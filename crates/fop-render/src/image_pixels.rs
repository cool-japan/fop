//! The images of an area tree, as the renderers need them.
//!
//! `fop-resources` reads and decodes the files. The renderers differ in what they
//! can take over: PDF has all kinds of samples, PostScript no transparency, and
//! SVG only whole PNG and JPEG files.

use crate::engine::Conversion;
use fop_context::{CollectSink, Context};
use fop_layout::{AreaId, AreaTree};
use fop_resources::{
    ColorModel, DenyAll, ImageFormat, ImageId, ImageInfo, ImageStore, ImageStoreOptions,
    JpegStream, Orientation, Raster, RasterColor, Samples,
};
use fop_types::{FopError, Result};
use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

/// The images of one document
///
/// The area tree holds the files of its images. The store makes one image of
/// equal files, and reports the ones that cannot be shown as events of the
/// context. Finished pages refer to images in the store of the conversion instead.
#[derive(Debug)]
pub(crate) enum DocumentImages {
    Own {
        ctx: Context,
        store: Box<ImageStore>,
    },
    Shared(Conversion),
}

impl Default for DocumentImages {
    /// Problems go to the log.
    fn default() -> Self {
        Self::new(Context::default())
    }
}

/// An image that can be shown, as far as its header tells
#[derive(Debug, Clone)]
pub(crate) struct LoadedImage {
    pub id: ImageId,
    pub info: Arc<ImageInfo>,
}

impl DocumentImages {
    /// Problems become events of this context.
    pub fn new(ctx: Context) -> Self {
        // A renderer decodes an image once and keeps what it has made of it.
        let options = ImageStoreOptions::default().with_cache_bytes(0);
        Self::Own {
            ctx,
            store: Box::new(ImageStore::new(Arc::new(DenyAll), options)),
        }
    }

    /// Those of a conversion, which layout has loaded
    pub fn of(conversion: &Conversion) -> Self {
        Self::Shared(conversion.clone())
    }

    fn context(&self) -> &Context {
        match self {
            Self::Own { ctx, .. } => ctx,
            Self::Shared(conversion) => conversion.context(),
        }
    }

    fn store(&self) -> &ImageStore {
        match self {
            Self::Own { store, .. } => store,
            Self::Shared(conversion) => conversion.services().images,
        }
    }

    /// An image that is in the store already
    pub fn get(&self, id: ImageId) -> Result<LoadedImage> {
        let info = self.store().info(id).ok_or_else(missing)?;
        Ok(LoadedImage { id, info })
    }

    /// The image in another form. `known` has those that are converted already; `None`
    /// stands for one that cannot be shown, which has been reported.
    ///
    /// # Errors
    ///
    /// Everything except [`FopError::Image`], which concerns the image alone.
    pub fn converted<T: Clone>(
        &self,
        id: ImageId,
        known: &mut HashMap<ImageId, Option<T>>,
        convert: impl FnOnce(&Self, &LoadedImage) -> Result<T>,
    ) -> Result<Option<T>> {
        if let Some(converted) = known.get(&id) {
            return Ok(converted.clone());
        }
        let converted = shown(convert(self, &self.get(id)?))?;
        known.insert(id, converted.clone());
        Ok(converted)
    }

    /// For callers that get every problem as an error and need no events
    pub fn silent() -> Self {
        let context = Context::builder().sink(Arc::new(CollectSink::default()));
        Self::new(context.build().unwrap_or_default())
    }

    /// The same with the limits of a job
    #[cfg(feature = "raster")]
    pub fn silent_with_limits(ctx: &Context) -> Self {
        let context = Context::builder().limits(ctx.limits().clone());
        let context = context.sink(Arc::new(CollectSink::default()));
        Self::new(context.build().unwrap_or_default())
    }

    /// Reads the header of an image file.
    ///
    /// # Errors
    ///
    /// [`FopError::Image`] if the file is not an image that can be shown, which
    /// has been reported. Every other error has to end the job.
    pub fn load(&self, file: &[u8]) -> Result<LoadedImage> {
        let id = self.store().insert(self.context(), Arc::from(file))?;
        self.get(id)
    }

    /// Decodes the pixels. Errors are like those of [`Self::load`].
    pub fn decode(&self, image: &LoadedImage) -> Result<Arc<Raster>> {
        Ok(self.store().decode(self.context(), image.id)?)
    }

    /// The file, if it is a JPEG image that other programs can read, too
    pub fn jpeg_stream(&self, image: &LoadedImage) -> Option<JpegStream> {
        self.store().jpeg_stream(image.id)
    }

    /// The file as it is in the area tree
    fn source(&self, image: &LoadedImage) -> Result<Arc<[u8]>> {
        let source = self.store().source(image.id);
        source.ok_or_else(missing)
    }

