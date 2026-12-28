//! PDF Image XObject support
//!
//! JPEG files go into the PDF as they are, where a reader of the PDF can decode
//! them. The samples of all other images are stored with FlateDecode, and their
//! transparency as a soft mask.

use super::document::object::{ObjectRef, ObjectWriter, PdfDict, PdfValue, StreamData};
use super::document::PdfDocument;
use crate::image::ImageInfo;
use crate::image_pixels::{big_endian, DocumentImages, LoadedImage, Pixels};
use fop_context::Context;
use fop_layout::{AreaId, AreaTree};
use fop_resources::{ColorModel, ImageFormat, ImageId, JpegStream, Orientation, Raster};
use fop_resources::{RasterColor, Samples};
use fop_types::{FopError, Result};
use oxiarc_deflate::zlib_compress;
use std::borrow::Cow;
use std::collections::HashMap;
use std::io::Write;
use std::sync::Arc;

/// PDF Image XObject representation
#[derive(Debug, Clone, Default)]
pub struct ImageXObject {
    /// Image width in pixels
    pub width: u32,

    /// Image height in pixels
    pub height: u32,

    /// The device colour space of the samples, or of the colours in `palette`:
    /// DeviceGray, DeviceRGB or DeviceCMYK
    pub color_space: String,

    /// Bits per component: 1, 8 or 16
    pub bits_per_component: u8,

    /// Filter name (DCTDecode for JPEG, FlateDecode for all others)
    pub filter: String,

    /// Image data (JPEG data for DCTDecode, compressed for FlateDecode)
    pub data: Vec<u8>,

    /// The colours as red, green and blue, if the samples are their numbers; at
    /// most 256
    pub palette: Option<Vec<[u8; 3]>>,

    /// ICC profile for the colours, with as many components as `color_space`
    pub icc_profile: Option<Arc<[u8]>>,

    /// Whether the largest sample stands for no ink, as in the CMYK files of Adobe
    pub inverted: bool,

    /// The parameter `ColorTransform` of DCTDecode
    pub color_transform: Option<u8>,

    /// The opacity of each pixel with 8 bits, compressed for FlateDecode
    pub soft_mask: Option<Vec<u8>>,

    /// How the picture has to be turned when it is painted
    pub orientation: Orientation,
}

/// An image of a document as a page uses it
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageUse {
    /// Its index in the images of the document
    pub index: usize,
    /// How the stored picture has to be turned
    pub orientation: Orientation,
}

/// The images that a document has already, so that each of them is stored once
#[derive(Debug)]
pub(super) struct ImageCollection {
    images: DocumentImages,
    known: HashMap<ImageId, Option<ImageUse>>,
}

impl ImageCollection {
    /// An empty one; problems become events of `context`.
    pub fn new(context: Context) -> Self {
        Self {
            images: DocumentImages::new(context),
            known: HashMap::new(),
        }
    }

    /// Adds the images of an area tree to the document and returns them by their
    /// areas. Those that cannot be shown are reported and left out.
    pub fn collect(
        &mut self,
        tree: &AreaTree,
        document: &mut PdfDocument,
    ) -> Result<HashMap<AreaId, ImageUse>> {
        self.images.convert(tree, &mut self.known, |images, image| {
            let object = ImageXObject::new(images, image)?;
            let orientation = object.orientation;
            Ok(ImageUse {
                index: document.add_image_xobject(object),
                orientation,
            })
        })
    }
}

impl ImageXObject {
    /// Create an XObject from an image file of any format that can be decoded
    ///
    /// # Errors
    ///
    /// If the image is damaged, too large, or of an unknown kind.
    pub fn from_bytes(file: &[u8]) -> Result<Self> {
        let images = DocumentImages::silent();
        Self::new(&images, &images.load(file)?)
    }

    /// Create an XObject from ImageInfo
    ///
    /// # Errors
    ///
    /// Like [`Self::from_bytes`]
    pub fn from_image_info(info: &ImageInfo) -> Result<Self> {
        Self::from_bytes(&info.data)
    }

