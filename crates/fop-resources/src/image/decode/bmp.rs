//! Windows and OS/2 bitmaps

use super::{allocate, le16, le32};
use crate::image::raster::{scale, unpack_bits};
use crate::image::{ColorModel, Density, ImageError, ImageFormat, ImageInfo};
use crate::image::{Raster, RasterColor, Samples};
use std::ops::Range;

const FORMAT: ImageFormat = ImageFormat::Bmp;
/// Length of the header of the file. Then follows that of the bitmap.
const FILE_HEADER: usize = 14;

fn damaged(reason: impl ToString) -> ImageError {
    ImageError::damaged(FORMAT, reason)
}

/// How the pixels are stored
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Coding {
    /// 1, 2, 4 or 8 bits, the number of a colour
    Indexed,
    /// Blue, green and red with 8 bits each
    Bgr,
    /// 16 or 32 bits, with a mask for each of red, green, blue and transparency
    Masks([u32; 4]),
    /// Numbers of colours, with a length for equal ones
    RunLength,
}

/// The description of a bitmap
struct Header {
    width: u32,
    height: u32,
    /// Whether the first stored row is the lowest one
    bottom_up: bool,
    bits: u16,
    coding: Coding,
    density: Option<Density>,
    /// Position of the colour table, number of colours and bytes for each
    palette: (usize, usize, usize),
    pixels: usize,
    icc: Option<Range<usize>>,
}

impl Header {
    fn read(data: &[u8]) -> Result<Self, ImageError> {
        Self::fields(data).unwrap_or_else(|| Err(damaged("the header is too short")))
    }

    /// `None` if the data ends inside of the header
    fn fields(data: &[u8]) -> Option<Result<Self, ImageError>> {
        let dib = data.get(FILE_HEADER..)?;
        let length = le32(dib, 0)? as usize;
        dib.get(..length)?;
        let os2 = length == 12;
        let (width, height, planes, bits) = if os2 {
            let side = |at| Some(i64::from(le16(dib, at)?));
            (side(4)?, side(6)?, le16(dib, 8)?, le16(dib, 10)?)
        } else {
            let side = |at| Some(i64::from(le32(dib, at)? as i32));
            (side(4)?, side(8)?, le16(dib, 12)?, le16(dib, 14)?)
        };
        if width <= 0 || height == 0 {
            return Some(Err(damaged(format!("the size is {width} x {height}"))));
        }
        if planes != 1 {
            return Some(Err(damaged(format!("it has {planes} planes"))));
        }
        let field = |at| if os2 { Some(0) } else { le32(dib, at) };
        let compression = field(16)?;

        // The oldest header has the masks after it, the later ones inside.
        let mask_count = match (length, compression) {
            (40, 3) => 3,
            (40, 6) => 4,
            _ => 0,
        };
        let has_alpha_mask = length >= 56 && length != 64 || mask_count == 4;
        let mask = |index: usize| le32(dib, 40 + index * 4);
        let coding = match (compression, bits) {
            (0, 1 | 2 | 4 | 8) => Coding::Indexed,
            (0, 24) => Coding::Bgr,
            (0, 16) => Coding::Masks([0x7c00, 0x03e0, 0x001f, 0]),
            (0, 32) => Coding::Masks([0x00ff_0000, 0xff00, 0xff, 0]),
            (1, 8) | (2, 4) => Coding::RunLength,
            (3 | 6, 16 | 32) if length != 64 => {
                let alpha = if has_alpha_mask { mask(3)? } else { 0 };
                let masks = [mask(0)?, mask(1)?, mask(2)?, alpha];
                let contiguous = |mask: u32| {
                    let shifted = mask.checked_shr(mask.trailing_zeros()).unwrap_or(0);
                    shifted & shifted.wrapping_add(1) == 0
                };
                if !masks.into_iter().all(contiguous) {
                    return Some(Err(damaged("the masks of the colours have gaps")));
                }
                Coding::Masks(masks)
            }
            _ => {
                let reason = format!("compression {compression} with {bits} bits");
                return Some(Err(ImageError::unsupported(FORMAT, reason)));
            }
        };

        let palette = FILE_HEADER + length + mask_count * 4;
        let mut pixels = le32(data, 10)? as usize;
        let mut colors = 0;
        let entry = if os2 { 3 } else { 4 };
        if bits <= 8 {
            let most = 1 << bits;
            colors = match field(32)? as usize {
                0 => most,
                used => used.min(most),
            };
            if pixels > palette {
                colors = colors.min((pixels - palette) / entry);
            }
        }
        if pixels == 0 {
            pixels = palette + colors * entry;
        }

        let per_metre = |at| Some(f64::from(field(at)? as i32));
        let icc = if length == 124 && dib.get(56..60)? == b"DEBM" {
            let start = FILE_HEADER.checked_add(le32(dib, 112)? as usize)?;
            Some(start..start.checked_add(le32(dib, 116)? as usize)?)
        } else {
            None
        };
        Some(Ok(Self {
            width: width as u32,
            height: height.unsigned_abs() as u32,
            bottom_up: height > 0,
            bits,
            coding,
            density: Density::per_metre(per_metre(24)?, per_metre(28)?),
            palette: (palette, colors, entry),
            pixels,
            icc: icc.filter(|range| data.get(range.clone()).is_some()),
        }))
    }

