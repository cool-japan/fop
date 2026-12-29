//! Glyphs that belong together, and what spacing and justification do with them

use super::{has_no_width, GlyphFlags, ShapedGlyph};
use std::iter::Peekable;
use std::ops::Range;
use unicode_script::{Script, UnicodeScript};
use unicode_segmentation::UnicodeSegmentation;

/// What a cluster is for letter-spacing, word-spacing and justification
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClusterKind {
    /// Letters, digits, punctuation and symbols
    Other,
    /// A space between words
    Space,
    /// Han or kana, and the punctuation that has the same width
    Ideograph,
    /// Nothing is painted, such as for joiners and marks of direction
    Invisible,
    /// U+FFFC, which stands for an image or another object
    Object,
}

/// Characters that cannot be parted, with their glyphs
#[derive(Clone, Debug)]
pub(crate) struct ClusterInfo {
    /// First byte in the text
    pub start: u32,
    /// Glyphs of the run
    pub glyphs: Range<u32>,
    /// Sum of the advances in font units
    pub advance: i64,
    pub kind: ClusterKind,
    /// A line can begin here without shaping again. Not known at the start of the
    /// run, where it is always so.
    pub safe: bool,
    /// The characters continue a grapheme of the run before, as an accent does
    /// that has another colour than its letter.
    pub continues: bool,
}

/// The space between words that word-spacing and justification change. A tab is
/// painted as a space.
pub(crate) fn is_word_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\u{A0}')
}

/// Whether a character is written in a square, one after the other without spaces
pub(crate) fn is_ideographic(c: char) -> bool {
    // The scripts of these are looked up in a table.
    if c < '\u{2EA}' {
        return false;
    }
    match c.script() {
        Script::Han | Script::Hiragana | Script::Katakana | Script::Bopomofo => true,
        // Punctuation, and digits and letters of full width
        Script::Common | Script::Latin | Script::Inherited => matches!(c,
            '\u{3000}'..='\u{303F}'
            | '\u{3099}'..='\u{30FF}'
            | '\u{FE30}'..='\u{FE4F}'
            | '\u{FF01}'..='\u{FF9F}'
            | '\u{FFE0}'..='\u{FFE6}'),
        _ => false,
    }
}

/// The first bytes of the graphemes of a part of a text that begins at `start`. ASCII needs no
/// search: only a line feed after a carriage return does not begin one.
pub(crate) fn grapheme_starts(part: &str, start: u32) -> impl Iterator<Item = u32> + '_ {
    let is_simple = part.is_ascii() && !part.contains('\r');
    let (simple, other) = if is_simple {
        (part.len() as u32, "")
    } else {
        (0, part)
    };
    let others = other.grapheme_indices(true).map(|(at, _)| at as u32);
    (0..simple).chain(others).map(move |at| start + at)
}

/// The clusters of the glyphs of a part of a text, in the order of the text.
///
/// `graphemes` gives the starts of the graphemes in and before the part. A cluster
/// of the shaper that begins inside of a grapheme is joined to the one before, so
/// that no spacing comes between a letter and its accent.
pub(crate) fn analyse(
    text: &str,
    range: Range<u32>,
    glyphs: &[ShapedGlyph],
    right_to_left: bool,
    graphemes: &mut Peekable<impl Iterator<Item = u32>>,
    out: &mut Vec<ClusterInfo>,
) {
    let first = out.len();
    out.reserve(glyphs.len());
    let mut add = |number: usize, glyph: &ShapedGlyph| {
        let number = number as u32;
        if let Some(last) = out.get_mut(first..).and_then(<[_]>::last_mut) {
            let same = last.start == glyph.cluster || {
                while graphemes.next_if(|&at| at < glyph.cluster).is_some() {}
                graphemes.peek() != Some(&glyph.cluster)
            };
            if same {
                last.advance += i64::from(glyph.x_advance);
                last.glyphs.start = last.glyphs.start.min(number);
                last.glyphs.end = last.glyphs.end.max(number + 1);
                // The flag is on all glyphs of a cluster of the shaper.
                return;
            }
        }
        while graphemes.next_if(|&at| at < glyph.cluster).is_some() {}
        out.push(ClusterInfo {
            start: glyph.cluster,
            glyphs: number..number + 1,
            advance: glyph.x_advance.into(),
            kind: ClusterKind::Other,
            safe: !glyph.flags.contains(GlyphFlags::UNSAFE_TO_BREAK),
            continues: graphemes.peek() != Some(&glyph.cluster),
        });
    };
    if right_to_left {
        for (number, glyph) in glyphs.iter().enumerate().rev() {
            add(number, glyph);
        }
    } else {
        for (number, glyph) in glyphs.iter().enumerate() {
            add(number, glyph);
        }
    }
    if out.len() == first && !range.is_empty() {
        // The font has no space to put in the place of invisible characters.
        out.push(ClusterInfo {
            start: range.start,
            glyphs: 0..0,
            advance: 0,
            kind: ClusterKind::Invisible,
            safe: true,
            continues: false,
        });
    }
    let mut end = range.end;
    for cluster in out[first..].iter_mut().rev() {
        let text = text.get(cluster.start as usize..end as usize);
        cluster.kind = kind(text.unwrap_or(""));
        end = cluster.start;
    }
}

fn kind(text: &str) -> ClusterKind {
    if let [b'!'..=b'~'] = text.as_bytes() {
        return ClusterKind::Other;
    }
    match text.chars().find(|&c| !has_no_width(c)) {
        None => ClusterKind::Invisible,
        Some(c) if is_word_space(c) => ClusterKind::Space,
        Some(c) if is_ideographic(c) => ClusterKind::Ideograph,
        Some(_) => ClusterKind::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The starts by the segmenter alone
    fn searched(text: &str) -> Vec<u32> {
        let starts = text.grapheme_indices(true);
        starts.map(|(at, _)| at as u32 + 5).collect()
    }

    #[test]
    fn graphemes_of_ascii_are_those_of_the_search() {
        let ascii = || (0..128_u8).map(char::from);
        for (a, b) in ascii().flat_map(|a| ascii().map(move |b| (a, b))) {
            let text = String::from_iter([a, b, 'x']);
            let found: Vec<u32> = grapheme_starts(&text, 5).collect();
            assert_eq!(found, searched(&text), "{text:?}");
        }
        let text = "ae\u{301}\r\n";
        let found: Vec<u32> = grapheme_starts(text, 5).collect();
        assert_eq!(found, [5, 6, 9]);
    }

    /// Scripts.txt of Unicode: before U+2E80 only U+02EA and U+02EB are written with Chinese
    /// characters, as signs of tone.
    #[test]
    fn no_letter_before_the_signs_of_bopomofo_is_ideographic() {
        let found: Vec<char> = ('\0'..'\u{2E80}').filter(|&c| is_ideographic(c)).collect();
        assert_eq!(found, ['\u{2EA}', '\u{2EB}']);
    }

    #[test]
    fn printable_ascii_has_its_kind() {
        for c in ' '..='~' {
            let expected = if c == ' ' {
                ClusterKind::Space
            } else {
                ClusterKind::Other
            };
            assert!(!has_no_width(c), "{c:?}");
            assert_eq!(kind(&c.to_string()), expected, "{c:?}");
        }
    }
}
