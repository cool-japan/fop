//! The characters that a face has glyphs for

use fop_types::font_metrics::equivalent;
use read_fonts::model::Font;

/// Sorted ranges of characters without gaps between them
#[derive(Debug, Default)]
pub(crate) struct Coverage {
    /// First and last character
    ranges: Vec<(u32, u32)>,
    /// The font has pictures at U+F000 to U+F0FF in place of letters
    symbolic: bool,
}

impl Coverage {
    pub(super) fn of(font: &Font) -> Self {
        let charmap = font.charmap();
        let glyphs = font.num_glyphs();
        let mut ranges: Vec<(u32, u32)> = Vec::new();
        let mut sorted = true;
        for (c, glyph) in charmap.unicodes() {
            if glyph.to_u32() >= glyphs {
                continue;
            }
            match ranges.last_mut() {
                Some((_, last)) if *last + 1 == c => *last = c,
                last => {
                    sorted &= last.is_none_or(|(_, last)| *last < c);
                    ranges.push((c, c));
                }
            }
        }
        if !sorted {
            ranges.sort_unstable();
            ranges.dedup_by(|next, kept| {
                let joined = next.0 <= kept.1.saturating_add(1);
                if joined {
                    kept.1 = kept.1.max(next.1);
                }
                joined
            });
        }
        ranges.shrink_to_fit();
        Self {
            ranges,
            symbolic: charmap.unicode_is_symbol(),
        }
    }

    /// Whether the font has a glyph for the character itself.
    pub(crate) fn contains(&self, c: char) -> bool {
        let c = u32::from(c);
        let next = self.ranges.partition_point(|&(first, _)| first <= c);
        next.checked_sub(1)
            .and_then(|i| self.ranges.get(i))
            .is_some_and(|&(_, last)| c <= last)
    }

    /// Whether shaping shows the character. It does more than [`Self::contains`]:
    /// it takes the letters of a symbol font for its pictures, makes the fixed
    /// spaces and the no-break space from U+0020 and shows U+2010 for U+2011.
    pub(crate) fn shows(&self, c: char) -> bool {
        self.contains(c)
            || match c {
                '\u{A0}' if self.contains(' ') => true,
                '\0'..='\u{FF}' if self.symbolic => {
                    char::from_u32(0xF000 + u32::from(c)).is_some_and(|c| self.contains(c))
                }
                '\u{2011}' => self.contains('\u{2010}'),
                _ => equivalent(c) == Some(' ') && self.contains(' '),
            }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn coverage(symbolic: bool) -> Coverage {
        Coverage {
            ranges: vec![(0x20, 0x20), (0x41, 0x5A), (0xF041, 0xF041)],
            symbolic,
        }
    }

    #[test]
    fn ranges_include_both_ends() {
        let coverage = coverage(false);
        let found = |c| coverage.contains(c);
        assert_eq!(
            ['\u{1F}', ' ', '!', '@', 'A', 'Z', '[', '\u{10FFFF}'].map(found),
            [false, true, false, false, true, true, false, false]
        );
        assert!(!Coverage::default().contains('A'));
    }

    #[test]
    fn what_shaping_adds() {
        // Full-width space, no-break hyphen
        assert!(coverage(false).shows('\u{3000}') && !coverage(false).contains('\u{3000}'));
        assert!(!coverage(false).shows('\u{2011}'));
        let pictures = Coverage {
            ranges: vec![(0xF041, 0xF041)],
            symbolic: true,
        };
        assert!(pictures.shows('A') && !pictures.contains('A') && !pictures.shows('B'));
    }
}