    /// Create an XObject from JPEG data
    ///
    /// The file is embedded unchanged with the DCTDecode filter, unless it is of a
    /// kind that PDF does not allow; then its samples are.
    ///
    /// # Errors
    ///
    /// If this is not a JPEG file, and like [`Self::from_bytes`]
    pub fn from_jpeg(jpeg_data: &[u8]) -> Result<Self> {
        Self::of_format(jpeg_data, ImageFormat::Jpeg)
    }

    /// Create an XObject from PNG data
    ///
    /// # Errors
    ///
    /// If this is not a PNG file, and like [`Self::from_bytes`]
    pub fn from_png(png_data: &[u8]) -> Result<Self> {
        Self::of_format(png_data, ImageFormat::Png)
    }

    fn of_format(file: &[u8], expected: ImageFormat) -> Result<Self> {
        let format = ImageFormat::detect(file);
        if format != expected {
            return Err(FopError::Image(format!(
                "this is not a {expected} image (format: {format})"
            )));
        }
        Self::from_bytes(file)
    }

    pub(super) fn new(images: &DocumentImages, image: &LoadedImage) -> Result<Self> {
        let mut object = match images.jpeg_stream(image) {
            Some(stream) => Self::of_jpeg_stream(stream, image)?,
            None => Self::of_raster(&*images.decode(image)?)?,
        };
        object.orientation = image.info.orientation;
        Ok(object)
    }

    fn of_jpeg_stream(stream: JpegStream, image: &LoadedImage) -> Result<Self> {
        let color_space = match stream.color {
            ColorModel::Gray => "DeviceGray",
            ColorModel::Rgb => "DeviceRGB",
            ColorModel::Cmyk => "DeviceCMYK",
            // Not `FopError::Image`, which would mean that this has been reported
            _ => {
                return Err(FopError::Generic(
                    "the colours of an image are of an unknown kind".to_string(),
                ))
            }
        };
        Ok(Self {
            width: image.info.width,
            height: image.info.height,
            color_space: color_space.to_string(),
            bits_per_component: 8,
            filter: "DCTDecode".to_string(),
            data: stream.data.to_vec(),
            icc_profile: stream.icc,
            inverted: stream.inverted,
            color_transform: stream.color_transform,
            ..Self::default()
        })
    }

    fn of_raster(raster: &Raster) -> Result<Self> {
        let eight = |raster| -> Result<_> {
            let pixels = Pixels::colors(raster)?;
            let color_space = match pixels.channels {
                1 => "DeviceGray",
                4 => "DeviceCMYK",
                _ => "DeviceRGB",
            };
            Ok((color_space, 8, pixels.samples, None))
        };
        let (color_space, bits, samples, palette) = match (&raster.samples, &raster.color) {
            (Samples::Bits1(data) | Samples::U8(data), RasterColor::Indexed(palette))
                if (1..=256).contains(&palette.len()) =>
            {
                let bits = raster.samples.bits();
                ("DeviceRGB", bits, Cow::from(data), Some(palette.clone()))
            }
            (Samples::Bits1(data), RasterColor::Gray) => ("DeviceGray", 1, data.into(), None),
            (Samples::U16(data), RasterColor::Gray) => {
                ("DeviceGray", 16, big_endian(data).into(), None)
            }
            (Samples::U16(data), RasterColor::Rgb) => {
                ("DeviceRGB", 16, big_endian(data).into(), None)
            }
            (Samples::U16(data), RasterColor::Cmyk) => {
                ("DeviceCMYK", 16, big_endian(data).into(), None)
            }
            _ => eight(raster)?,
        };
        let soft_mask = raster.alpha.as_deref().map(compress).transpose()?;
        Ok(Self {
            width: raster.width,
            height: raster.height,
            color_space: color_space.to_string(),
            bits_per_component: bits,
            filter: "FlateDecode".to_string(),
            data: compress(&samples)?,
            palette,
            icc_profile: raster.icc.clone(),
            soft_mask,
            ..Self::default()
        })
    }

