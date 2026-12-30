//! The 14 standard fonts (ISO 32000-1 §9.6.2.2)
//!
//! A PDF may use these fonts without embedding them and without `/Widths`.
//! The widths are those of the Adobe Font Metrics files, which `fop-types` holds
//! for the characters that FOP can write. Only the glyphs that are missing there
//! are listed here, from the same files; `font_metrics/standard14.rs` in `fop-types`
//! names them with their hash and their terms.
//!
//! In December 2026 a program compared all values of both tables with these files,
//! and the widths also with the AFM files of the URW base 35 fonts. None differed.

use fop_types::font_metrics::StandardFont;

/// Design of a standard font
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Family {
    Helvetica,
    Times,
    Courier,
    Symbol,
    ZapfDingbats,
}

/// One of the 14 standard fonts
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Standard14 {
    pub family: Family,
    pub bold: bool,
    pub italic: bool,
}

impl Standard14 {
    /// Look up a `/BaseFont` name. The names under which Windows applications
    /// write Arial, Times New Roman and Courier New are accepted as well.
    pub(crate) fn from_name(base_font: &str) -> Option<Self> {
        // A subset has a prefix of six letters and a plus sign (§9.6.4).
        let name = match base_font.split_once('+') {
            Some((prefix, name)) if prefix.len() == 6 => name,
            _ => base_font,
        };
        let (stem, style) = name.split_once(['-', ',']).unwrap_or((name, ""));
        let family = match stem {
            "Helvetica" | "Arial" | "ArialMT" => Family::Helvetica,
            "Times" | "TimesNewRoman" | "TimesNewRomanPS" | "TimesNewRomanPSMT" => Family::Times,
            "Courier" | "CourierNew" | "CourierNewPS" | "CourierNewPSMT" => Family::Courier,
            "Symbol" => Family::Symbol,
            "ZapfDingbats" => Family::ZapfDingbats,
            _ => return None,
        };
        let (bold, italic) = match style.strip_suffix("MT").unwrap_or(style) {
            "" | "Roman" | "Regular" => (false, false),
            "Bold" => (true, false),
            "Italic" | "Oblique" => (false, true),
            "BoldItalic" | "BoldOblique" => (true, true),
            _ => return None,
        };
        Some(Self {
            family,
            bold,
            italic,
        })
    }

    /// Whether the font's built-in encoding is not a Latin one
    pub(crate) fn is_symbolic(&self) -> bool {
        matches!(self.family, Family::Symbol | Family::ZapfDingbats)
    }

    fn font(&self) -> StandardFont {
        use StandardFont::*;
        match (self.family, self.bold, self.italic) {
            (Family::Helvetica, false, false) => Helvetica,
            (Family::Helvetica, true, false) => HelveticaBold,
            (Family::Helvetica, false, true) => HelveticaOblique,
            (Family::Helvetica, true, true) => HelveticaBoldOblique,
            (Family::Times, false, false) => TimesRoman,
            (Family::Times, true, false) => TimesBold,
            (Family::Times, false, true) => TimesItalic,
            (Family::Times, true, true) => TimesBoldItalic,
            (Family::Courier, false, false) => Courier,
            (Family::Courier, true, false) => CourierBold,
            (Family::Courier, false, true) => CourierOblique,
            (Family::Courier, true, true) => CourierBoldOblique,
            (Family::Symbol, ..) => Symbol,
            (Family::ZapfDingbats, ..) => ZapfDingbats,
        }
    }

    /// The character with this code in the built-in encoding of a symbolic font
    pub(crate) fn character(&self, code: u8) -> Option<char> {
        self.font().symbolic_character(code)
    }

    /// A character that every font has which can stand in for this symbolic one
    pub(crate) fn known_character(&self) -> Option<char> {
        match self.family {
            Family::Symbol => Some('α'),
            Family::ZapfDingbats => Some('✓'),
            _ => None,
        }
    }

    /// Advance width in thousandths of the font size. `code` is a character
    /// code in WinAnsiEncoding, or in the built-in encoding of a symbolic font.
    pub(crate) fn width(&self, code: u8) -> Option<u16> {
        /// Code of the bullet in WinAnsiEncoding
        const BULLET: usize = 0o225;
        let widths = self.font().widths();
        match widths[usize::from(code)] {
            0 => match self.family {
                Family::Symbol => find(&SYMBOL_WITHOUT_CHARACTER, code),
                Family::ZapfDingbats => find(&ZAPF_DINGBATS_WITHOUT_CHARACTER, code),
                // Unused codes from 41 (octal) on show the bullet (Annex D.2).
                _ => (code > 0o40).then_some(widths[BULLET]),
            },
            width => Some(width),
        }
    }

