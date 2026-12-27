//! Limits path coordinates to the surroundings of the page
//!
//! tiny-skia computes in 16.16 fixed point and overflows for coordinates that a
//! PDF may well contain. Whatever is far outside of the page is therefore cut
//! off before a path is drawn.

use tiny_skia::{Path, PathBuilder, PathSegment};

/// Paths that stay within this distance of the page, in pixels, are not changed.
const TOLERATED: f32 = 1000.0;

/// Longer paths are cut off at this distance from the page, in pixels.
const MARGIN: f64 = 100.0;

/// Largest distance of a line from the curve that it replaces, in pixels
const FLATNESS: f64 = 0.05;

/// Deepest subdivision of a curve. Each level halves its size, from at most
/// 2^128 pixels.
const MAX_DEPTH: u32 = 140;

type Point = (f64, f64);

/// Whether a path that reaches `reach` pixels beyond its bounds is near enough
/// to a page of the given size
pub(crate) fn is_near_page(path: &Path, reach: f32, (width, height): (u32, u32)) -> bool {
    let bounds = path.bounds();
    let slack = TOLERATED - reach;
    bounds.left() >= -slack
        && bounds.top() >= -slack
        && bounds.right() <= width as f32 + slack
        && bounds.bottom() <= height as f32 + slack
}

/// Cut off the parts of a filled area that are far outside of the page. The
/// winding number of every point of the page stays the same. `None` if nothing
/// is left.
pub(crate) fn limit_to_page(path: Path, page: (u32, u32)) -> Option<Path> {
    if is_near_page(&path, 0.0, page) {
        return Some(path);
    }
    let region = Region {
        low: (-MARGIN, -MARGIN),
        high: (f64::from(page.0) + MARGIN, f64::from(page.1) + MARGIN),
    };
    let mut out = PathBuilder::new();
    let mut contour: Vec<Point> = Vec::new();
    for segment in path.segments() {
        let current = contour.last().copied().unwrap_or_default();
        match segment {
            PathSegment::MoveTo(p) => {
                region.push_clipped(&mut contour, &mut out);
                contour.push(point(p));
            }
            PathSegment::LineTo(p) => contour.push(point(p)),
            PathSegment::QuadTo(p1, p2) => {
                let (p1, p2) = (point(p1), point(p2));
                // The same curve as a cubic one
                let toward = |a: Point| (a.0 + (p1.0 - a.0) / 1.5, a.1 + (p1.1 - a.1) / 1.5);
                let curve = [current, toward(current), toward(p2), p2];
                region.flatten(curve, 0, &mut contour);
            }
            PathSegment::CubicTo(p1, p2, p3) => {
                region.flatten([current, point(p1), point(p2), point(p3)], 0, &mut contour);
            }
            PathSegment::Close => {
                // A segment after this one starts at the first point again.
                let start = contour.first().copied();
                region.push_clipped(&mut contour, &mut out);
                contour.extend(start);
            }
        }
    }
    region.push_clipped(&mut contour, &mut out);
    out.finish()
}

fn point(p: tiny_skia::Point) -> Point {
    (f64::from(p.x), f64::from(p.y))
}

fn midpoint(a: Point, b: Point) -> Point {
    ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0)
}

/// The part of the plane that is kept
struct Region {
    low: Point,
    high: Point,
}

impl Region {
    /// Whether all points are beyond the same side of the region
    fn misses(&self, points: &[Point]) -> bool {
        points.iter().all(|p| p.0 < self.low.0)
            || points.iter().all(|p| p.0 > self.high.0)
            || points.iter().all(|p| p.1 < self.low.1)
            || points.iter().all(|p| p.1 > self.high.1)
    }

    /// Append a cubic curve, without its first point, as lines
    fn flatten(&self, curve: [Point; 4], depth: u32, out: &mut Vec<Point>) {
        let [p0, p1, p2, p3] = curve;
        // Distance of the control points from where they are on a straight line
        let bend = |a: Point, b: Point, c: Point| {
            (a.0 - 2.0 * b.0 + c.0)
                .abs()
                .max((a.1 - 2.0 * b.1 + c.1).abs())
        };
        let is_flat = bend(p0, p1, p2).max(bend(p1, p2, p3)) < FLATNESS;
        // Beyond one side, the line has the same effect as the curve.
        if is_flat || depth >= MAX_DEPTH || self.misses(&curve) {
            out.push(p3);
            return;
        }
        let (a, b, c) = (midpoint(p0, p1), midpoint(p1, p2), midpoint(p2, p3));
        let (d, e) = (midpoint(a, b), midpoint(b, c));
        let middle = midpoint(d, e);
        self.flatten([p0, a, d, middle], depth + 1, out);
        self.flatten([middle, e, c, p3], depth + 1, out);
    }

