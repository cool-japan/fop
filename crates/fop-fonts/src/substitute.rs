//! Fonts to draw the standard 14 fonts with

use crate::matching::Style;
use crate::{FaceId, FaceRecord, FontKey, FontSet, Slant, Stretch};
use fop_types::font_metrics::StandardFont;

/// A font to draw a standard font with, where no viewer supplies it (raster).
///
/// Best is a font that was made with the same widths, such as Liberation. If
/// there is none, it is a font with the letters in question, chosen by serifs,
/// fixed pitch, slant and weight. Its glyphs have other widths, so the output has
/// to scale each to the standard width. `None` if no font has the letters.
///
/// Permission to embed is not needed, since the output contains pixels only. The
/// search can read the characters of many fonts: keep the result.
#[must_use = "the result should be used"]
pub fn standard_substitute(set: &FontSet, font: StandardFont) -> Option<FaceId> {
    set.compatible(font, |_| true)
        .or_else(|| similar(set, font))
}

fn similar(set: &FontSet, font: StandardFont) -> Option<FaceId> {
    let symbols = match font {
        StandardFont::Symbol => "αβΩ∑∞≤",
        StandardFont::ZapfDingbats => "✁✓✿❶➔",
        _ => "",
    };
    let style = Style {
        weight: if font.name().contains("Bold") {
            700
        } else {
            400
        },
        slant: match font.name() {
            name if name.contains("Oblique") => Slant::Oblique,
            name if name.contains("Italic") => Slant::Italic,
            _ => Slant::Normal,
        },
        stretch: Stretch::Normal,
    };
    let has_letters = |face: &FaceRecord| {
        let coverage = face.coverage();
        let letters = 'A'..='Z';
        if symbols.is_empty() {
            letters
                .chain('a'..='z')
                .chain('0'..='9')
                .all(|c| coverage.contains(c))
        } else {
            symbols.chars().all(|c| coverage.contains(c))
        }
    };
    let mut faces: Vec<_> = set
        .faces()
        .filter(|(_, face)| !face.is_placeholder())
        .collect();
    faces.sort_by_key(|(id, face)| {
        let serifs = face.serif.is_some_and(|serif| serif != font.is_serif());
        (serifs, style.distance(face), *id)
    });
    let mut with_letters = faces.into_iter().filter(|(_, face)| has_letters(face));
    let first = with_letters.next()?;
    if font.is_symbolic() || pitch(set, first.0) == font.is_fixed_pitch() {
        return Some(first.0);
    }
    // The pitch matters more than the serifs, but it may exist in no font.
    let same_pitch = with_letters.find(|(id, _)| pitch(set, *id) == font.is_fixed_pitch());
    Some(same_pitch.unwrap_or(first).0)
}

fn pitch(set: &FontSet, face: FaceId) -> bool {
    set.metrics(FontKey::Face(face)).fixed_pitch
}
