//! GIF: the container; the compression is that of `oxiarc-lzw`

use super::{allocate, le16};
use crate::image::{ColorModel, ImageError, ImageFormat, ImageInfo};
use crate::image::{Raster, RasterColor, Samples};
use oxiarc_lzw::gif_decompress;

const FORMAT: ImageFormat = ImageFormat::Gif;

fn damaged(reason: impl ToString) -> ImageError {
    ImageError::damaged(FORMAT, reason)
}

fn too_short() -> ImageError {
    damaged("the end of the file is missing")
}

/// The first picture of a file, and the canvas it is on
struct Frame<'a> {
    /// The canvas. It includes the picture, whatever the header says.
    width: u32,
    height: u32,
    /// Position and size of the picture
    left: u32,
    top: u32,
    columns: u32,
    rows: u32,
    interlaced: bool,
    /// The colours, three bytes for each
    palette: &'a [u8],
    transparent: Option<u8>,
    /// The bits of the smallest code, then blocks with their lengths
    data: &'a [u8],
}

impl<'a> Frame<'a> {
    /// Finds the first picture. Later ones, of an animation, do not matter on
    /// paper.
    fn read(file: &'a [u8]) -> Result<Self, ImageError> {
        let short = |at: usize| le16(file, at).map(u32::from).ok_or_else(too_short);
        let byte = |at: usize| file.get(at).copied().ok_or_else(too_short);
        let table = |at: usize, flags: u8| {
            let length = 3 << ((flags & 7) + 1);
            file.get(at..at + length).ok_or_else(too_short)
        };
        const HAS_TABLE: u8 = 0x80;

        let (width, height) = (short(6)?, short(8)?);
        let flags = byte(10)?;
        let mut at = 13;
        let mut palette: &[u8] = &[];
        if flags & HAS_TABLE != 0 {
            palette = table(at, flags)?;
            at += palette.len();
        }
        let mut transparent = None;
        loop {
            match byte(at)? {
                // An extension: a label, then blocks
                0x21 => {
                    // The graphic control has 4 bytes: flags, a time, a colour.
                    if byte(at + 1)? == 0xf9 && byte(at + 2)? == 4 {
                        let has_transparency = byte(at + 3)? & 1 != 0;
                        let color = byte(at + 6)?;
                        transparent = has_transparency.then_some(color);
                    }
                    at += 2;
                    loop {
                        let length = usize::from(byte(at)?);
                        at += 1 + length;
                        if length == 0 {
                            break;
                        }
                    }
                }
                0x2c => {
                    let (left, top) = (short(at + 1)?, short(at + 3)?);
                    let (columns, rows) = (short(at + 5)?, short(at + 7)?);
                    if columns == 0 || rows == 0 {
                        return Err(damaged(format!("the size is {columns} x {rows}")));
                    }
                    let flags = byte(at + 9)?;
                    at += 10;
                    if flags & HAS_TABLE != 0 {
                        palette = table(at, flags)?;
                        at += palette.len();
                    }
                    return Ok(Self {
                        width: width.max(left + columns),
                        height: height.max(top + rows),
                        left,
                        top,
                        columns,
                        rows,
                        interlaced: flags & 0x40 != 0,
                        palette,
                        transparent,
                        data: file.get(at..).unwrap_or_default(),
                    });
                }
                0x3b => return Err(damaged("there is no picture in it")),
                // Some programs write empty blocks too often.
                0 => at += 1,
                other => return Err(damaged(format!("there is no block of the kind {other}"))),
            }
        }
    }

    fn covers_canvas(&self) -> bool {
        (self.columns, self.rows) == (self.width, self.height)
    }

    /// The numbers of the colours, in the order of the file
    fn indices(&self) -> Result<Vec<u8>, ImageError> {
        let (&bits, mut blocks) = self.data.split_first().ok_or_else(too_short)?;
        if !(2..=8).contains(&bits) {
            return Err(damaged(format!("the smallest code has {bits} bits")));
        }
        let mut codes = Vec::new();
        while let Some((&length, rest)) = blocks.split_first() {
            let length = usize::from(length);
            if length == 0 {
                break;
            }
            // The last block may be cut off; whether that matters shows below.
            let (block, rest) = rest.split_at(length.min(rest.len()));
            codes.extend_from_slice(block);
            blocks = rest;
        }
        let needed = self.columns as usize * self.rows as usize;
        let length = length_for(&codes, bits, needed)
            .ok_or_else(|| damaged("there is not enough data for its size"))?;
        let mut indices = gif_decompress(&codes[..length], bits).map_err(damaged)?;
        if indices.len() < needed {
            return Err(damaged("there is not enough data for its size"));
        }
        indices.truncate(needed);
        Ok(indices)
    }