    /// Converts the images of a document and returns them by their areas.
    ///
    /// `known` has the images that are converted already, so that equal ones are
    /// converted once; `None` stands for one that cannot be shown. Such images are
    /// left out.
    ///
    /// # Errors
    ///
    /// Everything except [`FopError::Image`], which concerns one image alone.
    pub fn convert<T: Clone>(
        &self,
        tree: &AreaTree,
        known: &mut HashMap<ImageId, Option<T>>,
        mut convert: impl FnMut(&Self, &LoadedImage) -> Result<T>,
    ) -> Result<HashMap<AreaId, T>> {
        let mut images = HashMap::new();
        // The store copies a file and calculates its SHA-256 every time, which is
        // slow for a logo on every page.
        let mut files: HashMap<&[u8], Option<T>> = HashMap::new();
        for (area, file) in crate::paint::images(tree) {
            let converted = match files.get(file) {
                Some(converted) => converted.clone(),
                None => {
                    let converted = self.convert_file(file, known, &mut convert)?;
                    files.insert(file, converted.clone());
                    converted
                }
            };
            if let Some(converted) = converted {
                images.insert(area, converted);
            }
        }
        Ok(images)
    }

    fn convert_file<T: Clone>(
        &self,
        file: &[u8],
        known: &mut HashMap<ImageId, Option<T>>,
        convert: &mut impl FnMut(&Self, &LoadedImage) -> Result<T>,
    ) -> Result<Option<T>> {
        let Some(image) = shown(self.load(file))? else {
            return Ok(None);
        };
        self.converted(image.id, known, convert)
    }
}

