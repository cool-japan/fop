//! Shapes, clips and groups in pixels. A point is a pixel here.

use super::canvas::{solid, Canvas};
use crate::paint::{Dash, Frame, Segment, Shape};
use fop_types::Color;
use tiny_skia::{FillRule, PathBuilder, Pixmap, PixmapRef, Rect};

const BLACK: [u8; 4] = [0, 0, 0, 255];
const NOTHING: [u8; 4] = [0; 4];

fn canvas(width: u32, height: u32) -> Canvas {
    let size = (f64::from(width), f64::from(height));
    Canvas::new((width, height), size).expect("test: canvas")
}

fn pixel(pixmap: &Pixmap, x: u32, y: u32) -> [u8; 4] {
    let color = pixmap.pixel(x, y).expect("test: pixel").demultiply();
    [color.red(), color.green(), color.blue(), color.alpha()]
}

fn rectangle(frame: [f64; 4], color: Color) -> Shape {
    let [x, y, width, height] = frame;
    Shape::Rectangle {
        frame: Frame::new(x, y, width, height),
        color,
    }
}

/// A shape that is not a rectangle, though it covers one
fn polygon(frame: [f64; 4]) -> Shape {
    let [x, y, width, height] = frame;
    let (right, bottom) = (x + width, y + height);
    Shape::Path {
        segments: vec![
            Segment::Move((x, y)),
            Segment::Line((right, y)),
            Segment::Line((right, bottom)),
            Segment::Line((x, bottom)),
            Segment::Close,
        ],
        color: Color::BLACK,
    }
}

/// The columns and rows with any colour: first and last of each
fn painted(pixmap: &Pixmap) -> Option<[u32; 4]> {
    let pixels = pixmap.pixels().iter().zip(0..);
    let painted = pixels.filter(|(pixel, _)| pixel.alpha() > 0);
    let places = painted.map(|(_, index)| (index % pixmap.width(), index / pixmap.width()));
    places.fold(None, |found: Option<[u32; 4]>, (x, y)| {
        let [left, right, top, bottom] = found.unwrap_or([x, x, y, y]);
        Some([left.min(x), right.max(x), top.min(y), bottom.max(y)])
    })
}

#[test]
fn everything_is_cut_off_at_all_clips() {
    let shapes = [
        rectangle([0.0, 0.0, 40.0, 40.0], Color::BLACK),
        polygon([0.0, 0.0, 40.0, 40.0]),
        Shape::Line {
            from: (0.0, 20.0),
            to: (39.0, 20.0),
            width: 40.0,
            color: Color::BLACK,
            dash: Dash::Dashes { on: 20.0, off: 1.0 },
        },
    ];
    for shape in &shapes {
        let mut canvas = canvas(40, 40);
        canvas.begin_clip(Frame::new(5.0, 10.0, 20.0, 20.0));
        canvas.begin_clip(Frame::new(0.0, 12.0, 12.0, 100.0));
        canvas.shape(shape);
        canvas.end_clip();
        canvas.end_clip();
        let pixmap = canvas.finish().expect("test: page");
        assert_eq!(painted(&pixmap), Some([5, 11, 12, 29]), "{shape:?}");
        assert_eq!(pixel(&pixmap, 5, 12), BLACK);
    }
}

#[test]
fn clips_without_a_common_part_hide_everything_until_they_end() {
    let mut canvas = canvas(20, 20);
    canvas.begin_clip(Frame::new(0.0, 0.0, 5.0, 5.0));
    canvas.begin_clip(Frame::new(5.0, 5.0, 5.0, 5.0));
    canvas.shape(&polygon([0.0, 0.0, 20.0, 20.0]));
    canvas.begin_clip(Frame::new(0.0, 0.0, 20.0, 20.0));
    canvas.shape(&rectangle([0.0, 0.0, 20.0, 20.0], Color::BLACK));
    canvas.end_clip();
    canvas.end_clip();
    canvas.shape(&rectangle([4.0, 4.0, 9.0, 9.0], Color::BLACK));
    let pixmap = canvas.finish().expect("test: page");
    assert_eq!(painted(&pixmap), Some([4, 4, 4, 4]));
}

