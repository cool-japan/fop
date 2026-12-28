//! Outlines of glyphs, for formats that cannot name the font.

use super::Segment;
use fop_fonts::{checked_outline, FontSubset, GlyphId, LoadedFace, OutlinePen};
use std::sync::Arc;

/// The shape of a glyph in font units, with y upwards from the baseline. It is filled
/// by the rule "nonzero", and it is empty for a space.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Drawing {
    pub segments: Vec<Segment>,
    /// Horizontal advance
    pub advance: f64,
}

impl Drawing {
    /// Left, bottom, right and top of a box around all points; zeros without any
    pub fn bounds(&self) -> [f64; 4] {
        let mut points = self
            .segments
            .iter()
            .flat_map(|segment| match *segment {
                Segment::Move(p) | Segment::Line(p) => vec![p],
                Segment::Curve(a, b, p) => vec![a, b, p],
                Segment::Close => Vec::new(),
            })
            .map(|(x, y)| [x, y, x, y]);
        let first = points.next().unwrap_or_default();
        points.fold(first, |[left, bottom, right, top], [x, y, ..]| {
            [left.min(x), bottom.min(y), right.max(x), top.max(y)]
        })
    }
}

/// The outline of a glyph that stands for `text`.
///
/// # Errors
///
/// The reason why there is none, if the glyph is damaged.
pub(crate) fn outline_of(
    face: &Arc<LoadedFace>,
    glyph: GlyphId,
    text: &str,
) -> Result<Drawing, String> {
    let mut pen = Pen::default();
    let is_drawn = checked_outline(face, glyph, &mut pen).map_err(|error| error.to_string())?;
    // Other damage, as of the tables that say where the outline is, is known to the
    // subset, if the font allows one.
    if !is_drawn && !text.chars().all(char::is_whitespace) {
        let subset = FontSubset::new(Arc::clone(face));
        let damaged = subset.map(|mut subset| subset.damaged_glyphs(&[glyph]));
        if let Some((_, error)) = damaged.unwrap_or_default().into_iter().next() {
            return Err(error.to_string());
        }
    }
    Ok(Drawing {
        segments: pen.segments,
        advance: face.advance(glyph).into(),
    })
}

#[derive(Default)]
struct Pen {
    segments: Vec<Segment>,
    at: (f64, f64),
}

fn point(x: f32, y: f32) -> (f64, f64) {
    (x.into(), y.into())
}

impl OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.at = point(x, y);
        self.segments.push(Segment::Move(self.at));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.at = point(x, y);
        self.segments.push(Segment::Line(self.at));
    }

    /// PostScript has cubic curves only; this one has the same shape.
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (control, end) = (point(x1, y1), point(x, y));
        let towards = |from: (f64, f64)| {
            let part = |from: f64, to: f64| from + (to - from) * 2.0 / 3.0;
            (part(from.0, control.0), part(from.1, control.1))
        };
        let segment = Segment::Curve(towards(self.at), towards(end), end);
        self.segments.push(segment);
        self.at = end;
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.at = point(x, y);
        let segment = Segment::Curve(point(x1, y1), point(x2, y2), self.at);
        self.segments.push(segment);
    }

    fn close(&mut self) {
        self.segments.push(Segment::Close);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The middle of a quadratic curve is (p0 + 2 p1 + p2) / 4, that of a cubic one
    /// (p0 + 3 p1 + 3 p2 + p3) / 8.
    #[test]
    fn quadratic_curves_keep_their_shape() {
        let mut pen = Pen::default();
        pen.move_to(0.0, 0.0);
        pen.quad_to(30.0, 60.0, 90.0, 0.0);
        pen.close();
        let Segment::Curve(a, b, end) = pen.segments[1] else {
            panic!("test: a curve");
        };
        assert_eq!((a, b, end), ((20.0, 40.0), (50.0, 40.0), (90.0, 0.0)));
        let middle = (3.0 * (a.0 + b.0) + end.0) / 8.0;
        assert_eq!(middle, (60.0 + 90.0) / 4.0);
        let drawing = Drawing {
            segments: pen.segments,
            advance: 90.0,
        };
        // Of the control points
        assert_eq!(drawing.bounds(), [0.0, 0.0, 90.0, 40.0]);
        assert_eq!(Drawing::default().bounds(), [0.0; 4]);
    }
}