    /// Advance width of a character of StandardEncoding or MacRomanEncoding
    /// that WinAnsiEncoding lacks. `fop-types` lists the codes of
    /// WinAnsiEncoding only.
    pub(crate) fn width_beyond_win_ansi(&self, character: char) -> Option<u16> {
        let (helvetica, times) = match (self.family, self.bold, self.italic) {
            (Family::Symbol | Family::ZapfDingbats, ..) => return None,
            (Family::Courier, ..) => {
                return matches!(
                    character,
                    '\u{2044}'
                        | '\u{FB01}'
                        | '\u{FB02}'
                        | '\u{141}'
                        | '\u{142}'
                        | '\u{131}'
                        | '\u{2C7}'
                        | '\u{2D8}'..='\u{2DB}' | '\u{2DD}'
                )
                .then_some(600)
            }
            (Family::Helvetica, bold, _) => (Some(bold), None),
            (Family::Times, bold, italic) => (None, Some((bold, italic))),
        };
        let width = match (character, helvetica, times) {
            ('\u{2044}', ..) => 167,
            ('\u{2C7}' | '\u{2D8}'..='\u{2DB}' | '\u{2DD}', ..) => 333,
            ('\u{131}', ..) => 278,
            ('\u{FB01}' | '\u{FB02}', Some(bold), _) => [500, 611][usize::from(bold)],
            ('\u{FB01}' | '\u{FB02}', _, Some((false, true))) => 500,
            ('\u{FB01}' | '\u{FB02}', ..) => 556,
            ('\u{141}', Some(bold), _) => [556, 611][usize::from(bold)],
            ('\u{141}', _, Some((true, false))) => 667,
            ('\u{141}', _, Some((false, true))) => 556,
            ('\u{141}', ..) => 611,
            ('\u{142}', Some(false), _) => 222,
            ('\u{142}', ..) => 278,
            _ => return None,
        };
        Some(width)
    }
}

/// Codes from the first to the last of each entry, and their width
type WidthRanges = [(u8, u8, u16)];

fn find(ranges: &WidthRanges, code: u8) -> Option<u16> {
    ranges
        .iter()
        .find(|(first, last, _)| (*first..=*last).contains(&code))
        .map(|&(.., width)| width)
}

/// Glyphs of Symbol for which Unicode has no character, so that `fop-types`
/// does not list them: parts of large brackets, serif and sans-serif variants
static SYMBOL_WITHOUT_CHARACTER: [(u8, u8, u16); 12] = [
    (96, 96, 500),    // radicalex
    (189, 189, 603),  // arrowvertex
    (190, 190, 1000), // arrowhorizex
    (210, 211, 790),  // registerserif, copyrightserif
    (212, 212, 890),  // trademarkserif
    (226, 227, 790),  // registersans, copyrightsans
    (228, 228, 786),  // trademarksans
    (230, 235, 384),  // parenlefttp to bracketleftbt
    (236, 239, 494),  // bracelefttp, braceleftmid, braceleftbt, braceex
    (244, 244, 686),  // integralex
    (246, 251, 384),  // parenrighttp to bracketrightbt
    (252, 254, 494),  // bracerighttp, bracerightmid, bracerightbt
];

/// Ornamental brackets of ZapfDingbats, which `fop-types` does not list
static ZAPF_DINGBATS_WITHOUT_CHARACTER: [(u8, u8, u16); 7] = [
    (128, 129, 390), // a89, a90
    (130, 131, 317), // a93, a94
    (132, 133, 276), // a91, a92
    (134, 135, 509), // a205, a85
    (136, 137, 410), // a206, a86
    (138, 139, 234), // a87, a88
    (140, 141, 334), // a95, a96
];

#[cfg(test)]
mod tests {
    use super::*;

    fn width_of(name: &str, text: &[u8]) -> u32 {
        let font = Standard14::from_name(name).expect("test: standard font");
        text.iter()
            .map(|&code| u32::from(font.width(code).expect("test: width")))
            .sum()
    }

    /// Widths from the Adobe Font Metrics files.
    #[test]
    fn test_widths_match_adobe_metrics() {
        // H 722, e 556, l 222, l 222, o 556
        assert_eq!(width_of("Helvetica", b"Hello"), 2278);
        // H 722, e 556, l 278, l 278, o 611
        assert_eq!(width_of("Helvetica-Bold", b"Hello"), 2445);
        // H 722, e 444, l 278, l 278, o 500
        assert_eq!(width_of("Times-Roman", b"Hello"), 2222);
        assert_eq!(width_of("Courier-BoldOblique", b"Hello"), 3000);
        // Euro, eacute and emdash in WinAnsiEncoding
        assert_eq!(width_of("Helvetica", b"\x80\xE9\x97"), 556 + 556 + 1000);
        // alpha, and the first dingbat (a1)
        assert_eq!(width_of("Symbol", b"a"), 631);
        assert_eq!(width_of("ZapfDingbats", b"!"), 974);
    }

