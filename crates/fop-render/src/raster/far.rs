//! Paths that go far beyond the page. The painter calculates with numbers that are too small
//! for them.

use std::borrow::Cow;
use tiny_skia::{Path, PathBuilder, PathSegment, Rect};

/// Up to here, in pixels, the painter has no trouble.
const NEAR: f32 = 30_000.0;

/// Most lines for a curve that is cut
const PIECES: usize = 200;

/// About so many lines for all curves of a path, if there are not more of them
const LINES: usize = 400_000;

type Point = (f64, f64);

/// The path without what is far outside of a page of this size. `None` if nothing is left.
///
/// The part on the page is the same for both rules of filling, because the cut goes along
/// the edges of a rectangle around the page.
pub(super) fn cut(path: &Path, (width, height): (u32, u32)) -> Option<Cow<'_, Path>> {
    let side = NEAR.max(2.0 * width.max(height) as f32);
    let edges = Rect::from_ltrb(-side, -side, side, side)?;
    let bounds = path.bounds();
    // A comparison with an infinite number is right, too.
    let is_near = bounds.left() >= edges.left()
        && bounds.top() >= edges.top()
        && bounds.right() <= edges.right()
        && bounds.bottom() <= edges.bottom();
    if is_near {
        return Some(Cow::Borrowed(path));
    }
    let mut out = PathBuilder::new();
    for outline in outlines(path) {
        add(&mut out, outline, side.into());
    }
    out.finish().map(Cow::Owned)
}

/// The outlines of a path as polygons
fn outlines(path: &Path) -> Vec<Vec<Point>> {
    let mut outlines: Vec<Vec<Point>> = Vec::new();
    let point = |p: tiny_skia::Point| (f64::from(p.x), f64::from(p.y));
    let pieces = (LINES / path.len().max(1)).clamp(1, PIECES) as u32;
    for segment in path.segments() {
        if let PathSegment::MoveTo(p) = segment {
            outlines.push(vec![point(p)]);
            continue;
        }
        let Some(outline) = outlines.last_mut() else {
            continue;
        };
        let start = outline.last().copied().unwrap_or_default();
        let mut curve = |points: [Point; 4]| {
            for piece in 1..=pieces {
                let t = f64::from(piece) / f64::from(pieces);
                let s = 1.0 - t;
                let parts = [s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t];
                let sum = |of: fn(&Point) -> f64| -> f64 {
                    points.iter().zip(parts).map(|(p, part)| of(p) * part).sum()
                };
                outline.push((sum(|p| p.0), sum(|p| p.1)));
            }
        };
        match segment {
            PathSegment::MoveTo(_) => {}
            PathSegment::LineTo(p) => outline.push(point(p)),
            PathSegment::QuadTo(a, p) => {
                let (a, p) = (point(a), point(p));
                let mix = |from: Point| {
                    let part = |from: f64, to: f64| from + (to - from) * 2.0 / 3.0;
                    (part(from.0, a.0), part(from.1, a.1))
                };
                curve([start, mix(start), mix(p), p]);
            }
            PathSegment::CubicTo(a, b, p) => curve([start, point(a), point(b), point(p)]),
            PathSegment::Close => {
                // What follows without a new start begins there.
                let first = outline.first().copied().unwrap_or_default();
                outlines.push(vec![first]);
            }
        }
    }
    outlines
}

/// Adds what is left of a polygon inside of a square (Sutherland and Hodgman).
fn add(out: &mut PathBuilder, mut polygon: Vec<Point>, side: f64) {
    // Each edge as the distance from it, which is positive inside
    let distances: [fn(Point, f64) -> f64; 4] = [
        |p, side| p.0 + side,
        |p, side| side - p.0,
        |p, side| p.1 + side,
        |p, side| side - p.1,
    ];
    for distance in distances {
        let mut cut = Vec::with_capacity(polygon.len() + 4);
        for (number, &to) in polygon.iter().enumerate() {
            let before = number.checked_sub(1).unwrap_or(polygon.len() - 1);
            let from = polygon[before];
            let (a, b) = (distance(from, side), distance(to, side));
            if (a < 0.0) != (b < 0.0) {
                let part = a / (a - b);
                cut.push((
                    from.0 + (to.0 - from.0) * part,
                    from.1 + (to.1 - from.1) * part,
                ));
            }
            if b >= 0.0 {
                cut.push(to);
            }
        }
        polygon = cut;
    }
    let is_finite = |p: &Point| p.0.is_finite() && p.1.is_finite();
    if polygon.len() < 3 || !polygon.iter().all(is_finite) {
        return;
    }
    for (number, (x, y)) in polygon.into_iter().enumerate() {
        // Errors of rounding must not lead outside again.
        let [x, y] = [x, y].map(|part| part.clamp(-side, side) as f32);
        if number == 0 {
            out.move_to(x, y);
        } else {
            out.line_to(x, y);
        }
    }
    out.close();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn polygon(points: &[(f32, f32)]) -> Path {
        let mut path = PathBuilder::new();
        path.move_to(points[0].0, points[0].1);
        for &(x, y) in &points[1..] {
            path.line_to(x, y);
        }
        path.close();
        path.finish().expect("test: a path")
    }

    /// The diagonal from (-1e9, -1e9) to (1e9, 1e9) goes through the corners of the square.
    #[test]
    fn far_corners_are_cut_off() {
        let triangle = polygon(&[(-1e9, -1e9), (1e9, 1e9), (-1e9, 1e9)]);
        let cut = cut(&triangle, (200, 100)).expect("test: a path");
        let mut corners: Vec<(i32, i32)> = cut
            .points()
            .iter()
            .map(|p| (p.x.round() as i32, p.y.round() as i32))
            .collect();
        corners.sort_unstable();
        corners.dedup();
        let side = 30_000;
        assert_eq!(corners, [(-side, -side), (-side, side), (side, side)]);
    }

    #[test]
    fn near_paths_stay_and_others_vanish() {
        let near = polygon(&[(0.0, 0.0), (500.0, 0.0), (0.0, 9.0)]);
        assert_eq!(cut(&near, (200, 100)), Some(Cow::Borrowed(&near)));
        let outside = polygon(&[(1e8, 0.0), (2e8, 0.0), (1e8, 9.0)]);
        assert_eq!(cut(&outside, (200, 100)), None);
    }
}