    /// The first version of PDF that has everything this image needs
    pub(super) fn required_version(&self) -> (u32, u32) {
        let samples = match (self.bits_per_component, &self.soft_mask) {
            (16, _) => (1, 5),
            (_, Some(_)) => (1, 4),
            _ => (1, 0),
        };
        let profile = self.usable_profile().map_or((1, 0), profile_version);
        samples.max(profile)
    }

    /// The ICC profile, unless it is for something else than PDF allows (ISO
    /// 32000-1, table 67)
    fn usable_profile(&self) -> Option<&Arc<[u8]>> {
        self.icc_profile.as_ref().filter(|profile| {
            let class = profile.get(12..16).unwrap_or_default();
            let is_for_colors = matches!(class, b"scnr" | b"mntr" | b"prtr" | b"spac");
            is_for_colors && profile.get(8).is_some_and(|major| (2..=4).contains(major))
        })
    }

    /// The ICC profile that a file of this kind gets. PDF 1.4, the base of PDF/A-1,
    /// has no profiles of version 4.
    pub(super) fn profile_for(&self, pdf_a: bool) -> Option<&Arc<[u8]>> {
        self.usable_profile()
            .filter(|profile| !pdf_a || profile_version(profile) <= (1, 4))
    }

    /// The entries of the dictionary that describe the samples
    fn describe(&self, profile: Option<ObjectRef>) -> PdfDict {
        let device = PdfValue::name(&self.color_space);
        let base = match profile {
            Some(profile) => PdfValue::Array(vec![PdfValue::name("ICCBased"), profile.into()]),
            None => device,
        };
        let space = match &self.palette {
            Some(palette) => PdfValue::Array(vec![
                PdfValue::name("Indexed"),
                base,
                PdfValue::Integer(palette.len() as i64 - 1),
                PdfValue::Bytes(palette.concat()),
            ]),
            None => base,
        };
        let mut dict = PdfDict::of_type("XObject")
            .with("Subtype", PdfValue::name("Image"))
            .with("Width", i64::from(self.width))
            .with("Height", i64::from(self.height))
            .with("ColorSpace", space)
            .with("BitsPerComponent", i64::from(self.bits_per_component))
            .with("Filter", PdfValue::name(&self.filter));
        if self.inverted {
            let ranges = [1, 0].repeat(self.components());
            let ranges: Vec<PdfValue> = ranges.into_iter().map(PdfValue::Integer).collect();
            dict.insert("Decode", ranges);
        }
        if let Some(transform) = self.color_transform {
            let parameters = PdfDict::new().with("ColorTransform", i64::from(transform));
            dict.insert("DecodeParms", parameters);
        }
        dict
    }

    /// Components of the device colour space
    fn components(&self) -> usize {
        match self.color_space.as_str() {
            "DeviceGray" => 1,
            "DeviceCMYK" => 4,
            _ => 3,
        }
    }

    /// Writes the image and the objects that belong to it. `profiles` has the ICC
    /// profiles that are in the file already.
    pub(super) fn write(
        &self,
        writer: &mut ObjectWriter<impl Write>,
        profiles: &mut HashMap<Arc<[u8]>, ObjectRef>,
        pdf_a: bool,
    ) -> Result<ObjectRef> {
        let target = writer.allocate();
        let profile = match self.profile_for(pdf_a) {
            None => None,
            Some(profile) => Some(match profiles.get(profile) {
                Some(&object) => object,
                None => {
                    let object = writer.allocate();
                    let dict = PdfDict::new()
                        .with("N", self.components() as i64)
                        .with("Alternate", PdfValue::name(&self.color_space));
                    writer.write_stream(object, dict, profile, StreamData::Compressible)?;
                    profiles.insert(Arc::clone(profile), object);
                    object
                }
            }),
        };
        let mut dict = self.describe(profile);
        if let Some(mask) = &self.soft_mask {
            let object = writer.allocate();
            let mask_dict = Self {
                width: self.width,
                height: self.height,
                color_space: "DeviceGray".to_string(),
                bits_per_component: 8,
                filter: "FlateDecode".to_string(),
                ..Self::default()
            }
            .describe(None);
            writer.write_stream(object, mask_dict, mask, StreamData::Verbatim)?;
            dict.insert("SMask", object);
        }
        writer.write_stream(target, dict, &self.data, StreamData::Verbatim)?;
        Ok(target)
    }