/// `None` for an image that cannot be shown. The store has reported it.
pub(crate) fn shown<T>(result: Result<T>) -> Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(FopError::Image(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

/// The matrix `[a b c d e f]` that turns a stored picture into the shown one.
///
/// Both are one unit wide and high with the origin at the top left corner and y
/// downwards. A point goes to `(a x + c y + e, b x + d y + f)`.
pub(crate) fn turn(orientation: Orientation) -> [f64; 6] {
    match orientation {
        Orientation::Normal => [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        Orientation::FlipHorizontal => [-1.0, 0.0, 0.0, 1.0, 1.0, 0.0],
        Orientation::Rotate180 => [-1.0, 0.0, 0.0, -1.0, 1.0, 1.0],
        Orientation::FlipVertical => [1.0, 0.0, 0.0, -1.0, 0.0, 1.0],
        Orientation::Transpose => [0.0, 1.0, 1.0, 0.0, 0.0, 0.0],
        Orientation::Rotate90 => [0.0, 1.0, -1.0, 0.0, 1.0, 0.0],
        Orientation::Transverse => [0.0, -1.0, -1.0, 0.0, 1.0, 1.0],
        Orientation::Rotate270 => [0.0, -1.0, 1.0, 0.0, 0.0, 1.0],
    }
}

/// The same as [`turn`] for the unit squares of PDF and PostScript, which have the
/// origin at the bottom left corner and y upwards
pub(crate) fn turn_upwards(orientation: Orientation) -> [f64; 6] {
    let [a, b, c, d, e, f] = turn(orientation);
    // 0 minus the value, because -0 would be written with its sign.
    [a, 0.0 - b, 0.0 - c, d, c + e, 1.0 - d - f]
}

/// The nearest value of 8 bits: 65535 = 255 x 257
fn to_8_bits(sample: u16) -> u8 {
    ((u32::from(sample) + 128) / 257) as u8
}

// These two are mistakes of the program, which nobody has reported. They are not of
// the kind that leaves an image out, so that they do not go unnoticed.

fn missing() -> FopError {
    FopError::Generic("the store of images has lost one".to_string())
}

fn unknown_samples() -> FopError {
    FopError::Generic("the samples of an image are of an unknown kind".to_string())
}

/// All samples with 8 bits, and the numbers of a palette as such
fn samples_of_8_bits(raster: &Raster) -> Result<Cow<'_, [u8]>> {
    Ok(match &raster.samples {
        Samples::U8(samples) => Cow::Borrowed(samples),
        Samples::U16(samples) => samples.iter().map(|&sample| to_8_bits(sample)).collect(),
        Samples::Bits1(bits) => {
            let width = raster.width as usize;
            let white = match raster.color {
                RasterColor::Indexed(_) => 1,
                _ => 255,
            };
            bits.chunks(width.div_ceil(8).max(1))
                .flat_map(|row| {
                    (0..width).map(move |x| {
                        let bit = row.get(x / 8).map_or(0, |byte| byte >> (7 - x % 8) & 1);
                        bit * white
                    })
                })
                .collect()
        }
        _ => return Err(unknown_samples()),
    })
}

/// The samples of an image with 8 bits each, row by row from the top
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pixels<'a> {
    /// 1 for gray, 3 for RGB, 4 for CMYK, where 0 is no ink
    pub channels: u8,
    pub samples: Cow<'a, [u8]>,
}

impl<'a> Pixels<'a> {
    /// The colours without the transparency
    pub fn colors(raster: &'a Raster) -> Result<Self> {
        let samples = samples_of_8_bits(raster)?;
        let (channels, samples) = match &raster.color {
            RasterColor::Gray => (1, samples),
            RasterColor::Rgb => (3, samples),
            RasterColor::Cmyk => (4, samples),
            RasterColor::Indexed(palette) => {
                let color =
                    |&index: &u8| palette.get(usize::from(index)).copied().unwrap_or_default();
                (3, samples.iter().flat_map(color).collect())
            }
            _ => return Err(unknown_samples()),
        };
        Ok(Self { channels, samples })
    }

    /// The colours with what shows through where the image is transparent: white,
    /// the paper
    pub fn on_paper(raster: &'a Raster) -> Result<Self> {
        let mut pixels = Self::colors(raster)?;
        if let Some(alpha) = &raster.alpha {
            let paper = if pixels.channels == 4 { 0 } else { 255 };
            let samples = pixels.samples.to_mut();
            let rows = samples.chunks_exact_mut(pixels.channels.into());
            for (pixel, &alpha) in rows.zip(alpha) {
                let alpha = u32::from(alpha);
                for sample in pixel {
                    let mixed = u32::from(*sample) * alpha + paper * (255 - alpha);
                    *sample = ((mixed + 127) / 255) as u8;
                }
            }
        }
        Ok(pixels)
    }

    /// The same without CMYK
    pub(crate) fn without_inks(self) -> Self {
        if self.channels != 4 {
            return self;
        }
        let light = |ink: u8| 255 - u32::from(ink);
        let samples = self.samples.chunks_exact(4);
        let samples = samples
            .flat_map(|p| [0, 1, 2].map(|i| (light(p[i]) * light(p[3]) / 255) as u8))
            .collect();
        Self {
            channels: 3,
            samples,
        }
    }
}

/// An image file for programs that read PNG and ordinary JPEG files, such as web
/// browsers. Nothing in it tells them to turn the picture; that is up to
/// the caller.
///
/// Files of unusual kinds, which our decoders know but others do not, are written
/// again as PNG.
///
/// The pixels are always decoded: one damaged image can keep a whole document from
/// being shown.
pub(crate) fn portable_file(
    images: &DocumentImages,
    image: &LoadedImage,
) -> Result<(&'static str, Vec<u8>)> {
    let raster = images.decode(image)?;
    let upright = image.info.orientation == Orientation::Normal;
    match image.info.format {
        ImageFormat::Png if upright => {
            let file = images.source(image)?;
            if is_plain_png(&file) {
                return Ok(("image/png", file.to_vec()));
            }
        }
        ImageFormat::Jpeg if image.info.color != ColorModel::Cmyk => {
            let stream = images.jpeg_stream(image);
            if let Some(stream) = stream.filter(|stream| is_plain_jpeg(image, stream)) {
                let file = if upright {
                    stream.data.to_vec()
                } else {
                    without_exif(&stream.data)
                };
                return Ok(("image/jpeg", file));
            }
        }
        _ => {}
    }
    Ok(("image/png", write_png(&raster)?))
}

/// Whether a PNG file begins and ends as the standard says. Files for iPhones begin
/// with a chunk of their own and have another kind of compression; other
/// programs read neither these nor files without an end.
fn is_plain_png(file: &[u8]) -> bool {
    file.get(12..16) == Some(b"IHDR") && file.ends_with(b"\0\0\0\0IEND\xae\x42\x60\x82")
}

/// Whether other programs read a JPEG file, too. Some read neither files with red,
/// green and blue instead of YCbCr nor those whose colours are reduced in an unusual
/// way.
fn is_plain_jpeg(image: &LoadedImage, stream: &JpegStream) -> bool {
    let adobe = image.info.jpeg.and_then(|jpeg| jpeg.adobe_transform);
    let is_rgb = adobe == Some(0) || stream.color_transform == Some(0);
    if stream.color == ColorModel::Rgb && is_rgb {
        return false;
    }
    // Baseline and progressive files begin the frame with C0 to C2. After the length,
    // the bits, the size and a number, there are three bytes for every component. The
    // second one has the horizontal and the vertical factor.
    let file = &stream.data;
    let frame = jpeg_segments(file).find(|(marker, _)| (0xc0..=0xc2).contains(marker));
    let components = frame.and_then(|(_, segment)| file[segment].get(10..));
    let mut factors =
        (components.unwrap_or_default().chunks_exact(3)).map(|component| component[1]);
    matches!(factors.next(), Some(0x11 | 0x12 | 0x21 | 0x22 | 0x41))
        && factors.all(|factor| factor == 0x11)
}

/// The segments between the start of a JPEG file and its first scan, as their marker
/// and all of their bytes
fn jpeg_segments(file: &[u8]) -> impl Iterator<Item = (u8, Range<usize>)> + '_ {
    let mut at = 2;
    std::iter::from_fn(move || {
        // Any number of FF may stand in front of a marker.
        while file.get(at..at + 2)? == [0xff, 0xff] {
            at += 1;
        }
        // FF, a marker, and a length that includes itself
        let &[0xff, marker, high, low] = file.get(at..at + 4)? else {
            return None;
        };
        let end = at + 2 + usize::from(u16::from_be_bytes([high, low]));
        if marker == 0xda || end > file.len() {
            return None;
        }
        Some((marker, std::mem::replace(&mut at, end)..end))
    })
}

