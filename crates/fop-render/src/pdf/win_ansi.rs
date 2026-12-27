//! WinAnsiEncoding (CP1252) support for the standard 14 fonts.
//!
//! The standard fonts are written with `/Encoding /WinAnsiEncoding`, so text
//! shown with them must be a string of CP1252 bytes rather than UTF-8.

use fop_types::font_metrics::{equivalent, is_invisible, win_ansi_code};

/// Byte shown in place of a character WinAnsiEncoding cannot represent.
const REPLACEMENT: u8 = b'?';

/// Encode `text` as WinAnsi bytes.
///
/// Characters outside the encoding become an equivalent space or hyphen where
/// one exists and `?` otherwise; the latter is reported once per call through
/// the `log` crate, since showing them requires an embedded font.
pub fn encode(text: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut missing: Vec<char> = Vec::new();
    for c in text.chars() {
        if is_invisible(c) {
            continue;
        }
        if let Some(byte) = win_ansi_code(c).or_else(|| win_ansi_code(equivalent(c)?)) {
            bytes.push(byte);
        } else {
            bytes.push(REPLACEMENT);
            if !missing.contains(&c) {
                missing.push(c);
            }
        }
    }
    if !missing.is_empty() {
        log::warn!(
            "standard PDF fonts cannot show {:?}; printed as '?' (embed a font that covers them)",
            missing.iter().collect::<String>()
        );
    }
    bytes
}

/// Encode `text` as the inside of a PDF literal string `(...)`.
///
/// The result is pure ASCII: delimiters are backslash-escaped and bytes outside
/// the printable ASCII range are written as octal escapes.
pub fn encode_literal(text: &str) -> String {
    let bytes = encode(text);
    let mut out = String::with_capacity(bytes.len());
    for byte in bytes {
        match byte {
            b'(' | b')' | b'\\' => {
                out.push('\\');
                out.push(char::from(byte));
            }
            b' '..=b'~' => out.push(char::from(byte)),
            _ => out.push_str(&format!("\\{:03o}", byte)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_latin_1_and_cp1252_extensions() {
        assert_eq!(encode("Übersicht"), b"\xDCbersicht");
        assert_eq!(encode("äöüßÄÖÜ"), b"\xE4\xF6\xFC\xDF\xC4\xD6\xDC");
        assert_eq!(encode("éàèçñ©"), b"\xE9\xE0\xE8\xE7\xF1\xA9");
        assert_eq!(encode("€–—“”•™"), b"\x80\x96\x97\x93\x94\x95\x99");
    }

    #[test]
    fn agrees_with_the_decoding_table_of_the_pdf_reader() {
        for (byte, &code) in fop_pdf_renderer::font::WIN_ANSI_TABLE.iter().enumerate() {
            if code != 0 {
                let c = char::from_u32(u32::from(code)).expect("test: scalar value");
                assert_eq!(win_ansi_code(c).map(usize::from), Some(byte), "{c:?}");
            }
        }
        for code in 0..=0xFFFF {
            if let Some(byte) = char::from_u32(code).and_then(win_ansi_code) {
                let decoded = fop_pdf_renderer::font::WIN_ANSI_TABLE[usize::from(byte)];
                assert_eq!(u32::from(decoded), code);
            }
        }
    }

    #[test]
    fn literal_is_ascii_and_escaped() {
        assert_eq!(encode_literal("Ü(1)\\"), "\\334\\(1\\)\\\\");
        assert_eq!(encode_literal("€5"), "\\2005");
    }

    #[test]
    fn characters_outside_the_encoding_fall_back() {
        assert_eq!(encode("a日😀b"), b"a??b");
        assert_eq!(encode("1\u{202F}000\u{2212}5\u{200B}"), b"1 000-5");
    }
}
