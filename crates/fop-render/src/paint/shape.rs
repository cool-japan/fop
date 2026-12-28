//! Backgrounds, borders and rules as simple shapes.

use super::Frame;
use fop_layout::area::BorderStyle;
use fop_types::Color;

type Point = (f64, f64);

/// Part of a path.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Segment {
    Move(Point),
    Line(Point),
    /// A cubic Bézier curve: two control points and the end.
    Curve(Point, Point, Point),
    Close,
}

#[cfg(feature = "raster")]
impl Segment {
    /// The segment with its points moved
    pub fn map(self, place: impl Fn(Point) -> Point) -> Self {
        match self {
            Self::Move(p) => Self::Move(place(p)),
            Self::Line(p) => Self::Line(place(p)),
            Self::Curve(a, b, p) => Self::Curve(place(a), place(b), place(p)),
            Self::Close => Self::Close,
        }
    }
}

/// How a line is interrupted.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Dash {
    Dashes {
        on: f64,
        off: f64,
    },
    /// Round dots, as wide as the line, with this distance between the centres.
    Dots {
        distance: f64,
    },
}

/// Something to be painted in one colour.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Shape {
    Rectangle {
        frame: Frame,
        color: Color,
    },
    /// A filled path. Where two parts of it overlap, there is a hole.
    Path {
        segments: Vec<Segment>,
        color: Color,
    },
    Line {
        from: Point,
        to: Point,
        width: f64,
        color: Color,
        dash: Dash,
    },
}

/// The background of an area with the given radii of the corners (top left,
/// top right, bottom right, bottom left).
pub(crate) fn background(frame: Frame, color: Color, radii: [f64; 4]) -> Shape {
    let radii = fitting_radii(frame, radii);
    if radii == [0.0; 4] {
        return Shape::Rectangle { frame, color };
    }
    let mut segments = Vec::new();
    rounded(frame, radii, &mut segments);
    Shape::Path { segments, color }
}

/// What is left of a box and of the radii of its corners without a border of these widths
/// (top, right, bottom, left)
pub(crate) fn inside(frame: Frame, widths: [f64; 4], radii: [f64; 4]) -> (Frame, [f64; 4]) {
    let [top, right, bottom, left] = widths;
    let inner = Frame::new(
        frame.x + left,
        frame.y + top,
        (frame.width - left - right).max(0.0),
        (frame.height - top - bottom).max(0.0),
    );
    let radii = fitting_radii(frame, radii);
    let widest = [
        left.max(top),
        right.max(top),
        right.max(bottom),
        left.max(bottom),
    ];
    let radii = std::array::from_fn(|corner| (radii[corner] - widest[corner]).max(0.0));
    (inner, radii)
}

/// Whether borders on all sides are painted as one ring without seams
fn is_one_ring(colors: [Color; 4], styles: [BorderStyle; 4]) -> bool {
    matches!(styles[0], BorderStyle::Solid | BorderStyle::Double)
        && colors.iter().all(|c| *c == colors[0])
        && styles.iter().all(|s| *s == styles[0])
}

/// Whether [`borders`] can make the corners round: there is no border, or it is one ring
pub(crate) fn can_be_round(widths: [f64; 4], colors: [Color; 4], styles: [BorderStyle; 4]) -> bool {
    let count = widths.iter().filter(|width| **width > 0.0).count();
    count == 0 || (count == 4 && is_one_ring(colors, styles))
}

/// Where a dotted line ends in a format whose dots are dashes of no length. It is a little
/// behind the last dot, which would be missing if the numbers of the file were rounded up.
pub(crate) fn end_of_dots(from: Point, to: Point, distance: f64) -> Point {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let length = dx.hypot(dy);
    if length <= 0.0 {
        return to;
    }
    let part = distance / 4.0 / length;
    (to.0 + dx * part, to.1 + dy * part)
}