/// A JPEG file without its EXIF data, where the orientation is
fn without_exif(file: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(file.len());
    let mut at = 0;
    for (marker, segment) in jpeg_segments(file) {
        let content = file.get(segment.start + 4..segment.end);
        if marker == 0xe1 && content.is_some_and(|content| content.starts_with(b"Exif\0")) {
            out.extend_from_slice(&file[at..segment.start]);
            at = segment.end;
        }
    }
    out.extend_from_slice(&file[at..]);
    out
}

/// A PNG file with the picture; inks become RGB
pub(crate) fn write_png(raster: &Raster) -> Result<Vec<u8>> {
    use oxiarc_png::{BitDepth, ColorType};

    let mut info = oxiarc_png::Info::with_size(raster.width, raster.height);
    info.icc_profile = match raster.color {
        RasterColor::Cmyk => None,
        _ => raster.icc.as_deref().map(Cow::Borrowed),
    };
    let samples: Cow<'_, [u8]> = match (&raster.samples, &raster.color, &raster.alpha) {
        // PNG stores these in the same way.
        (Samples::Bits1(bits), RasterColor::Gray, None) => {
            (info.color_type, info.bit_depth) = (ColorType::Grayscale, BitDepth::One);
            bits.into()
        }
        (Samples::Bits1(data) | Samples::U8(data), RasterColor::Indexed(palette), None)
            if (1..=256).contains(&palette.len()) =>
        {
            info.color_type = ColorType::Indexed;
            let mut colors = palette.len();
            if matches!(raster.samples, Samples::Bits1(_)) {
                info.bit_depth = BitDepth::One;
                // More of them are not allowed.
                colors = colors.min(2);
            }
            info.palette = Some(palette[..colors].concat().into());
            data.into()
        }
        (Samples::U16(samples), RasterColor::Gray | RasterColor::Rgb, alpha) => {
            info.bit_depth = BitDepth::Sixteen;
            let channels = raster.color.components();
            info.color_type = png_color(channels, alpha.is_some());
            match alpha {
                None => big_endian(samples).into(),
                Some(alpha) => samples
                    .chunks_exact(channels)
                    .zip(alpha)
                    .flat_map(|(pixel, &alpha)| {
                        let alpha = [alpha; 2];
                        let pixel = pixel.iter().flat_map(|sample| sample.to_be_bytes());
                        pixel.chain(alpha)
                    })
                    .collect(),
            }
        }
        (_, _, alpha) => {
            let pixels = Pixels::colors(raster)?.without_inks();
            let channels = usize::from(pixels.channels);
            info.color_type = png_color(channels, alpha.is_some());
            match alpha {
                None => pixels.samples,
                Some(alpha) => (pixels.samples.chunks_exact(channels).zip(alpha))
                    .flat_map(|(pixel, alpha)| pixel.iter().chain([alpha]).copied())
                    .collect(),
            }
        }
    };

    let error = |e: oxiarc_png::EncodingError| {
        FopError::Generic(format!("an image cannot be written as PNG: {e}"))
    };
    let mut file = Vec::new();
    let encoder = oxiarc_png::Encoder::with_info(&mut file, info).map_err(error)?;
    let mut writer = encoder.write_header().map_err(error)?;
    writer.write_image_data(&samples).map_err(error)?;
    writer.finish().map_err(error)?;
    Ok(file)
}

fn png_color(channels: usize, alpha: bool) -> oxiarc_png::ColorType {
    use oxiarc_png::ColorType;
    match (channels, alpha) {
        (1, false) => ColorType::Grayscale,
        (1, true) => ColorType::GrayscaleAlpha,
        (_, false) => ColorType::Rgb,
        (_, true) => ColorType::Rgba,
    }
}

/// The byte order of PNG and PDF
pub(crate) fn big_endian(samples: &[u16]) -> Vec<u8> {
    samples
        .iter()
        .flat_map(|sample| sample.to_be_bytes())
        .collect()
}

#[cfg(test)]
pub(crate) mod tests;
