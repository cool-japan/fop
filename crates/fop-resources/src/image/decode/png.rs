//! PNG, through `oxiarc-png`

use super::exif::Exif;
use super::{allocate, array, be16, be32};
use crate::image::raster::{separate, stretch, unpack_bits, unpremultiply};
use crate::image::{ColorModel, Density, ImageError, ImageFormat, ImageInfo};
use crate::image::{Raster, RasterColor, Samples};
use oxiarc_png::ancillary::color::parse_iccp;
use oxiarc_png::chunk::{chunk_crc, ChunkType};
use oxiarc_png::{BitDepth, ColorType, DecodeLimits, DecodeOptions, Decoder, DecodingError};
use std::borrow::Cow;
use std::io::Cursor;
use std::ops::Range;

const FORMAT: ImageFormat = ImageFormat::Png;

/// Deflate cannot make a byte into more bytes than this.
const MAX_COMPRESSION: u64 = 1032;

fn damaged(reason: impl ToString) -> ImageError {
    ImageError::damaged(FORMAT, reason)
}

/// A part of the file. If the file ends inside of it, there is no checksum, and
/// `content` is what is there.
struct Chunk<'a> {
    kind: [u8; 4],
    content: &'a [u8],
    checksum: Option<u32>,
    /// Where all of it is in the file
    range: Range<usize>,
}

impl Chunk<'_> {
    fn is(&self, kind: &[u8; 4]) -> bool {
        self.kind == *kind
    }

    fn is_intact(&self) -> bool {
        self.checksum == Some(chunk_crc(ChunkType(self.kind), self.content))
    }

    /// Whether the picture cannot be decoded without knowing this kind
    fn is_critical(&self) -> bool {
        self.kind[0].is_ascii_uppercase()
    }
}

fn chunks(data: &[u8]) -> impl Iterator<Item = Chunk<'_>> {
    let mut at = 8;
    std::iter::from_fn(move || {
        let length = be32(data, at)? as usize;
        let kind = array(data, at + 4)?;
        let start = at + 8;
        let end = start.saturating_add(length);
        let content = data.get(start..end).unwrap_or(&data[start..]);
        let checksum = be32(data, end);
        let after = end.saturating_add(4).min(data.len());
        let range = std::mem::replace(&mut at, after)..after;
        Some(Chunk {
            kind,
            content,
            checksum,
            range,
        })
    })
}

/// Reads all chunks except those with pixels. A chunk that is damaged and not
/// necessary has no effect, and of several of one kind the first one counts.
pub(super) fn probe(data: &[u8]) -> Result<ImageInfo, ImageError> {
    let mut info: Option<ImageInfo> = None;
    let mut has_pixels = false;
    let (mut density, mut exif) = (None, None);
    for chunk in chunks(data) {
        if chunk.is(b"IDAT") {
            has_pixels = true;
            continue;
        }
        if chunk.is(b"IEND") {
            if !has_pixels {
                return Err(damaged("there is no picture in it"));
            }
            break;
        }
        let is_intact = chunk.is_intact();
        if chunk.is(b"eXIf") && is_intact {
            // This is the only one that may also follow the pixels.
            exif.get_or_insert_with(|| Exif::parse(chunk.content));
        }
        if has_pixels {
            continue;
        }
        match (&chunk.kind, &mut info) {
            (b"IHDR", None) if chunk.checksum.is_none() => break,
            (b"IHDR", None) if !is_intact => {
                return Err(damaged("the checksum of the header is wrong"));
            }
            (b"IHDR", None) => info = Some(header(chunk.content)?),
            (b"tRNS", Some(info)) if is_intact => info.alpha = true,
            (b"iCCP", Some(info)) if is_intact => info.has_icc = true,
            (b"pHYs", _) if is_intact => {
                if let (None, Some(x), Some(y), Some(1)) = (
                    density,
                    be32(chunk.content, 0),
                    be32(chunk.content, 4),
                    chunk.content.get(8),
                ) {
                    density = Density::per_metre(x.into(), y.into());
                }
            }
            _ => {}
        }
    }
    if !has_pixels {
        return Err(damaged("the end of the file is missing"));
    }
    let mut info = info.ok_or_else(|| damaged("the header is missing"))?;
    let exif = exif.unwrap_or_default();
    info.orientation = exif.orientation;
    info.density = density.or(exif.density);
    Ok(info)
}

/// The file without what the pixels do not depend on, so that a mistake there, or
/// its size, is no reason to leave the picture out. Also the frames of an animation
/// go; the picture for programs that know no animations remains.
fn essential(data: &[u8]) -> Cow<'_, [u8]> {
    let mut color_type = None;
    let (mut has_transparency, mut has_pixels) = (false, false);
    // Only a file that contains something else is copied.
    let mut file: Option<Vec<u8>> = None;
    for chunk in chunks(data) {
        if chunk.is(b"IHDR") && color_type.is_none() {
            color_type = chunk.content.get(9).copied();
        }
        has_pixels |= chunk.is(b"IDAT");
        // Pictures with transparency for each pixel cannot have more of it.
        let is_transparency = chunk.is(b"tRNS")
            && !has_pixels
            && !has_transparency
            && matches!(color_type, Some(0 | 2 | 3))
            && chunk.is_intact();
        has_transparency |= is_transparency;
        let is_kept = chunk.is_critical() || is_transparency;
        match &mut file {
            Some(file) if is_kept => file.extend_from_slice(&data[chunk.range]),
            None if !is_kept => file = Some(data[..chunk.range.start].to_vec()),
            _ => {}
        }
    }
    file.map_or(Cow::Borrowed(data), Cow::Owned)
}

/// The ICC profile. One that is damaged or longer than 16 MiB is no reason to
/// leave the picture out.
fn profile(data: &[u8]) -> Option<Vec<u8>> {
    const MOST_BYTES: usize = 16 * 1024 * 1024;
    let chunk = chunks(data)
        .take_while(|chunk| !chunk.is(b"IDAT"))
        .find(|chunk| chunk.is(b"iCCP") && chunk.is_intact())?;
    let (_, profile) = parse_iccp(chunk.content, MOST_BYTES).ok()?;
    Some(profile)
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
    // The number of pixels and the length of the data are checked instead.
    options.set_limits(
        DecodeLimits::default()
            .with_max_width(u32::MAX)
            .with_max_height(u32::MAX)
            .with_max_pixels(u64::MAX)
            .with_max_alloc_bytes(usize::MAX),
    );
    let file = essential(data);
    let mut decoder = Decoder::new_with_options(Cursor::new(&*file), options);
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
            .map(|key| alpha_of_key(&samples, size, (color_type.samples(), depth), key)),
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
    Ok(Raster::new(size, samples, color, alpha, profile(data)))
}

/// Compares the checksum of the last chunk with pixels. The decoder checks those
/// before it, but it does not report what it finds after the last pixel. A checksum
/// that is missing is not wrong, since all pixels are there.
fn last_checksum_is_right(data: &[u8]) -> bool {
    let last = chunks(data).filter(|chunk| chunk.is(b"IDAT")).last();
    last.is_none_or(|chunk| chunk.checksum.is_none() || chunk.is_intact())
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
/// each component. Only as many of the lowest bits count as the samples have.
fn alpha_of_key(
    samples: &Samples,
    size: (u32, u32),
    (components, depth): (usize, u8),
    key: &[u8],
) -> Vec<u8> {
    let mask = u16::MAX >> (16 - depth);
    let key: Vec<u16> = (0..components)
        .filter_map(|component| Some(be16(key, component * 2)? & mask))
        .collect();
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
