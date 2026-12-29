//! From characters to glyphs: the interface, and its implementation

mod clusters;
mod harfrust;
mod standard;

use crate::{FontError, GlyphId, LanguageTag, LoadedFace};
use fop_types::font_metrics::is_invisible;
use std::fmt;
use std::ops::{BitOr, Range};

pub use self::harfrust::*;
pub(crate) use clusters::{
    analyse, grapheme_starts, is_ideographic, is_word_space, ClusterInfo, ClusterKind,
};
pub(crate) use standard::shape_standard;

/// Turns characters into glyphs
///
/// [`HarfrustShaper`] is the implementation that a
/// [`FontSession`](crate::FontSession) uses, unless its maker gives another one.
pub trait TextShaper: Send + Sync {
    /// Appends the glyphs of `item` in visual order.
    ///
    /// The clusters of the glyphs are byte offsets in `item.text` and never
    /// descend from left to right, or never ascend in text from right to left.
    /// Each cluster holds the characters up to the next one, and the first cluster
    /// begins at `item.range.start`.
    ///
    /// # Errors
    ///
    /// Fails if the text cannot be shaped at all. A character without a glyph is
    /// no error; it gives glyph 0 with [`GlyphFlags::MISSING`].
    fn shape(&self, item: &ShapeItem<'_>, out: &mut Vec<ShapedGlyph>) -> Result<(), FontError>;
}

/// A piece of text in one font, script, language and direction
#[derive(Clone, Debug)]
pub struct ShapeItem<'a> {
    /// The font
    pub font: &'a LoadedFace,
    /// The whole paragraph
    pub text: &'a str,
    /// Bytes of the part to shape. The text around it is context, which decides on
    /// the forms of Arabic letters.
    pub range: Range<usize>,
    /// Direction of the text
    pub direction: Direction,
    /// Script of the text
    pub script: Script,
    /// Language of the text, if known
    pub language: Option<&'a LanguageTag>,
    /// Features to switch on or off. Later ones count more than earlier ones.
    pub features: &'a [FontFeature],
}

/// Direction of a run of text
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Direction {
    /// As in Latin
    #[default]
    LeftToRight,
    /// As in Arabic
    RightToLeft,
    /// Vertical Japanese. Reserved: paragraphs do not use it yet.
    TopToBottom,
}

/// A script by its code in ISO 15924, such as `Latn`
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Script(pub [u8; 4]);

impl fmt::Debug for Script {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Script({})", self.0.escape_ascii())
    }
}

/// An OpenType feature with its value
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct FontFeature {
    /// The tag, such as `smcp`
    pub tag: [u8; 4],
    /// 0 switches the feature off, 1 on; some features have more values
    pub value: u32,
}

impl fmt::Debug for FontFeature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}={}", self.tag.escape_ascii(), self.value)
    }
}

/// A glyph with its place, in font units
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShapedGlyph {
    /// The glyph
    pub glyph: GlyphId,
    /// First byte of its characters in the text
    pub cluster: u32,
    /// Distance to the next glyph
    pub x_advance: i32,
    /// Distance to the next glyph in vertical text
    pub y_advance: i32,
    /// Shift to the right that does not move the next glyph
    pub x_offset: i32,
    /// Shift upwards that does not move the next glyph
    pub y_offset: i32,
    /// What else is known about the glyph
    pub flags: GlyphFlags,
}

impl ShapedGlyph {
    /// Whether both look the same at the same place of the text
    pub(crate) fn is_like(&self, other: &Self) -> bool {
        let flags = self.flags;
        *self == Self { flags, ..*other }
    }
}

/// Properties of a [`ShapedGlyph`]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct GlyphFlags(u8);

impl GlyphFlags {
    /// If a line begins or ends before the characters of this glyph, the text on
    /// both sides has to be shaped again.
    pub const UNSAFE_TO_BREAK: Self = Self(1);
    /// The font has no glyph for the character. A mark has to be painted.
    pub const MISSING: Self = Self(2);
    /// The space between two words
    pub const SPACE: Self = Self(4);
    /// The font needs too much work for the text, so that the glyphs are those of the single
    /// characters, without ligatures, kerning and joined letters. This is reported.
    pub const NOT_SHAPED: Self = Self(8);

    /// Whether all flags of `other` are set
    #[must_use = "the result should be used"]
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

impl BitOr for GlyphFlags {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

/// Whether the character ends a line or a paragraph
pub(crate) fn is_separator(c: char) -> bool {
    matches!(c, '\n'..='\r' | '\u{85}' | '\u{2028}' | '\u{2029}')
}

/// Whether nothing is painted for the character and it has no width
pub(crate) fn has_no_width(c: char) -> bool {
    is_separator(c) || is_invisible(c)
}

/// The character whose glyph shows `c` in text from right to left (UAX #9, L4)
///
/// These are the pairs of `BidiMirroring.txt` that the standard fonts can show.
/// Fonts with files are mirrored by the shaper, which knows all pairs.
pub(crate) fn mirrored(c: char) -> char {
    const PAIRS: [(char, char); 11] = [
        ('(', ')'),
        ('<', '>'),
        ('[', ']'),
        ('{', '}'),
        ('«', '»'),
        ('‹', '›'),
        ('∈', '∋'),
        ('≤', '≥'),
        ('⊂', '⊃'),
        ('⊆', '⊇'),
        ('\u{2329}', '\u{232A}'),
    ];
    let pair = PAIRS.iter().find_map(|&(a, b)| match c {
        _ if c == a => Some(b),
        _ if c == b => Some(a),
        _ => None,
    });
    pair.unwrap_or(c)
}
