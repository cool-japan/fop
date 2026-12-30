//! Outlines of glyphs, for output without fonts

use crate::embed::damaged;
use crate::{EmbedError, GlyphId, LoadedFace};
use read_fonts::model::glyph::outline::{DrawMemory, DrawOptions, PathElement};

/// Receives the outline of a glyph
///
/// All numbers are font units, with y upwards from the baseline. The path is
/// filled by the rule "nonzero".
pub trait OutlinePen {
    /// Starts a contour.
    fn move_to(&mut self, x: f32, y: f32);
    /// A straight line from the last point
    fn line_to(&mut self, x: f32, y: f32);
    /// A quadratic curve with one control point, then its end
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32);
    /// A cubic curve with two control points, then its end
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32);
    /// Ends the contour with a line to its start.
    fn close(&mut self);
}

/// Outline for raster output and paths. False when the font has none for the
/// glyph.
///
/// That is the case for a space, for a glyph that the font does not have, and
/// for a damaged one, which [`checked_outline`] tells apart. The pen receives nothing then. A variable font gives the
/// outline of its default instance.
pub fn outline(face: &LoadedFace, glyph: GlyphId, pen: &mut dyn OutlinePen) -> bool {
    checked_outline(face, glyph, pen).unwrap_or(false)
}

/// Like [`outline`], but a glyph whose outline cannot be read is an error. The licence of
/// the font does not matter.
///
/// # Errors
///
/// [`EmbedError::Damaged`]
pub fn checked_outline(
    face: &LoadedFace,
    glyph: GlyphId,
    pen: &mut dyn OutlinePen,
) -> Result<bool, EmbedError> {
    let font = face.font();
    if u32::from(glyph.0) >= font.num_glyphs() {
        return Ok(false);
    }
    let Some(glyph) = font.outline_glyphs().get(glyph.0.into()) else {
        return Ok(false);
    };
    // An error can come after the first contours.
    let mut path: Vec<PathElement> = Vec::new();
    let drawn = glyph.draw(&DrawOptions::new(), DrawMemory::Scratch, &mut path);
    if let Err(error) = drawn {
        return Err(damaged(error.to_string()));
    }
    if path.is_empty() {
        return Ok(false);
    }
    for element in path {
        match element {
            PathElement::MoveTo { x, y } => pen.move_to(x, y),
            PathElement::LineTo { x, y } => pen.line_to(x, y),
            PathElement::QuadTo { cx0, cy0, x, y } => pen.quad_to(cx0, cy0, x, y),
            PathElement::CurveTo {
                cx0,
                cy0,
                cx1,
                cy1,
                x,
                y,
            } => pen.curve_to(cx0, cy0, cx1, cy1, x, y),
            PathElement::Close => pen.close(),
        }
    }
    Ok(true)
}