    /// Generate the PDF XObject dictionary up to the start of the stream
    ///
    /// The ICC profile and the soft mask are objects of their own, which this
    /// cannot refer to; [`PdfDocument`] writes them.
    pub fn to_pdf_stream(&self, object_id: u32) -> String {
        let mut result = format!("{object_id} 0 obj\n<<\n/Type /XObject\n/Subtype /Image\n");
        let space = match &self.palette {
            Some(palette) => {
                let colors = palette.as_flattened().iter();
                let colors: String = colors.map(|byte| format!("{byte:02X}")).collect();
                let last = palette.len().saturating_sub(1);
                format!("[/Indexed /{} {last} <{colors}>]", self.color_space)
            }
            None => format!("/{}", self.color_space),
        };
        result.push_str(&format!(
            "/Width {}\n/Height {}\n/ColorSpace {space}\n/BitsPerComponent {}\n/Filter /{}\n",
            self.width, self.height, self.bits_per_component, self.filter
        ));
        if self.inverted {
            let ranges = vec!["1 0"; self.components()].join(" ");
            result.push_str(&format!("/Decode [{ranges}]\n"));
        }
        if let Some(transform) = self.color_transform {
            result.push_str(&format!("/DecodeParms <</ColorTransform {transform}>>\n"));
        }
        result.push_str(&format!("/Length {}\n>>\nstream\n", self.data.len()));

        // Binary data will be added separately
        result
    }

    /// Get the stream data
    pub fn stream_data(&self) -> &[u8] {
        &self.data
    }

    /// Get the stream end marker
    pub fn stream_end() -> &'static str {
        "\nendstream\nendobj\n"
    }
}

fn compress(data: &[u8]) -> Result<Vec<u8>> {
    zlib_compress(data, 6).map_err(|e| FopError::Generic(format!("Compression error: {e}")))
}

/// The version of PDF that came with this version of ICC profiles (ISO 32000-1,
/// table 67). The header has it as major version, minor version and revision.
fn profile_version(profile: &Arc<[u8]>) -> (u32, u32) {
    match (profile.get(8), profile.get(9).map(|minor| minor >> 4)) {
        (Some(4), Some(0)) => (1, 5),
        (Some(4), Some(1)) => (1, 6),
        (Some(4), _) => (1, 7),
        _ => (1, 3),
    }
}