    /// Every glyph with a code in Symbol.afm and ZapfDingbats.afm: how many
    /// there are, the sum of their widths, and the sum of code times width. The
    /// numbers were calculated from the files of Adobe.
    #[test]
    fn test_symbolic_fonts_are_complete() {
        for (name, expected) in [
            ("Symbol", (189, 110_936, 16_177_927)),
            ("ZapfDingbats", (202, 150_697, 21_755_713)),
        ] {
            let font = Standard14::from_name(name).expect("test: standard font");
            let widths: Vec<(u32, u32)> = (0..=255u8)
                .filter_map(|code| Some((code.into(), font.width(code)?.into())))
                .collect();
            let sum = widths.iter().map(|(_, width)| width).sum::<u32>();
            let weighted = widths.iter().map(|(code, width)| code * width).sum();
            assert_eq!((widths.len(), sum, weighted), expected, "{name}");
        }
        // The apple is in Symbol.afm, but it has no code. 790 was given for 128.
        let symbol = Standard14::from_name("Symbol").expect("test: Symbol");
        assert_eq!(symbol.width(128), None);
    }

    /// The same sums for WinAnsiEncoding, calculated from the glyph widths of the
    /// metric-compatible URW fonts. All codes from 32 on have a width.
    #[test]
    fn test_latin_fonts_are_complete() {
        for (name, expected) in [
            ("Helvetica", (120_823, 17_589_399)),
            ("Helvetica-Bold", (125_109, 18_191_999)),
            ("Helvetica-Oblique", (120_823, 17_589_399)),
            ("Helvetica-BoldOblique", (125_109, 18_191_999)),
            ("Times-Roman", (115_160, 16_604_792)),
            ("Times-Bold", (119_951, 17_275_691)),
            ("Times-Italic", (114_393, 16_501_424)),
            ("Times-BoldItalic", (116_587, 16_820_302)),
            ("Courier-Bold", (224 * 600, 19_286_400)),
        ] {
            let font = Standard14::from_name(name).expect("test: standard font");
            let width = |code: u8| u32::from(font.width(code).expect("test: width"));
            let sum = (32..=255).map(width).sum::<u32>();
            let weighted = (32..=255).map(|code| u32::from(code) * width(code)).sum();
            assert_eq!((sum, weighted), expected, "{name}");
        }
    }

    /// What `fop-types` has is not repeated here.
    #[test]
    fn test_there_is_one_source_for_each_width() {
        for (font, ranges) in [
            (StandardFont::Symbol, &SYMBOL_WITHOUT_CHARACTER[..]),
            (StandardFont::ZapfDingbats, &ZAPF_DINGBATS_WITHOUT_CHARACTER),
        ] {
            let widths = font.widths();
            for code in ranges.iter().flat_map(|&(first, last, _)| first..=last) {
                assert_eq!(widths[usize::from(code)], 0, "{font:?} {code}");
            }
        }
    }

    /// ISO 32000-1, Annex D.2: all unused codes greater than 40 (octal) map to
    /// the bullet, which is 350 wide in Helvetica and Times.
    #[test]
    fn test_unused_codes_show_the_bullet() {
        for (name, bullet) in [
            ("Helvetica-Bold", 350),
            ("Times-Italic", 350),
            ("Courier", 600),
        ] {
            let font = Standard14::from_name(name).expect("test: standard font");
            for code in [0o177, 0x81, 0x8D, 0x8F, 0x90, 0x9D] {
                assert_eq!(font.width(code), Some(bullet), "{name} {code:#X}");
            }
            assert_eq!([0, 0o37].map(|code| font.width(code)), [None; 2]);
        }
    }

    #[test]
    fn test_names() {
        let bold_italic = Standard14 {
            family: Family::Times,
            bold: true,
            italic: true,
        };
        for name in [
            "Times-BoldItalic",
            "TimesNewRoman,BoldItalic",
            "TimesNewRomanPS-BoldItalicMT",
            "ABCDEF+Times-BoldItalic",
        ] {
            assert_eq!(Standard14::from_name(name), Some(bold_italic), "{name}");
        }
        for name in [
            "",
            "DejaVuSans",
            "Helvetica-Narrow",
            "Arial-Black",
            "ArialNarrow",
        ] {
            assert_eq!(Standard14::from_name(name), None, "{name}");
        }
    }
}
