//! Tests of the decoders with files that are made here
//!
//! Expected values follow from the specifications of the formats. Where a file was
//! written by Pillow, it says so, and the values are what was given to Pillow.

mod bmp;
#[cfg(feature = "gif")]
mod gif;
mod jpeg;
mod png;
pub(in crate::image) mod robustness;
#[cfg(feature = "tiff")]
mod tiff;

use super::*;
use crate::image::{RasterColor, Samples};

fn load(data: &[u8]) -> Result<Raster, ImageError> {
    let info = probe(data)?;
    let raster = decode(info.format, data)?;
    assert_eq!((raster.width, raster.height), (info.width, info.height));
    assert!(
        info.alpha || raster.alpha.is_none(),
        "the header says that everything is opaque"
    );
    Ok(raster)
}

fn is_damaged(result: Result<Raster, ImageError>) -> bool {
    matches!(result, Err(ImageError::Damaged { .. }))
}

fn from_hex(text: &str) -> Vec<u8> {
    let digits: Vec<u8> = text.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    digits
        .chunks_exact(2)
        .map(|pair| {
            let pair = std::str::from_utf8(pair).expect("test: ASCII");
            u8::from_str_radix(pair, 16).expect("test: hexadecimal")
        })
        .collect()
}

/// Joins values of `bits` bits, the first one in the highest bits of a byte. Every
/// row begins with a new byte.
fn pack(values: &[u16], row: usize, bits: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    for row in values.chunks(row) {
        let (mut buffer, mut used) = (0u32, 0);
        for &value in row {
            buffer = buffer << bits | u32::from(value);
            used += bits;
            while used >= 8 {
                used -= 8;
                bytes.push((buffer >> used) as u8);
            }
        }
        if used > 0 {
            bytes.push((buffer << (8 - used)) as u8);
        }
    }
    bytes
}

/// One small file of every kind that can be decoded
pub(in crate::image) fn samples() -> Vec<(&'static str, Vec<u8>)> {
    let mut samples = png::samples();
    samples.extend(jpeg::samples());
    samples.extend(bmp::samples());
    #[cfg(feature = "gif")]
    samples.extend(gif::samples());
    #[cfg(feature = "tiff")]
    samples.extend(tiff::samples());
    samples
}