#[cfg(test)]
mod pixel_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::ImageFormat;

    // Minimal JPEG header (SOI + SOF0 + EOI)
    fn minimal_jpeg() -> Vec<u8> {
        vec![
            0xFF, 0xD8, // SOI (Start of Image)
            0xFF, 0xE0, // APP0
            0x00, 0x10, // Length
            0x4A, 0x46, 0x49, 0x46, 0x00, // "JFIF\0"
            0x01, 0x01, // Version 1.1
            0x00, // Density units
            0x00, 0x01, 0x00, 0x01, // X and Y density
            0x00, 0x00, // Thumbnail size
            0xFF, 0xC0, // SOF0 (Start of Frame, baseline DCT)
            0x00, 0x11, // Length
            0x08, // Precision (8 bits)
            0x00, 0x64, // Height (100)
            0x00, 0x64, // Width (100)
            0x03, // Number of components (RGB)
            0x01, 0x22, 0x00, // Component 1 (Y)
            0x02, 0x11, 0x01, // Component 2 (Cb)
            0x03, 0x11, 0x01, // Component 3 (Cr)
            0xFF, 0xD9, // EOI (End of Image)
        ]
    }

    #[test]
    fn test_jpeg_xobject_creation() {
        let jpeg_data = minimal_jpeg();
        let xobject = ImageXObject::from_jpeg(&jpeg_data).expect("test: should succeed");

        assert_eq!(xobject.width, 100);
        assert_eq!(xobject.height, 100);
        assert_eq!(xobject.color_space, "DeviceRGB");
        assert_eq!(xobject.bits_per_component, 8);
        assert_eq!(xobject.filter, "DCTDecode");
        assert_eq!(xobject.data.len(), jpeg_data.len());
    }

    #[test]
    fn test_jpeg_xobject_pdf_stream() {
        let jpeg_data = minimal_jpeg();
        let xobject = ImageXObject::from_jpeg(&jpeg_data).expect("test: should succeed");
        let pdf_stream = xobject.to_pdf_stream(5);

        assert!(pdf_stream.contains("5 0 obj"));
        assert!(pdf_stream.contains("/Type /XObject"));
        assert!(pdf_stream.contains("/Subtype /Image"));
        assert!(pdf_stream.contains("/Width 100"));
        assert!(pdf_stream.contains("/Height 100"));
        assert!(pdf_stream.contains("/ColorSpace /DeviceRGB"));
        assert!(pdf_stream.contains("/BitsPerComponent 8"));
        assert!(pdf_stream.contains("/Filter /DCTDecode"));
        assert!(pdf_stream.contains(&format!("/Length {}", jpeg_data.len())));
        assert!(pdf_stream.contains("stream"));
    }

    #[test]
    fn test_jpeg_xobject_stream_data() {
        let jpeg_data = minimal_jpeg();
        let xobject = ImageXObject::from_jpeg(&jpeg_data).expect("test: should succeed");
        let stream_data = xobject.stream_data();

        assert_eq!(stream_data, &jpeg_data[..]);
    }

    #[test]
    fn test_jpeg_xobject_stream_end() {
        let end = ImageXObject::stream_end();
        assert_eq!(end, "\nendstream\nendobj\n");
    }

    /// Create a minimal valid PNG image (1x1 red pixel)
    fn create_test_png() -> Vec<u8> {
        let mut png_data = Vec::new();
        let mut encoder = oxiarc_png::Encoder::new(&mut png_data, 1, 1);
        encoder.set_color(oxiarc_png::ColorType::Rgb);
        encoder.set_depth(oxiarc_png::BitDepth::Eight);

        let mut writer = encoder.write_header().expect("test: should succeed");
        let data = vec![255, 0, 0]; // Red pixel
        writer
            .write_image_data(&data)
            .expect("test: should succeed");
        drop(writer);

        png_data
    }

    #[test]
    fn test_png_xobject_creation() {
        let png_data = create_test_png();
        let xobject = ImageXObject::from_png(&png_data).expect("test: should succeed");

        assert_eq!(xobject.width, 1);
        assert_eq!(xobject.height, 1);
        assert_eq!(xobject.color_space, "DeviceRGB");
        assert_eq!(xobject.bits_per_component, 8);
        assert_eq!(xobject.filter, "FlateDecode");
        assert!(!xobject.data.is_empty());
    }

    #[test]
    fn test_png_xobject_pdf_stream() {
        let png_data = create_test_png();
        let xobject = ImageXObject::from_png(&png_data).expect("test: should succeed");
        let pdf_stream = xobject.to_pdf_stream(6);

        assert!(pdf_stream.contains("6 0 obj"));
        assert!(pdf_stream.contains("/Type /XObject"));
        assert!(pdf_stream.contains("/Subtype /Image"));
        assert!(pdf_stream.contains("/Width 1"));
        assert!(pdf_stream.contains("/Height 1"));
        assert!(pdf_stream.contains("/ColorSpace /DeviceRGB"));
        assert!(pdf_stream.contains("/BitsPerComponent 8"));
        assert!(pdf_stream.contains("/Filter /FlateDecode"));
        assert!(pdf_stream.contains("stream"));
    }

    #[test]
    fn test_strip_alpha_rgba() {
        let rgba = vec![
            255, 0, 0, 255, // Red with full alpha
            0, 255, 0, 128, // Green with half alpha
        ];

        let rgb = pixel_tests::colors(oxiarc_png::ColorType::Rgba, 2, &rgba);

        assert_eq!(rgb, vec![255, 0, 0, 0, 255, 0]);
    }

    #[test]
    fn test_strip_alpha_grayscale() {
        let ga = vec![
            128, 255, // Gray 128 with full alpha
            64, 128, // Gray 64 with half alpha
        ];

        let gray = pixel_tests::colors(oxiarc_png::ColorType::GrayscaleAlpha, 2, &ga);

        assert_eq!(gray, vec![128, 64]);
    }

    #[test]
    fn test_from_image_info_jpeg() {
        let jpeg_data = minimal_jpeg();
        let image_info = ImageInfo {
            format: ImageFormat::JPEG,
            width_px: 100,
            height_px: 100,
            bits_per_component: 8,
            color_space: "DeviceRGB".to_string(),
            data: jpeg_data,
        };

        let xobject = ImageXObject::from_image_info(&image_info).expect("test: should succeed");
        assert_eq!(xobject.filter, "DCTDecode");
    }

    #[test]
    fn test_from_image_info_unknown() {
        let image_info = ImageInfo {
            format: ImageFormat::Unknown,
            width_px: 100,
            height_px: 100,
            bits_per_component: 8,
            color_space: "DeviceRGB".to_string(),
            data: vec![],
        };

        let result = ImageXObject::from_image_info(&image_info);
        assert!(result.is_err());
    }
}

