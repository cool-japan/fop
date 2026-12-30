//! The characters that a face has glyphs for

use fop_types::font_metrics::{equivalent, is_invisible};
use read_fonts::model::glyph::outline::{DrawMemory, DrawOptions, OutlineGlyphs, PathElement};
use read_fonts::model::Font;
use read_fonts::types::GlyphId;

/// How a font shows the glyphs that have no outline
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Colors {
    /// They are blank.
    None,
    /// In layers or as pictures (`COLR`, `sbix`, `CBDT`), which only an output of pixels has
    Pixels,
    /// As pictures in the table `SVG `, which no output has
    Unused,
}

/// Sorted ranges of characters without gaps between them: the first and the last one
#[derive(Debug, Default)]
struct Ranges(Vec<(u32, u32)>);

impl Ranges {
    /// Adds a character, which may be out of order until [`Self::sort`].
    fn push(&mut self, c: u32) {
        match self.0.last_mut() {
            Some((_, last)) if *last + 1 == c => *last = c,
            _ => self.0.push((c, c)),
        }
    }

    fn sort(&mut self) {
        let ranges = &mut self.0;
        if !ranges.is_sorted_by(|a, b| a.1 < b.0) {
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
    }

    fn contains(&self, c: char) -> bool {
        let c = u32::from(c);
        let next = self.0.partition_point(|&(first, _)| first <= c);
        next.checked_sub(1)
            .and_then(|i| self.0.get(i))
            .is_some_and(|&(_, last)| c <= last)
    }
}

/// The characters of a font
#[derive(Debug, Default)]
pub(crate) struct Coverage {
    all: Ranges,
    /// Those that the font shows in colours only
    colored: Ranges,
    /// The font has pictures at U+F000 to U+F0FF in place of letters
    symbolic: bool,
}

impl Coverage {
    pub(super) fn of(font: &Font, colors: Colors) -> Self {
        let charmap = font.charmap();
        let glyphs = font.num_glyphs();
        // Only few fonts have colours, and the outlines of the others are not read for this.
        let outlines = (colors != Colors::None).then(|| font.outline_glyphs());
        // Without a source, their table is too large to be read here.
        let outlines = outlines.filter(|outlines| outlines.source().is_some());
        let only_colored = |c, glyph| {
            let blank = |outlines| is_visible(c) && !has_outline(outlines, glyph);
            outlines.as_ref().is_some_and(blank)
        };
        let (mut all, mut colored) = (Ranges::default(), Ranges::default());
        for (c, glyph) in charmap.unicodes() {
            if glyph.to_u32() >= glyphs {
                continue;
            }
            if only_colored(c, glyph) {
                if colors == Colors::Unused {
                    continue;
                }
                colored.push(c);
            }
            all.push(c);
        }
        all.sort();
        colored.sort();
        Self {
            all,
            colored,
            symbolic: charmap.unicode_is_symbol(),
        }
    }

    /// Whether the font has a glyph for the character itself.
    pub(crate) fn contains(&self, c: char) -> bool {
        self.all.contains(c)
    }

    /// Whether the font has colours for the character, but no outline. A document that
    /// contains the font would show nothing.
    pub(crate) fn is_colored(&self, c: char) -> bool {
        self.colored.contains(c)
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

/// Whether something is to be seen for a character
fn is_visible(c: u32) -> bool {
    char::from_u32(c).is_none_or(|c| {
        // Blank by their nature: a pattern of Braille, and fillers of Hangul
        let is_blank = matches!(
            c,
            '\u{2800}' | '\u{115F}' | '\u{1160}' | '\u{3164}' | '\u{FFA0}'
        );
        !(is_blank || c.is_whitespace() || is_invisible(c))
    })
}

/// Whether the outline of a glyph encloses anything. A damaged one counts, so that it is
/// reported where it is used.
fn has_outline(outlines: &OutlineGlyphs<'_>, glyph: GlyphId) -> bool {
    let mut path: Vec<PathElement> = Vec::new();
    outlines.get(glyph).is_some_and(|glyph| {
        let drawn = glyph.draw(&DrawOptions::new(), DrawMemory::Scratch, &mut path);
        drawn.is_err() || encloses_anything(&path)
    })
}

/// Whether a contour has three different points. Those of "Apple Color Emoji" have one,
/// and only tell how large the picture is.
fn encloses_anything(path: &[PathElement]) -> bool {
    let mut contour: Vec<(f32, f32)> = Vec::new();
    path.iter().any(|element| {
        match *element {
            PathElement::MoveTo { x, y } => contour = vec![(x, y)],
            PathElement::LineTo { x, y } => contour.push((x, y)),
            PathElement::QuadTo { cx0, cy0, x, y } => contour.extend([(cx0, cy0), (x, y)]),
            PathElement::CurveTo {
                cx0,
                cy0,
                cx1,
                cy1,
                x,
                y,
            } => contour.extend([(cx0, cy0), (cx1, cy1), (x, y)]),
            PathElement::Close => {}
        }
        let others = |known: &[(f32, f32)]| contour.iter().copied().find(|p| !known.contains(p));
        let first = others(&[]);
        let second = first.and_then(|first| Some((first, others(&[first])?)));
        second.is_some_and(|(first, second)| others(&[first, second]).is_some())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn coverage(symbolic: bool) -> Coverage {
        Coverage {
            all: Ranges(vec![(0x20, 0x20), (0x41, 0x5A), (0xF041, 0xF041)]),
            symbolic,
            ..Coverage::default()
        }
    }

    #[test]
    fn ranges_are_sorted_and_joined() {
        let mut ranges = Ranges::default();
        for c in [5, 6, 7, 1, 2, 7, 8, 3, 20] {
            ranges.push(c);
        }
        ranges.sort();
        assert_eq!(ranges.0, [(1, 3), (5, 8), (20, 20)]);
    }

    #[test]
    fn an_outline_needs_three_points() {
        let start = PathElement::MoveTo { x: 0.0, y: 0.0 };
        let line = |x, y| PathElement::LineTo { x, y };
        let point = [start, PathElement::Close];
        // The corners of its picture, as "Apple Color Emoji" has them, and a line and back
        let corner = PathElement::MoveTo { x: 800.0, y: 800.0 };
        let corners = [start, PathElement::Close, corner, PathElement::Close];
        let back = [start, line(9.0, 9.0), line(0.0, 0.0), PathElement::Close];
        for path in [&[][..], &point, &corners, &back] {
            assert!(!encloses_anything(path), "{path:?}");
        }
        let lens = PathElement::QuadTo {
            cx0: 5.0,
            cy0: 5.0,
            x: 9.0,
            y: 0.0,
        };
        for path in [
            &[start, line(9.0, 0.0), line(9.0, 9.0)][..],
            &[start, PathElement::Close, corner, lens],
        ] {
            assert!(encloses_anything(path), "{path:?}");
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
            all: Ranges(vec![(0xF041, 0xF041)]),
            ..coverage(true)
        };
        assert!(pictures.shows('A') && !pictures.contains('A') && !pictures.shows('B'));
    }
}
