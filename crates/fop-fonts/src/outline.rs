//! Outlines of glyphs, for output without fonts

use crate::{GlyphId, LoadedFace};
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
/// for a damaged one. The pen receives nothing then. A variable font gives the
/// outline of its default instance.
pub fn outline(face: &LoadedFace, glyph: GlyphId, pen: &mut dyn OutlinePen) -> bool {
    let font = face.font();
    if u32::from(glyph.0) >= font.num_glyphs() {
        return false;
    }
    let Some(glyph) = font.outline_glyphs().get(glyph.0.into()) else {
        return false;
    };
    // An error can come after the first contours.
    let mut path: Vec<PathElement> = Vec::new();
    let drawn = glyph.draw(&DrawOptions::new(), DrawMemory::Scratch, &mut path);
    if drawn.is_err() || path.is_empty() {
        return false;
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
    true
}