#[cfg(test)]
mod tests_extended {
    use super::*;

    // ── JPEG magic bytes and header ──────────────────────────────────────────

    /// The headers of a JPEG file, without a scan
    fn minimal_jpeg() -> Vec<u8> {
        vec![
            0xFF, 0xD8, // SOI
            0xFF, 0xE0, // APP0
            0x00, 0x10, // Length 16
            0x4A, 0x46, 0x49, 0x46, 0x00, // "JFIF\0"
            0x01, 0x01, // Version 1.1
            0x00, // Density units
            0x00, 0x01, 0x00, 0x01, // X and Y density
            0x00, 0x00, // Thumbnail size
            0xFF, 0xC0, // SOF0
            0x00, 0x11, // Length 17
            0x08, // Precision 8
            0x00, 0x64, // Height 100
            0x00, 0x64, // Width 100
            0x03, // 3 components
            0x01, 0x22, 0x00, 0x02, 0x11, 0x01, 0x03, 0x11, 0x01, 0xFF, 0xD9, // EOI
        ]
    }

    fn create_test_png_1x1() -> Vec<u8> {
        let mut png_data = Vec::new();
        let mut encoder = oxiarc_png::Encoder::new(&mut png_data, 1, 1);
        encoder.set_color(oxiarc_png::ColorType::Rgb);
        encoder.set_depth(oxiarc_png::BitDepth::Eight);
        let mut writer = encoder.write_header().expect("test: should succeed");
        writer
            .write_image_data(&[255u8, 0, 0])
            .expect("test: should succeed");
        drop(writer);
        png_data
    }

    fn create_test_png_gray() -> Vec<u8> {
        let mut png_data = Vec::new();
        let mut encoder = oxiarc_png::Encoder::new(&mut png_data, 2, 2);
        encoder.set_color(oxiarc_png::ColorType::Grayscale);
        encoder.set_depth(oxiarc_png::BitDepth::Eight);
        let mut writer = encoder.write_header().expect("test: should succeed");
        writer
            .write_image_data(&[100u8, 150, 200, 250])
            .expect("test: should succeed");
        drop(writer);
        png_data
    }

    fn create_test_png_rgba() -> Vec<u8> {
        let mut png_data = Vec::new();
        let mut encoder = oxiarc_png::Encoder::new(&mut png_data, 1, 1);
        encoder.set_color(oxiarc_png::ColorType::Rgba);
        encoder.set_depth(oxiarc_png::BitDepth::Eight);
        let mut writer = encoder.write_header().expect("test: should succeed");
        writer
            .write_image_data(&[255u8, 128, 0, 200])
            .expect("test: should succeed");
        drop(writer);
        png_data
    }

    // ── JPEG magic bytes ─────────────────────────────────────────────────────

    #[test]
    fn test_jpeg_soi_marker() {
        let data = minimal_jpeg();
        // JPEG files start with SOI marker 0xFF 0xD8
        assert_eq!(data[0], 0xFF);
        assert_eq!(data[1], 0xD8);
    }

