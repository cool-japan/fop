//! Stream filters (ISO 32000-1 §7.4)
//!
//! A filter that is not implemented is an error: handing out the still encoded
//! bytes would make the consumer interpret garbage.

use crate::error::{PdfRenderError, Result};
use oxiarc_deflate::ZlibStreamDecoder;
use std::io::Read;

/// Predictor settings from `/DecodeParms` (ISO 32000-1 §7.4.4.4, Table 8)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Predictor {
    pub predictor: i64,
    pub colors: i64,
    pub bits_per_component: i64,
    pub columns: i64,
}

impl Default for Predictor {
    fn default() -> Self {
        Self {
            predictor: 1,
            colors: 1,
            bits_per_component: 8,
            columns: 1,
        }
    }
}

/// One entry of a stream's filter pipeline
#[derive(Debug, Clone)]
pub(crate) struct FilterSpec {
    pub name: String,
    pub predictor: Predictor,
}

/// An image format that is left for the image decoder
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageCodec {
    /// `DCTDecode`: the data is a JPEG file
    Jpeg,
}

/// Output of a filter pipeline
#[derive(Debug)]
pub(crate) struct Decoded {
    pub data: Vec<u8>,
    /// Set when the pipeline ends with an image format
    pub codec: Option<ImageCodec>,
}

/// Run the filter pipeline; no stage may produce more than `limit` bytes.
///
/// The bytes that the stages read and write are added to `work`, also if one of
/// them fails: the result says little about the effort.
pub(crate) fn decode(
    specs: &[FilterSpec],
    raw: &[u8],
    limit: usize,
    work: &mut usize,
) -> Result<Decoded> {
    *work = work.saturating_add(raw.len());
    let mut data: Option<Vec<u8>> = None;
    for (i, spec) in specs.iter().enumerate() {
        let input = data.as_deref().unwrap_or(raw);
        let output = match spec.name.as_str() {
            "FlateDecode" | "Fl" => {
                let inflated = inflate(input, limit, work)?;
                apply_predictor(inflated, &spec.predictor, limit)?
            }
            "ASCIIHexDecode" | "AHx" => ascii_hex(input)?,
            "ASCII85Decode" | "A85" => ascii_85(input, limit)?,
            "RunLengthDecode" | "RL" => run_length(input, limit)?,
            "DCTDecode" | "DCT" => {
                if i + 1 != specs.len() {
                    return Err(PdfRenderError::Unsupported(
                        "DCTDecode followed by another filter".to_string(),
                    ));
                }
                return Ok(Decoded {
                    data: data.unwrap_or_else(|| raw.to_vec()),
                    codec: Some(ImageCodec::Jpeg),
                });
            }
            other => {
                return Err(PdfRenderError::Unsupported(format!(
                    "stream filter {}",
                    crate::diagnostics::printable(other)
                )))
            }
        };
        *work = work.saturating_add(output.len());
        data = Some(output);
    }
    let data = data.unwrap_or_else(|| raw.to_vec());
    if data.len() > limit {
        return Err(too_large(limit));
    }
    Ok(Decoded { data, codec: None })
}

fn too_large(limit: usize) -> PdfRenderError {
    PdfRenderError::LimitExceeded(format!("decoded stream is larger than {limit} bytes"))
}

fn inflate(data: &[u8], limit: usize, work: &mut usize) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    // One byte more than allowed tells "exactly at the limit" from "over it".
    let mut decoder = ZlibStreamDecoder::new(data)
        .with_max_output(limit.saturating_add(1))
        .take(limit as u64 + 1);
    let result = decoder.read_to_end(&mut out);
    *work = work.saturating_add(out.len());
    match result {
        _ if out.len() > limit => Err(too_large(limit)),
        Ok(_) => Ok(out),
        Err(e) => Err(PdfRenderError::Decompress(e.to_string())),
    }
}

/// Whitespace of ISO 32000-1 §7.2.2, Table 1 (includes NUL)
pub(crate) fn is_pdf_whitespace(byte: u8) -> bool {
    matches!(byte, 0 | b'\t' | b'\n' | 0x0C | b'\r' | b' ')
}

fn ascii_hex(data: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(data.len() / 2);
    let mut high: Option<u8> = None;
    for &byte in data {
        if is_pdf_whitespace(byte) {
            continue;
        }
        if byte == b'>' {
            break;
        }
        let digit = match byte {
            b'0'..=b'9' => byte - b'0',
            b'a'..=b'f' => byte - b'a' + 10,
            b'A'..=b'F' => byte - b'A' + 10,
            _ => {
                return Err(PdfRenderError::Decompress(format!(
                    "ASCIIHexDecode: invalid byte 0x{byte:02X}"
                )))
            }
        };
        match high.take() {
            None => high = Some(digit << 4),
            Some(h) => out.push(h | digit),
        }
    }
    // A missing last digit counts as 0 (§7.4.2).
    out.extend(high);
    Ok(out)
}

