//! Decoding of PNG and JPEG images to 8-bit samples.
//!
//! The SVG and raster backends embed the original file and decode it only to
//! find out whether it is intact; the PostScript backend needs the samples.

use fop_types::{FopError, Result};
use std::io::Cursor;

/// Largest image that is decoded, in pixels. A PNG file of a few hundred
/// kilobytes can describe gigabytes of samples.
const MAX_PIXELS: u64 = 100_000_000;

/// The samples of an image, row by row from the top, without transparency.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pixels {
    pub width: u32,
    pub height: u32,
    /// 1 for gray, 3 for RGB
    pub channels: u8,
    pub samples: Vec<u8>,
}

/// The file formats that can be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FileFormat {
    Png,
    Jpeg {
        /// Gray or RGB with 8 bits in one of the lossy modes, which every JPEG
        /// reader understands
        plain: bool,
    },
}

/// Decode an image. Transparent parts are blended with white, the paper.
pub(crate) fn decode(data: &[u8]) -> Result<(FileFormat, Pixels)> {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        Ok((FileFormat::Png, decode_png(data)?))
    } else if data.starts_with(b"\xff\xd8\xff") {
        decode_jpeg(data)
    } else {
        Err(FopError::Generic(
            "unknown image format (only PNG and JPEG can be read)".to_string(),
        ))
    }
}

fn check_size(width: u32, height: u32) -> Result<()> {
    if width == 0 || height == 0 {
        return Err(FopError::Generic("the image is empty".to_string()));
    }
    if u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(FopError::Generic(format!(
            "the image of {width} x {height} pixels is too large (maximum {MAX_PIXELS} pixels)"
        )));
    }
    Ok(())
}

fn decode_png(data: &[u8]) -> Result<Pixels> {
    let error = |e: png::DecodingError| FopError::Generic(format!("PNG decode error: {e}"));

    let mut decoder = png::Decoder::new(Cursor::new(data));
    // Palettes, 1, 2 and 4 bits, tRNS transparency and 16 bits all become
    // 8-bit gray or RGB, with an alpha channel if there is transparency.
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(error)?;
    let (width, height) = reader.info().size();
    check_size(width, height)?;
    let size = reader
        .output_buffer_size()
        .ok_or_else(|| FopError::Generic("the PNG image is too large".to_string()))?;
    let mut samples = vec![0; size];
    let frame = reader.next_frame(&mut samples).map_err(error)?;
    samples.truncate(frame.buffer_size());

    let on_paper = |sample: u8, alpha: u8| {
        let (sample, alpha) = (u32::from(sample), u32::from(alpha));
        ((sample * alpha + 255 * (255 - alpha) + 127) / 255) as u8
    };
    let (channels, samples) = match frame.color_type {
        png::ColorType::Grayscale => (1, samples),
        png::ColorType::Rgb => (3, samples),
        png::ColorType::GrayscaleAlpha => (
            1,
            samples
                .chunks_exact(2)
                .map(|p| on_paper(p[0], p[1]))
                .collect(),
        ),
        png::ColorType::Rgba => (
            3,
            samples
                .chunks_exact(4)
                .flat_map(|p| [0, 1, 2].map(|i| on_paper(p[i], p[3])))
                .collect(),
        ),
        png::ColorType::Indexed => {
            return Err(FopError::Generic(
                "the palette of the PNG image was not expanded".to_string(),
            ))
        }
    };
    Ok(Pixels {
        width,
        height,
        channels,
        samples,
    })
}

