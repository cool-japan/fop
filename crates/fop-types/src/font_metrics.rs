//! The standard 14 PDF fonts: which one a text is set in, what it can show and
//! how wide it is.
//!
//! Layout and renderers must agree on the face, or lines run past the margin.
//! Layout chooses fonts with the crate `fop-fonts`, which finds the standard ones by
//! [`StandardFont::named`] and [`StandardFont::resolve`], and takes what is shown for
//! a character and how far it advances from [`StandardFont::glyph`].
//!
//! The numbers come from Adobe's AFM files; see the head of `standard14.rs` for
//! source and terms.

mod standard14;

/// One of the 14 fonts every PDF reader has to supply (ISO 32000-1, 9.6.2.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum StandardFont {
    /// Helvetica
    Helvetica,
    /// Helvetica-Bold
    HelveticaBold,
    /// Helvetica-Oblique
    HelveticaOblique,
    /// Helvetica-BoldOblique
    HelveticaBoldOblique,
    /// Times-Roman
    TimesRoman,
    /// Times-Bold
    TimesBold,
    /// Times-Italic
    TimesItalic,
    /// Times-BoldItalic
    TimesBoldItalic,
    /// Courier
    Courier,
    /// Courier-Bold
    CourierBold,
    /// Courier-Oblique
    CourierOblique,
    /// Courier-BoldOblique
    CourierBoldOblique,
    /// Symbol
    Symbol,
    /// ZapfDingbats
    ZapfDingbats,
}

/// What is painted for a character of a text in a standard font.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StandardGlyph {
    /// The glyph `code` of `font`, which need not be the font of the text.
    Painted {
        /// The font that has the glyph
        font: StandardFont,
        /// The code in WinAnsiEncoding, or in the built-in encoding of a
        /// symbolic font
        code: u8,
        /// Advance in thousandths of the font size
        width: u16,
    },
    /// The character is invisible and takes no space.
    Nothing,
    /// None of the standard fonts has the character.
    Missing {
        /// Advance of the mark that stands in for it
        width: u16,
    },
}

impl StandardGlyph {
    /// Advance in thousandths of the font size.
    pub fn width(self) -> u16 {
        match self {
            Self::Painted { width, .. } | Self::Missing { width } => width,
            Self::Nothing => 0,
        }
    }
}

/// Global metrics and glyphs of a font, in thousandths of the font size.
struct Face {
    name: &'static str,
    ascender: i16,
    descender: i16,
    cap_height: u16,
    x_height: u16,
    bbox: [i16; 4],
    italic_angle: f32,
    stem_v: u16,
    underline_position: i16,
    underline_thickness: u16,
    is_fixed_pitch: bool,
    glyphs: Glyphs,
}

