//! Gradients in the form that all formats can paint

use super::super::{apply, bounds, concat, inverse, Frame, Matrix};
use fop_types::Color;

/// Most stops of a gradient that is written out where it repeats itself. Beyond that its
/// lines are too fine to see.
const MAX_STOPS: usize = 2048;

/// Pieces between two stops whose colours are mixed in linear light
const PIECES: u32 = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Spread {
    Pad,
    Reflect,
    Repeat,
}

/// Where the first and the last colour of a gradient are
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Course {
    /// From (0, 0) to (1, 0)
    Linear,
    /// From this circle, with the centre `x`, `y` and the radius, to the one with the radius 1
    /// around (0, 0)
    Radial(f64, f64, f64),
}

/// A gradient, in coordinates in which it has a size of 1
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Gradient {
    pub course: Course,
    /// From 0 to 1, not less than two
    pub stops: Vec<(f64, Color)>,
    pub spread: Spread,
    /// From these coordinates to those of the shape
    pub matrix: Matrix,
}

/// The visible part of a gradient, which repeats nothing
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Unrolled {
    /// `x`, `y` and the radius of the first and the last circle; for a linear gradient the
    /// points, with a radius of 0
    pub from: [f64; 3],
    pub to: [f64; 3],
    pub stops: Vec<(f64, Color)>,
}

impl Gradient {
    /// `None` if it has no size. Then the last colour is everywhere.
    pub fn new(paint: &usvg::Paint, opacity: f64) -> Option<Self> {
        let (course, base) = match paint {
            usvg::Paint::LinearGradient(linear) => {
                let [x1, y1, x2, y2] =
                    [linear.x1(), linear.y1(), linear.x2(), linear.y2()].map(f64::from);
                let (dx, dy) = (x2 - x1, y2 - y1);
                (Course::Linear, [dx, dy, -dy, dx, x1, y1])
            }
            usvg::Paint::RadialGradient(radial) => {
                let r = f64::from(radial.r().get());
                let (cx, cy) = (f64::from(radial.cx()), f64::from(radial.cy()));
                let part = |value: f32, center: f64| (f64::from(value) - center) / r;
                let first = f64::from(radial.fr().get()) / r;
                let course = Course::Radial(part(radial.fx(), cx), part(radial.fy(), cy), first);
                (course, [r, 0.0, 0.0, r, cx, cy])
            }
            _ => return None,
        };
        let known: &usvg::BaseGradient = match paint {
            usvg::Paint::LinearGradient(linear) => linear,
            usvg::Paint::RadialGradient(radial) => radial,
            _ => return None,
        };
        let matrix = concat(base, super::matrix(known.transform()));
        inverse(matrix)?;
        let is_linear = known.color_interpolation() == usvg::ColorInterpolation::LinearRGB;
        Some(Self {
            course,
            stops: stops(known.stops(), opacity, is_linear),
            spread: match known.spread_method() {
                usvg::SpreadMethod::Pad => Spread::Pad,
                usvg::SpreadMethod::Reflect => Spread::Reflect,
                usvg::SpreadMethod::Repeat => Spread::Repeat,
            },
            matrix,
        })
    }

    pub fn is_opaque(&self) -> bool {
        self.stops.iter().all(|(_, color)| color.a == 255)
    }

    /// The same with other colours
    pub fn map(&self, color: impl Fn(Color) -> Color) -> Self {
        let stops = self.stops.iter().map(|&(at, of)| (at, color(of)));
        Self {
            stops: stops.collect(),
            ..self.clone()
        }
    }