/// The border of an area. The arrays are in the order top, right, bottom, left.
pub(crate) fn borders(
    frame: Frame,
    widths: [f64; 4],
    colors: [Color; 4],
    styles: [BorderStyle; 4],
    radii: [f64; 4],
) -> Vec<Shape> {
    let visible: [bool; 4] = std::array::from_fn(|i| {
        widths[i] > 0.0 && !matches!(styles[i], BorderStyle::None | BorderStyle::Hidden)
    });
    // A side that is not there takes no space from its neighbours.
    let widths: [f64; 4] = std::array::from_fn(|i| if visible[i] { widths[i] } else { 0.0 });

    if visible == [true; 4] && is_one_ring(colors, styles) {
        if colors[0].is_transparent() {
            return Vec::new();
        }
        // Without seams at the corners
        let radii = fitting_radii(frame, radii);
        return layers(styles[0], 0, colors[0])
            .into_iter()
            .map(|(from, to, color)| {
                let mut segments = Vec::new();
                for part in [from, to] {
                    let (inner, radii) = inside(frame, widths.map(|w| w * part), radii);
                    rounded(inner, radii, &mut segments);
                }
                Shape::Path { segments, color }
            })
            .collect();
    }

    (0..4)
        .filter(|&side| visible[side] && !colors[side].is_transparent())
        .flat_map(|side| border_side(frame, widths, side, styles[side], colors[side]))
        .collect()
}

fn border_side(
    frame: Frame,
    widths: [f64; 4],
    side: usize,
    style: BorderStyle,
    color: Color,
) -> Vec<Shape> {
    let Frame {
        x,
        y,
        width: w,
        height: h,
    } = frame;
    let [top, right, bottom, left] = widths;
    let thickness = widths[side];
    let half = thickness / 2.0;
    if matches!(style, BorderStyle::Dashed | BorderStyle::Dotted) {
        let (from, to) = match side {
            0 => ((x, y + half), (x + w, y + half)),
            1 => ((x + w - half, y), (x + w - half, y + h)),
            2 => ((x, y + h - half), (x + w, y + h - half)),
            _ => ((x + half, y), (x + half, y + h)),
        };
        let dotted = style == BorderStyle::Dotted;
        return interrupted_line(from, to, thickness, color, dotted)
            .into_iter()
            .collect();
    }
    // Corners of the border box and of the padding box, clockwise
    let outer = [(x, y), (x + w, y), (x + w, y + h), (x, y + h)];
    let inner = [
        (x + left, y + top),
        (x + w - right, y + top),
        (x + w - right, y + h - bottom),
        (x + left, y + h - bottom),
    ];
    let between = |corner: usize, part: f64| {
        let ((ox, oy), (ix, iy)) = (outer[corner % 4], inner[corner % 4]);
        (ox + (ix - ox) * part, oy + (iy - oy) * part)
    };
    let mitred = widths[(side + 1) % 4] > 0.0 || widths[(side + 3) % 4] > 0.0;
    layers(style, side, color)
        .into_iter()
        .map(|(from, to, color)| {
            let corners = [
                between(side, from),
                between(side + 1, from),
                between(side + 1, to),
                between(side, to),
            ];
            if mitred {
                polygon(&corners, color)
            } else {
                rectangle_around(&corners, color)
            }
        })
        .collect()
}

/// The strips a border consists of: where each begins and ends, as a part of
/// the width counted from outside, and its colour.
fn layers(style: BorderStyle, side: usize, color: Color) -> Vec<(f64, f64, Color)> {
    // The light comes from the top left.
    let lit = matches!(side, 0 | 3);
    let shade = |raised: bool| {
        if raised == lit {
            mix(color, 255, 1.0 / 3.0)
        } else {
            mix(color, 0, 1.0 / 3.0)
        }
    };
    match style {
        BorderStyle::Double => vec![(0.0, 1.0 / 3.0, color), (2.0 / 3.0, 1.0, color)],
        BorderStyle::Groove => vec![(0.0, 0.5, shade(false)), (0.5, 1.0, shade(true))],
        BorderStyle::Ridge => vec![(0.0, 0.5, shade(true)), (0.5, 1.0, shade(false))],
        BorderStyle::Inset => vec![(0.0, 1.0, shade(false))],
        BorderStyle::Outset => vec![(0.0, 1.0, shade(true))],
        _ => vec![(0.0, 1.0, color)],
    }
}