enum Glyphs {
    /// Advance widths for the codes 32 to 255 of WinAnsiEncoding
    WinAnsi(&'static [u16; 224]),
    /// Character, code in the built-in encoding and advance width, by character
    Symbolic(&'static [(char, u8, u16)]),
}

/// The individual families that a `font-family` value lists, without quotes.
pub fn font_families(list: &str) -> impl Iterator<Item = &str> {
    let mut rest = list;
    std::iter::from_fn(move || {
        while !rest.is_empty() {
            let mut quote = None;
            let end = rest
                .char_indices()
                .find(|&(_, c)| {
                    match (quote, c) {
                        (None, ',') => return true,
                        (None, '"' | '\'') => quote = Some(c),
                        (Some(open), _) if open == c => quote = None,
                        _ => {}
                    }
                    false
                })
                .map_or(rest.len(), |(i, _)| i);
            let family = rest[..end]
                .trim()
                .trim_matches(|c| c == '"' || c == '\'')
                .trim();
            rest = rest.get(end + 1..).unwrap_or("");
            if !family.is_empty() {
                return Some(family);
            }
        }
        None
    })
}

/// Whether text of this weight is set in the bold face of a standard font.
pub fn is_bold(weight: u16) -> bool {
    weight >= 600
}

/// The four faces of a text family, or a font without variants.
#[derive(Clone, Copy)]
enum Family {
    Helvetica,
    Times,
    Courier,
    Symbol,
    ZapfDingbats,
}

impl Family {
    /// The family that `name` stands for: its own name, that of the font it is
    /// metrically compatible with, or a generic family (XSL-FO 1.1, 7.9.2).
    fn from_name(name: &str) -> Option<Self> {
        let key: String = name
            .chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect();
        Some(match key.as_str() {
            "helvetica" | "arial" | "sansserif" => Self::Helvetica,
            "times" | "timesroman" | "timesnewroman" | "serif" => Self::Times,
            "courier" | "couriernew" | "monospace" => Self::Courier,
            "symbol" => Self::Symbol,
            "zapfdingbats" | "itczapfdingbats" | "dingbats" => Self::ZapfDingbats,
            _ => return None,
        })
    }

    /// The most similar family for a font that is not available, by its name.
    fn guess(name: &str) -> Option<Self> {
        let name = name.to_lowercase();
        if name.contains("times") || (name.contains("serif") && !name.contains("sans")) {
            Some(Self::Times)
        } else if name.contains("courier") || name.contains("mono") {
            Some(Self::Courier)
        } else {
            None
        }
    }
}

impl StandardFont {
    /// All 14 fonts
    pub const ALL: [Self; 14] = [
        Self::Helvetica,
        Self::HelveticaBold,
        Self::HelveticaOblique,
        Self::HelveticaBoldOblique,
        Self::TimesRoman,
        Self::TimesBold,
        Self::TimesItalic,
        Self::TimesBoldItalic,
        Self::Courier,
        Self::CourierBold,
        Self::CourierOblique,
        Self::CourierBoldOblique,
        Self::Symbol,
        Self::ZapfDingbats,
    ];

    /// The face for the values of `font-family`, `font-weight` and `font-style`.
    ///
    /// The first family of the list that is a standard font, an equivalent of
    /// one or a generic family wins. Without any, the names are searched for
    /// hints such as "Mono", and Helvetica is the last resort.
    pub fn resolve(families: Option<&str>, weight: Option<u16>, slanted: bool) -> Self {
        let families = families.unwrap_or_default();
        let bold = weight.is_some_and(is_bold);
        font_families(families)
            .find_map(|name| Self::named(name, bold, slanted))
            .unwrap_or_else(|| {
                font_families(families)
                    .find_map(Family::guess)
                    .unwrap_or(Family::Helvetica)
                    .face(bold, slanted)
            })
    }

    /// The face of the single family `name`, or `None` if that is not one of the
    /// standard fonts, an equivalent of one or a generic family.
    ///
    /// The name of a face, such as `Times-Bold`, is accepted as well.
    pub fn named(name: &str, bold: bool, slanted: bool) -> Option<Self> {
        if let Some(family) = Family::from_name(name) {
            return Some(family.face(bold, slanted));
        }
        let face = Self::ALL
            .into_iter()
            .find(|font| font.name().eq_ignore_ascii_case(name))?;
        let suffix = face.name().split_once('-').map_or("", |(_, suffix)| suffix);
        let family = Family::from_name(face.name().split('-').next()?)?;
        Some(family.face(
            bold || suffix.starts_with("Bold"),
            slanted || suffix.ends_with("Oblique") || suffix.ends_with("Italic"),
        ))
    }

    /// The PostScript name, which is the value of `/BaseFont`.
    pub fn name(self) -> &'static str {
        self.data().name
    }

    /// Whether the font has its own encoding instead of a Latin one.
    pub fn is_symbolic(self) -> bool {
        matches!(self.data().glyphs, Glyphs::Symbolic(_))
    }

    /// Whether the glyphs have serifs.
    pub fn is_serif(self) -> bool {
        self.name().starts_with("Times") || self.name().starts_with("Courier")
    }

    /// Whether all glyphs have the same width.
    pub fn is_fixed_pitch(self) -> bool {
        self.data().is_fixed_pitch
    }

    /// Height of the ascenders above the baseline, in thousandths.
    pub fn ascender(self) -> i16 {
        self.data().ascender
    }

    /// Position of the lower end of the descenders, negative below the baseline.
    pub fn descender(self) -> i16 {
        self.data().descender
    }

    /// Height of capital letters.
    pub fn cap_height(self) -> u16 {
        self.data().cap_height
    }

    /// Height of the lowercase letter x.
    pub fn x_height(self) -> u16 {
        self.data().x_height
    }

    /// Bounding box of all glyphs: left, bottom, right, top.
    pub fn bbox(self) -> [i16; 4] {
        self.data().bbox
    }

    /// Angle in degrees counterclockwise from the vertical.
    pub fn italic_angle(self) -> f32 {
        self.data().italic_angle
    }

    /// Width of the vertical stems.
    pub fn stem_v(self) -> u16 {
        self.data().stem_v
    }

    /// Centre of the underline, negative below the baseline, and its thickness.
    pub fn underline(self) -> (i16, u16) {
        let face = self.data();
        (face.underline_position, face.underline_thickness)
    }

    /// Advance widths by code, as in the `/Widths` array of a font dictionary:
    /// WinAnsiEncoding, or the built-in encoding of a symbolic font. Codes
    /// without a glyph have the width 0.
    pub fn widths(self) -> [u16; 256] {
        let mut widths = [0; 256];
        match self.data().glyphs {
            Glyphs::WinAnsi(table) => widths[32..].copy_from_slice(table),
            Glyphs::Symbolic(table) => {
                for &(_, code, width) in table {
                    widths[usize::from(code)] = width;
                }
            }
        }
        widths
    }

    /// The character that has this code in the built-in encoding of a symbolic font.
    ///
    /// `None` for the other fonts, and for a code whose glyph is no character of its own.
    pub fn symbolic_character(self, code: u8) -> Option<char> {
        let Glyphs::Symbolic(table) = self.data().glyphs else {
            return None;
        };
        let entry = table.iter().find(|&&(_, own, _)| own == code)?;
        Some(entry.0)
    }

    /// What is painted for `c` in a text set in this font.
    ///
    /// Characters the font lacks are taken from Symbol and ZapfDingbats, or
    /// from Helvetica in a text set in one of those.
    pub fn glyph(self, c: char) -> StandardGlyph {
        if is_invisible(c) {
            return StandardGlyph::Nothing;
        }
        let substitute = if self.is_symbolic() {
            Self::Helvetica
        } else {
            self
        };
        self.own_glyph(c)
            .or_else(|| substitute.own_glyph(c))
            .or_else(|| Self::Symbol.own_glyph(c))
            .or_else(|| Self::ZapfDingbats.own_glyph(c))
            .or_else(|| substitute.own_glyph(equivalent(c)?))
            .unwrap_or(StandardGlyph::Missing {
                width: self.missing_width(c),
            })
    }

    /// The glyph of `c` if the font has the character itself.
    pub fn own_glyph(self, c: char) -> Option<StandardGlyph> {
        let (code, width) = match self.data().glyphs {
            Glyphs::WinAnsi(table) => {
                let code = win_ansi_code(c)?;
                (code, *table.get(usize::from(code).checked_sub(32)?)?)
            }
            Glyphs::Symbolic(table) => {
                let index = table.binary_search_by_key(&c, |&(c, ..)| c).ok()?;
                let (_, code, width) = table[index];
                (code, width)
            }
        };
        Some(StandardGlyph::Painted {
            font: self,
            code,
            width,
        })
    }

    /// Advance of the mark for a character without glyph: that of the character
    /// in most fonts which have it.
    fn missing_width(self, c: char) -> u16 {
        if is_wide(c) {
            1000
        } else if self.is_fixed_pitch() {
            600
        } else {
            DEFAULT_WIDTH
        }
    }

    fn data(self) -> &'static Face {
        match self {
            Self::Helvetica => &standard14::HELVETICA,
            Self::HelveticaBold => &standard14::HELVETICA_BOLD,
            Self::HelveticaOblique => &standard14::HELVETICA_OBLIQUE,
            Self::HelveticaBoldOblique => &standard14::HELVETICA_BOLD_OBLIQUE,
            Self::TimesRoman => &standard14::TIMES_ROMAN,
            Self::TimesBold => &standard14::TIMES_BOLD,
            Self::TimesItalic => &standard14::TIMES_ITALIC,
            Self::TimesBoldItalic => &standard14::TIMES_BOLD_ITALIC,
            Self::Courier => &standard14::COURIER,
            Self::CourierBold => &standard14::COURIER_BOLD,
            Self::CourierOblique => &standard14::COURIER_OBLIQUE,
            Self::CourierBoldOblique => &standard14::COURIER_BOLD_OBLIQUE,
            Self::Symbol => &standard14::SYMBOL,
            Self::ZapfDingbats => &standard14::ZAPF_DINGBATS,
        }
    }
}