/// Two black squares in a group of opacity 0.5: where they overlap, it is as gray as
/// elsewhere. A group in it halves that again, and its picture is used a second time.
#[test]
fn groups_are_transparent_as_a_whole() {
    let mut canvas = canvas(40, 20);
    canvas.begin_group(0.5);
    canvas.shape(&rectangle([0.0, 0.0, 10.0, 10.0], Color::BLACK));
    canvas.shape(&polygon([5.0, 5.0, 10.0, 10.0]));
    for x in [20.0, 30.0] {
        canvas.begin_group(0.5);
        canvas.shape(&rectangle([x, 0.0, 5.0, 5.0], Color::RED));
        canvas.end_group();
    }
    canvas.begin_group(0.0);
    canvas.shape(&rectangle([0.0, 0.0, 40.0, 20.0], Color::RED));
    canvas.end_group();
    canvas.end_group();
    let pixmap = canvas.finish().expect("test: page");
    for (x, y) in [(2, 2), (7, 7), (12, 12)] {
        let [r, g, b, alpha] = pixel(&pixmap, x, y);
        assert_eq!([r, g, b], [0; 3]);
        assert!(alpha.abs_diff(128) <= 1, "{alpha}");
    }
    for x in [22, 32] {
        let [r, g, b, alpha] = pixel(&pixmap, x, 2);
        assert_eq!([r, g, b], [255, 0, 0]);
        assert!(alpha.abs_diff(64) <= 1, "{alpha}");
    }
    assert_eq!(pixel(&pixmap, 27, 2), NOTHING);
    assert_eq!(pixel(&pixmap, 2, 15), NOTHING);
}

#[test]
fn groups_beyond_the_limit_are_an_error() {
    let mut canvas = canvas(10, 10);
    // The page and two groups
    canvas.maximum = 300;
    for expected in [false, false, true] {
        canvas.begin_group(0.5);
        canvas.shape(&rectangle([0.0, 0.0, 5.0, 5.0], Color::BLACK));
        assert_eq!(canvas.has_failed(), expected);
    }
    let error = canvas.finish().expect_err("test: must fail").to_string();
    assert!(error.contains("4 transparent areas"), "{error}");
    assert!(error.contains("10 x 10 pixels"), "{error}");
}

/// Dots of 4 points with a distance of 8, from 2 to 42: six of them
#[test]
fn the_last_dot_is_there() {
    for (from, to) in [((2.0, 2.0), (42.0, 2.0)), ((2.0, 42.0), (2.0, 2.0))] {
        let mut canvas = canvas(50, 50);
        canvas.shape(&Shape::Line {
            from,
            to,
            width: 4.0,
            color: Color::BLACK,
            dash: Dash::Dots { distance: 8.0 },
        });
        let pixmap = canvas.finish().expect("test: page");
        let along: Vec<u32> = (0..50)
            .filter(|&at| {
                let (x, y) = if from.1 == to.1 { (at, 2) } else { (2, at) };
                pixel(&pixmap, x, y)[3] > 200
            })
            .collect();
        let expected: Vec<u32> = (0..6).flat_map(|dot| 8 * dot..8 * dot + 4).collect();
        assert_eq!(along, expected);
        // Round: the corners are free. A circle covers 79 % of its square.
        assert!(pixel(&pixmap, 0, 0)[3] < 140);
    }
}

/// The centre of the third dot is a point behind the edge, and that of the second one a
/// point before the other edge.
#[test]
fn dots_are_cut_and_not_left_out() {
    let mut canvas = canvas(50, 10);
    canvas.begin_clip(Frame::new(11.0, 0.0, 6.0, 10.0));
    canvas.shape(&Shape::Line {
        from: (2.0, 2.0),
        to: (42.0, 2.0),
        width: 4.0,
        color: Color::BLACK,
        dash: Dash::Dots { distance: 8.0 },
    });
    let pixmap = canvas.finish().expect("test: page");
    let columns: Vec<u32> = (0..50).filter(|&x| pixel(&pixmap, x, 2)[3] > 200).collect();
    assert_eq!(columns, [11, 16]);
}

