//! WOFF and WOFF2 through `oxifont-webfont`
//!
//! A small compressed file can become very large. The decoder has no limit that a
//! caller can set, so this module only lets files through whose result is bounded.

use super::sfnt::malformed;
use std::io::Result;

/// The most that one byte of a DEFLATE stream can become (zlib's `deflate.c`)
const MAX_DEFLATE_RATIO: u64 = 1032;
/// Largest result when the job sets no limit
const MAX_DECODED: u64 = 256 << 20;

/// The TrueType or OpenType font in `bytes`, or `None` if they are neither WOFF
/// nor WOFF2.
///
/// A WOFF file is refused if the compressed tables *could* exceed the limit,
/// which with 256 MiB happens above 254 KB of them. WOFF2 is not affected: its
/// decoder never produces more than 256 MiB.
pub(super) fn decode(bytes: &[u8], maximum: Option<u64>) -> Option<Result<Vec<u8>>> {
    let maximum = maximum.map_or(MAX_DECODED, |maximum| maximum.min(MAX_DECODED));
    let result = match bytes.get(..4)? {
        b"wOFF" => decode_1(bytes, maximum),
        b"wOF2" => decode_2(bytes, maximum),
        _ => return None,
    };
    Some(result.and_then(|font| {
        if font.len() as u64 > maximum {
            return Err(too_large(maximum));
        }
        Ok(font)
    }))
}

fn too_large(maximum: u64) -> std::io::Error {
    malformed(&format!(
        "the decompressed font can be larger than the limit of {maximum} bytes"
    ))
}

fn number(bytes: &[u8], offset: usize) -> u32 {
    match bytes.get(offset..offset + 4) {
        Some(&[a, b, c, d]) => u32::from_be_bytes([a, b, c, d]),
        _ => 0,
    }
}

/// A copy without the block of metadata, which would be decompressed as well.
fn without_metadata(bytes: &[u8], fields: std::ops::Range<usize>) -> Result<Vec<u8>> {
    let mut bytes = bytes.to_vec();
    bytes
        .get_mut(fields)
        .ok_or_else(|| malformed("the header is incomplete"))?
        .fill(0);
    Ok(bytes)
}

fn decode_1(bytes: &[u8], maximum: u64) -> Result<Vec<u8>> {
    let bytes = without_metadata(bytes, 24..44)?;
    let tables = (number(&bytes, 12) >> 16) as usize;
    let largest: u64 = (0..tables)
        .map(|i| {
            let entry = 44 + i * 20;
            let (compressed, original) = (number(&bytes, entry + 8), number(&bytes, entry + 12));
            if compressed < original {
                u64::from(compressed) * MAX_DEFLATE_RATIO
            } else {
                u64::from(compressed)
            }
        })
        .sum();
    if largest > maximum {
        return Err(too_large(maximum));
    }
    oxifont_webfont::decode_woff1(&bytes).map_err(|error| malformed(&error.to_string()))
}

fn decode_2(bytes: &[u8], maximum: u64) -> Result<Vec<u8>> {
    let bytes = without_metadata(bytes, 28..48)?;
    if bytes.get(4..8) == Some(b"ttcf") {
        // One table can be in any number of fonts, each of which gets a copy.
        return Err(malformed("collections in WOFF2 are not supported"));
    }
    if u64::from(number(&bytes, 16)) > maximum {
        return Err(too_large(maximum));
    }
    oxifont_webfont::decode_woff2(&bytes).map_err(|error| malformed(&error.to_string()))
}