impl Family {
    fn face(self, bold: bool, slanted: bool) -> StandardFont {
        use StandardFont::*;
        let [regular, heavy, italic, both] = match self {
            Self::Helvetica => [
                Helvetica,
                HelveticaBold,
                HelveticaOblique,
                HelveticaBoldOblique,
            ],
            Self::Times => [TimesRoman, TimesBold, TimesItalic, TimesBoldItalic],
            Self::Courier => [Courier, CourierBold, CourierOblique, CourierBoldOblique],
            Self::Symbol => [Symbol; 4],
            Self::ZapfDingbats => [ZapfDingbats; 4],
        };
        match (bold, slanted) {
            (false, false) => regular,
            (true, false) => heavy,
            (false, true) => italic,
            (true, true) => both,
        }
    }
}

/// The WinAnsiEncoding byte for `c` (ISO 32000-1, D.2), or `None` when the
/// encoding does not have the character.
pub fn win_ansi_code(c: char) -> Option<u8> {
    let byte = match c {
        ' '..='~' | '\u{A0}'..='\u{FF}' => return u8::try_from(u32::from(c)).ok(),
        '\u{20AC}' => 0x80,
        '\u{201A}' => 0x82,
        '\u{0192}' => 0x83,
        '\u{201E}' => 0x84,
        '\u{2026}' => 0x85,
        '\u{2020}' => 0x86,
        '\u{2021}' => 0x87,
        '\u{02C6}' => 0x88,
        '\u{2030}' => 0x89,
        '\u{0160}' => 0x8A,
        '\u{2039}' => 0x8B,
        '\u{0152}' => 0x8C,
        '\u{017D}' => 0x8E,
        '\u{2018}' => 0x91,
        '\u{2019}' => 0x92,
        '\u{201C}' => 0x93,
        '\u{201D}' => 0x94,
        '\u{2022}' => 0x95,
        '\u{2013}' => 0x96,
        '\u{2014}' => 0x97,
        '\u{02DC}' => 0x98,
        '\u{2122}' => 0x99,
        '\u{0161}' => 0x9A,
        '\u{203A}' => 0x9B,
        '\u{0153}' => 0x9C,
        '\u{017E}' => 0x9E,
        '\u{0178}' => 0x9F,
        _ => return None,
    };
    Some(byte)
}