    fn has_palette(&self) -> bool {
        matches!(self.coding, Coding::Indexed | Coding::RunLength)
    }
}

pub(super) fn probe(data: &[u8]) -> Result<ImageInfo, ImageError> {
    let header = Header::read(data)?;
    let (color, bits) = if header.has_palette() {
        (ColorModel::Indexed, header.bits as u8)
    } else {
        (ColorModel::Rgb, 8)
    };
    let mut info = ImageInfo::new(FORMAT, (header.width, header.height), color, bits);
    info.density = header.density;
    info.alpha = matches!(header.coding, Coding::Masks([.., alpha]) if alpha != 0);
    info.has_icc = header.icc.is_some();
    Ok(info)
}

pub(super) fn decode(data: &[u8]) -> Result<Raster, ImageError> {
    let header = Header::read(data)?;
    let pixels = data.get(header.pixels..).unwrap_or_default();
    let mut alpha = None;
    let samples = match header.coding {
        Coding::RunLength => Samples::U8(run_length(&header, pixels)?),
        coding => {
            let rows = Rows::new(&header, pixels)?;
            match coding {
                Coding::Indexed if header.bits == 1 => Samples::Bits1(rows.concat()),
                Coding::Indexed if header.bits < 8 => {
                    let (packed, bits) = (rows.concat(), header.bits as u8);
                    Samples::U8(unpack_bits(&packed, rows.used, header.width, bits))
                }
                Coding::Masks(masks) => {
                    let (colors, opacity) = masked(&header, &rows, masks)?;
                    alpha = opacity;
                    Samples::U8(colors)
                }
                Coding::Bgr => {
                    let mut colors = rows.concat();
                    for pixel in colors.chunks_exact_mut(3) {
                        pixel.swap(0, 2);
                    }
                    Samples::U8(colors)
                }
                _ => Samples::U8(rows.concat()),
            }
        }
    };
    let color = if header.has_palette() {
        let (start, colors, entry) = header.palette;
        let table = data
            .get(start..start + colors * entry)
            .ok_or_else(|| damaged("the end of the colour table is missing"))?;
        let bgr = table.chunks_exact(entry);
        RasterColor::Indexed(bgr.map(|color| [color[2], color[1], color[0]]).collect())
    } else {
        RasterColor::Rgb
    };
    let icc = header
        .icc
        .clone()
        .and_then(|range| data.get(range))
        .map(<[u8]>::to_vec);
    let size = (header.width, header.height);
    Ok(Raster::new(size, samples, color, alpha, icc))
}

/// The rows of a bitmap without compression, from the top
struct Rows<'a> {
    data: &'a [u8],
    /// Bytes from one row to the next, a multiple of 4
    stride: usize,
    /// Bytes of a row that contain pixels
    used: usize,
    height: usize,
    bottom_up: bool,
}

impl<'a> Rows<'a> {
    fn new(header: &Header, data: &'a [u8]) -> Result<Self, ImageError> {
        let used = (u64::from(header.width) * u64::from(header.bits)).div_ceil(8);
        let stride = used.next_multiple_of(4);
        // Some programs do not fill up the last row.
        let needed = stride * u64::from(header.height - 1) + used;
        if needed > data.len() as u64 {
            return Err(damaged("the end of the pixels is missing"));
        }
        Ok(Self {
            data,
            stride: stride as usize,
            used: used as usize,
            height: header.height as usize,
            bottom_up: header.bottom_up,
        })
    }

