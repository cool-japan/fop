//! What is known about an image without decoding it

use fop_types::Length;
use std::fmt;

/// The format of an image file
///
/// The content decides, not the name of the file or its media type. Not all of
/// these can be decoded; the others are recognised so that the message can name
/// them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ImageFormat {
    /// PNG
    Png,
    /// JPEG
    Jpeg,
    /// TIFF, also with 64-bit offsets; decoded with the feature `tiff`
    Tiff,
    /// GIF; decoded with the feature `gif`
    Gif,
    /// Windows or OS/2 bitmap
    Bmp,
    /// WebP; not decoded
    WebP,
    /// SVG, also compressed. It has no pixels, so it is not decoded: renderers paint
    /// its [`source`](super::ImageStore::source).
    Svg,
    /// Encapsulated PostScript; not decoded
    Eps,
    /// Windows Enhanced Metafile; not decoded
    Emf,
    /// JPEG 2000, as a file or as a bare codestream; not decoded
    Jpeg2000,
    /// Something else
    Unknown,
}

impl fmt::Display for ImageFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Png => "PNG",
            Self::Jpeg => "JPEG",
            Self::Tiff => "TIFF",
            Self::Gif => "GIF",
            Self::Bmp => "BMP",
            Self::WebP => "WebP",
            Self::Svg => "SVG",
            Self::Eps => "EPS",
            Self::Emf => "EMF",
            Self::Jpeg2000 => "JPEG 2000",
            Self::Unknown => "unknown",
        })
    }
}

/// The colours of an image
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ColorModel {
    /// Shades of grey
    Gray,
    /// Red, green and blue, or something that is decoded to it
    Rgb,
    /// Cyan, magenta, yellow and black
    Cmyk,
    /// Numbers of colours in a table of RGB colours
    Indexed,
}

/// The resolution of an image, in dots per inch; both values are greater than 0
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Density {
    /// Along the stored rows
    pub x: f64,
    /// Across the stored rows
    pub y: f64,
}

impl Density {
    const METRES_PER_INCH: f64 = 0.0254;
    pub(super) const CENTIMETRES_PER_INCH: f64 = 2.54;

    /// `None` unless both values can be used. Files write 0 where they mean that
    /// the resolution is not known.
    pub(super) fn per_inch(x: f64, y: f64) -> Option<Self> {
        let usable = |value: f64| value.is_finite() && value > 0.0;
        (usable(x) && usable(y)).then_some(Self { x, y })
    }

    pub(super) fn per_metre(x: f64, y: f64) -> Option<Self> {
        Self::per_inch(x * Self::METRES_PER_INCH, y * Self::METRES_PER_INCH)
    }
}

/// How the stored picture has to be turned to be shown
///
/// The numbers are those of EXIF and TIFF. Pixels are always stored and decoded
/// as they are in the file; whoever paints them turns them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Orientation {
    /// As stored
    #[default]
    Normal = 1,
    /// Left and right are exchanged
    FlipHorizontal = 2,
    /// Turn by 180 degrees
    Rotate180 = 3,
    /// Top and bottom are exchanged
    FlipVertical = 4,
    /// Rows are columns: the first row is on the left, its first pixel at the top
    Transpose = 5,
    /// Turn clockwise by 90 degrees: the first row is on the right, its first
    /// pixel at the top
    Rotate90 = 6,
    /// The first row is on the right, its first pixel at the bottom
    Transverse = 7,
    /// Turn clockwise by 270 degrees: the first row is on the left, its first
    /// pixel at the bottom
    Rotate270 = 8,
}

impl Orientation {
    /// The orientation with this number; numbers without a meaning count as 1
    #[must_use]
    pub fn from_number(number: u16) -> Self {
        match number {
            2 => Self::FlipHorizontal,
            3 => Self::Rotate180,
            4 => Self::FlipVertical,
            5 => Self::Transpose,
            6 => Self::Rotate90,
            7 => Self::Transverse,
            8 => Self::Rotate270,
            _ => Self::Normal,
        }
    }

    /// Whether the stored rows are columns of the picture that is shown
    #[must_use]
    pub fn swaps_axes(self) -> bool {
        matches!(
            self,
            Self::Transpose | Self::Rotate90 | Self::Transverse | Self::Rotate270
        )
    }
}

/// How the data of a JPEG image is coded
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum JpegProcess {
    /// Baseline
    Baseline,
    /// Extended sequential
    Extended,
    /// Progressive
    Progressive,
    /// Lossless
    Lossless,
}

/// What only JPEG images have
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct JpegTraits {
    /// Number of colour components
    pub components: u8,
    /// How the data is coded
    pub process: JpegProcess,
    /// Whether arithmetic coding is used instead of Huffman coding
    pub arithmetic: bool,
    /// The colour transform in Adobe's marker, if there is one. The values of a
    /// CMYK image with this marker are stored inverted.
    pub adobe_transform: Option<u8>,
}