/// The Latin character that looks the same: a space or a hyphen for its
/// typographic variants.
pub fn equivalent(c: char) -> Option<char> {
    match c {
        '\t' | '\n' | '\r' | '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}' | '\u{3000}' => {
            Some(' ')
        }
        '\u{2010}' | '\u{2011}' | '\u{2212}' => Some('-'),
        _ => None,
    }
}

/// Whether nothing is painted for `c` in any font: controls, and what Unicode
/// lists as `Default_Ignorable_Code_Point`, such as joiners, marks of direction,
/// variation selectors (also those of ideographs) and possible breaks.
///
/// Two groups of that list do not count: the fillers of Hangul, which take up
/// space, and the controls of shorthand. A soft hyphen shows only where a line is
/// broken at it, and lines are not broken there.
pub fn is_invisible(c: char) -> bool {
    match c {
        '\t' | '\n' | '\r' => false,
        '\u{AD}'
        | '\u{34F}'
        | '\u{61C}'
        | '\u{17B4}'..='\u{17B5}'
        | '\u{180B}'..='\u{180F}'
        | '\u{200B}'..='\u{200F}'
        | '\u{202A}'..='\u{202E}'
        | '\u{2060}'..='\u{206F}'
        | '\u{FE00}'..='\u{FE0F}'
        | '\u{FEFF}'
        | '\u{FFF0}'..='\u{FFF8}'
        | '\u{1D173}'..='\u{1D17A}'
        | '\u{E0000}'..='\u{E0FFF}' => true,
        _ => c.is_control(),
    }
}

/// Whether `c` belongs to the East Asian characters as wide as they are high.
fn is_wide(c: char) -> bool {
    matches!(c,
        '\u{1100}'..='\u{115F}'
        | '\u{2E80}'..='\u{303E}'
        | '\u{3041}'..='\u{A4CF}'
        | '\u{AC00}'..='\u{D7A3}'
        | '\u{F900}'..='\u{FAFF}'
        | '\u{FE30}'..='\u{FE6F}'
        | '\u{FF01}'..='\u{FF60}'
        | '\u{FFE0}'..='\u{FFE6}'
        | '\u{1F300}'..='\u{1F64F}'
        | '\u{1F900}'..='\u{1F9FF}'
        | '\u{20000}'..='\u{3FFFD}'
    )
}