    /// Everything that can be seen in `area`, whose coordinates are those of `matrix`,
    /// without a repetition
    pub fn unrolled(&self, matrix: Matrix, area: Frame) -> Unrolled {
        let (first, last) = match self.spread {
            Spread::Pad => (0, 1),
            _ => self.periods(matrix, area).unwrap_or((0, 1)),
        };
        let at = |t: f64| match self.course {
            Course::Linear => [t, 0.0, 0.0],
            Course::Radial(x, y, r) => [x * (1.0 - t), y * (1.0 - t), (r + (1.0 - r) * t).max(0.0)],
        };
        let (from, to) = (at(first as f64), at(last as f64));
        let count = usize::try_from(last - first).unwrap_or(1).max(1);
        if count == 1 && self.spread == Spread::Pad {
            return Unrolled {
                from,
                to,
                stops: self.stops.clone(),
            };
        }
        if count.saturating_mul(self.stops.len()) > MAX_STOPS {
            let mean = self.mean();
            return Unrolled {
                from,
                to,
                stops: vec![(0.0, mean), (1.0, mean)],
            };
        }
        let mut stops = Vec::with_capacity(count * self.stops.len());
        for number in 0..count {
            let period = first + number as i64;
            let is_backwards = self.spread == Spread::Reflect && period.rem_euclid(2) == 1;
            let place = |at: f64| (number as f64 + at) / count as f64;
            if is_backwards {
                let of = self.stops.iter().rev();
                stops.extend(of.map(|&(at, color)| (place(1.0 - at), color)));
            } else {
                stops.extend(self.stops.iter().map(|&(at, color)| (place(at), color)));
            }
        }
        Unrolled { from, to, stops }
    }

    /// The first and the last period in an area
    fn periods(&self, matrix: Matrix, area: Frame) -> Option<(i64, i64)> {
        let area = bounds(inverse(matrix)?, area);
        let (right, bottom) = (area.x + area.width, area.y + area.height);
        let whole = |t: f64| (t.abs() < 1e9).then_some(t as i64);
        match self.course {
            Course::Linear => {
                let first = whole((area.x + 1e-9).floor())?;
                Some((first, whole((right - 1e-9).ceil())?.max(first + 1)))
            }
            Course::Radial(x, y, r) => {
                let corners = [
                    (area.x, area.y),
                    (right, area.y),
                    (area.x, bottom),
                    (right, bottom),
                ];
                // The circles grow by a constant and move to the other side.
                let speed = 1.0 - r;
                let reach = |t: f64| {
                    let (cx, cy, radius) = (x * (1.0 - t), y * (1.0 - t), r + speed * t);
                    let distance = |&(px, py): &(f64, f64)| (px - cx).hypot(py - cy);
                    corners.iter().all(|corner| distance(corner) <= radius)
                };
                let mut last = 1.0;
                while !reach(last) {
                    last *= 2.0;
                    if last > MAX_STOPS as f64 {
                        break;
                    }
                }
                // Back to the smallest number that is enough
                let mut low = (last / 2.0_f64).floor();
                while last - low > 1.0 {
                    let middle = ((low + last) / 2.0).floor();
                    if reach(middle) {
                        last = middle;
                    } else {
                        low = middle;
                    }
                }
                let first = if r > 0.0 && speed > 0.0 {
                    whole((-r / speed).ceil())?
                } else {
                    0
                };
                Some((first, whole(last)?))
            }
        }
    }

    fn mean(&self) -> Color {
        let mut sums = [0.0; 4];
        for pair in self.stops.windows(2) {
            let width = pair[1].0 - pair[0].0;
            for (sum, (a, b)) in sums
                .iter_mut()
                .zip(parts(pair[0].1).into_iter().zip(parts(pair[1].1)))
            {
                *sum += width * (a + b) / 2.0;
            }
        }
        color(sums)
    }
}

fn parts(color: Color) -> [f64; 4] {
    [color.r, color.g, color.b, color.a].map(f64::from)
}

fn color(parts: [f64; 4]) -> Color {
    let [r, g, b, a] = parts.map(|part| part.round().clamp(0.0, 255.0) as u8);
    Color { r, g, b, a }
}

/// The light of a value of sRGB (IEC 61966-2-1), both from 0 to 255
pub(super) fn to_linear(value: f64) -> f64 {
    let value = value / 255.0;
    let light = if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    };
    light * 255.0
}