/// The clips use one mask in turn, and nothing of the last one stays in it.
#[test]
fn each_clip_has_its_own_edges() {
    let mut canvas = canvas(40, 40);
    let half = |x, y| {
        let everywhere = [x, y, 60.0, 60.0];
        let Shape::Path { segments, .. } = polygon(everywhere) else {
            panic!("test: a path");
        };
        let color = Color {
            a: 128,
            ..Color::BLACK
        };
        Shape::Path { segments, color }
    };
    canvas.begin_clip(Frame::new(2.0, 2.0, 20.0, 20.0));
    canvas.shape(&half(-5.0, -5.0));
    canvas.begin_clip(Frame::new(10.5, 10.0, 30.0, 4.0));
    canvas.shape(&half(-5.0, -5.0));
    canvas.end_clip();
    canvas.shape(&half(-5.0, -5.0));
    canvas.end_clip();
    canvas.begin_clip(Frame::new(30.0, 30.0, 5.0, 5.0));
    canvas.shape(&half(-5.0, -5.0));
    canvas.end_clip();
    let pixmap = canvas.finish().expect("test: page");
    // Every layer leaves half of the light: 1/2, 1/4, 1/8 are left, and 3/4 of 1/4 where the
    // inner clip covers half a pixel.
    for ((x, y), expected) in [
        ((1, 5), 0),
        ((5, 5), 191),
        ((9, 12), 191),
        ((10, 12), 207),
        ((12, 12), 223),
        ((12, 15), 191),
        ((21, 21), 191),
        ((22, 12), 0),
        ((30, 30), 128),
        ((34, 34), 128),
        ((35, 34), 0),
    ] {
        let alpha = pixel(&pixmap, x, y)[3];
        assert!(alpha.abs_diff(expected) <= 2, "{x}, {y}: {alpha}");
    }
}

#[test]
fn dashes_begin_and_end_with_the_line() {
    let mut canvas = canvas(30, 10);
    canvas.shape(&Shape::Line {
        from: (1.0, 5.0),
        to: (28.0, 5.0),
        width: 2.0,
        color: Color::BLACK,
        dash: Dash::Dashes { on: 7.0, off: 3.0 },
    });
    let pixmap = canvas.finish().expect("test: page");
    let columns: Vec<u32> = (0..30)
        .filter(|&x| pixel(&pixmap, x, 4) == BLACK && pixel(&pixmap, x, 5) == BLACK)
        .collect();
    let expected: Vec<u32> = [1..8, 11..18, 21..28].into_iter().flatten().collect();
    assert_eq!(columns, expected);
    assert_eq!(painted(&pixmap), Some([1, 27, 4, 5]));
}

/// Layout makes such areas from hostile documents.
#[test]
fn shapes_far_beyond_the_page_are_cut_off() {
    let far = 1e12;
    let around = [-far, -far, 2.0 * far, 2.0 * far];
    let dots = |dash| Shape::Line {
        from: (-far, 5.0),
        to: (far, 5.0),
        width: 10.0,
        color: Color::BLACK,
        dash,
    };
    for shape in [
        rectangle(around, Color::BLACK),
        polygon([-1e5, -1e5, 2e5, 2e5]),
        // Dashes without a gap
        dots(Dash::Dashes { on: 5.0, off: 0.0 }),
        dots(Dash::Dashes { on: 1e-9, off: 0.0 }),
    ] {
        let mut canvas = canvas(10, 10);
        canvas.shape(&shape);
        let pixmap = canvas.finish().expect("test: page");
        assert_eq!(pixel(&pixmap, 5, 5), BLACK, "{shape:?}");
        assert_eq!(painted(&pixmap), Some([0, 9, 0, 9]), "{shape:?}");
    }
    // Whatever these show, they are no reason to fail.
    let mut canvas = canvas(10, 10);
    for value in [1e9, 1e30, 1e300, f64::INFINITY, f64::NAN] {
        for frame in [
            [-value, 0.0, value, 5.0],
            [0.0, 0.0, value, value],
            [value; 4],
        ] {
            canvas.begin_clip(Frame::new(frame[0], frame[1], frame[2], frame[3]));
            canvas.shape(&polygon(frame));
            canvas.end_clip();
            canvas.shape(&polygon(frame));
            canvas.shape(&rectangle(frame, Color::RED));
            canvas.shape(&dots(Dash::Dots { distance: value }));
        }
    }
    canvas.finish().expect("test: page");
}