/// Width of the mark for a missing character in a proportional font.
const DEFAULT_WIDTH: u16 = 500;

#[cfg(test)]
mod tests {
    use super::*;

    fn width(font: StandardFont, c: char) -> u16 {
        font.glyph(c).width()
    }

    /// `DerivedCoreProperties.txt`, `Default_Ignorable_Code_Point`, with the
    /// controls of category Cc
    #[test]
    fn invisible_characters_are_those_of_unicode() {
        let ranges = [
            (0x00, 0x08),
            (0x0B, 0x0C),
            (0x0E, 0x1F),
            (0x7F, 0x9F),
            (0xAD, 0xAD),
            (0x34F, 0x34F),
            (0x61C, 0x61C),
            (0x17B4, 0x17B5),
            (0x180B, 0x180F),
            (0x200B, 0x200F),
            (0x202A, 0x202E),
            (0x2060, 0x206F),
            (0xFE00, 0xFE0F),
            (0xFEFF, 0xFEFF),
            (0xFFF0, 0xFFF8),
            (0x1D173, 0x1D17A),
            (0xE0000, 0xE0FFF),
        ];
        for c in '\0'..=char::MAX {
            let code = u32::from(c);
            let expected = ranges.iter().any(|&(a, b)| (a..=b).contains(&code));
            assert_eq!(is_invisible(c), expected, "U+{code:04X}");
        }
    }

    #[test]
    fn test_helvetica_char_width() {
        let metrics = StandardFont::Helvetica;

        assert_eq!(width(metrics, 'A'), 667);
        assert_eq!(width(metrics, 'a'), 556);
        assert_eq!(width(metrics, ' '), 278);
    }

    #[test]
    fn test_unknown_character() {
        let metrics = StandardFont::Helvetica;

        // In no standard font, so the mark for a missing character is measured
        assert_eq!(width(metrics, '\u{0416}'), 500);
        assert_eq!(width(metrics, '日'), 1000);
        // Euro has a width of its own (Adobe AFM: 556)
        assert_eq!(width(metrics, '€'), 556);
    }

    /// Names that are unknown have no face of their own and are set in Helvetica.
    #[test]
    fn fonts_are_found_by_name() {
        for font in StandardFont::ALL {
            assert_eq!(StandardFont::named(font.name(), false, false), Some(font));
        }
        assert_eq!(StandardFont::named("NonExistent", false, false), None);
        let default = StandardFont::resolve(Some("NonExistent"), None, false);
        assert_eq!(default.name(), "Helvetica");
    }

    #[test]
    fn test_times_roman() {
        let metrics = StandardFont::TimesRoman;

        assert_eq!(width(metrics, 'A'), 722);
        assert_eq!(width(metrics, 'a'), 444);
        assert_eq!(metrics.name(), "Times-Roman");
    }

    #[test]
    fn test_courier() {
        let metrics = StandardFont::Courier;

        // Courier is monospace - all characters should have width 600
        assert_eq!(width(metrics, 'A'), 600);
        assert_eq!(width(metrics, 'a'), 600);
        assert_eq!(width(metrics, 'i'), 600);
        assert_eq!(width(metrics, 'W'), 600);
        assert_eq!(width(metrics, ' '), 600);
        assert_eq!(metrics.name(), "Courier");
        assert_eq!(width(metrics, '\u{0416}'), 600);
    }

    #[test]
    fn test_symbol() {
        let metrics = StandardFont::Symbol;

        // Test Greek letters
        assert_eq!(width(metrics, 'α'), 631); // alpha
        assert_eq!(width(metrics, 'Ω'), 768); // Omega

        // Test math symbols
        assert_eq!(width(metrics, '∑'), 713); // summation
        assert_eq!(width(metrics, '∫'), 274); // integral
        assert_eq!(width(metrics, '∞'), 713); // infinity

        assert_eq!(metrics.name(), "Symbol");
    }

    #[test]
    fn test_zapf_dingbats() {
        let metrics = StandardFont::ZapfDingbats;

        // WX of a19, a35, a117 and a120 in ZapfDingbats.afm
        assert_eq!(width(metrics, '✓'), 755); // check mark
        assert_eq!(width(metrics, '★'), 816); // black star
        assert_eq!(width(metrics, '✉'), 690); // envelope
        assert_eq!(width(metrics, '①'), 788); // circled digit one

        assert_eq!(metrics.name(), "ZapfDingbats");
    }