/// Mix `part` of black (0) or white (255) into a colour.
fn mix(color: Color, with: u8, part: f64) -> Color {
    let mix = |c: u8| (f64::from(c) * (1.0 - part) + f64::from(with) * part).round() as u8;
    Color {
        r: mix(color.r),
        g: mix(color.g),
        b: mix(color.b),
        a: color.a,
    }
}

/// The line of a rule leader, vertically in the middle of its area.
pub(crate) fn rule(frame: Frame, thickness: f64, style: &str, color: Color) -> Vec<Shape> {
    if thickness <= 0.0 || frame.width <= 0.0 || color.is_transparent() {
        return Vec::new();
    }
    let top = frame.y + (frame.height - thickness) / 2.0;
    let style = match style {
        "none" => return Vec::new(),
        "dashed" => BorderStyle::Dashed,
        "dotted" => BorderStyle::Dotted,
        "double" => BorderStyle::Double,
        "groove" => BorderStyle::Groove,
        "ridge" => BorderStyle::Ridge,
        _ => BorderStyle::Solid,
    };
    // The same as the top border of a box
    let frame = Frame::new(frame.x, top, frame.width, thickness);
    border_side(frame, [thickness, 0.0, 0.0, 0.0], 0, style, color)
}

/// A dashed or dotted line that begins and ends with a whole dash or dot.
/// `from` and `to` are its ends.
fn interrupted_line(
    from: Point,
    to: Point,
    width: f64,
    color: Color,
    dotted: bool,
) -> Option<Shape> {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let length = dx.hypot(dy);
    if length <= 0.0 {
        return None;
    }
    let along = |distance: f64| {
        let part = distance / length;
        (from.0 + dx * part, from.1 + dy * part)
    };
    Some(if dotted && length > width {
        let count = ((length - width) / (2.0 * width)).round().max(1.0);
        Shape::Line {
            from: along(width / 2.0),
            to: along(length - width / 2.0),
            width,
            color,
            dash: Dash::Dots {
                distance: (length - width) / count,
            },
        }
    } else {
        let on = (3.0 * width).min(length);
        let gaps = ((length - on) / (on + 2.0 * width)).round();
        let off = if gaps > 0.0 {
            (length - on) / gaps - on
        } else {
            0.0
        };
        if off <= 0.0 {
            // Too short for a gap
            let half = width / 2.0;
            let frame = if dy == 0.0 {
                Frame::new(from.0, from.1 - half, length, width)
            } else {
                Frame::new(from.0 - half, from.1, width, length)
            };
            return Some(Shape::Rectangle { frame, color });
        }
        Shape::Line {
            from,
            to,
            width,
            color,
            dash: Dash::Dashes { on, off },
        }
    })
}

fn polygon(corners: &[Point; 4], color: Color) -> Shape {
    let [first, rest @ ..] = corners;
    let mut segments = vec![Segment::Move(*first)];
    segments.extend(rest.iter().map(|p| Segment::Line(*p)));
    segments.push(Segment::Close);
    Shape::Path { segments, color }
}

fn rectangle_around(corners: &[Point; 4], color: Color) -> Shape {
    let (a, b) = (corners[0], corners[2]);
    Shape::Rectangle {
        frame: Frame::new(
            a.0.min(b.0),
            a.1.min(b.1),
            (a.0 - b.0).abs(),
            (a.1 - b.1).abs(),
        ),
        color,
    }
}

/// Make radii smaller where neighbours do not both fit on one side.
fn fitting_radii(frame: Frame, radii: [f64; 4]) -> [f64; 4] {
    let radii = radii.map(|r| r.max(0.0));
    let [tl, tr, br, bl] = radii;
    let factor = [
        (tl + tr, frame.width),
        (tr + br, frame.height),
        (br + bl, frame.width),
        (bl + tl, frame.height),
    ]
    .into_iter()
    .filter(|(sum, _)| *sum > 0.0)
    .map(|(sum, side)| (side / sum).max(0.0))
    .fold(1.0, f64::min);
    radii.map(|r| r * factor)
}

