//! Predefined Latin encodings (ISO 32000-1 Annex D.2)
//!
//! WinAnsiEncoding is in [`super::WIN_ANSI_TABLE`].

/// Characters of the codes 0x80 to 0xFF; 0 marks an unused code.
static STANDARD_HIGH: [u16; 128] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0x00A1, 0x00A2, 0x00A3, 0x2044, 0x00A5, 0x0192, 0x00A7, 0x00A4, 0x0027, 0x201C, 0x00AB,
    0x2039, 0x203A, 0xFB01, 0xFB02, 0, 0x2013, 0x2020, 0x2021, 0x00B7, 0, 0x00B6, 0x2022, 0x201A,
    0x201E, 0x201D, 0x00BB, 0x2026, 0x2030, 0, 0x00BF, 0, 0x0060, 0x00B4, 0x02C6, 0x02DC, 0x00AF,
    0x02D8, 0x02D9, 0x00A8, 0, 0x02DA, 0x00B8, 0, 0x02DD, 0x02DB, 0x02C7, 0x2014, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x00C6, 0, 0x00AA, 0, 0, 0, 0, 0x0141, 0x00D8, 0x0152, 0x00BA, 0,
    0, 0, 0, 0, 0x00E6, 0, 0, 0, 0x0131, 0, 0, 0x0142, 0x00F8, 0x0153, 0x00DF, 0, 0, 0, 0,
];

/// Characters of the codes 0x80 to 0xFF; 0 marks an unused code. This is the
/// encoding of the PDF specification: it lacks some mathematical characters of
/// the Mac OS character set.
static MAC_ROMAN_HIGH: [u16; 128] = [
    0x00C4, 0x00C5, 0x00C7, 0x00C9, 0x00D1, 0x00D6, 0x00DC, 0x00E1, 0x00E0, 0x00E2, 0x00E4, 0x00E3,
    0x00E5, 0x00E7, 0x00E9, 0x00E8, 0x00EA, 0x00EB, 0x00ED, 0x00EC, 0x00EE, 0x00EF, 0x00F1, 0x00F3,
    0x00F2, 0x00F4, 0x00F6, 0x00F5, 0x00FA, 0x00F9, 0x00FB, 0x00FC, 0x2020, 0x00B0, 0x00A2, 0x00A3,
    0x00A7, 0x2022, 0x00B6, 0x00DF, 0x00AE, 0x00A9, 0x2122, 0x00B4, 0x00A8, 0, 0x00C6, 0x00D8, 0,
    0x00B1, 0, 0, 0x00A5, 0x00B5, 0, 0, 0, 0, 0, 0x00AA, 0x00BA, 0, 0x00E6, 0x00F8, 0x00BF, 0x00A1,
    0x00AC, 0, 0x0192, 0, 0, 0x00AB, 0x00BB, 0x2026, 0x0020, 0x00C0, 0x00C3, 0x00D5, 0x0152,
    0x0153, 0x2013, 0x2014, 0x201C, 0x201D, 0x2018, 0x2019, 0x00F7, 0, 0x00FF, 0x0178, 0x2044,
    0x00A4, 0x2039, 0x203A, 0xFB01, 0xFB02, 0x2021, 0x00B7, 0x201A, 0x201E, 0x2030, 0x00C2, 0x00CA,
    0x00C1, 0x00CB, 0x00C8, 0x00CD, 0x00CE, 0x00CF, 0x00CC, 0x00D3, 0x00D4, 0, 0x00D2, 0x00DA,
    0x00DB, 0x00D9, 0x0131, 0x02C6, 0x02DC, 0x00AF, 0x02D8, 0x02D9, 0x02DA, 0x00B8, 0x02DD, 0x02DB,
    0x02C7,
];

fn lookup(high: &[u16; 128], code: u8) -> Option<char> {
    match code {
        0x20..=0x7E => Some(char::from(code)),
        0x80..=0xFF => match high[usize::from(code) - 0x80] {
            0 => None,
            value => char::from_u32(u32::from(value)),
        },
        _ => None,
    }
}

/// Character of a code in StandardEncoding
pub(super) fn standard(code: u8) -> Option<char> {
    match code {
        // These two differ from ASCII.
        0x27 => Some('\u{2019}'),
        0x60 => Some('\u{2018}'),
        _ => lookup(&STANDARD_HIGH, code),
    }
}

/// Character of a code in MacRomanEncoding
pub(super) fn mac_roman(code: u8) -> Option<char> {
    lookup(&MAC_ROMAN_HIGH, code)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Octal codes from the table in Annex D.2
    #[test]
    fn test_codes_match_annex_d() {
        for (standard_code, mac_code, character) in [
            (Some(0o101), Some(0o101), 'A'),
            (Some(0o341), Some(0o256), 'Æ'),
            (None, Some(0o216), 'é'),
            (Some(0o267), Some(0o245), '\u{2022}'),
            (Some(0o320), Some(0o321), '\u{2014}'),
            (Some(0o256), Some(0o336), '\u{FB01}'),
            (Some(0o373), Some(0o247), 'ß'),
            (Some(0o251), Some(0o47), '\''),
            (Some(0o47), Some(0o325), '\u{2019}'),
            (Some(0o301), Some(0o140), '`'),
            (Some(0o277), Some(0o300), '¿'),
        ] {
            for (code, decode) in [
                (standard_code, standard as fn(u8) -> Option<char>),
                (mac_code, mac_roman),
            ] {
                if let Some(code) = code {
                    assert_eq!(decode(code), Some(character), "{code:o}");
                }
            }
        }
        // StandardEncoding has 149 characters.
        assert_eq!((0..=255).filter_map(standard).count(), 149);
        for code in [0x0A, 0x7F, 0x80, 0xFF] {
            assert_eq!(standard(code), None);
        }
    }
}