    #[test]
    fn test_jpeg_xobject_stores_original_data() {
        let jpeg_data = minimal_jpeg();
        let xobj = ImageXObject::from_jpeg(&jpeg_data).expect("test: should succeed");
        // DCT decode stores the raw JPEG bytes
        assert_eq!(xobj.data, jpeg_data);
        assert_eq!(xobj.stream_data(), &jpeg_data[..]);
    }

    #[test]
    fn test_jpeg_xobject_filter_is_dctdecode() {
        let jpeg_data = minimal_jpeg();
        let xobj = ImageXObject::from_jpeg(&jpeg_data).expect("test: should succeed");
        assert_eq!(xobj.filter, "DCTDecode");
    }

    #[test]
    fn test_jpeg_color_space_is_device_rgb() {
        let jpeg_data = minimal_jpeg();
        let xobj = ImageXObject::from_jpeg(&jpeg_data).expect("test: should succeed");
        assert_eq!(xobj.color_space, "DeviceRGB");
    }

    #[test]
    fn test_jpeg_bits_per_component_is_8() {
        let jpeg_data = minimal_jpeg();
        let xobj = ImageXObject::from_jpeg(&jpeg_data).expect("test: should succeed");
        assert_eq!(xobj.bits_per_component, 8);
    }

    // ── Image dictionary entries ─────────────────────────────────────────────

    #[test]
    fn test_pdf_stream_type_xobject() {
        let jpeg_data = minimal_jpeg();
        let xobj = ImageXObject::from_jpeg(&jpeg_data).expect("test: should succeed");
        let stream = xobj.to_pdf_stream(10);
        assert!(stream.contains("/Type /XObject"), "/Type /XObject missing");
    }

    #[test]
    fn test_pdf_stream_subtype_image() {
        let jpeg_data = minimal_jpeg();
        let xobj = ImageXObject::from_jpeg(&jpeg_data).expect("test: should succeed");
        let stream = xobj.to_pdf_stream(10);
        assert!(
            stream.contains("/Subtype /Image"),
            "/Subtype /Image missing"
        );
    }

    #[test]
    fn test_pdf_stream_width_entry() {
        let png_data = create_test_png_1x1();
        let xobj = ImageXObject::from_png(&png_data).expect("test: should succeed");
        let stream = xobj.to_pdf_stream(7);
        assert!(stream.contains("/Width 1"), "/Width entry wrong");
    }

    #[test]
    fn test_pdf_stream_height_entry() {
        let png_data = create_test_png_1x1();
        let xobj = ImageXObject::from_png(&png_data).expect("test: should succeed");
        let stream = xobj.to_pdf_stream(7);
        assert!(stream.contains("/Height 1"), "/Height entry wrong");
    }

    #[test]
    fn test_pdf_stream_colorspace_device_rgb() {
        let png_data = create_test_png_1x1();
        let xobj = ImageXObject::from_png(&png_data).expect("test: should succeed");
        let stream = xobj.to_pdf_stream(7);
        assert!(
            stream.contains("/ColorSpace /DeviceRGB"),
            "ColorSpace entry wrong: {}",
            stream
        );
    }

    #[test]
    fn test_pdf_stream_bits_per_component_8() {
        let png_data = create_test_png_1x1();
        let xobj = ImageXObject::from_png(&png_data).expect("test: should succeed");
        let stream = xobj.to_pdf_stream(7);
        assert!(
            stream.contains("/BitsPerComponent 8"),
            "BitsPerComponent missing"
        );
    }

    #[test]
    fn test_pdf_stream_has_stream_keyword() {
        let png_data = create_test_png_1x1();
        let xobj = ImageXObject::from_png(&png_data).expect("test: should succeed");
        let stream = xobj.to_pdf_stream(7);
        assert!(stream.contains("stream\n"), "stream keyword missing");
    }

    #[test]
    fn test_pdf_stream_length_matches_data() {
        let jpeg_data = minimal_jpeg();
        let xobj = ImageXObject::from_jpeg(&jpeg_data).expect("test: should succeed");
        let stream = xobj.to_pdf_stream(5);
        let expected = format!("/Length {}", jpeg_data.len());
        assert!(stream.contains(&expected), "Length entry wrong: {}", stream);
    }

