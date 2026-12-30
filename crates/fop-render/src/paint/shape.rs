//! Backgrounds, borders and rules as simple shapes.

use super::Frame;
use fop_core::style::{BorderStyle, RuleStyle};
use fop_types::Color;

type Point = (f64, f64);

/// The horizontal and the vertical radius of a corner
pub(crate) type Radius = [f64; 2];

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
pub(crate) fn background(frame: Frame, color: Color, radii: [Radius; 4]) -> Shape {
    let radii = fitting_radii(frame, radii);
    if radii == [[0.0; 2]; 4] {
        return Shape::Rectangle { frame, color };
    }
    let mut segments = Vec::new();
    rounded(frame, radii, &mut segments);
    Shape::Path { segments, color }
}

/// What is left of a box and of the radii of its corners without a border of these widths
/// (top, right, bottom, left)
pub(crate) fn inside(frame: Frame, widths: [f64; 4], radii: [Radius; 4]) -> (Frame, [Radius; 4]) {
    let [top, right, bottom, left] = widths;
    let inner = Frame::new(
        frame.x + left,
        frame.y + top,
        (frame.width - left - right).max(0.0),
        (frame.height - top - bottom).max(0.0),
    );
    let radii = fitting_radii(frame, radii);
    let edges = [[left, top], [right, top], [right, bottom], [left, bottom]];
    let radii = std::array::from_fn(|corner| {
        let [x, y] = radii[corner];
        let [dx, dy] = edges[corner];
        if x > dx && y > dy {
            [x - dx, y - dy]
        } else {
            [0.0; 2]
        }
    });
    (inner, radii)
}

/// Whether two neighbours meet without a seam, so that the corner between them can be round
fn are_alike(a: (BorderStyle, Color), b: (BorderStyle, Color)) -> bool {
    can_bend(a.0) && a == b
}

fn can_bend(style: BorderStyle) -> bool {
    matches!(style, BorderStyle::Solid | BorderStyle::Double)
}

