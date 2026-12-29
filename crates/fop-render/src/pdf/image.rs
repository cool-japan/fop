//! PDF Image XObject support
//!
//! JPEG files go into the PDF as they are, where a reader of the PDF can decode
//! them. The samples of all other images are stored with FlateDecode, and their
//! transparency as a soft mask.

use super::compliance::PdfALevel;
use super::document::object::{ObjectRef, ObjectWriter, PdfDict, PdfValue, StreamData};
use crate::image_pixels::{big_endian, DocumentImages, LoadedImage, Pixels};
use fop_resources::{ColorModel, JpegStream, Orientation, Raster};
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

impl ImageXObject {
    /// An image file of any format that can be decoded
    #[cfg(test)]
    pub fn from_bytes(file: &[u8]) -> Result<Self> {
        let images = DocumentImages::silent();
        Self::new(&images, &images.load(file)?)
    }

    /// The image with everything of it that is transparent on white
    pub(super) fn on_paper(images: &DocumentImages, image: &LoadedImage) -> Result<Self> {
        let raster = images.decode(image)?;
        if raster.alpha.is_none() {
            return Self::new(images, image);
        }
        let pixels = Pixels::on_paper(&raster)?;
        Ok(Self {
            width: raster.width,
            height: raster.height,
            color_space: device_space(&pixels).to_string(),
            bits_per_component: 8,
            filter: "FlateDecode".to_string(),
            data: compress(&pixels.samples)?,
            icc_profile: raster.icc.clone(),
            orientation: image.info.orientation,
            ..Self::default()
        })
    }

    pub(super) fn new(images: &DocumentImages, image: &LoadedImage) -> Result<Self> {
        let mut object = match images.jpeg_stream(image)? {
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
            Ok((device_space(&pixels), 8, pixels.samples, None))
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
    pub(super) fn profile_for(&self, pdf_a: Option<PdfALevel>) -> Option<&Arc<[u8]>> {
        let last = pdf_a.map_or((1, 7), PdfALevel::pdf_version);
        self.usable_profile()
            .filter(|profile| profile_version(profile) <= last)
    }

    /// Forgets a usable profile that a file of this kind cannot have, and tells whether there was
    /// one.
    pub(super) fn drop_profile(&mut self, pdf_a: Option<PdfALevel>) -> bool {
        let is_lost = self.usable_profile().is_some() && self.profile_for(pdf_a).is_none();
        if is_lost {
            self.icc_profile = None;
        }
        is_lost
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
        pdf_a: Option<PdfALevel>,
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
}

fn device_space(pixels: &Pixels<'_>) -> &'static str {
    match pixels.channels {
        1 => "DeviceGray",
        4 => "DeviceCMYK",
        _ => "DeviceRGB",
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

    fn png(size: u32, color: oxiarc_png::ColorType, samples: &[u8]) -> Vec<u8> {
        let mut file = Vec::new();
        let mut encoder = oxiarc_png::Encoder::new(&mut file, size, size);
        encoder.set_color(color);
        encoder.set_depth(oxiarc_png::BitDepth::Eight);
        let mut writer = encoder.write_header().expect("test: should succeed");
        writer
            .write_image_data(samples)
            .expect("test: should succeed");
        drop(writer);
        file
    }

    /// ISO 32000-1, table 89: the entries of an image and their values
    fn assert_describes(image: &ImageXObject, side: i64, space: &str, filter: &str) {
        let name = PdfValue::name;
        let dict = image.describe(None);
        for (key, value) in [
            ("Type", name("XObject")),
            ("Subtype", name("Image")),
            ("Width", side.into()),
            ("Height", side.into()),
            ("ColorSpace", name(space)),
            ("BitsPerComponent", 8.into()),
            ("Filter", name(filter)),
        ] {
            assert_eq!(dict.get(key), Some(&value), "/{key}");
        }
    }

    /// The file is embedded as it is.
    #[test]
    fn a_jpeg_file_stays_whole() {
        let file = minimal_jpeg();
        let image = ImageXObject::from_bytes(&file).expect("test: should succeed");
        assert_describes(&image, 100, "DeviceRGB", "DCTDecode");
        assert_eq!(image.data, file);
    }

    #[test]
    fn the_samples_of_a_png_file_are_compressed() {
        let file = png(1, oxiarc_png::ColorType::Rgb, &[255, 0, 0]);
        let image = ImageXObject::from_bytes(&file).expect("test: should succeed");
        assert_describes(&image, 1, "DeviceRGB", "FlateDecode");
        let samples = oxiarc_deflate::zlib_decompress(&image.data);
        assert_eq!(samples.expect("test: zlib"), [255, 0, 0]);

        let file = png(2, oxiarc_png::ColorType::Grayscale, &[100, 150, 200, 250]);
        let image = ImageXObject::from_bytes(&file).expect("test: should succeed");
        assert_describes(&image, 2, "DeviceGray", "FlateDecode");
    }

    #[test]
    fn colors_are_stored_without_the_opacity() {
        let file = png(1, oxiarc_png::ColorType::Rgba, &[255, 128, 0, 200]);
        let image = ImageXObject::from_bytes(&file).expect("test: should succeed");
        assert_eq!(image.color_space, "DeviceRGB");
        let rgba = [10, 20, 30, 255, 40, 50, 60, 128];
        assert_eq!(
            pixel_tests::colors(oxiarc_png::ColorType::Rgba, 2, &rgba),
            [10, 20, 30, 40, 50, 60]
        );
        let gray = [50, 255, 100, 128, 200, 64];
        assert_eq!(
            pixel_tests::colors(oxiarc_png::ColorType::GrayscaleAlpha, 3, &gray),
            [50, 100, 200]
        );
    }

    #[test]
    fn what_is_no_image_is_an_error() {
        assert!(ImageXObject::from_bytes(&[]).is_err());
    }
}