/// Append a rectangle with rounded corners.
fn rounded(frame: Frame, radii: [f64; 4], segments: &mut Vec<Segment>) {
    // Distance of the control points that comes closest to a quarter circle
    const KAPPA: f64 = 0.552_284_75;
    let (left, top) = (frame.x, frame.y);
    let (right, bottom) = (left + frame.width, top + frame.height);
    // Corner, direction of travel into it and out of it
    let corners = [
        ((left, top), (0.0, -1.0), (1.0, 0.0)),
        ((right, top), (1.0, 0.0), (0.0, 1.0)),
        ((right, bottom), (0.0, 1.0), (-1.0, 0.0)),
        ((left, bottom), (-1.0, 0.0), (0.0, -1.0)),
    ];
    for (i, ((cx, cy), before, after)) in corners.into_iter().enumerate() {
        let r = radii[i];
        let start = (cx - before.0 * r, cy - before.1 * r);
        segments.push(if i == 0 {
            Segment::Move(start)
        } else {
            Segment::Line(start)
        });
        if r > 0.0 {
            let c = r * (1.0 - KAPPA);
            segments.push(Segment::Curve(
                (cx - before.0 * c, cy - before.1 * c),
                (cx + after.0 * c, cy + after.1 * c),
                (cx + after.0 * r, cy + after.1 * r),
            ));
        }
    }
    segments.push(Segment::Close);
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOX: Frame = Frame {
        x: 10.0,
        y: 20.0,
        width: 100.0,
        height: 50.0,
    };
    const NONE: BorderStyle = BorderStyle::None;

    fn corners(shape: &Shape) -> Vec<Point> {
        match shape {
            Shape::Path { segments, .. } => segments
                .iter()
                .filter_map(|s| match s {
                    Segment::Move(p) | Segment::Line(p) => Some(*p),
                    _ => None,
                })
                .collect(),
            other => panic!("not a path: {other:?}"),
        }
    }

    fn sides(widths: [f64; 4], styles: [BorderStyle; 4]) -> Vec<Shape> {
        let colors = [Color::BLACK, Color::BLUE, Color::RED, Color::GREEN];
        borders(BOX, widths, colors, styles, [0.0; 4])
    }

    #[test]
    fn a_single_solid_side_is_a_rectangle_inside_the_box() {
        let shapes = sides([2.0; 4], [NONE, NONE, BorderStyle::Solid, NONE]);
        assert_eq!(
            shapes,
            [Shape::Rectangle {
                frame: Frame::new(10.0, 68.0, 100.0, 2.0),
                color: Color::RED
            }]
        );
    }

    #[test]
    fn corners_between_sides_are_mitred() {
        let shapes = sides([2.0, 4.0, 2.0, 4.0], [BorderStyle::Solid; 4]);
        assert_eq!(shapes.len(), 4);
        assert_eq!(
            corners(&shapes[0]),
            [(10.0, 20.0), (110.0, 20.0), (106.0, 22.0), (14.0, 22.0)]
        );
        assert_eq!(
            corners(&shapes[3]),
            [(10.0, 70.0), (10.0, 20.0), (14.0, 22.0), (14.0, 68.0)]
        );
    }

    #[test]
    fn a_uniform_border_is_one_frame() {
        let shapes = borders(
            BOX,
            [3.0; 4],
            [Color::RED; 4],
            [BorderStyle::Solid; 4],
            [0.0; 4],
        );
        assert_eq!(shapes.len(), 1);
        assert_eq!(
            corners(&shapes[0]),
            [
                (10.0, 20.0),
                (110.0, 20.0),
                (110.0, 70.0),
                (10.0, 70.0),
                (13.0, 23.0),
                (107.0, 23.0),
                (107.0, 67.0),
                (13.0, 67.0)
            ]
        );
    }

    #[test]
    fn a_double_border_has_a_gap_of_one_third() {
        let shapes = sides(
            [6.0, 0.0, 0.0, 0.0],
            [BorderStyle::Double, NONE, NONE, NONE],
        );
        let frames: Vec<(f64, f64)> = shapes
            .iter()
            .map(|s| match s {
                Shape::Rectangle { frame, .. } => (frame.y, frame.height),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(frames, [(20.0, 2.0), (24.0, 2.0)]);
    }

    #[test]
    fn dashes_and_dots_end_at_the_corners() {
        let shapes = sides(
            [2.0; 4],
            [BorderStyle::Dashed, BorderStyle::Dotted, NONE, NONE],
        );
        let [Shape::Line {
            from,
            to,
            dash: Dash::Dashes { on, off },
            ..
        }, Shape::Line {
            from: first,
            to: last,
            dash: Dash::Dots { distance },
            ..
        }] = shapes.as_slice()
        else {
            panic!("{shapes:?}");
        };
        assert_eq!((*from, *to), ((10.0, 21.0), (110.0, 21.0)));
        let periods = (100.0 - on) / (on + off);
        assert!((periods - periods.round()).abs() < 1e-9 && *off > 0.0);
        // The dots have a radius of 1, so the first centre is 1 below the top.
        assert_eq!((*first, *last), ((109.0, 21.0), (109.0, 69.0)));
        assert!((48.0 / distance - 12.0).abs() < 1e-9);
    }

    /// The dots have a distance of 8 and the last one is at 40, so nothing more begins before
    /// 48.
    #[test]
    fn a_line_goes_on_behind_its_last_dot() {
        assert_eq!(end_of_dots((0.0, 3.0), (40.0, 3.0), 8.0), (42.0, 3.0));
        assert_eq!(end_of_dots((1.0, 48.0), (1.0, 8.0), 8.0), (1.0, 6.0));
        assert_eq!(end_of_dots((1.0, 2.0), (1.0, 2.0), 8.0), (1.0, 2.0));
    }

    #[test]
    fn inset_and_outset_differ_in_the_light() {
        let color_of_top = |style| match &sides([2.0, 0.0, 0.0, 0.0], [style, NONE, NONE, NONE])[0]
        {
            Shape::Rectangle { color, .. } => color.r,
            other => panic!("{other:?}"),
        };
        assert_eq!(color_of_top(BorderStyle::Inset), 0);
        assert_eq!(color_of_top(BorderStyle::Outset), 85);
    }

    #[test]
    fn radii_are_reduced_until_they_fit() {
        assert_eq!(fitting_radii(BOX, [50.0; 4]), [25.0; 4]);
        assert_eq!(fitting_radii(BOX, [5.0, 0.0, 0.0, 9.0])[3], 9.0);
        let shape = background(BOX, Color::RED, [5.0, 0.0, 0.0, 0.0]);
        // The top left corner is cut off, the others are not.
        assert_eq!(
            corners(&shape),
            [(10.0, 25.0), (110.0, 20.0), (110.0, 70.0), (10.0, 70.0)]
        );
        assert!(matches!(
            background(BOX, Color::RED, [0.0; 4]),
            Shape::Rectangle { .. }
        ));
    }

    #[test]
    fn a_rule_is_in_the_middle_of_its_area() {
        let frame = Frame::new(0.0, 10.0, 80.0, 12.0);
        assert_eq!(
            rule(frame, 2.0, "solid", Color::BLACK),
            [Shape::Rectangle {
                frame: Frame::new(0.0, 15.0, 80.0, 2.0),
                color: Color::BLACK
            }]
        );
        assert!(rule(frame, 2.0, "none", Color::BLACK).is_empty());
        assert!(matches!(
            rule(frame, 1.0, "dotted", Color::BLACK)[..],
            [Shape::Line {
                dash: Dash::Dots { .. },
                ..
            }]
        ));
    }
}