fn decode_jpeg(data: &[u8]) -> Result<(FileFormat, Pixels)> {
    use jpeg_decoder::{CodingProcess, PixelFormat};
    let error = |e: jpeg_decoder::Error| FopError::Generic(format!("JPEG decode error: {e}"));

    // The decoder fills up missing data without a word.
    if !data.windows(2).any(|marker| marker == b"\xff\xd9") {
        return Err(FopError::Generic("the JPEG image is truncated".to_string()));
    }
    let mut decoder = jpeg_decoder::Decoder::new(Cursor::new(data));
    decoder.read_info().map_err(error)?;
    let info = decoder
        .info()
        .ok_or_else(|| FopError::Generic("the JPEG image has no header".to_string()))?;
    let (width, height) = (u32::from(info.width), u32::from(info.height));
    check_size(width, height)?;
    let samples = decoder.decode().map_err(error)?;

    let lossy = info.coding_process != CodingProcess::Lossless;
    let (plain, channels, samples) = match info.pixel_format {
        PixelFormat::L8 => (lossy, 1, samples),
        PixelFormat::RGB24 => (lossy, 3, samples),
        // Two bytes per sample in the byte order of the machine
        PixelFormat::L16 => (
            false,
            1,
            samples
                .chunks_exact(2)
                .map(|p| (u16::from_ne_bytes([p[0], p[1]]) >> 8) as u8)
                .collect(),
        ),
        PixelFormat::CMYK32 => (
            false,
            3,
            samples
                .chunks_exact(4)
                .flat_map(|p| {
                    let black = 255 - u32::from(p[3]);
                    [0, 1, 2].map(|i| ((255 - u32::from(p[i])) * black / 255) as u8)
                })
                .collect(),
        ),
    };
    Ok((
        FileFormat::Jpeg { plain },
        Pixels {
            width,
            height,
            channels,
            samples,
        },
    ))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A PNG file with the given raw rows.
    pub(crate) fn png_file(
        size: (u32, u32),
        color: png::ColorType,
        depth: png::BitDepth,
        palette: Option<(&[u8], &[u8])>,
        rows: &[u8],
    ) -> Vec<u8> {
        let mut file = Vec::new();
        let mut encoder = png::Encoder::new(&mut file, size.0, size.1);
        encoder.set_color(color);
        encoder.set_depth(depth);
        if let Some((palette, transparency)) = palette {
            encoder.set_palette(palette.to_vec());
            encoder.set_trns(transparency.to_vec());
        }
        let mut writer = encoder.write_header().expect("test: PNG header");
        writer.write_image_data(rows).expect("test: PNG data");
        drop(writer);
        file
    }

    fn samples(file: &[u8]) -> (u8, Vec<u8>) {
        let (_, pixels) = decode(file).expect("test: decode");
        (pixels.channels, pixels.samples)
    }

    #[test]
    fn palettes_are_expanded_and_transparency_shows_the_paper() {
        let file = png_file(
            (3, 1),
            png::ColorType::Indexed,
            png::BitDepth::Two,
            Some((&[255, 0, 0, 0, 0, 255, 0, 0, 0], &[255, 255, 0])),
            // Pixels 0, 1, 2
            &[0b0001_1000],
        );
        assert_eq!(
            samples(&file),
            (3, vec![255, 0, 0, 0, 0, 255, 255, 255, 255])
        );
    }

    #[test]
    fn all_bit_depths_become_eight_bits() {
        use png::BitDepth::{Four, One, Sixteen};
        use png::ColorType::{Grayscale, Rgb};
        let gray = |depth, rows: &[u8]| png_file((2, 1), Grayscale, depth, None, rows);
        assert_eq!(samples(&gray(One, &[0b0100_0000])), (1, vec![0, 255]));
        assert_eq!(samples(&gray(Four, &[0x5F])), (1, vec![0x55, 255]));
        assert_eq!(
            samples(&gray(Sixteen, &[0x12, 0x34, 0xAB, 0xCD])),
            (1, vec![0x12, 0xAB])
        );
        let rgb = png_file((1, 1), Rgb, Sixteen, None, &[1, 9, 2, 9, 3, 9]);
        assert_eq!(samples(&rgb), (3, vec![1, 2, 3]));
    }

    #[test]
    fn alpha_is_blended_with_white() {
        let file = png_file(
            (2, 1),
            png::ColorType::Rgba,
            png::BitDepth::Eight,
            None,
            &[255, 0, 0, 255, 0, 0, 0, 0],
        );
        assert_eq!(samples(&file), (3, vec![255, 0, 0, 255, 255, 255]));
    }

    #[test]
    fn unusable_files_are_errors() {
        let rows: Vec<u8> = (0..64 * 64 * 3).map(|i| (i * 7 % 251) as u8).collect();
        let png = png_file(
            (64, 64),
            png::ColorType::Rgb,
            png::BitDepth::Eight,
            None,
            &rows,
        );
        assert!(decode(&png).is_ok());
        for bad in [&png[..png.len() / 2], b"GIF89a", b"", b"\xff\xd8\xff"] {
            assert!(decode(bad).is_err());
        }
        // Only the header claims to be large.
        let mut large = png;
        large[16..24].copy_from_slice(&[0, 1, 0, 0, 0, 1, 0, 0]);
        let checksum = crc32(&large[12..29]);
        large[29..33].copy_from_slice(&checksum.to_be_bytes());
        let error = decode(&large).expect_err("test: too large").to_string();
        assert!(error.contains("65536 x 65536"), "{error}");
    }

    fn crc32(data: &[u8]) -> u32 {
        !data.iter().fold(!0, |crc: u32, byte| {
            (0..8).fold(crc ^ u32::from(*byte), |crc, _| {
                (crc >> 1) ^ (0xEDB8_8320 * (crc & 1))
            })
        })
    }

    #[cfg(feature = "raster")]
    mod jpeg {
        use super::*;
        use jpeg_encoder::ColorType;

        pub(crate) fn jpeg_file(color: ColorType, sample: &[u8]) -> Vec<u8> {
            let mut file = Vec::new();
            jpeg_encoder::Encoder::new(&mut file, 100)
                .encode(&sample.repeat(256), 16, 16, color)
                .expect("test: JPEG");
            file
        }

        #[test]
        fn cmyk_becomes_rgb() {
            // Full magenta, half black
            let file = jpeg_file(ColorType::Cmyk, &[0, 255, 0, 128]);
            let (format, pixels) = decode(&file).expect("test: decode");
            assert_eq!(format, FileFormat::Jpeg { plain: false });
            let near = |a: u8, b: u8| a.abs_diff(b) <= 3;
            let p = &pixels.samples[..3];
            assert!(near(p[0], 127) && near(p[1], 0) && near(p[2], 127), "{p:?}");
        }

        #[test]
        fn a_truncated_file_is_an_error() {
            let file = jpeg_file(ColorType::Rgb, &[200, 10, 10]);
            let (format, pixels) = decode(&file).expect("test: decode");
            assert_eq!(format, FileFormat::Jpeg { plain: true });
            assert_eq!((pixels.width, pixels.height, pixels.channels), (16, 16, 3));
            assert!(decode(&file[..file.len() - 20]).is_err());
        }
    }
}