fn ascii_85(data: &[u8], limit: usize) -> Result<Vec<u8>> {
    let invalid = |what: &str| PdfRenderError::Decompress(format!("ASCII85Decode: {what}"));
    let mut out = Vec::new();
    let mut group = [0u8; 5];
    let mut filled = 0;
    for &byte in data {
        if out.len() > limit {
            return Err(too_large(limit));
        }
        match byte {
            _ if is_pdf_whitespace(byte) => {}
            b'~' => break,
            b'z' if filled == 0 => out.extend_from_slice(&[0; 4]),
            b'!'..=b'u' => {
                group[filled] = byte - b'!';
                filled += 1;
                if filled == 5 {
                    let word = ascii_85_word(&group).ok_or_else(|| invalid("group overflow"))?;
                    out.extend_from_slice(&word);
                    filled = 0;
                }
            }
            _ => return Err(invalid("invalid byte")),
        }
    }
    match filled {
        0 => {}
        1 => return Err(invalid("incomplete final group")),
        n => {
            // Pad with 'u' (84) and keep n-1 bytes (§7.4.3).
            group[n..].fill(84);
            let word = ascii_85_word(&group).ok_or_else(|| invalid("group overflow"))?;
            out.extend_from_slice(&word[..n - 1]);
        }
    }
    if out.len() > limit {
        return Err(too_large(limit));
    }
    Ok(out)
}

fn ascii_85_word(group: &[u8; 5]) -> Option<[u8; 4]> {
    let value = group
        .iter()
        .fold(0u64, |acc, &digit| acc * 85 + u64::from(digit));
    u32::try_from(value).ok().map(u32::to_be_bytes)
}

fn run_length(data: &[u8], limit: usize) -> Result<Vec<u8>> {
    let truncated = || PdfRenderError::Decompress("RunLengthDecode: truncated run".to_string());
    let mut out = Vec::new();
    let mut rest = data;
    while let Some((&length, tail)) = rest.split_first() {
        match length {
            128 => break,
            0..=127 => {
                let count = usize::from(length) + 1;
                out.extend_from_slice(tail.get(..count).ok_or_else(truncated)?);
                rest = &tail[count..];
            }
            _ => {
                let (&byte, after) = tail.split_first().ok_or_else(truncated)?;
                out.resize(out.len() + 257 - usize::from(length), byte);
                rest = after;
            }
        }
        if out.len() > limit {
            return Err(too_large(limit));
        }
    }
    Ok(out)
}

/// Undo the prediction applied before compression.
fn apply_predictor(mut data: Vec<u8>, settings: &Predictor, limit: usize) -> Result<Vec<u8>> {
    if settings.predictor == 1 {
        return Ok(data);
    }
    let invalid =
        || PdfRenderError::Decompress(format!("invalid predictor parameters {settings:?}"));
    let colors = usize::try_from(settings.colors).map_err(|_| invalid())?;
    let bits = usize::try_from(settings.bits_per_component).map_err(|_| invalid())?;
    let columns = usize::try_from(settings.columns).map_err(|_| invalid())?;
    if colors == 0 || colors > 32 || columns == 0 || !matches!(bits, 1 | 2 | 4 | 8 | 16) {
        return Err(invalid());
    }
    let row_bytes = columns
        .checked_mul(colors * bits)
        .map(|b| b.div_ceil(8))
        .filter(|&b| b <= limit)
        .ok_or_else(invalid)?;
    let pixel_bytes = (colors * bits).div_ceil(8);

    match settings.predictor {
        2 => {
            match bits {
                8 => {
                    for row in data.chunks_mut(row_bytes) {
                        for i in colors..row.len() {
                            row[i] = row[i].wrapping_add(row[i - colors]);
                        }
                    }
                }
                16 => {
                    for row in data.chunks_mut(row_bytes) {
                        for i in (colors..row.len() / 2).map(|sample| sample * 2) {
                            let left = i - 2 * colors;
                            let value = u16::from_be_bytes([row[i], row[i + 1]])
                                .wrapping_add(u16::from_be_bytes([row[left], row[left + 1]]));
                            row[i..i + 2].copy_from_slice(&value.to_be_bytes());
                        }
                    }
                }
                _ => {
                    return Err(PdfRenderError::Unsupported(format!(
                        "TIFF predictor with {bits} bits per component"
                    )))
                }
            }
            Ok(data)
        }
        10..=15 => png_unfilter(&data, row_bytes, pixel_bytes),
        other => Err(PdfRenderError::Unsupported(format!("predictor {other}"))),
    }
}