/// What only images without pixels have
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct VectorTraits {
    /// The width that the image gives itself, in pixels of 1/96 inch; greater than 0
    pub width: f64,
    /// The height in the same unit
    pub height: f64,
    /// Whether a `viewBox` scales the content to this size. Without it, the content has
    /// its own size, and what is outside of the image is cut off.
    pub has_view_box: bool,
}

/// What is known about an image without decoding it
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ImageInfo {
    /// The format of the file
    pub format: ImageFormat,
    /// Pixels in a stored row; more than 0. For SVG images the width in whole pixels.
    pub width: u32,
    /// Number of stored rows; more than 0
    pub height: u32,
    /// The resolution, if the file has one
    pub density: Option<Density>,
    /// The colours that the decoded image has
    pub color: ColorModel,
    /// Bits of one sample in the file. 8 for BMP images without a colour table.
    pub bits: u8,
    /// Whether the file can contain transparent pixels
    pub alpha: bool,
    /// Whether the file contains an ICC profile. It is not checked here; a profile
    /// that cannot be used is missing from the decoded image.
    pub has_icc: bool,
    /// How to turn the stored picture
    pub orientation: Orientation,
    /// For JPEG images only
    pub jpeg: Option<JpegTraits>,
    /// Number of pages of a TIFF file, otherwise 1. The first one is used.
    pub pages: u32,
    /// For SVG images only
    pub vector: Option<VectorTraits>,
}

impl ImageInfo {
    pub(super) fn new(
        format: ImageFormat,
        (width, height): (u32, u32),
        color: ColorModel,
        bits: u8,
    ) -> Self {
        Self {
            format,
            width,
            height,
            density: None,
            color,
            bits,
            alpha: false,
            has_icc: false,
            orientation: Orientation::Normal,
            jpeg: None,
            pages: 1,
            vector: None,
        }
    }

    /// Number of pixels, 0 for SVG images
    #[must_use]
    pub fn pixels(&self) -> u64 {
        if self.vector.is_some() {
            return 0;
        }
        u64::from(self.width) * u64::from(self.height)
    }

    /// Width and height of the picture that is shown, after turning it
    ///
    /// `default_dpi` is the resolution of images that do not have one, the
    /// `source-resolution` of the configuration. A value that is not a resolution
    /// counts as 72. The lengths in an SVG image do not depend on it: a pixel is 0.75pt
    /// there.
    #[must_use]
    pub fn intrinsic_size(&self, default_dpi: f64) -> (Length, Length) {
        if let Some(vector) = self.vector {
            let points = |pixels: f64| Length::from_pt(pixels * 72.0 / 96.0);
            return (points(vector.width), points(vector.height));
        }
        let density = self
            .density
            .or_else(|| Density::per_inch(default_dpi, default_dpi))
            .unwrap_or(Density { x: 72.0, y: 72.0 });
        let row = Length::from_pt(f64::from(self.width) * 72.0 / density.x);
        let column = Length::from_pt(f64::from(self.height) * 72.0 / density.y);
        if self.orientation.swaps_axes() {
            (column, row)
        } else {
            (row, column)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(width: u32, height: u32) -> ImageInfo {
        ImageInfo::new(ImageFormat::Png, (width, height), ColorModel::Rgb, 8)
    }

    #[test]
    fn the_size_follows_from_the_resolution() {
        let mut info = info(300, 100);
        let pt = |x, y| (Length::from_pt(x), Length::from_pt(y));
        assert_eq!(info.intrinsic_size(72.0), pt(300.0, 100.0));
        assert_eq!(info.intrinsic_size(96.0), pt(225.0, 75.0));
        for useless in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(info.intrinsic_size(useless), pt(300.0, 100.0));
        }
        info.density = Density::per_inch(150.0, 300.0);
        assert_eq!(info.intrinsic_size(96.0), pt(144.0, 24.0));
    }

    #[test]
    fn a_turned_picture_is_as_wide_as_it_is_stored_high() {
        let mut info = info(300, 100);
        info.density = Density::per_inch(150.0, 300.0);
        for number in 1..=8 {
            info.orientation = Orientation::from_number(number);
            assert_eq!(info.orientation as u16, number);
            let size = (Length::from_pt(144.0), Length::from_pt(24.0));
            let expected = if number < 5 { size } else { (size.1, size.0) };
            assert_eq!(info.intrinsic_size(72.0), expected, "orientation {number}");
        }
        assert_eq!(Orientation::from_number(0), Orientation::Normal);
        assert_eq!(Orientation::from_number(9), Orientation::Normal);
    }

    #[test]
    fn a_hostile_resolution_does_not_overflow() {
        let mut info = info(u32::MAX, 1);
        info.density = Density::per_inch(1e-300, 1e300);
        assert_eq!(info.intrinsic_size(72.0), (Length::MAX, Length::ZERO));
        assert_eq!(Density::per_inch(0.0, 72.0), None);
        assert_eq!(Density::per_metre(f64::NAN, 1.0), None);
    }
}
