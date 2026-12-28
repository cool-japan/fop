//! Images as the caller of a renderer sees them
//!
//! `fop-resources` reads the files. This is what is known about one of them and
//! where it goes on a page.

use crate::image_pixels::DocumentImages;
use fop_resources::ColorModel;
use fop_types::{FopError, Length, Result};

/// Image format
///
/// The names of [`fop_resources::ImageFormat`] that can be decoded
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ImageFormat {
    /// PNG format
    PNG,

    /// JPEG format
    JPEG,

    /// TIFF format, with the feature `tiff`
    TIFF,

    /// GIF format, with the feature `gif`
    GIF,

    /// Windows or OS/2 bitmap
    BMP,

    /// Unknown format, or one that cannot be decoded
    Unknown,
}

impl From<fop_resources::ImageFormat> for ImageFormat {
    fn from(format: fop_resources::ImageFormat) -> Self {
        match format {
            fop_resources::ImageFormat::Png => Self::PNG,
            fop_resources::ImageFormat::Jpeg => Self::JPEG,
            fop_resources::ImageFormat::Tiff => Self::TIFF,
            fop_resources::ImageFormat::Gif => Self::GIF,
            fop_resources::ImageFormat::Bmp => Self::BMP,
            _ => Self::Unknown,
        }
    }
}

/// Image information
#[derive(Debug, Clone)]
pub struct ImageInfo {
    /// Image format
    pub format: ImageFormat,

    /// Image width in pixels
    pub width_px: u32,

    /// Image height in pixels
    pub height_px: u32,

    /// Bits per component: 1, 2, 4, 8 or 16
    pub bits_per_component: u8,

    /// Colour space: DeviceGray, DeviceRGB, DeviceCMYK, or Indexed for an
    /// image with a palette
    pub color_space: String,

    /// Raw image data
    pub data: Vec<u8>,
}

impl ImageInfo {
    /// Create image info from raw data
    ///
    /// # Errors
    ///
    /// If the data is not an image whose header can be read.
    pub fn from_bytes(data: &[u8]) -> Result<Self> {
        let image = DocumentImages::silent().load(data)?;
        let color_space = match image.info.color {
            ColorModel::Gray => "DeviceGray",
            ColorModel::Rgb => "DeviceRGB",
            ColorModel::Cmyk => "DeviceCMYK",
            ColorModel::Indexed => "Indexed",
            _ => {
                return Err(FopError::Image(
                    "its colours are of an unknown kind".to_string(),
                ))
            }
        };
        Ok(Self {
            format: image.info.format.into(),
            width_px: image.info.width,
            height_px: image.info.height,
            bits_per_component: image.info.bits,
            color_space: color_space.to_string(),
            data: data.to_vec(),
        })
    }

    /// Calculate display dimensions maintaining aspect ratio
    pub fn calculate_display_size(
        &self,
        max_width: Length,
        max_height: Length,
    ) -> (Length, Length) {
        let aspect_ratio = self.width_px as f64 / self.height_px as f64;

        // Try fitting by width
        let width_fit = max_width;
        let height_for_width = Length::from_pt(width_fit.to_pt() / aspect_ratio);

        if height_for_width <= max_height {
            return (width_fit, height_for_width);
        }

        // Fit by height
        let height_fit = max_height;
        let width_for_height = Length::from_pt(height_fit.to_pt() * aspect_ratio);

        (width_for_height, height_fit)
    }

    /// Get DPI assuming standard 72 DPI display
    pub fn dpi_at_size(&self, display_width: Length) -> f64 {
        72.0 * self.width_px as f64 / display_width.to_pt()
    }
}

/// Image placement in PDF
#[derive(Debug, Clone)]
pub struct ImagePlacement {
    /// X position
    pub x: Length,

    /// Y position
    pub y: Length,

    /// Display width
    pub width: Length,

    /// Display height
    pub height: Length,

    /// Image data
    pub image: ImageInfo,
}

impl ImagePlacement {
    /// Create a new image placement
    pub fn new(x: Length, y: Length, width: Length, height: Length, image: ImageInfo) -> Self {
        Self {
            x,
            y,
            width,
            height,
            image,
        }
    }