/// Dashes of a thousandth of a pixel are a tone: half of black.
#[test]
fn the_finest_dashes_are_a_tone() {
    let mut canvas = canvas(10, 10);
    canvas.shape(&Shape::Line {
        from: (0.0, 5.0),
        to: (10.0, 5.0),
        width: 10.0,
        color: Color::BLACK,
        dash: Dash::Dashes {
            on: 0.001,
            off: 0.001,
        },
    });
    let pixmap = canvas.finish().expect("test: page");
    assert_eq!(pixel(&pixmap, 5, 4), [0, 0, 0, 128]);
}

/// The scale is not the same in both directions if a page has no whole number of
/// pixels.
#[test]
fn points_become_pixels_in_both_directions() {
    let mut canvas = Canvas::new((40, 30), (20.0, 10.0)).expect("test: canvas");
    canvas.shape(&rectangle([5.0, 2.0, 10.0, 5.0], Color::BLACK));
    let pixmap = canvas.finish().expect("test: page");
    assert_eq!(painted(&pixmap), Some([10, 29, 6, 20]));
}

#[test]
fn pictures_of_the_page_keep_their_pixels() {
    let mut canvas = canvas(10, 10);
    let samples = [[10, 20, 30, 255], [0; 4], [0, 0, 100, 100], [255; 4]].concat();
    let picture = PixmapRef::from_bytes(&samples, 2, 2).expect("test: picture");
    canvas.stamp(picture, (3, 4));
    let pixmap = canvas.finish().expect("test: page");
    assert_eq!(pixmap.data()[(4 * 10 + 3) * 4..][..8], samples[..8]);
    assert_eq!(pixmap.data()[(5 * 10 + 3) * 4..][..8], samples[8..]);
    assert_eq!(painted(&pixmap), Some([3, 4, 4, 5]));
}

/// The painter works in tiles above 8191 pixels.
#[test]
fn long_pages_are_painted_to_the_end() {
    let mut canvas = canvas(9000, 4);
    canvas.begin_clip(Frame::new(1.0, 1.0, 8998.0, 2.0));
    let circle = Rect::from_ltrb(-1000.0, -5000.0, 10_000.0, 5000.0);
    let path = circle.and_then(PathBuilder::from_oval).expect("test: path");
    canvas.fill(&path, &solid(Color::BLACK), FillRule::Winding);
    canvas.end_clip();
    canvas.begin_group(0.5);
    canvas.shape(&polygon([8990.0, 0.0, 20.0, 1.0]));
    canvas.end_group();
    let pixmap = canvas.finish().expect("test: page");
    assert_eq!(pixel(&pixmap, 1, 1), BLACK);
    assert_eq!(pixel(&pixmap, 8998, 2), BLACK);
    assert_eq!(pixel(&pixmap, 8999, 2), NOTHING);
    assert_eq!(pixel(&pixmap, 5000, 3), NOTHING);
    assert!(pixel(&pixmap, 8999, 0)[3].abs_diff(128) <= 1);
}

#[test]
fn nothing_is_painted_after_an_error() {
    let mut canvas = canvas(4, 4);
    canvas.fail(fop_types::FopError::Generic("first".to_string()));
    canvas.fail(fop_types::FopError::Generic("second".to_string()));
    assert!(canvas.is_idle());
    let error = canvas.finish().expect_err("test: must fail").to_string();
    assert!(error.contains("first"), "{error}");
}