    #[test]
    fn test_stream_end_marker() {
        let end = ImageXObject::stream_end();
        assert!(end.contains("endstream"), "endstream missing");
        assert!(end.contains("endobj"), "endobj missing");
    }

    // ── PNG-specific tests ───────────────────────────────────────────────────

    #[test]
    fn test_png_xobject_filter_is_flatedecode() {
        let png_data = create_test_png_1x1();
        let xobj = ImageXObject::from_png(&png_data).expect("test: should succeed");
        assert_eq!(xobj.filter, "FlateDecode");
    }

    #[test]
    fn test_png_grayscale_color_space() {
        let png_data = create_test_png_gray();
        let xobj = ImageXObject::from_png(&png_data).expect("test: should succeed");
        assert_eq!(xobj.color_space, "DeviceGray");
    }

    #[test]
    fn test_png_rgba_strips_alpha_to_rgb() {
        let png_data = create_test_png_rgba();
        let xobj = ImageXObject::from_png(&png_data).expect("test: should succeed");
        // Alpha stripped → DeviceRGB
        assert_eq!(xobj.color_space, "DeviceRGB");
    }

    #[test]
    fn test_png_data_is_compressed() {
        let png_data = create_test_png_1x1();
        let xobj = ImageXObject::from_png(&png_data).expect("test: should succeed");
        // Compressed data should be non-empty
        assert!(!xobj.data.is_empty());
        // The raw pixel data (3 bytes for 1x1 RGB) gets compressed; the result
        // is not equal to the raw pixel bytes.
        assert_ne!(xobj.data, vec![255u8, 0, 0]);
    }

    #[test]
    fn test_png_2x2_dimensions() {
        let png_data = create_test_png_gray();
        let xobj = ImageXObject::from_png(&png_data).expect("test: should succeed");
        assert_eq!(xobj.width, 2);
        assert_eq!(xobj.height, 2);
    }

    // ── Strip alpha helpers ──────────────────────────────────────────────────

    #[test]
    fn test_strip_alpha_rgba_pixel_order() {
        // 2 pixels: RGBA RGBA → RGB RGB
        let rgba = vec![10u8, 20, 30, 255, 40, 50, 60, 128];
        let rgb = pixel_tests::colors(oxiarc_png::ColorType::Rgba, 2, &rgba);
        assert_eq!(rgb, vec![10, 20, 30, 40, 50, 60]);
    }

    #[test]
    fn test_strip_alpha_grayscale_alpha_removed() {
        // 3 pixels: GA GA GA → G G G
        let ga = vec![50u8, 255, 100, 128, 200, 64];
        let gray = pixel_tests::colors(oxiarc_png::ColorType::GrayscaleAlpha, 3, &ga);
        assert_eq!(gray, vec![50, 100, 200]);
    }

    // ── Object ID in PDF stream ──────────────────────────────────────────────

    #[test]
    fn test_pdf_stream_uses_provided_object_id() {
        let jpeg_data = minimal_jpeg();
        let xobj = ImageXObject::from_jpeg(&jpeg_data).expect("test: should succeed");

        for id in [1u32, 42, 100, 999] {
            let stream = xobj.to_pdf_stream(id);
            assert!(
                stream.starts_with(&format!("{} 0 obj\n", id)),
                "object id {} not at start: {}",
                id,
                &stream[..20]
            );
        }
    }

    // ── from_image_info dispatch ─────────────────────────────────────────────

    #[test]
    fn test_from_image_info_png_dispatch() {
        let png_data = create_test_png_1x1();
        let info = ImageInfo {
            format: crate::image::ImageFormat::PNG,
            width_px: 1,
            height_px: 1,
            bits_per_component: 8,
            color_space: "DeviceRGB".to_string(),
            data: png_data,
        };
        let xobj = ImageXObject::from_image_info(&info).expect("test: should succeed");
        assert_eq!(xobj.filter, "FlateDecode");
    }
}
