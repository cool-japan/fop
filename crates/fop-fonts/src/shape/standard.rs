//! The standard fonts: one glyph per character, without kerning
//!
//! Kerning them needs the pairs in Adobe's AFM files, which are not here.

use super::{has_no_width, is_word_space, mirrored, GlyphFlags, ShapedGlyph};
use crate::GlyphId;
use fop_types::font_metrics::{StandardFont, StandardGlyph};
use std::ops::Range;
use unicode_normalization::UnicodeNormalization;
use unicode_segmentation::UnicodeSegmentation;

/// Code of the space in the encodings of all standard fonts
const SPACE: GlyphId = GlyphId(32);

/// Appends the glyphs of a part of a text in visual order.
///
/// Brackets are mirrored in text from right to left. A letter and its accents become
/// one glyph if Unicode has a character for them, because these fonts cannot place an
/// accent.
pub(crate) fn shape_standard(
    font: StandardFont,
    text: &str,
    range: Range<usize>,
    right_to_left: bool,
    out: &mut Vec<ShapedGlyph>,
) {
    let first = out.len();
    let start = range.start;
    let part = text.get(range).unwrap_or("");
    let glyph = |c, at| glyph(font, if right_to_left { mirrored(c) } else { c }, at);
    out.reserve(part.len());
    if part.is_ascii() {
        // Every character is a glyph.
        let chars = part.char_indices();
        out.extend(chars.map(|(at, c)| glyph(c, (start + at) as u32)));
        if right_to_left {
            out[first..].reverse();
        }
        return;
    }
    for (at, cluster) in part.grapheme_indices(true) {
        let at = (start + at) as u32;
        let several = cluster.chars().nth(1).is_some();
        if several && cluster.nfc().count() < cluster.chars().count() {
            out.extend(cluster.nfc().map(|c| glyph(c, at)));
        } else {
            let chars = cluster.char_indices();
            out.extend(chars.map(|(inside, c)| glyph(c, at + inside as u32)));
        }
    }
    if right_to_left {
        out[first..].reverse();
    }
}

fn glyph(font: StandardFont, c: char, cluster: u32) -> ShapedGlyph {
    let (glyph, width, flags) = if has_no_width(c) {
        (SPACE, 0, GlyphFlags::default())
    } else {
        match font.glyph(c) {
            StandardGlyph::Painted {
                font: found,
                code,
                width,
            } if found == font => {
                let flags = if is_word_space(c) {
                    GlyphFlags::SPACE
                } else {
                    GlyphFlags::default()
                };
                (GlyphId(code.into()), width, flags)
            }
            other => (GlyphId(0), other.width(), GlyphFlags::MISSING),
        }
    };
    ShapedGlyph {
        glyph,
        cluster,
        x_advance: width.into(),
        y_advance: 0,
        x_offset: 0,
        y_offset: 0,
        flags,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shaped(text: &str, right_to_left: bool) -> Vec<(u16, u32, i32)> {
        let mut out = Vec::new();
        shape_standard(
            StandardFont::Helvetica,
            text,
            0..text.len(),
            right_to_left,
            &mut out,
        );
        out.iter()
            .map(|g| (g.glyph.0, g.cluster, g.x_advance))
            .collect()
    }

    /// Helvetica.afm: A 667, eacute 556, space 278. WinAnsiEncoding: é is 0xE9.
    #[test]
    fn letters_with_accents_are_one_glyph() {
        let expected = [(65, 0, 667), (0xE9, 1, 556), (32, 4, 278)];
        assert_eq!(shaped("Ae\u{301} ", false), expected);
        let mut reversed = expected;
        reversed.reverse();
        assert_eq!(shaped("Ae\u{301} ", true), reversed);
    }

    /// WinAnsiEncoding: guillemotleft 0xAB, guillemotright 0xBB
    #[test]
    fn brackets_are_mirrored_from_right_to_left() {
        let glyphs = |text, rtl| shaped(text, rtl).iter().map(|g| g.0).collect::<Vec<_>>();
        assert_eq!(glyphs("(a»", false), [0x28, 0x61, 0xBB]);
        assert_eq!(glyphs("(a»", true), [0xAB, 0x61, 0x29]);
    }

    #[test]
    fn invisible_characters_have_no_width() {
        assert_eq!(
            shaped("A\u{AD}\n", false),
            [(65, 0, 667), (32, 1, 0), (32, 3, 0)]
        );
    }
}