/// Undo the PNG row filters. Each row starts with a byte naming its filter, so
/// the value of `/Predictor` (10 to 15) does not matter for decoding.
fn png_unfilter(data: &[u8], row_bytes: usize, pixel_bytes: usize) -> Result<Vec<u8>> {
    let mut out: Vec<u8> = Vec::with_capacity(data.len());
    let mut previous_start: Option<usize> = None;
    for row in data.chunks(row_bytes + 1) {
        let Some((&filter, encoded)) = row.split_first() else {
            break;
        };
        if filter > 4 {
            return Err(PdfRenderError::Decompress(format!(
                "invalid PNG row filter {filter}"
            )));
        }
        let start = out.len();
        for (i, &byte) in encoded.iter().enumerate() {
            let left = i
                .checked_sub(pixel_bytes)
                .map_or(0, |offset| out[start + offset]);
            let up = previous_start.map_or(0, |p| out[p + i]);
            let up_left = match (previous_start, i.checked_sub(pixel_bytes)) {
                (Some(p), Some(offset)) => out[p + offset],
                _ => 0,
            };
            let prediction = match filter {
                1 => left,
                2 => up,
                3 => ((u16::from(left) + u16::from(up)) / 2) as u8,
                4 => paeth(left, up, up_left),
                _ => 0,
            };
            out.push(byte.wrapping_add(prediction));
        }
        previous_start = Some(start);
    }
    Ok(out)
}

