//! Decoded pixels, and what the decoders share to produce them

use std::sync::Arc;

/// The values of the pixels, without transparency
///
/// Rows follow each other from the top, pixels from the left, and the components
/// of a pixel are next to each other.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Samples {
    /// One bit for each pixel. The first pixel is in the highest bit, and every
    /// row begins with a new byte. The bits after the end of a row have no
    /// meaning. Only for grey (0 is black) and indexed images.
    Bits1(Vec<u8>),
    /// One byte for each sample
    U8(Vec<u8>),
    /// 16 bits for each sample, in the byte order of the machine
    U16(Vec<u16>),
}

impl Samples {
    /// Bits of one sample: 1, 8 or 16
    #[must_use]
    pub fn bits(&self) -> u8 {
        match self {
            Self::Bits1(_) => 1,
            Self::U8(_) => 8,
            Self::U16(_) => 16,
        }
    }

    fn byte_len(&self) -> usize {
        match self {
            Self::Bits1(data) | Self::U8(data) => data.len(),
            Self::U16(data) => data.len() * 2,
        }
    }
}

/// What the samples of a [`Raster`] mean
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RasterColor {
    /// One sample for each pixel; 0 is black
    Gray,
    /// Three samples: red, green, blue
    Rgb,
    /// Four samples: cyan, magenta, yellow, black; 0 is no ink, whatever the file
    /// stores
    Cmyk,
    /// One sample, the number of a colour in this table of red, green and blue.
    /// The table has a colour for every number that occurs.
    Indexed(Vec<[u8; 3]>),
}

impl RasterColor {
    /// Samples for each pixel
    #[must_use]
    pub fn components(&self) -> usize {
        match self {
            Self::Gray | Self::Indexed(_) => 1,
            Self::Rgb => 3,
            Self::Cmyk => 4,
        }
    }
}

/// A decoded image
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Raster {
    /// Pixels in a row
    pub width: u32,
    /// Number of rows
    pub height: u32,
    /// The values of the pixels
    pub samples: Samples,
    /// What the values mean
    pub color: RasterColor,
    /// One value for each pixel, from 0 for transparent to 255 for opaque. The
    /// colours are not multiplied by it. `None` if all pixels are opaque.
    pub alpha: Option<Vec<u8>>,
    /// The ICC profile for these colours, or for those of the table
    pub icc: Option<Arc<[u8]>>,
}

impl Raster {
    /// Completes what a decoder has produced: transparency without effect goes,
    /// as does a profile for other colours, and short colour tables are filled up
    /// with black.
    pub(super) fn new(
        (width, height): (u32, u32),
        samples: Samples,
        mut color: RasterColor,
        alpha: Option<Vec<u8>>,
        icc: Option<Vec<u8>>,
    ) -> Self {
        if let RasterColor::Indexed(palette) = &mut color {
            let greatest = match &samples {
                Samples::Bits1(_) => 1,
                Samples::U8(data) => data.iter().copied().max().unwrap_or(0).into(),
                Samples::U16(data) => data.iter().copied().max().unwrap_or(0).into(),
            };
            if palette.len() <= greatest {
                palette.resize(greatest + 1, [0; 3]);
            }
        }
        let alpha = alpha.filter(|alpha| alpha.iter().any(|&value| value != u8::MAX));
        let icc = icc
            .filter(|profile| icc_fits(profile, color.components(), &color))
            .map(Arc::from);
        Self {
            width,
            height,
            samples,
            color,
            alpha,
            icc,
        }
    }

    /// The memory that the image takes, in bytes
    #[must_use]
    pub fn byte_len(&self) -> usize {
        self.samples.byte_len()
            + self.alpha.as_ref().map_or(0, Vec::len)
            + self.icc.as_ref().map_or(0, |icc| icc.len())
            + size_of::<Self>()
    }
}

/// Whether an ICC profile describes colours of this kind. A PDF with a profile for
/// another number of components is not valid.
pub(super) fn icc_fits(profile: &[u8], components: usize, color: &RasterColor) -> bool {
    let space: &[u8] = match (components, color) {
        (_, RasterColor::Indexed(_)) | (3, _) => b"RGB ",
        (1, _) => b"GRAY",
        _ => b"CMYK",
    };
    // The header has 128 bytes, with the colour space at 16 and "acsp" at 36.
    profile.len() > 128
        && profile.get(16..20) == Some(space)
        && profile.get(36..40) == Some(b"acsp")
}

/// A number type for samples
pub(super) trait Sample: Copy {
    const MAX: u32;
    fn get(self) -> u32;
    /// `value` is not greater than `MAX`.
    fn of(value: u32) -> Self;
    /// The nearest value of 8 bits
    fn to_u8(self) -> u8 {
        scale(self.get(), Self::MAX, 255) as u8
    }
}

impl Sample for u8 {
    const MAX: u32 = 255;
    fn get(self) -> u32 {
        self.into()
    }
    fn of(value: u32) -> Self {
        value as u8
    }
}

impl Sample for u16 {
    const MAX: u32 = 65535;
    fn get(self) -> u32 {
        self.into()
    }
    fn of(value: u32) -> Self {
        value as u16
    }
}

/// The nearest value on a scale up to `to` for a value on a scale up to `from`
pub(super) fn scale(value: u32, from: u32, to: u32) -> u32 {
    let (value, from, to) = (u64::from(value.min(from)), u64::from(from), u64::from(to));
    if from == 0 {
        return 0;
    }
    ((value * to + from / 2) / from) as u32
}