    #[test]
    fn there_are_14_fonts() {
        let names = StandardFont::ALL.map(StandardFont::name);
        let expected = [
            "Helvetica",
            "Helvetica-Bold",
            "Helvetica-Oblique",
            "Helvetica-BoldOblique",
            "Times-Roman",
            "Times-Bold",
            "Times-Italic",
            "Times-BoldItalic",
            "Courier",
            "Courier-Bold",
            "Courier-Oblique",
            "Courier-BoldOblique",
            "Symbol",
            "ZapfDingbats",
        ];
        assert_eq!(names, expected);
    }

    // ---- variant-metrics tests (bug-fix coverage) ----

    #[test]
    fn test_helvetica_bold_differs_from_regular() {
        let regular = StandardFont::Helvetica;
        let bold = StandardFont::HelveticaBold;

        // Core bug: Helvetica-Bold 'A' must be 722, not 667 (regular)
        assert_eq!(width(bold, 'A'), 722);
        assert_ne!(width(bold, 'A'), width(regular, 'A'));

        // Lowercase letters widen in the bold face
        assert_eq!(width(bold, 'b'), 611);
        assert_ne!(width(bold, 'b'), width(regular, 'b')); // 556

        assert_eq!(width(bold, 'm'), 889);
        assert_ne!(width(bold, 'm'), width(regular, 'm')); // 833

        assert_eq!(bold.name(), "Helvetica-Bold");
        assert_eq!(bold.x_height(), 532);
        assert_eq!(bold.cap_height(), 718);
    }

    #[test]
    fn test_helvetica_oblique_same_widths_as_regular() {
        let regular = StandardFont::Helvetica;
        let oblique = StandardFont::HelveticaOblique;

        // Oblique is a pure slant; advance widths must match the upright form
        assert_eq!(width(oblique, 'A'), width(regular, 'A'));
        assert_eq!(width(oblique, 'm'), width(regular, 'm'));
        assert_eq!(width(oblique, ' '), width(regular, ' '));
        assert_eq!(oblique.name(), "Helvetica-Oblique");
        assert_eq!(oblique.cap_height(), regular.cap_height());
    }

    #[test]
    fn test_helvetica_bold_oblique_same_widths_as_bold() {
        let bold = StandardFont::HelveticaBold;
        let bold_oblique = StandardFont::HelveticaBoldOblique;

        assert_eq!(width(bold_oblique, 'A'), width(bold, 'A'));
        assert_eq!(width(bold_oblique, 'A'), 722);
        assert_eq!(width(bold_oblique, 'm'), width(bold, 'm'));
        assert_eq!(bold_oblique.name(), "Helvetica-BoldOblique");
        assert_eq!(bold_oblique.x_height(), 532);
    }

    #[test]
    fn test_times_bold_widths() {
        let regular = StandardFont::TimesRoman;
        let bold = StandardFont::TimesBold;

        // Times-Bold 'b' widens vs. regular
        assert_eq!(width(bold, 'b'), 556);
        assert_ne!(width(bold, 'b'), width(regular, 'b')); // 500

        assert_eq!(width(bold, 'A'), 722); // same as regular
        assert_eq!(bold.name(), "Times-Bold");
        assert_eq!(bold.cap_height(), 676);
        assert_eq!(bold.x_height(), 461);
    }

    #[test]
    fn test_times_italic_widths() {
        let regular = StandardFont::TimesRoman;
        let italic = StandardFont::TimesItalic;

        // Times-Italic 'A' narrows significantly vs. regular
        assert_eq!(width(italic, 'A'), 611);
        assert_ne!(width(italic, 'A'), width(regular, 'A')); // 722

        assert_eq!(width(italic, 'm'), 722);
        assert_ne!(width(italic, 'm'), width(regular, 'm')); // 778

        assert_eq!(italic.name(), "Times-Italic");
        assert_eq!(italic.cap_height(), 653);
        assert_eq!(italic.x_height(), 441);
    }