    /// Create with automatic sizing
    pub fn auto_size(
        x: Length,
        y: Length,
        max_width: Length,
        max_height: Length,
        image: ImageInfo,
    ) -> Self {
        let (width, height) = image.calculate_display_size(max_width, max_height);
        Self {
            x,
            y,
            width,
            height,
            image,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_detect_png() {
        let png_header = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];
        let format = ImageFormat::from(fop_resources::ImageFormat::detect(&png_header));
        assert_eq!(format, ImageFormat::PNG);
    }

    #[test]
    fn test_detect_jpeg() {
        let jpeg_header = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 0x4A, 0x46]; // JFIF header
        let format = ImageFormat::from(fop_resources::ImageFormat::detect(&jpeg_header));
        assert_eq!(format, ImageFormat::JPEG);
    }

    #[test]
    fn test_detect_unknown() {
        let unknown = vec![0x00, 0x00, 0x00, 0x00];
        let format = ImageFormat::from(fop_resources::ImageFormat::detect(&unknown));
        assert_eq!(format, ImageFormat::Unknown);
    }

    #[test]
    fn png_header_with_a_palette_and_low_bit_depth() {
        let file = crate::image_pixels::tests::png_file(
            (3, 1),
            oxiarc_png::ColorType::Indexed,
            oxiarc_png::BitDepth::Two,
            Some((&[255, 0, 0, 0, 0, 255, 0, 0, 0], &[])),
            &[0b0001_1000],
        );
        let info = ImageInfo::from_bytes(&file).expect("test: header");
        assert_eq!((info.width_px, info.height_px), (3, 1));
        assert_eq!(info.bits_per_component, 2);
        assert_eq!(info.color_space, "Indexed");
    }

    #[test]
    fn test_aspect_ratio_fit_by_width() {
        let image = ImageInfo {
            format: ImageFormat::PNG,
            width_px: 200,
            height_px: 100, // 2:1 aspect ratio
            bits_per_component: 8,
            color_space: "DeviceRGB".to_string(),
            data: Vec::new(),
        };

        let (w, h) = image.calculate_display_size(Length::from_pt(100.0), Length::from_pt(100.0));

        // Should fit by width: 100pt wide, 50pt tall
        assert_eq!(w, Length::from_pt(100.0));
        assert_eq!(h, Length::from_pt(50.0));
    }

    #[test]
    fn test_aspect_ratio_fit_by_height() {
        let image = ImageInfo {
            format: ImageFormat::PNG,
            width_px: 100,
            height_px: 200, // 1:2 aspect ratio
            bits_per_component: 8,
            color_space: "DeviceRGB".to_string(),
            data: Vec::new(),
        };

        let (w, h) = image.calculate_display_size(Length::from_pt(100.0), Length::from_pt(100.0));

        // Should fit by height: 50pt wide, 100pt tall
        assert_eq!(w, Length::from_pt(50.0));
        assert_eq!(h, Length::from_pt(100.0));
    }

    #[test]
    fn test_dpi_calculation() {
        let image = ImageInfo {
            format: ImageFormat::PNG,
            width_px: 720,
            height_px: 720,
            bits_per_component: 8,
            color_space: "DeviceRGB".to_string(),
            data: Vec::new(),
        };

        // Display at 72pt -> 720px / 72pt * 72dpi = 720 DPI
        let dpi = image.dpi_at_size(Length::from_pt(72.0));
        assert_eq!(dpi, 720.0);
    }

    #[test]
    fn test_image_placement() {
        let image = ImageInfo {
            format: ImageFormat::JPEG,
            width_px: 100,
            height_px: 100,
            bits_per_component: 8,
            color_space: "DeviceRGB".to_string(),
            data: Vec::new(),
        };

        let placement = ImagePlacement::new(
            Length::from_pt(10.0),
            Length::from_pt(20.0),
            Length::from_pt(50.0),
            Length::from_pt(50.0),
            image,
        );

        assert_eq!(placement.x, Length::from_pt(10.0));
        assert_eq!(placement.width, Length::from_pt(50.0));
    }

    #[test]
    fn test_auto_size_placement() {
        let image = ImageInfo {
            format: ImageFormat::PNG,
            width_px: 200,
            height_px: 100,
            bits_per_component: 8,
            color_space: "DeviceRGB".to_string(),
            data: Vec::new(),
        };

        let placement = ImagePlacement::auto_size(
            Length::ZERO,
            Length::ZERO,
            Length::from_pt(100.0),
            Length::from_pt(100.0),
            image,
        );

        assert_eq!(placement.width, Length::from_pt(100.0));
        assert_eq!(placement.height, Length::from_pt(50.0));
    }
}