    /// Clip a closed polygon at each side in turn (Sutherland and Hodgman) and
    /// append it to `out`. Clears `contour`.
    fn push_clipped(&self, contour: &mut Vec<Point>, out: &mut PathBuilder) {
        let mut polygon = std::mem::take(contour);
        clip_side(&mut polygon, |p| p.0 - self.low.0, |p| (self.low.0, p.1));
        clip_side(&mut polygon, |p| self.high.0 - p.0, |p| (self.high.0, p.1));
        clip_side(&mut polygon, |p| p.1 - self.low.1, |p| (p.0, self.low.1));
        clip_side(&mut polygon, |p| self.high.1 - p.1, |p| (p.0, self.high.1));
        let mut points = polygon.iter().map(|p| (p.0 as f32, p.1 as f32));
        if let Some((x, y)) = points.next() {
            out.move_to(x, y);
            points.for_each(|(x, y)| out.line_to(x, y));
            out.close();
        }
    }
}

/// Keep the part of a polygon where `distance` is not negative. `snap` moves a
/// point onto the side, because an intersection computed from huge coordinates
/// is far from exact.
fn clip_side(
    polygon: &mut Vec<Point>,
    distance: impl Fn(Point) -> f64,
    snap: impl Fn(Point) -> Point,
) {
    let Some(&last) = polygon.last() else {
        return;
    };
    let mut out = Vec::with_capacity(polygon.len() + 4);
    let mut previous = (last, distance(last));
    for &p in polygon.iter() {
        let current = (p, distance(p));
        if (previous.1 >= 0.0) != (current.1 >= 0.0) {
            let t = previous.1 / (previous.1 - current.1);
            let (a, b) = (previous.0, current.0);
            out.push(snap((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)));
        }
        if current.1 >= 0.0 {
            out.push(p);
        }
        previous = current;
    }
    *polygon = out;
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: (u32, u32) = (100, 80);

    fn fill(path: &Path, rule: tiny_skia::FillRule) -> Vec<u8> {
        let mut mask = tiny_skia::Mask::new(PAGE.0, PAGE.1).expect("test: mask");
        mask.fill_path(path, rule, false, tiny_skia::Transform::identity());
        mask.data().to_vec()
    }

    #[test]
    fn test_small_paths_are_unchanged() {
        let rect = tiny_skia::Rect::from_xywh(-50.0, 0.0, 500.0, 20.0).expect("test: rect");
        let path = PathBuilder::from_rect(rect);
        assert_eq!(limit_to_page(path.clone(), PAGE), Some(path));
    }

    /// Two overlapping curved shapes, far larger than the page: the pixels must
    /// not depend on where the path was cut off.
    #[test]
    fn test_pixels_do_not_change() {
        let mut builder = PathBuilder::new();
        builder.move_to(-3000.0, 40.0);
        builder.cubic_to(-1000.0, -2500.0, 1000.0, 2500.0, 3000.0, 30.0);
        builder.line_to(2500.0, 2000.0);
        builder.quad_to(50.0, -1500.0, -2500.0, 1800.0);
        builder.close();
        builder.move_to(20.0, -3000.0);
        builder.line_to(70.0, -3000.0);
        builder.line_to(60.0, 3000.0);
        builder.line_to(10.0, 3000.0);
        let path = builder.finish().expect("test: path");
        let limited = limit_to_page(path.clone(), PAGE).expect("test: visible");
        assert!(is_near_page(&limited, 0.0, PAGE));
        for rule in [tiny_skia::FillRule::Winding, tiny_skia::FillRule::EvenOdd] {
            let (a, b) = (fill(&path, rule), fill(&limited, rule));
            let different = a.iter().zip(&b).filter(|(a, b)| a != b).count();
            let filled = a.iter().filter(|&&value| value > 0).count();
            assert!(filled > 500 && filled < 7500, "{filled}");
            // Rounding may differ along the edges.
            assert!(different < 80, "{rule:?}: {different} pixels");
        }
    }

    #[test]
    fn test_extreme_coordinates() {
        let far = f32::MAX / 4.0;
        let mut builder = PathBuilder::new();
        builder.move_to(-far, -far);
        builder.cubic_to(far, -far, far, far, -far, far);
        builder.close();
        let path = builder.finish().expect("test: path");
        let limited = limit_to_page(path, PAGE).expect("test: visible");
        let mask = fill(&limited, tiny_skia::FillRule::Winding);
        assert!(mask.iter().all(|&value| value == 255));

        let mut builder = PathBuilder::new();
        builder.move_to(far, far);
        builder.line_to(far / 2.0, far);
        builder.line_to(far, far / 2.0);
        let path = builder.finish().expect("test: path");
        assert_eq!(limit_to_page(path, PAGE), None);
    }
}
