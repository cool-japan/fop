//! Images in PostScript files.

use crate::image_pixels::{turn_upwards, DocumentImages, LoadedImage, Pixels};
use crate::paint::{factor, number};
use fop_resources::{ColorModel, Orientation};
use fop_types::{FopError, Result};
use oxiarc_deflate::zlib_compress;

/// An image as it is written into the file.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct PsImage {
    width: u32,
    height: u32,
    /// 1 for DeviceGray, 3 for DeviceRGB, 4 for DeviceCMYK
    channels: u8,
    /// Whether the largest sample stands for no ink
    inverted: bool,
    orientation: Orientation,
    /// The filter that decodes the data, with its parameters
    filter: &'static str,
    /// The filtered data in ASCII base 85, with the end marker
    data: String,
    /// Whether pixels are mixed with white, if those with the [`key_color`] are not painted
    cut_out: Option<bool>,
}

impl PsImage {
    /// The pixels are always decoded, because a printer that finds an error in the
    /// middle of the data gives up the whole document.
    pub fn new(images: &DocumentImages, image: &LoadedImage) -> Result<Self> {
        let raster = images.decode(image)?;
        let (channels, inverted, filter, data) = match images.jpeg_stream(image)? {
            // PostScript reads the file as it is.
            Some(stream) => {
                let channels = match stream.color {
                    ColorModel::Gray => 1,
                    ColorModel::Cmyk => 4,
                    _ => 3,
                };
                let filter = match stream.color_transform {
                    Some(0) => "<< /ColorTransform 0 >> /DCTDecode",
                    _ => "/DCTDecode",
                };
                (channels, stream.inverted, filter, ascii85(&stream.data))
            }
            None => {
                let pixels = Pixels::on_paper(&raster)?;
                let compressed = zlib_compress(&pixels.samples, 6)
                    .map_err(|e| FopError::Generic(format!("compression failed: {e}")))?;
                (pixels.channels, false, "/FlateDecode", ascii85(&compressed))
            }
        };
        Ok(Self {
            width: raster.width,
            height: raster.height,
            channels,
            inverted,
            orientation: image.info.orientation,
            filter,
            data,
            cut_out: None,
        })
    }

    /// An image without the pixels that are completely transparent. The others are mixed
    /// with white. `None` if all of them can be seen.
    pub fn cut_out(images: &DocumentImages, image: &LoadedImage) -> Result<Option<Self>> {
        let raster = images.decode(image)?;
        let Some(alpha) = &raster.alpha else {
            return Ok(None);
        };
        let pixels = Pixels::on_paper(&raster)?;
        let key = key_color(pixels.channels);
        // Its neighbour looks the same.
        let mut other = key.to_vec();
        if let Some(last) = other.last_mut() {
            *last = if *last == 1 { 0 } else { 255 };
        }
        let mut samples = Vec::with_capacity(pixels.samples.len());
        for (pixel, &alpha) in pixels.samples.chunks_exact(key.len()).zip(alpha) {
            samples.extend_from_slice(match alpha {
                0 => key,
                _ if pixel == key => &other,
                _ => pixel,
            });
        }
        let compressed = zlib_compress(&samples, 6)
            .map_err(|e| FopError::Generic(format!("compression failed: {e}")))?;
        Ok(Some(Self {
            width: raster.width,
            height: raster.height,
            channels: pixels.channels,
            inverted: false,
            orientation: image.info.orientation,
            filter: "/FlateDecode",
            data: ascii85(&compressed),
            cut_out: Some(alpha.iter().any(|alpha| !matches!(alpha, 0 | 255))),
        }))
    }

    /// Whether colours were mixed with white
    pub fn is_translucent(&self) -> bool {
        self.cut_out == Some(true)
    }

    /// The program that paints the image into the unit square, mixed with white
    /// if the opacity is less than 1.
    pub fn program(&self, opacity: f64) -> String {
        // All tokens up to `exec` are read before the image reads its data from the file;
        // flushfile skips the end marker.
        format!(
            "{}/ImageData currentfile /ASCII85Decode filter def\n\
             {}\
             {{ image ImageData flushfile }} exec\n\
             {}\n",
            self.preparation(opacity),
            self.dictionary(opacity),
            self.data
        )
    }

    /// The program that makes a pattern of the image the colour. Each is `width` wide and
    /// `height` high, and the lower left corner of one of them is at the origin.
    pub fn pattern(&self, opacity: f64, (width, height): (f64, f64)) -> String {
        let (width, height) = (factor(width), factor(height));
        // The data is needed several times, so it has to be kept.
        format!(
            "/ImageData currentfile /ASCII85Decode filter << >> /ReusableStreamDecode filter\n\
             {}\n\
             def\n\
             << /PatternType 1 /PaintType 1 /TilingType 2 /BBox [0 0 {width} {height}]\n   \
             /XStep {width} /YStep {height} /ImageData ImageData\n   \
             /PaintProc {{ begin ImageData 0 setfileposition {width} {height} scale\n\
             {}{}\
             image end }}\n\
             >> matrix makepattern setpattern\n",
            self.data,
            self.preparation(opacity),
            self.dictionary(opacity),
        )
    }

    /// The colour space and the range of the values for the smallest and the largest sample
    fn space(&self, opacity: f64) -> (&'static str, String) {
        match (self.channels, self.inverted) {
            (1, _) => ("DeviceGray", format!("{} 1", number(1.0 - opacity))),
            (4, false) => ("DeviceCMYK", format!("0 {}", number(opacity))),
            (4, true) => ("DeviceCMYK", format!("{} 0", number(opacity))),
            _ => ("DeviceRGB", format!("{} 1", number(1.0 - opacity))),
        }
    }