    #[test]
    fn test_times_bold_italic_widths() {
        let regular = StandardFont::TimesRoman;
        let bold_italic = StandardFont::TimesBoldItalic;

        assert_eq!(width(bold_italic, 'A'), 667);
        assert_ne!(width(bold_italic, 'A'), width(regular, 'A')); // 722

        assert_eq!(width(bold_italic, 'H'), 778);
        assert_eq!(bold_italic.name(), "Times-BoldItalic");
        assert_eq!(bold_italic.cap_height(), 669);
        assert_eq!(bold_italic.x_height(), 462);
    }

    #[test]
    fn test_courier_bold_widths() {
        let regular = StandardFont::Courier;
        let bold = StandardFont::CourierBold;

        // Courier-Bold is still monospaced at 600
        assert_eq!(width(bold, 'A'), 600);
        assert_eq!(width(bold, 'm'), 600);
        assert_eq!(width(bold, ' '), 600);

        // CapHeight and XHeight in Courier-Bold.afm
        assert_eq!(bold.cap_height(), 562);
        assert_eq!(bold.x_height(), 439);
        assert_ne!(bold.x_height(), regular.x_height()); // 426

        assert_eq!(bold.name(), "Courier-Bold");
    }

    #[test]
    fn test_courier_oblique_widths() {
        let regular = StandardFont::Courier;
        let oblique = StandardFont::CourierOblique;

        assert_eq!(width(oblique, 'A'), 600);
        assert_eq!(oblique.cap_height(), regular.cap_height());
        assert_eq!(oblique.x_height(), regular.x_height());
        assert_eq!(oblique.name(), "Courier-Oblique");
    }

    #[test]
    fn test_courier_bold_oblique_widths() {
        let bold = StandardFont::CourierBold;
        let bold_oblique = StandardFont::CourierBoldOblique;

        assert_eq!(width(bold_oblique, 'A'), 600);
        assert_eq!(bold_oblique.cap_height(), bold.cap_height());
        assert_eq!(bold_oblique.x_height(), bold.x_height());
        assert_eq!(bold_oblique.name(), "Courier-BoldOblique");
    }

    /// WX of A in the AFM files
    #[test]
    fn faces_found_by_name_have_their_own_widths() {
        for (name, expected) in [
            ("Helvetica", 667),
            ("Helvetica-Bold", 722),
            ("Helvetica-BoldOblique", 722),
            ("Courier-Bold", 600),
            ("Times-Roman", 722),
            ("Times-Italic", 611),
            ("Times-BoldItalic", 667),
        ] {
            let font = StandardFont::named(name, false, false).expect("test: a standard font");
            assert_eq!((font.name(), width(font, 'A')), (name, expected));
        }
    }

    #[test]
    fn widths_beyond_ascii_are_those_of_the_afm_files() {
        // name: right quote, em dash, A acute, sharp s (AFM: quoteright, emdash,
        // Aacute, germandbls)
        for (font, expected) in [
            (StandardFont::Helvetica, [222, 1000, 667, 611]),
            (StandardFont::HelveticaBold, [278, 1000, 722, 611]),
            (StandardFont::TimesRoman, [333, 1000, 722, 500]),
            (StandardFont::TimesBold, [333, 1000, 722, 556]),
            (StandardFont::TimesItalic, [333, 889, 611, 500]),
            (StandardFont::TimesBoldItalic, [333, 1000, 667, 500]),
        ] {
            assert_eq!(['’', '—', 'Á', 'ß'].map(|c| width(font, c)), expected);
        }
        // Capitals that were 55 units too narrow
        let bold = StandardFont::TimesBold;
        assert_eq!(
            ['C', 'H', 'I', 'M', 'W'].map(|c| width(bold, c)),
            [722, 778, 389, 944, 1000]
        );
    }

    #[test]
    fn every_win_ansi_character_has_a_width() {
        for font in StandardFont::ALL.into_iter().filter(|f| !f.is_symbolic()) {
            for c in (0u32..=0xFFFF).filter_map(char::from_u32) {
                let Some(code) = win_ansi_code(c) else {
                    continue;
                };
                assert_ne!(font.widths()[usize::from(code)], 0, "{} {c:?}", font.name());
            }
        }
    }

    #[test]
    fn families_are_split_and_unquoted() {
        let split = |list| font_families(list).collect::<Vec<_>>();
        assert_eq!(
            split("Lato, 'Times New Roman' ,serif"),
            ["Lato", "Times New Roman", "serif"]
        );
        assert_eq!(split("\"A, B\",C"), ["A, B", "C"]);
        assert!(split(" , '' ,").is_empty());
    }