    fn iter(&self) -> impl Iterator<Item = &'a [u8]> + '_ {
        (0..self.height).map(|y| {
            let row = if self.bottom_up {
                self.height - 1 - y
            } else {
                y
            };
            let start = row * self.stride;
            &self.data[start..start + self.used]
        })
    }

    fn concat(&self) -> Vec<u8> {
        let mut pixels = Vec::with_capacity(self.used * self.height);
        pixels.extend(self.iter().flatten());
        pixels
    }
}

/// Colours and transparency of pixels with 16 or 32 bits
fn masked(
    header: &Header,
    rows: &Rows<'_>,
    masks: [u32; 4],
) -> Result<(Vec<u8>, Option<Vec<u8>>), ImageError> {
    let pixels = u64::from(header.width) * u64::from(header.height);
    let has_alpha = masks[3] != 0;
    let mut colors: Vec<u8> = allocate(FORMAT, pixels * 3)?;
    let mut alpha: Vec<u8> = allocate(FORMAT, if has_alpha { pixels } else { 0 })?;
    let channel = |value: u32, mask: u32| {
        let shift = mask.trailing_zeros();
        let part = |value: u32| value.checked_shr(shift).unwrap_or(0);
        scale(part(value & mask), part(mask), 255) as u8
    };
    let values = rows
        .iter()
        .flat_map(|row| row.chunks_exact(usize::from(header.bits / 8)))
        .map(|pixel| match *pixel {
            [a, b] => u32::from(u16::from_le_bytes([a, b])),
            [a, b, c, d] => u32::from_le_bytes([a, b, c, d]),
            _ => 0,
        });
    let mut opacities = alpha.iter_mut();
    for (value, color) in values.zip(colors.chunks_exact_mut(3)) {
        for (sample, mask) in color.iter_mut().zip(masks) {
            *sample = channel(value, mask);
        }
        if let Some(opacity) = opacities.next() {
            *opacity = channel(value, masks[3]);
        }
    }
    // Many programs declare transparency, but leave it at 0 everywhere. They do
    // not mean an invisible picture.
    let used = alpha.iter().any(|&opacity| opacity != 0);
    Ok((colors, used.then_some(alpha)))
}

/// Pixels with run-length coding for 4 or 8 bits. Pixels that are left out get the
/// first colour.
fn run_length(header: &Header, data: &[u8]) -> Result<Vec<u8>, ImageError> {
    let (width, height) = (header.width as usize, header.height as usize);
    let mut pixels: Vec<u8> = allocate(FORMAT, u64::from(header.width) * height as u64)?;
    let nibbles = header.bits == 4;
    let (mut x, mut y) = (0, 0);
    // What does not fit into the picture is left out.
    let mut put = |x: usize, y: usize, value: u8| {
        if x < width && y < height {
            let row = if header.bottom_up { height - 1 - y } else { y };
            pixels[row * width + x] = value;
        }
    };
    let mut bytes = data.iter().copied();
    let mut next = || {
        bytes
            .next()
            .ok_or_else(|| damaged("the end of the pixels is missing"))
    };
    let half = |byte: u8, index: usize| {
        if !nibbles {
            byte
        } else if index.is_multiple_of(2) {
            byte >> 4
        } else {
            byte & 0x0f
        }
    };
    loop {
        if y >= height || y == height - 1 && x >= width {
            break;
        }
        match (next()?, next()?) {
            // End of the row, end of the picture, and a jump
            (0, 0) => (x, y) = (0, y + 1),
            (0, 1) => break,
            (0, 2) => {
                x += usize::from(next()?);
                y += usize::from(next()?);
            }
            (0, count) => {
                let count = usize::from(count);
                let stored = if nibbles { count.div_ceil(2) } else { count };
                for index in 0..stored {
                    let byte = next()?;
                    let pixels = if nibbles { 2 } else { 1 };
                    for part in 0..pixels {
                        if index * pixels + part < count {
                            put(x + index * pixels + part, y, half(byte, part));
                        }
                    }
                }
                if stored % 2 == 1 {
                    next()?;
                }
                x += count;
            }
            (count, value) => {
                let count = usize::from(count);
                for index in 0..count.min(width.saturating_sub(x)) {
                    put(x + index, y, half(value, index));
                }
                x += count;
            }
        }
    }
    Ok(pixels)
}