/// The radii without those of the corners that [`borders`] cannot make round. The two borders
/// that meet at a round corner are alike, or one of them is missing and the other one becomes
/// thinner towards it (CSS Backgrounds and Borders 3, 5.2), or there is none.
pub(crate) fn possible_radii(
    widths: [f64; 4],
    colors: [Color; 4],
    styles: [BorderStyle; 4],
    radii: [Radius; 4],
) -> [Radius; 4] {
    std::array::from_fn(|corner| {
        // Clockwise, the side before the corner and the one behind it
        let (a, b) = ((corner + 3) % 4, corner);
        let is_possible = match (widths[a] > 0.0, widths[b] > 0.0) {
            (false, false) => true,
            (true, false) => can_bend(styles[a]),
            (false, true) => can_bend(styles[b]),
            (true, true) => are_alike((styles[a], colors[a]), (styles[b], colors[b])),
        };
        if is_possible {
            radii[corner]
        } else {
            [0.0; 2]
        }
    })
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

/// The border of an area. The arrays are in the order top, right, bottom, left. The radii have
/// to be [`possible_radii`].
pub(crate) fn borders(
    frame: Frame,
    widths: [f64; 4],
    colors: [Color; 4],
    styles: [BorderStyle; 4],
    radii: [Radius; 4],
) -> Vec<Shape> {
    let visible: [bool; 4] = std::array::from_fn(|i| {
        widths[i] > 0.0 && !matches!(styles[i], BorderStyle::None | BorderStyle::Hidden)
    });
    // A side that is not there takes no space from its neighbours.
    let widths: [f64; 4] = std::array::from_fn(|i| if visible[i] { widths[i] } else { 0.0 });

    let is_seam = |corner: usize| {
        let (a, b) = ((corner + 3) % 4, corner % 4);
        !visible[a] || !visible[b] || !are_alike((styles[a], colors[a]), (styles[b], colors[b]))
    };
    // What the strips of a border have as edges
    let edges = |side: usize, radii: [Radius; 4]| {
        layers(styles[side], side, colors[side])
            .into_iter()
            .map(move |(from, to, color)| {
                let [outer, inner] =
                    [from, to].map(|part| inside(frame, widths.map(|w| w * part), radii));
                (outer, inner, color)
            })
    };
    if (0..4).all(|corner| !is_seam(corner)) {
        if colors[0].is_transparent() {
            return Vec::new();
        }
        // Without seams at the corners
        let radii = fitting_radii(frame, radii);
        return edges(0, radii)
            .map(|(outer, inner, color)| {
                let mut segments = Vec::new();
                for (frame, radii) in [outer, inner] {
                    rounded(frame, radii, &mut segments);
                }
                Shape::Path { segments, color }
            })
            .collect();
    }

    let radii = fitting_radii(frame, radii);
    // Sides without a seam between them, as the first one and their number
    let run_of = |side: usize| {
        let first = (0..4)
            .map(|back| (side + 4 - back) % 4)
            .find(|&side| is_seam(side));
        let first = first.unwrap_or(side);
        let count = (1..4).find(|count| is_seam(first + count)).unwrap_or(4);
        (first, count)
    };
    let mut shapes = Vec::new();
    for side in (0..4).filter(|&side| visible[side] && !colors[side].is_transparent()) {
        let (first, count) = run_of(side);
        let is_round = (first..=first + count).any(|corner| radii[corner % 4] != [0.0; 2]);
        if !is_round || !can_bend(styles[side]) {
            shapes.extend(border_side(frame, widths, side, styles[side], colors[side]));
        } else if side == first {
            shapes.extend(edges(side, radii).map(|(outer, inner, color)| Shape::Path {
                segments: strip(outer, inner, first, count),
                color,
            }));
        }
    }
    shapes
}

/// The path around some sides of a border that has no seams between them: along the outer edge
/// from the corner `first`, and back along the inner one
fn strip(
    outer: (Frame, [Radius; 4]),
    inner: (Frame, [Radius; 4]),
    first: usize,
    count: usize,
) -> Vec<Segment> {
    let mut segments = Vec::new();
    for number in first..=first + count {
        let (start, curve) = corner(outer.0, outer.1, number % 4);
        segments.push(if segments.is_empty() {
            Segment::Move(start)
        } else {
            Segment::Line(start)
        });
        segments.extend(curve.map(|[a, b, end]| Segment::Curve(a, b, end)));
    }
    for number in (first..=first + count).rev() {
        let (start, curve) = corner(inner.0, inner.1, number % 4);
        match curve {
            Some([a, b, end]) => {
                segments.extend([Segment::Line(end), Segment::Curve(b, a, start)]);
            }
            None => segments.push(Segment::Line(start)),
        }
    }
    segments.push(Segment::Close);
    segments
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

/// The line of a rule leader, which fills the frame.
pub(crate) fn rule(frame: Frame, style: RuleStyle, color: Color) -> Vec<Shape> {
    if frame.height <= 0.0 || frame.width <= 0.0 || color.is_transparent() {
        return Vec::new();
    }
    let style = match style {
        RuleStyle::None => return Vec::new(),
        RuleStyle::Dashed => BorderStyle::Dashed,
        RuleStyle::Dotted => BorderStyle::Dotted,
        RuleStyle::Double => BorderStyle::Double,
        RuleStyle::Groove => BorderStyle::Groove,
        RuleStyle::Ridge => BorderStyle::Ridge,
        RuleStyle::Solid => BorderStyle::Solid,
    };
    // The same as the top border of a box
    border_side(frame, [frame.height, 0.0, 0.0, 0.0], 0, style, color)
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
fn fitting_radii(frame: Frame, radii: [Radius; 4]) -> [Radius; 4] {
    // Without one of the radii there is no curve.
    let radii = radii.map(|[x, y]| if x > 0.0 && y > 0.0 { [x, y] } else { [0.0; 2] });
    let [tl, tr, br, bl] = radii;
    let factor = [
        (tl[0] + tr[0], frame.width),
        (tr[1] + br[1], frame.height),
        (br[0] + bl[0], frame.width),
        (bl[1] + tl[1], frame.height),
    ]
    .into_iter()
    .filter(|(sum, _)| *sum > 0.0)
    .map(|(sum, side)| (side / sum).max(0.0))
    .fold(1.0, f64::min);
    radii.map(|radius| radius.map(|r| r * factor))
}

/// The path of a rectangle with rounded corners
pub(crate) fn rounded_path(frame: Frame, radii: [Radius; 4]) -> Vec<Segment> {
    let mut segments = Vec::new();
    rounded(frame, fitting_radii(frame, radii), &mut segments);
    segments
}

/// Append a rectangle with rounded corners.
fn rounded(frame: Frame, radii: [Radius; 4], segments: &mut Vec<Segment>) {
    for number in 0..4 {
        let (start, curve) = corner(frame, radii, number);
        segments.push(if number == 0 {
            Segment::Move(start)
        } else {
            Segment::Line(start)
        });
        segments.extend(curve.map(|[a, b, end]| Segment::Curve(a, b, end)));
    }
    segments.push(Segment::Close);
}

/// Where the curve of a corner begins on the way clockwise, and its two control points and its
/// end if there is one
fn corner(frame: Frame, radii: [Radius; 4], number: usize) -> (Point, Option<[Point; 3]>) {
    // Distance of the control points that comes closest to a quarter of an ellipse
    const KAPPA: f64 = 0.552_284_75;
    let (left, top) = (frame.x, frame.y);
    let (right, bottom) = (left + frame.width, top + frame.height);
    // Corner, direction of travel into it and out of it
    let ((cx, cy), before, after) = match number {
        0 => ((left, top), (0.0, -1.0), (1.0, 0.0)),
        1 => ((right, top), (1.0, 0.0), (0.0, 1.0)),
        2 => ((right, bottom), (0.0, 1.0), (-1.0, 0.0)),
        _ => ((left, bottom), (-1.0, 0.0), (0.0, -1.0)),
    };
    let [rx, ry] = radii[number];
    let (x, y) = (rx * (1.0 - KAPPA), ry * (1.0 - KAPPA));
    let curve = [
        (cx - before.0 * x, cy - before.1 * y),
        (cx + after.0 * x, cy + after.1 * y),
        (cx + after.0 * rx, cy + after.1 * ry),
    ];
    let start = (cx - before.0 * rx, cy - before.1 * ry);
    (start, (rx > 0.0).then_some(curve))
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
        borders(BOX, widths, colors, styles, [[0.0; 2]; 4])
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
            [[0.0; 2]; 4],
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
        assert_eq!(fitting_radii(BOX, [[50.0; 2]; 4]), [[25.0; 2]; 4]);
        assert_eq!(
            fitting_radii(BOX, [[5.0; 2], [0.0; 2], [0.0; 2], [9.0; 2]])[3],
            [9.0; 2]
        );
        let shape = background(BOX, Color::RED, [[5.0; 2], [0.0; 2], [0.0; 2], [0.0; 2]]);
        // The top left corner is cut off, the others are not.
        assert_eq!(
            corners(&shape),
            [(10.0, 25.0), (110.0, 20.0), (110.0, 70.0), (10.0, 70.0)]
        );
        assert!(matches!(
            background(BOX, Color::RED, [[0.0; 2]; 4]),
            Shape::Rectangle { .. }
        ));
    }

    /// CSS Backgrounds and Borders 3, 5.2 and 5.5, which Apache FOP names for its corners
    #[test]
    fn corners_can_be_ellipses() {
        // 60 + 60 are too long for 100, and so all radii are 5 / 6 of what is asked for.
        assert_eq!(fitting_radii(BOX, [[60.0, 12.0]; 4]), [[50.0, 10.0]; 4],);
        // Without one of the two there is no curve.
        assert_eq!(fitting_radii(BOX, [[60.0, 0.0]; 4]), [[0.0; 2]; 4]);
        // The inner edge is nearer by the width of the border on each side.
        let radii = [[20.0, 10.0], [3.0, 10.0], [20.0, 10.0], [20.0, 1.0]];
        let (inner, radii) = inside(BOX, [1.0, 3.0, 2.0, 4.0], radii);
        assert_eq!(inner, Frame::new(14.0, 21.0, 93.0, 47.0));
        assert_eq!(radii, [[16.0, 9.0], [0.0; 2], [17.0, 8.0], [0.0; 2]]);
        let shape = background(
            BOX,
            Color::RED,
            [[0.0; 2], [20.0, 10.0], [0.0; 2], [0.0; 2]],
        );
        let Shape::Path { segments, .. } = shape else {
            panic!("not a path");
        };
        assert_eq!(segments[1], Segment::Line((90.0, 20.0)));
        let Segment::Curve(a, b, end) = segments[2] else {
            panic!("{segments:?}");
        };
        assert_eq!(end, (110.0, 30.0));
        // The point in the middle of the curve is that of the ellipse around (90, 30) at 45
        // degrees.
        let middle = |p: [f64; 4]| (p[0] + 3.0 * p[1] + 3.0 * p[2] + p[3]) / 8.0;
        let half = std::f64::consts::FRAC_1_SQRT_2;
        assert!((middle([90.0, a.0, b.0, end.0]) - (90.0 + 20.0 * half)).abs() < 1e-3);
        assert!((middle([20.0, a.1, b.1, end.1]) - (30.0 - 10.0 * half)).abs() < 1e-3);
    }

    /// The first part of a box that a page break divides has no lower border. Its two upper
    /// corners are round, and the strip ends with a straight cut at the break.
    #[test]
    fn three_sides_have_two_round_corners() {
        let solid = BorderStyle::Solid;
        let radii = [[10.0; 2], [10.0; 2], [0.0; 2], [0.0; 2]];
        let widths = [2.0, 2.0, 0.0, 2.0];
        let shapes = borders(BOX, widths, [Color::RED; 4], [solid; 4], radii);
        let [Shape::Path { segments, .. }] = &shapes[..] else {
            panic!("{shapes:?}");
        };
        let ends: Vec<Point> = segments
            .iter()
            .filter_map(|segment| match segment {
                Segment::Move(p) | Segment::Line(p) | Segment::Curve(_, _, p) => Some(*p),
                Segment::Close => None,
            })
            .collect();
        let expected = [
            // Outside: up the left side, along the top, and down the right side
            (10.0, 70.0),
            (10.0, 30.0),
            (20.0, 20.0),
            (100.0, 20.0),
            (110.0, 30.0),
            (110.0, 70.0),
            // Inside, with radii of 8
            (108.0, 70.0),
            (108.0, 30.0),
            (100.0, 22.0),
            (20.0, 22.0),
            (12.0, 30.0),
            (12.0, 70.0),
        ];
        assert_eq!(ends, expected);
        // A double border has two such strips.
        let shapes = borders(
            BOX,
            widths,
            [Color::RED; 4],
            [BorderStyle::Double; 4],
            radii,
        );
        assert_eq!(shapes.len(), 2);
    }

    /// Each corner is judged by the two borders that meet there.
    #[test]
    fn corners_are_round_where_alike_borders_meet() {
        let (solid, dashed) = (BorderStyle::Solid, BorderStyle::Dashed);
        let radii = [[5.0; 2]; 4];
        let is_round = |widths, colors, styles| {
            possible_radii(widths, colors, styles, radii).map(|radius| radius == [5.0; 2])
        };
        let red = [Color::RED; 4];
        assert_eq!(is_round([1.0, 2.0, 3.0, 4.0], red, [solid; 4]), [true; 4]);
        assert_eq!(is_round([1.0; 4], red, [dashed; 4]), [false; 4]);
        assert_eq!(is_round([0.0; 4], red, [dashed; 4]), [true; 4]);
        let blue_left = [Color::RED, Color::RED, Color::RED, Color::BLUE];
        let found = is_round([1.0; 4], blue_left, [solid; 4]);
        assert_eq!(found, [false, true, true, false]);
        // The dashed side is at the bottom; there is none on the left.
        let styles = [solid, solid, dashed, solid];
        let found = is_round([1.0, 1.0, 1.0, 0.0], red, styles);
        assert_eq!(found, [true, true, false, false]);
    }

    /// A border that has no neighbour becomes thinner along the curve and ends where that would
    /// begin.
    #[test]
    fn a_border_without_a_neighbour_tapers() {
        let shapes = borders(
            BOX,
            [2.0, 0.0, 0.0, 0.0],
            [Color::RED; 4],
            [BorderStyle::Solid; 4],
            [[10.0; 2], [0.0; 2], [0.0; 2], [0.0; 2]],
        );
        let [Shape::Path { segments, .. }] = &shapes[..] else {
            panic!("{shapes:?}");
        };
        assert_eq!(segments[0], Segment::Move((10.0, 30.0)));
        assert!(matches!(segments[1], Segment::Curve(_, _, (20.0, 20.0))));
        assert_eq!(segments[2], Segment::Line((110.0, 20.0)));
        assert_eq!(segments[3], Segment::Line((110.0, 22.0)));
        assert_eq!(segments[4], Segment::Line((20.0, 22.0)));
        assert!(matches!(segments[5], Segment::Curve(_, _, (10.0, 30.0))));
    }

    #[test]
    fn a_rule_fills_its_area() {
        let frame = Frame::new(0.0, 15.0, 80.0, 2.0);
        assert_eq!(
            rule(frame, RuleStyle::Solid, Color::BLACK),
            [Shape::Rectangle {
                frame,
                color: Color::BLACK
            }]
        );
        assert!(rule(frame, RuleStyle::None, Color::BLACK).is_empty());
        assert!(matches!(
            rule(frame, RuleStyle::Dotted, Color::BLACK)[..],
            [Shape::Line {
                dash: Dash::Dots { .. },
                ..
            }]
        ));
    }
}