    fn preparation(&self, opacity: f64) -> String {
        let turned = match self.orientation {
            Orientation::Normal => String::new(),
            other => format!("[{}] concat\n", turn_upwards(other).map(number).join(" ")),
        };
        format!("{turned}/{} setcolorspace\n", self.space(opacity).0)
    }

    /// The image dictionary with `ImageData` as its source
    fn dictionary(&self, opacity: f64) -> String {
        let (width, height) = (self.width, self.height);
        let range = self.space(opacity).1;
        let decode = vec![range; usize::from(self.channels)].join(" ");
        let kind = if self.cut_out.is_some() {
            // The pixels with this colour are not painted (PostScript Language Reference,
            // 4.10.6).
            let key = key_color(self.channels).iter().map(u8::to_string);
            format!("4 /MaskColor [{}]", key.collect::<Vec<_>>().join(" "))
        } else {
            "1".to_string()
        };
        // ImageMatrix leads from the unit square to the samples, the first row
        // of which is at the top.
        format!(
            "<< /ImageType {kind} /Width {width} /Height {height} /BitsPerComponent 8\n   \
             /Decode [{decode}] /ImageMatrix [{width} 0 0 -{height} 0 {height}]\n   \
             /DataSource ImageData {} filter >>\n",
            self.filter
        )
    }
}

/// Stands for a pixel that is not painted: almost white
fn key_color(channels: u8) -> &'static [u8] {
    match channels {
        1 => &[254],
        4 => &[0, 0, 0, 1],
        _ => &[255, 255, 254],
    }
}

/// Encode bytes in ASCII base 85 (PostScript Language Reference, 3.13.3).
fn ascii85(data: &[u8]) -> String {
    const GROUPS_PER_LINE: usize = 15;
    let mut out = String::with_capacity(data.len() / 4 * 5 + data.len() / 60 + 8);
    for (index, group) in data.chunks(4).enumerate() {
        if index > 0 && index % GROUPS_PER_LINE == 0 {
            out.push('\n');
        }
        let mut bytes = [0; 4];
        bytes[..group.len()].copy_from_slice(group);
        let mut value = u32::from_be_bytes(bytes);
        if value == 0 && group.len() == 4 {
            out.push('z');
            continue;
        }
        let mut digits = [0; 5];
        for digit in digits.iter_mut().rev() {
            *digit = (value % 85) as u8 + b'!';
            value /= 85;
        }
        out.extend(digits[..=group.len()].iter().map(|d| char::from(*d)));
    }
    // "%%" at the beginning of a line would look like a structuring comment.
    let mut out = out.replace("\n%", "\n %");
    if out.starts_with('%') {
        out.insert(0, ' ');
    }
    out.push_str("~>");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "raster")]
    use crate::image_pixels::tests::jpeg::{jpeg_file, two_blocks};
    use crate::image_pixels::tests::png_file;
    #[cfg(feature = "raster")]
    use oxiarc_jpeg::InputColor;

    fn image(file: &[u8]) -> PsImage {
        let images = DocumentImages::silent();
        let loaded = images.load(file).expect("test: load");
        PsImage::new(&images, &loaded).expect("test: image")
    }

    #[test]
    fn base_85() {
        assert_eq!(ascii85(b""), "~>");
        assert_eq!(ascii85(b"Man "), "9jqo^~>");
        assert_eq!(ascii85(b"Man sure."), "9jqo^F*2M7/c~>");
        assert_eq!(ascii85(&[0; 5]), "z!!~>");
        let long = ascii85(&[0x12; 6000]);
        assert!(long.lines().all(|line| line.len() <= 80));
    }

    #[test]
    fn the_matrix_is_in_pixels_with_the_first_row_at_the_top() {
        let file = png_file(
            (3, 2),
            oxiarc_png::ColorType::Grayscale,
            oxiarc_png::BitDepth::Eight,
            None,
            &[0, 50, 100, 150, 200, 250],
        );
        let program = image(&file).program(1.0);
        assert!(program.contains("/Width 3 /Height 2"), "{program}");
        assert!(program.contains("/ImageMatrix [3 0 0 -2 0 2]"), "{program}");
        assert!(program.contains("/DeviceGray setcolorspace"), "{program}");
    }

    /// The second pixel is invisible, and the third one has the colour that stands for that.
    #[test]
    fn invisible_pixels_are_left_out() {
        let file = png_file(
            (3, 1),
            oxiarc_png::ColorType::Rgba,
            oxiarc_png::BitDepth::Eight,
            None,
            &[255, 0, 0, 255, 9, 9, 9, 0, 255, 255, 254, 255],
        );
        let images = DocumentImages::silent();
        let loaded = images.load(&file).expect("test: load");
        let image = PsImage::cut_out(&images, &loaded).expect("test: image");
        let image = image.expect("test: a transparent pixel");
        let samples = [255, 0, 0, 255, 255, 254, 255, 255, 255];
        let compressed = zlib_compress(&samples, 6).expect("test: compressed");
        assert_eq!(image.data, ascii85(&compressed));
        assert!(!image.is_translucent());
        let program = image.program(1.0);
        assert!(
            program.contains("/ImageType 4 /MaskColor [255 255 254]"),
            "{program}"
        );
    }

    #[cfg(feature = "raster")]
    #[test]
    fn ordinary_jpeg_files_are_passed_through() {
        let file = jpeg_file(&two_blocks(&[128; 3], &[128; 3]), InputColor::Rgb, |_| {});
        let image = image(&file);
        assert_eq!(image.filter, "/DCTDecode");
        assert_eq!(image.data, ascii85(&file));
    }
}