fn from_linear(light: f64) -> f64 {
    let light = light / 255.0;
    let value = if light <= 0.003_130_8 {
        light * 12.92
    } else {
        1.055 * light.powf(1.0 / 2.4) - 0.055
    };
    value * 255.0
}

/// Stops from 0 to 1. The formats mix colours in sRGB only, so between two stops of a
/// gradient in linear light come more.
fn stops(given: &[usvg::Stop], opacity: f64, is_linear: bool) -> Vec<(f64, Color)> {
    let mut stops: Vec<(f64, Color)> = Vec::with_capacity(given.len() + 2);
    for stop in given {
        let of = stop.color();
        let alpha = f64::from(stop.opacity().get()) * opacity * 255.0;
        let of = Color {
            r: of.red,
            g: of.green,
            b: of.blue,
            a: alpha.round().clamp(0.0, 255.0) as u8,
        };
        let at = f64::from(stop.offset().get());
        let before = stops.last().copied();
        if stops.is_empty() && at > 0.0 {
            stops.push((0.0, of));
        }
        if let Some((start, first)) = before.filter(|(_, first)| is_linear && *first != of) {
            let light = |color: Color| {
                let [r, g, b, a] = parts(color);
                [to_linear(r), to_linear(g), to_linear(b), a]
            };
            let (from, to) = (light(first), light(of));
            for piece in 1..PIECES {
                let part = f64::from(piece) / f64::from(PIECES);
                let mix = |index: usize| from[index] + (to[index] - from[index]) * part;
                let [r, g, b] = [0, 1, 2].map(|index| from_linear(mix(index)));
                stops.push((start + (at - start) * part, color([r, g, b, mix(3)])));
            }
        }
        stops.push((at, of));
    }
    let last = stops.last().copied().unwrap_or((0.0, Color::BLACK));
    if last.0 < 1.0 || stops.len() < 2 {
        stops.push((1.0, last.1));
    }
    stops
}

/// The box around a path of points, with some room
pub(super) fn around(points: impl Iterator<Item = (f64, f64)>, room: f64) -> Option<Frame> {
    let start = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    let [left, top, right, bottom] = points.fold(start, |[l, t, r, b], (x, y)| {
        [l.min(x), t.min(y), r.max(x), b.max(y)]
    });
    let size = (right - left + 2.0 * room, bottom - top + 2.0 * room);
    (left <= right).then(|| Frame::new(left - room, top - room, size.0, size.1))
}

/// How much larger a matrix makes everything, on average
pub(super) fn scale_of([a, b, c, d, ..]: Matrix) -> f64 {
    (a * d - b * c).abs().sqrt()
}

/// Whether a matrix only moves, turns, mirrors and scales alike in all directions
pub(super) fn keeps_shapes([a, b, c, d, ..]: Matrix) -> bool {
    let size = a.abs().max(b.abs()).max(c.abs()).max(d.abs());
    let is_small = |value: f64| value.abs() <= size * 1e-6;
    is_small(a - d) && is_small(b + c) || is_small(a + d) && is_small(b - c)
}

/// The unit square as a frame, and the matrix from there
pub(super) fn unit_square(matrix: Matrix) -> (Frame, Option<Matrix>) {
    let [a, b, c, d, e, f] = matrix;
    if b == 0.0 && c == 0.0 && a > 0.0 && d > 0.0 {
        return (Frame::new(e, f, a, d), None);
    }
    let (width, height) = (a.hypot(b), c.hypot(d));
    let turn = [a / width, b / width, c / height, d / height, e, f];
    let is_flat = !turn.iter().all(|part| part.is_finite());
    let turn = if is_flat { [0.0; 6] } else { turn };
    (Frame::new(0.0, 0.0, width, height), Some(turn))
}

