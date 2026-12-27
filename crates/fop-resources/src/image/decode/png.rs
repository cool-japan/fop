//! PNG, through `oxiarc-png`

use super::exif::Exif;
use super::{allocate, array, be16, be32};
use crate::image::raster::{separate, stretch, unpack_bits, unpremultiply};
use crate::image::{ColorModel, Density, ImageError, ImageFormat, ImageInfo};
use crate::image::{Raster, RasterColor, Samples};
use oxiarc_png::chunk::{chunk_crc, ChunkType};
use oxiarc_png::{BitDepth, ColorType, DecodeLimits, DecodeOptions, Decoder, DecodingError};
use std::io::Cursor;

const FORMAT: ImageFormat = ImageFormat::Png;

/// Deflate cannot make a byte into more bytes than this.
const MAX_COMPRESSION: u64 = 1032;

fn damaged(reason: impl ToString) -> ImageError {
    ImageError::damaged(FORMAT, reason)
}

/// Reads the chunks in front of the pixels.
pub(super) fn probe(data: &[u8]) -> Result<ImageInfo, ImageError> {
    let too_short = || damaged("the end of the file is missing");
    let mut info = None;
    let mut at = 8;
    loop {
        let length = be32(data, at).ok_or_else(too_short)? as usize;
        let kind: [u8; 4] = array(data, at + 4).ok_or_else(too_short)?;
        let start = at + 8;
        if &kind == b"IDAT" {
            return info.ok_or_else(|| damaged("the header is missing"));
        }
        let end = start.checked_add(length).ok_or_else(too_short)?;
        let content = data.get(start..end).ok_or_else(too_short)?;
        match (&kind, &mut info) {
            (b"IHDR", None) => info = Some(header(content)?),
            (b"IEND", _) => return Err(damaged("there is no picture in it")),
            (b"tRNS", Some(info)) => info.alpha = true,
            (b"iCCP", Some(info)) => info.has_icc = true,
            (b"eXIf", Some(info)) => {
                let exif = Exif::parse(content);
                info.orientation = exif.orientation;
                info.density = info.density.or(exif.density);
            }
            (b"pHYs", Some(info)) => {
                if let (Some(x), Some(y), Some(1)) =
                    (be32(content, 0), be32(content, 4), content.get(8))
                {
                    info.density = Density::per_metre(x.into(), y.into());
                }
            }
            _ => {}
        }
        // After the content is a checksum, which the decoder checks.
        at = end.checked_add(4).ok_or_else(too_short)?;
    }
}

fn header(content: &[u8]) -> Result<ImageInfo, ImageError> {
    let (Some(width), Some(height), Some(&[bits, kind])) =
        (be32(content, 0), be32(content, 4), content.get(8..10))
    else {
        return Err(damaged("the header is too short"));
    };
    if width == 0 || height == 0 || width.max(height) > i32::MAX as u32 {
        return Err(damaged(format!("the size is {width} x {height}")));
    }
    let color = match (kind, bits) {
        (0, 1 | 2 | 4 | 8 | 16) | (4, 8 | 16) => ColorModel::Gray,
        (2 | 6, 8 | 16) => ColorModel::Rgb,
        (3, 1 | 2 | 4 | 8) => ColorModel::Indexed,
        _ => {
            let reason = format!("there is no colour type {kind} with {bits} bits");
            return Err(damaged(reason));
        }
    };
    let mut info = ImageInfo::new(FORMAT, (width, height), color, bits);
    info.alpha = kind >= 4;
    Ok(info)
}