    /// The rows of the picture in the order in which they are stored
    fn stored_rows(&self) -> Vec<usize> {
        let rows = self.rows as usize;
        if !self.interlaced {
            return (0..rows).collect();
        }
        [(0, 8), (4, 8), (2, 4), (1, 2)]
            .into_iter()
            .flat_map(|(first, step)| (first..rows).step_by(step))
            .collect()
    }
}

/// The number of bytes that contain codes for `needed` values, or `None` if all of
/// them contain less
///
/// A few bytes can stand for millions of values, and the decoder has no limit. So
/// this counts the values first, by the lengths of the strings that the codes
/// stand for. Whether the codes are valid is left to the decoder.
fn length_for(codes: &[u8], bits: u8, needed: usize) -> Option<usize> {
    const MOST_CODES: usize = 1 << 12;
    let clear = 1 << bits;
    let first_width = u32::from(bits) + 1;
    let mut lengths = [1usize; MOST_CODES];
    let mut free = clear + 2;
    let mut width = first_width;
    let mut previous = None;
    let mut count = 0;
    let (mut buffer, mut available) = (0u32, 0);
    for (index, &byte) in codes.iter().enumerate() {
        buffer |= u32::from(byte) << available;
        available += 8;
        while available >= width {
            let code = buffer as usize & ((1 << width) - 1);
            buffer >>= width;
            available -= width;
            if code == clear {
                (free, width, previous) = (clear + 2, first_width, None);
                continue;
            }
            if code == clear + 1 {
                return None;
            }
            if let Some(previous) = previous {
                if free < MOST_CODES {
                    lengths[free] = lengths[previous] + 1;
                    free += 1;
                    if free == 1 << width && free < MOST_CODES {
                        width += 1;
                    }
                }
            }
            count += lengths[code];
            if count >= needed {
                return Some(index + 1);
            }
            previous = Some(code);
        }
    }
    None
}

pub(super) fn probe(file: &[u8]) -> Result<ImageInfo, ImageError> {
    let frame = Frame::read(file)?;
    let size = (frame.width, frame.height);
    // The table has 2, 4, 8 and so on up to 256 colours.
    let bits = (frame.palette.len() / 3).max(2).ilog2() as u8;
    let mut info = ImageInfo::new(FORMAT, size, ColorModel::Indexed, bits);
    info.alpha = frame.transparent.is_some() || !frame.covers_canvas();
    Ok(info)
}

pub(super) fn decode(file: &[u8]) -> Result<Raster, ImageError> {
    let frame = Frame::read(file)?;
    if frame.palette.is_empty() {
        return Err(damaged("the colour table is missing"));
    }
    let stored = frame.indices()?;
    let pixels = u64::from(frame.width) * u64::from(frame.height);
    let canvas = frame.width as usize;
    let columns = frame.columns as usize;

    // What the picture does not cover stays transparent.
    let mut indices: Vec<u8> = allocate(FORMAT, pixels)?;
    let mut alpha: Vec<u8> = allocate(FORMAT, pixels)?;
    for (row, stored) in frame.stored_rows().into_iter().zip(stored.chunks(columns)) {
        let start = (frame.top as usize + row) * canvas + frame.left as usize;
        indices[start..start + columns].copy_from_slice(stored);
        for (alpha, index) in alpha[start..start + columns].iter_mut().zip(stored) {
            *alpha = if Some(*index) == frame.transparent {
                0
            } else {
                u8::MAX
            };
        }
    }
    let colors = frame.palette.chunks_exact(3);
    let palette = colors.map(|c| [c[0], c[1], c[2]]).collect();
    Ok(Raster::new(
        (frame.width, frame.height),
        Samples::U8(indices),
        RasterColor::Indexed(palette),
        Some(alpha),
        None,
    ))
}