/// The box around the unit square after a matrix
pub(super) fn square_bounds(matrix: Matrix) -> Frame {
    let corners = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)];
    let points = corners.map(|corner| apply(matrix, corner)).into_iter();
    around(points, 0.0).unwrap_or(Frame::new(0.0, 0.0, 0.0, 0.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Color = Color {
        r: 255,
        g: 0,
        b: 0,
        a: 255,
    };

    fn gradient(course: Course, spread: Spread) -> Gradient {
        Gradient {
            course,
            stops: vec![(0.0, Color::BLACK), (1.0, RED)],
            spread,
            // 10 units long
            matrix: [10.0, 0.0, 0.0, 10.0, 0.0, 0.0],
        }
    }

    fn offsets(unrolled: &Unrolled) -> Vec<(f64, u8)> {
        let stops = unrolled.stops.iter();
        stops.map(|(at, color)| (*at, color.r)).collect()
    }

    /// From -10 to 20 there are three periods of 10.
    #[test]
    fn repeated_gradients_are_written_out() {
        let area = Frame::new(-10.0, 0.0, 30.0, 5.0);
        let of = gradient(Course::Linear, Spread::Repeat);
        let all = of.unrolled(of.matrix, area);
        assert_eq!((all.from, all.to), ([-1.0, 0.0, 0.0], [2.0, 0.0, 0.0]));
        let third = 1.0 / 3.0;
        assert_eq!(
            offsets(&all),
            [
                (0.0, 0),
                (third, 255),
                (third, 0),
                (2.0 * third, 255),
                (2.0 * third, 0),
                (1.0, 255)
            ]
        );
        let of = gradient(Course::Linear, Spread::Reflect);
        let all = of.unrolled(of.matrix, area);
        assert_eq!(
            offsets(&all),
            [
                (0.0, 255),
                (third, 0),
                (third, 0),
                (2.0 * third, 255),
                (2.0 * third, 255),
                (1.0, 0)
            ]
        );
        let of = gradient(Course::Linear, Spread::Pad);
        assert_eq!(
            offsets(&of.unrolled(of.matrix, area)),
            [(0.0, 0), (1.0, 255)]
        );
    }

    /// The corner (30, 40) is 50 from the centre: five circles of 10.
    #[test]
    fn circles_reach_the_corners() {
        let of = gradient(Course::Radial(0.0, 0.0, 0.0), Spread::Repeat);
        let all = of.unrolled(of.matrix, Frame::new(0.0, 0.0, 30.0, 40.0));
        assert_eq!((all.from, all.to), ([0.0; 3], [0.0, 0.0, 5.0]));
        // A first circle of half the size leaves room for one more inside.
        let of = gradient(Course::Radial(0.0, 0.0, 0.5), Spread::Repeat);
        let all = of.unrolled(of.matrix, Frame::new(0.0, 0.0, 9.0, 1.0));
        assert_eq!((all.from, all.to), ([0.0; 3], [0.0, 0.0, 1.0]));
    }

    #[test]
    fn too_fine_gradients_have_one_colour() {
        let of = gradient(Course::Linear, Spread::Repeat);
        let all = of.unrolled(of.matrix, Frame::new(0.0, 0.0, 1e6, 1.0));
        assert_eq!(offsets(&all), [(0.0, 128), (1.0, 128)]);
    }

    /// Half the light of white has the value 188 (IEC 61966-2-1).
    #[test]
    fn light_is_not_the_value() {
        assert_eq!(from_linear(127.5).round(), 188.0);
        assert_eq!(to_linear(188.0).round(), 128.0);
    }

    #[test]
    fn matrices_are_told_apart() {
        assert!(keeps_shapes([0.0, 2.0, -2.0, 0.0, 5.0, 5.0]));
        assert!(keeps_shapes([2.0, 0.0, 0.0, -2.0, 0.0, 0.0]));
        assert!(!keeps_shapes([2.0, 0.0, 0.0, 3.0, 0.0, 0.0]));
        assert_eq!(scale_of([2.0, 0.0, 0.0, 8.0, 0.0, 0.0]), 4.0);
    }
}