pub(super) fn decode(data: &[u8]) -> Result<Raster, ImageError> {
    let mut options = DecodeOptions::default();
    options.set_ignore_text_chunk(true);
    options.set_retain_unknown_chunks(false);
    // The number of pixels and the length of the data are checked instead.
    options.set_limits(
        DecodeLimits::default()
            .with_max_width(u32::MAX)
            .with_max_height(u32::MAX)
            .with_max_pixels(u64::MAX)
            .with_max_alloc_bytes(usize::MAX),
    );
    let mut decoder = Decoder::new_with_options(Cursor::new(data), options);
    decoder.set_limits(oxiarc_png::Limits { bytes: usize::MAX });

    let header = decoder.read_header_info().map_err(error)?;
    let raw_row = 1 + (header.bits_per_pixel() as u64 * u64::from(header.width)).div_ceil(8);
    // With interlacing it is a little more.
    let raw = raw_row.saturating_mul(header.height.into());
    if raw > (data.len() as u64).saturating_mul(MAX_COMPRESSION) {
        return Err(damaged("there is not enough data for its size"));
    }

    let mut reader = decoder.read_info().map_err(error)?;
    let length = reader
        .output_buffer_size()
        .ok_or_else(|| ImageError::unsupported(FORMAT, "it is too large"))?;
    let mut pixels: Vec<u8> = allocate(FORMAT, length as u64)?;
    let output = reader.next_frame(&mut pixels).map_err(error)?;
    if !last_checksum_is_right(data) {
        return Err(damaged("the checksum of the pixels is wrong"));
    }
    let info = reader.info();
    let premultiplied = info.cgbi.is_some_and(|cgbi| cgbi.premultiplied_alpha);
    let size = (output.width, output.height);
    let color_type = output.color_type;
    let depth = output.bit_depth as u8;

    let mut samples = match output.bit_depth {
        BitDepth::One => Samples::Bits1(pixels),
        BitDepth::Two | BitDepth::Four => {
            Samples::U8(unpack_bits(&pixels, output.line_size, output.width, depth))
        }
        BitDepth::Eight => Samples::U8(pixels),
        BitDepth::Sixteen => Samples::U16(words(&pixels)),
    };

    let alpha = match color_type {
        ColorType::GrayscaleAlpha | ColorType::Rgba => {
            let stride = color_type.samples();
            let colors = stride - 1;
            match &mut samples {
                Samples::U16(data) => {
                    if premultiplied {
                        unpremultiply(data, stride, colors, colors);
                    }
                    separate(data, stride, colors, Some(colors))
                }
                Samples::U8(data) | Samples::Bits1(data) => {
                    if premultiplied {
                        unpremultiply(data, stride, colors, colors);
                    }
                    separate(data, stride, colors, Some(colors))
                }
            }
        }
        ColorType::Indexed => info
            .trns
            .as_deref()
            .map(|table| alpha_of_table(&samples, size, table)),
        ColorType::Grayscale | ColorType::Rgb => info
            .trns_original
            .as_deref()
            .map(|key| alpha_of_key(&samples, size, color_type.samples(), key)),
    };

    let color = match color_type {
        ColorType::Grayscale | ColorType::GrayscaleAlpha => {
            if let Samples::U8(data) = &mut samples {
                stretch(data, u32::from(u8::MAX >> (8 - depth)));
            }
            RasterColor::Gray
        }
        ColorType::Rgb | ColorType::Rgba => RasterColor::Rgb,
        ColorType::Indexed => {
            let palette = info
                .palette
                .as_deref()
                .ok_or_else(|| damaged("the colour table is missing"))?;
            let colors = palette.chunks_exact(3);
            RasterColor::Indexed(colors.map(|c| [c[0], c[1], c[2]]).collect())
        }
    };
    let icc = info.icc_profile.as_deref().map(<[u8]>::to_vec);
    Ok(Raster::new(size, samples, color, alpha, icc))
}

/// Compares the checksum of the last chunk with pixels. The decoder checks those
/// before it, but it does not report what it finds after the last pixel. A checksum
/// that is missing is not wrong, since all pixels are there.
fn last_checksum_is_right(data: &[u8]) -> bool {
    let mut last = None;
    let mut at = 8;
    while let (Some(length), Some(kind)) = (be32(data, at), array(data, at + 4)) {
        let start = at + 8;
        let end = start.saturating_add(length as usize);
        let (Some(content), Some(checksum)) = (data.get(start..end), be32(data, end)) else {
            break;
        };
        if &kind == b"IDAT" {
            last = Some((kind, content, checksum));
        }
        at = end + 4;
    }
    last.is_none_or(|(kind, content, checksum)| chunk_crc(ChunkType(kind), content) == checksum)
}

fn words(bytes: &[u8]) -> Vec<u16> {
    let pairs = bytes.chunks_exact(2);
    pairs.map(|b| u16::from_be_bytes([b[0], b[1]])).collect()
}

/// The values of a picture with one sample for each pixel
fn values(samples: &Samples, (width, _): (u32, u32)) -> Box<dyn Iterator<Item = u16> + '_> {
    match samples {
        Samples::Bits1(data) => {
            let width = width as usize;
            let rows = data.chunks_exact(width.div_ceil(8));
            Box::new(
                rows.flat_map(move |row| {
                    (0..width).map(|x| u16::from(row[x / 8] >> (7 - x % 8) & 1))
                }),
            )
        }
        Samples::U8(data) => Box::new(data.iter().copied().map(u16::from)),
        Samples::U16(data) => Box::new(data.iter().copied()),
    }
}

/// Transparency from the table of a picture with a colour table. Colours without
/// an entry are opaque.
fn alpha_of_table(samples: &Samples, size: (u32, u32), table: &[u8]) -> Vec<u8> {
    values(samples, size)
        .map(|index| table.get(usize::from(index)).copied().unwrap_or(u8::MAX))
        .collect()
}

/// Transparency where the pixels have exactly the colour `key`, of 16 bits for
/// each component. The file has as many bits of them as the samples have.
fn alpha_of_key(samples: &Samples, size: (u32, u32), components: usize, key: &[u8]) -> Vec<u8> {
    let key: Vec<u16> = (0..components).filter_map(|c| be16(key, c * 2)).collect();
    let opacity = |same: bool| if same { 0 } else { u8::MAX };
    match samples {
        Samples::U8(data) if components > 1 => data
            .chunks_exact(components)
            .map(|pixel| opacity(pixel.iter().copied().map(u16::from).eq(key.iter().copied())))
            .collect(),
        Samples::U16(data) if components > 1 => data
            .chunks_exact(components)
            .map(|pixel| opacity(*pixel == *key))
            .collect(),
        _ => values(samples, size)
            .map(|value| opacity(key.first() == Some(&value)))
            .collect(),
    }
}

fn error(error: DecodingError) -> ImageError {
    match error {
        DecodingError::LimitsExceeded => ImageError::unsupported(FORMAT, "it is too large"),
        error => damaged(error),
    }
}