fn paeth(left: u8, up: u8, up_left: u8) -> u8 {
    let (a, b, c) = (i16::from(left), i16::from(up), i16::from(up_left));
    let estimate = a + b - c;
    let (da, db, dc) = (
        (estimate - a).abs(),
        (estimate - b).abs(),
        (estimate - c).abs(),
    );
    if da <= db && da <= dc {
        left
    } else if db <= dc {
        up
    } else {
        up_left
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMIT: usize = 1 << 20;

    fn run(name: &str, data: &[u8]) -> Result<Vec<u8>> {
        run_with(name, Predictor::default(), data, LIMIT)
    }

    fn run_with(name: &str, predictor: Predictor, data: &[u8], limit: usize) -> Result<Vec<u8>> {
        let spec = FilterSpec {
            name: name.to_string(),
            predictor,
        };
        decode(&[spec], data, limit, &mut 0).map(|d| d.data)
    }

    fn flate(data: &[u8]) -> Vec<u8> {
        oxiarc_deflate::zlib_compress(data, 6).expect("test: compress")
    }

    #[test]
    fn test_ascii_hex_ignores_whitespace_and_pads_odd_digit() {
        assert_eq!(run("AHx", b"48 65\n6C6c 7>zz").expect("hex"), b"Hell\x70");
    }

    /// The bytes used to be sliced as UTF-8 text, which panicked.
    #[test]
    fn test_ascii_hex_with_non_ascii_byte_is_error() {
        for data in ["1é1>".as_bytes(), "3131 é1 >".as_bytes(), b"0g>"] {
            assert!(matches!(
                run("ASCIIHexDecode", data),
                Err(PdfRenderError::Decompress(_))
            ));
        }
    }

    #[test]
    fn test_ascii_85() {
        assert_eq!(
            run("ASCII85Decode", b"87cUR D]i,\"Ebo80~>").expect("a85"),
            b"Hello World!"
        );
        assert_eq!(run("A85", b"z87~>").expect("a85"), b"\0\0\0\0H");
        assert!(run("A85", b"!~>").is_err(), "single final digit");
        assert!(run("A85", b"uuuuu~>").is_err(), "value above 2^32-1");
        assert!(run("A85", b"\xFF~>").is_err(), "byte outside the alphabet");
    }

    #[test]
    fn test_run_length() {
        assert_eq!(
            run("RunLengthDecode", b"\x02abc\xFEx\x80rest").expect("rl"),
            b"abcxxx"
        );
        assert!(run("RL", b"\x05ab").is_err());
        assert!(matches!(
            run_with("RL", Predictor::default(), &[129, 0, 129, 0], 200),
            Err(PdfRenderError::LimitExceeded(_))
        ));
    }

    /// Unknown filters used to hand out the encoded bytes.
    #[test]
    fn test_unknown_filters_are_errors() {
        for name in [
            "LZWDecode",
            "JBIG2Decode",
            "JPXDecode",
            "CCITTFaxDecode",
            "Crypt",
            "X",
        ] {
            match run(name, b"data") {
                Err(PdfRenderError::Unsupported(message)) => assert!(message.contains(name)),
                other => panic!("{name}: {other:?}"),
            }
        }
    }

    #[test]
    fn test_flate_output_is_limited() {
        let data = flate(&vec![0u8; 100_000]);
        let decode = |limit| run_with("FlateDecode", Predictor::default(), &data, limit);
        assert_eq!(decode(100_000).expect("at the limit").len(), 100_000);
        assert!(matches!(
            decode(99_999),
            Err(PdfRenderError::LimitExceeded(_))
        ));
    }

    /// These filters shrink the data, but the limit applies all the same.
    #[test]
    fn test_unfiltered_and_hexadecimal_data_is_limited() {
        for specs in [vec![], vec!["AHx"]] {
            let specs: Vec<FilterSpec> = specs
                .into_iter()
                .map(|name| FilterSpec {
                    name: name.to_string(),
                    predictor: Predictor::default(),
                })
                .collect();
            let mut work = 0;
            assert!(matches!(
                decode(&specs, &[b'1'; 64], 31, &mut work),
                Err(PdfRenderError::LimitExceeded(_))
            ));
            assert!(work >= 64, "{work}");
        }
    }

    /// What was decoded before a failure counts.
    #[test]
    fn test_effort_of_failures_is_counted() {
        let mut data = flate(&vec![0u8; 100_000]);
        let end = data.len() - 1;
        data[end] ^= 1; // checksum
        let spec = FilterSpec {
            name: "Fl".to_string(),
            predictor: Predictor::default(),
        };
        let mut work = 0;
        assert!(decode(&[spec], &data, LIMIT, &mut work).is_err());
        assert!(work >= 50_000, "{work}");
    }

    #[test]
    fn test_corrupt_flate_is_error() {
        assert!(matches!(
            run("FlateDecode", b"not zlib at all"),
            Err(PdfRenderError::Decompress(_))
        ));
    }

    #[test]
    fn test_png_predictor_all_row_filters() {
        // Three columns of one byte; every row decodes to its expected value.
        let encoded = [
            0, 10, 20, 30, // None
            1, 5, 1, 1, // Sub:     5 6 7
            2, 1, 1, 1, // Up:      6 7 8
            3, 1, 1, 1, // Average: 4 6 8
            4, 1, 1, 1, // Paeth:   5 7 9
        ];
        let settings = Predictor {
            predictor: 12,
            columns: 3,
            ..Predictor::default()
        };
        assert_eq!(
            run_with("FlateDecode", settings, &flate(&encoded), LIMIT).expect("png"),
            [10, 20, 30, 5, 6, 7, 6, 7, 8, 4, 6, 8, 5, 7, 9]
        );
    }

    #[test]
    fn test_png_predictor_rejects_unknown_row_filter() {
        let settings = Predictor {
            predictor: 15,
            columns: 1,
            ..Predictor::default()
        };
        assert!(run_with("Fl", settings, &flate(&[9, 1]), LIMIT).is_err());
    }

    #[test]
    fn test_tiff_predictor() {
        let rgb = Predictor {
            predictor: 2,
            colors: 3,
            columns: 2,
            ..Predictor::default()
        };
        assert_eq!(
            run_with(
                "Fl",
                rgb,
                &flate(&[1, 2, 3, 1, 1, 1, 9, 9, 9, 0, 0, 1]),
                LIMIT
            )
            .expect("8 bit"),
            [1, 2, 3, 2, 3, 4, 9, 9, 9, 9, 9, 10]
        );
        let gray16 = Predictor {
            predictor: 2,
            bits_per_component: 16,
            columns: 2,
            ..Predictor::default()
        };
        assert_eq!(
            run_with("Fl", gray16, &flate(&[0, 255, 0, 1]), LIMIT).expect("16 bit"),
            [0, 255, 1, 0]
        );
    }

    #[test]
    fn test_hostile_predictor_parameters_are_errors() {
        for (colors, bits_per_component, columns) in [
            (1, 8, i64::MAX),
            (1, 8, -1),
            (1, 8, 0),
            (0, 8, 1),
            (i64::MAX, 8, 1),
            (1, 7, 1),
        ] {
            let settings = Predictor {
                predictor: 12,
                colors,
                bits_per_component,
                columns,
            };
            assert!(
                run_with("Fl", settings, &flate(&[0, 1]), LIMIT).is_err(),
                "{settings:?}"
            );
        }
    }

    #[test]
    fn test_dct_is_left_to_the_image_decoder() {
        let specs = ["ASCIIHexDecode", "DCTDecode"].map(|name| FilterSpec {
            name: name.to_string(),
            predictor: Predictor::default(),
        });
        let decoded = decode(&specs, b"FFD8>", LIMIT, &mut 0).expect("chain");
        assert_eq!(decoded.codec, Some(ImageCodec::Jpeg));
        assert_eq!(decoded.data, [0xFF, 0xD8]);
        let [hex, dct] = specs;
        assert!(decode(&[dct, hex], b"FFD8>", LIMIT, &mut 0).is_err());
    }
}