    #[test]
    fn faces_follow_family_weight_and_style() {
        use StandardFont::*;
        for (family, weight, slanted, expected) in [
            (None, None, false, Helvetica),
            (Some("serif"), None, false, TimesRoman),
            (Some("sans-serif"), Some(700), false, HelveticaBold),
            (Some("monospace"), Some(400), true, CourierOblique),
            (Some("Times New Roman"), Some(900), true, TimesBoldItalic),
            (Some("'Arial'"), Some(500), false, Helvetica),
            (Some("Courier New"), Some(600), false, CourierBold),
            (Some("Symbol"), Some(700), true, Symbol),
            (Some("ZapfDingbats"), None, false, ZapfDingbats),
            (Some("Times-Bold"), None, true, TimesBoldItalic),
            // The first available family of a list counts, not a later one
            (Some("Lato, Courier, serif"), None, false, Courier),
            // Unknown families are replaced by a similar one
            (Some("DejaVu Sans Mono"), None, false, Courier),
            (Some("DejaVu Serif"), Some(700), false, TimesBold),
            (Some("Lato"), None, true, HelveticaOblique),
        ] {
            assert_eq!(
                StandardFont::resolve(family, weight, slanted),
                expected,
                "{family:?}"
            );
        }
    }

    #[test]
    fn missing_characters_come_from_the_symbolic_fonts() {
        let glyph = |c| StandardFont::TimesRoman.glyph(c);
        let painted = |font, code, width| StandardGlyph::Painted { font, code, width };
        assert_eq!(glyph('ä'), painted(StandardFont::TimesRoman, 0xE4, 444));
        // Codes from ISO 32000-1, D.5 and D.6
        assert_eq!(glyph('α'), painted(StandardFont::Symbol, 0o141, 631));
        assert_eq!(glyph('≤'), painted(StandardFont::Symbol, 0o243, 549));
        assert_eq!(glyph('✓'), painted(StandardFont::ZapfDingbats, 0o63, 755));
        assert_eq!(
            glyph('\u{2009}'),
            painted(StandardFont::TimesRoman, b' ', 250)
        );
        // Soft hyphen, and the variation selector in an ideographic sequence
        assert_eq!(glyph('\u{AD}'), StandardGlyph::Nothing);
        assert_eq!(glyph('\u{E0100}'), StandardGlyph::Nothing);
        assert_eq!(glyph('字'), StandardGlyph::Missing { width: 1000 });
        // Symbol has no Latin letters
        assert_eq!(
            StandardFont::Symbol.glyph('a'),
            painted(StandardFont::Helvetica, b'a', 556)
        );
    }

    /// ISO 32000-1, annex D.5 and D.6
    #[test]
    fn symbolic_fonts_have_encodings_of_their_own() {
        let character = StandardFont::symbolic_character;
        assert_eq!(character(StandardFont::Symbol, b'a'), Some('α'));
        assert_eq!(character(StandardFont::Symbol, 0o245), Some('∞'));
        assert_eq!(character(StandardFont::ZapfDingbats, 0o63), Some('✓'));
        // `parenlefttp` is a part of a parenthesis.
        assert_eq!(character(StandardFont::Symbol, 0o346), None);
        assert_eq!(character(StandardFont::Helvetica, b'a'), None);
    }

    #[test]
    fn symbolic_tables_are_sorted_for_the_search() {
        for font in [StandardFont::Symbol, StandardFont::ZapfDingbats] {
            let Glyphs::Symbolic(table) = font.data().glyphs else {
                panic!("{} must be symbolic", font.name());
            };
            assert!(table.windows(2).all(|pair| pair[0].0 < pair[1].0));
        }
    }

    /// `Ascender`, `Descender`, `CapHeight` and `XHeight` in the AFM files
    #[test]
    fn heights_are_those_of_the_afm_files() {
        let heights = |font: StandardFont| {
            let vertical = (font.ascender(), font.descender());
            (vertical, font.cap_height(), font.x_height())
        };
        assert_eq!(heights(StandardFont::Helvetica), ((718, -207), 718, 523));
        assert_eq!(heights(StandardFont::TimesRoman), ((683, -217), 662, 450));
        assert_eq!(heights(StandardFont::Courier), ((629, -157), 562, 426));
    }
}