/// Brings samples with a greatest value of `from` to the full range of their type
pub(super) fn stretch<T: Sample>(samples: &mut [T], from: u32) {
    if from != T::MAX {
        for sample in samples {
            *sample = T::of(scale(sample.get(), from, T::MAX));
        }
    }
}

/// Divides colours by the transparency they were multiplied by. `samples` has
/// `stride` samples for each pixel, first `colors` of colour.
pub(super) fn unpremultiply<T: Sample>(
    samples: &mut [T],
    stride: usize,
    colors: usize,
    alpha: usize,
) {
    for pixel in samples.chunks_exact_mut(stride) {
        let opacity = pixel[alpha].get();
        for color in &mut pixel[..colors] {
            *color = T::of(scale(color.get(), opacity, T::MAX));
        }
    }
}

/// Keeps the first `colors` of `stride` samples for each pixel, and returns the
/// transparency from the sample at `alpha`
pub(super) fn separate<T: Sample>(
    samples: &mut Vec<T>,
    stride: usize,
    colors: usize,
    alpha: Option<usize>,
) -> Option<Vec<u8>> {
    let opacity = alpha.map(|at| {
        samples
            .chunks_exact(stride)
            .map(|pixel| pixel[at].to_u8())
            .collect()
    });
    if stride != colors {
        let pixels = samples.len() / stride;
        for pixel in 0..pixels {
            for color in 0..colors {
                samples[pixel * colors + color] = samples[pixel * stride + color];
            }
        }
        samples.truncate(pixels * colors);
        samples.shrink_to_fit();
    }
    opacity
}

/// Writes values of 1, 2 or 4 bits as bytes. Every row begins with a new byte;
/// `data` has all rows.
pub(super) fn unpack_bits(data: &[u8], row_bytes: usize, width: u32, bits: u8) -> Vec<u8> {
    let width = width as usize;
    let rows = data.len() / row_bytes.max(1);
    let mut unpacked = Vec::with_capacity(rows * width);
    let per_byte = usize::from(8 / bits);
    let mask = u8::MAX >> (8 - bits);
    for row in data.chunks_exact(row_bytes.max(1)) {
        unpacked.extend((0..width).map(|x| {
            let shift = 8 - usize::from(bits) * (x % per_byte + 1);
            row[x / per_byte] >> shift & mask
        }));
    }
    unpacked
}

/// Writes bytes that are 0 or 1 as bits, as in [`Samples::Bits1`]
#[cfg(feature = "tiff")]
pub(super) fn pack_bits(data: &[u8], width: u32) -> Vec<u8> {
    let width = (width as usize).max(1);
    let mut packed = Vec::with_capacity(data.len() / width * width.div_ceil(8));
    for row in data.chunks(width) {
        packed.extend(row.chunks(8).map(|pixels| {
            pixels
                .iter()
                .enumerate()
                .fold(0, |byte, (x, &value)| byte | (value & 1) << (7 - x))
        }));
    }
    packed
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A profile that consists of a header only
    fn profile(space: &[u8; 4]) -> Vec<u8> {
        let mut profile = vec![0; 132];
        profile[16..20].copy_from_slice(space);
        profile[36..40].copy_from_slice(b"acsp");
        profile
    }

    #[test]
    fn a_profile_has_to_fit_the_colours() {
        let raster = |color: RasterColor, icc| {
            let samples = Samples::U8(vec![0; color.components()]);
            Raster::new((1, 1), samples, color, None, Some(icc))
        };
        let palette = || RasterColor::Indexed(vec![[1, 2, 3]]);
        assert!(raster(RasterColor::Gray, profile(b"GRAY")).icc.is_some());
        assert!(raster(RasterColor::Rgb, profile(b"RGB ")).icc.is_some());
        assert!(raster(RasterColor::Cmyk, profile(b"CMYK")).icc.is_some());
        assert!(raster(palette(), profile(b"RGB ")).icc.is_some());
        assert!(raster(palette(), profile(b"GRAY")).icc.is_none());
        assert!(raster(RasterColor::Gray, profile(b"RGB ")).icc.is_none());
        assert!(raster(RasterColor::Rgb, profile(b"Lab ")).icc.is_none());
        assert!(raster(RasterColor::Rgb, b"RGB ".to_vec()).icc.is_none());
    }

    #[test]
    fn the_colour_table_covers_every_number() {
        let samples = Samples::U8(vec![0, 3]);
        let color = RasterColor::Indexed(vec![[9, 8, 7]]);
        let raster = Raster::new((2, 1), samples, color, Some(vec![255, 255]), None);
        let expected = vec![[9, 8, 7], [0; 3], [0; 3], [0; 3]];
        assert_eq!(raster.color, RasterColor::Indexed(expected));
        assert_eq!(raster.alpha, None, "opaque pixels need no transparency");
    }

    #[test]
    fn scaling_reaches_both_ends_and_rounds() {
        assert_eq!(scale(31, 31, 255), 255);
        assert_eq!(scale(15, 31, 255), 123); // 123.39
        assert_eq!(scale(1, 65535, 255), 0);
        assert_eq!(scale(129, 65535, 255), 1); // 0.502
        assert_eq!(scale(9, 3, 255), 255, "a value beyond the scale");
        assert_eq!(scale(1, 0, 255), 0);
    }

    #[test]
    fn premultiplied_colours_are_divided() {
        let mut pixels = [100u8, 50, 128, 200, 9, 0, 255, 0, 255];
        unpremultiply(&mut pixels, 3, 2, 2);
        // 100 * 255 / 128 = 199.2, 50 * 255 / 128 = 99.6
        assert_eq!(pixels, [199, 100, 128, 0, 0, 0, 255, 0, 255]);
    }
}
