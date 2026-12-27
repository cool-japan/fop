//! Images in PostScript files.

use crate::image_pixels::{self, FileFormat};
use crate::paint::number;
use fop_types::{FopError, Result};
use oxiarc_deflate::zlib_compress;

/// An image as it is written into the file.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct PsImage {
    width: u32,
    height: u32,
    /// 1 for DeviceGray, 3 for DeviceRGB
    channels: u8,
    filter: &'static str,
    /// The filtered data in ASCII base 85, with the end marker
    data: String,
}

impl PsImage {
    pub fn new(file: &[u8]) -> Result<Self> {
        let (format, pixels) = image_pixels::decode(file)?;
        let (filter, data) = match format {
            // PostScript reads the file as it is.
            FileFormat::Jpeg { plain: true } => ("DCTDecode", ascii85(file)),
            _ => {
                let compressed = zlib_compress(&pixels.samples, 6)
                    .map_err(|e| FopError::Generic(format!("compression failed: {e}")))?;
                ("FlateDecode", ascii85(&compressed))
            }
        };
        Ok(Self {
            width: pixels.width,
            height: pixels.height,
            channels: pixels.channels,
            filter,
            data,
        })
    }

    /// The program that paints the image into the unit square, mixed with white
    /// if the opacity is less than 1.
    pub fn program(&self, opacity: f64) -> String {
        let (width, height) = (self.width, self.height);
        let black = number(1.0 - opacity);
        let space = if self.channels == 1 {
            "DeviceGray"
        } else {
            "DeviceRGB"
        };
        // The colour values for the smallest and the largest sample
        let decode = vec![format!("{black} 1"); usize::from(self.channels)].join(" ");
        // ImageMatrix leads from the unit square to the samples, the first row
        // of which is at the top. All tokens up to `exec` are read before the
        // image reads its data from the file; flushfile skips the end marker.
        format!(
            "/{space} setcolorspace\n\
             /ImageData currentfile /ASCII85Decode filter def\n\
             << /ImageType 1 /Width {width} /Height {height} /BitsPerComponent 8\n   \
             /Decode [{decode}] /ImageMatrix [{width} 0 0 -{height} 0 {height}]\n   \
             /DataSource ImageData /{} filter >>\n\
             {{ image ImageData flushfile }} exec\n\
             {}\n",
            self.filter, self.data
        )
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
    use crate::image_pixels::tests::png_file;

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
            png::ColorType::Grayscale,
            png::BitDepth::Eight,
            None,
            &[0, 50, 100, 150, 200, 250],
        );
        let program = PsImage::new(&file).expect("test: image").program(1.0);
        assert!(program.contains("/Width 3 /Height 2"), "{program}");
        assert!(program.contains("/ImageMatrix [3 0 0 -2 0 2]"), "{program}");
        assert!(program.contains("/DeviceGray setcolorspace"), "{program}");
    }

    #[cfg(feature = "raster")]
    #[test]
    fn ordinary_jpeg_files_are_passed_through() {
        let mut file = Vec::new();
        jpeg_encoder::Encoder::new(&mut file, 90)
            .encode(&[128; 8 * 8 * 3], 8, 8, jpeg_encoder::ColorType::Rgb)
            .expect("test: JPEG");
        let image = PsImage::new(&file).expect("test: image");
        assert_eq!(image.filter, "DCTDecode");
        assert_eq!(image.data, ascii85(&file));
    }
}
