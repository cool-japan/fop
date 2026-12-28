//! Glyphs in colours, from fonts that are made here. The expected colours come from the
//! OpenType specification, chapters COLR, CPAL, sbix and CBDT.
//!
//! The font size is 100, so 10 font units are a point, and a point is a pixel. The glyphs
//! are boxes from 50 units to 50 units before their advance, and from 0 to 700 upwards.

use super::emoji::PictureFonts;
use super::glyphs::Glyphs;
use super::tests::build_font::FontBuilder;
use super::*;
use crate::image_pixels::tests::png_file;
use crate::paint::Frame;
use fop_layout::area::{Area, TraitSet};
use fop_types::{Length, Rect};
use tiny_skia::Pixmap;

const RED: [u8; 3] = [255, 0, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const GREEN: [u8; 3] = [0, 128, 0];
const WHITE: [u8; 3] = [255; 3];
/// For the colour of the text
const TEXT: u16 = 0xFFFF;

fn u16s(values: &[i32]) -> Vec<u8> {
    let values = values.iter();
    values
        .flat_map(|value| (*value as u16).to_be_bytes())
        .collect()
}

fn u32s(values: &[usize]) -> Vec<u8> {
    let values = values.iter();
    values
        .flat_map(|value| (*value as u32).to_be_bytes())
        .collect()
}

/// A palette of red and blue
fn cpal() -> Vec<u8> {
    let mut table = u16s(&[0, 2, 1, 2]);
    table.extend(u32s(&[14]));
    table.extend(u16s(&[0]));
    table.extend([0, 0, 255, 255, 255, 0, 0, 255]);
    table
}

/// A `COLR` table of version 1 with one glyph
fn colr(glyph: u16, paint: &[u8]) -> Vec<u8> {
    let mut table = u16s(&[1, 0, 0, 0, 0, 0, 0]);
    table.extend(u32s(&[34, 0, 0, 0, 0]));
    table.extend(u32s(&[1]));
    table.extend(glyph.to_be_bytes());
    table.extend(u32s(&[10]));
    table.extend(paint);
    table
}

/// An offset of 24 bits
fn u24(value: usize) -> [u8; 3] {
    let [_, a, b, c] = (value as u32).to_be_bytes();
    [a, b, c]
}

/// A number with 14 bits behind the point
fn f2dot14(value: f64) -> [u8; 2] {
    ((value * 16384.0).round() as i16).to_be_bytes()
}

fn solid_paint(color: u16) -> Vec<u8> {
    [&[2][..], &color.to_be_bytes(), &f2dot14(1.0)].concat()
}

/// `PaintGlyph`: the outline of a glyph filled with a paint
fn glyph_paint(glyph: u16, paint: &[u8]) -> Vec<u8> {
    [&[10][..], &u24(6), &glyph.to_be_bytes(), paint].concat()
}

/// A gradient of this format from red to blue
fn gradient_paint(format: u8, places: &[u8]) -> Vec<u8> {
    let mut paint = [&[format][..], &u24(4 + places.len()), places].concat();
    paint.extend([0, 0, 2]);
    for (place, color) in [(0.0, 0_u16), (1.0, 1)] {
        paint.extend(f2dot14(place));
        paint.extend(color.to_be_bytes());
        paint.extend(f2dot14(1.0));
    }
    paint
}

/// A font with A and C 1000 units wide and B 500, so with a box half as wide
fn font() -> FontBuilder {
    let font = FontBuilder::new("Colours").chars("AC", 1000).char('B', 500);
    font.typo_line([750, -250, 0]).hhea_line([750, -250, 0])
}

fn glyph(c: char) -> u16 {
    font().glyph(c)
}

const PAGE: (f64, f64) = (130.0, 120.0);

/// The page with a green text of this font. Its first glyph has its origin at 10, 85.
fn page(font: &FontBuilder, text: &str) -> Pixmap {
    page_within(font, text, Context::default())
}

fn page_within(font: &FontBuilder, text: &str, context: Context) -> Pixmap {
    let fonts = FontSetBuilder::new().add_bytes(font.build().into());
    let fonts = fonts.build(&context).expect("test: fonts");
    let conversion = Engine::new(fonts).conversion(context, POLICY);
    paint(&conversion, "Colours", text, None)
}

fn paint(
    conversion: &Conversion,
    family: &str,
    text: &str,
    pictures: Option<PictureFonts>,
) -> Pixmap {
    let point = Length::from_pt;
    let frame = Rect::new(point(10.0), point(10.0), point(120.0), point(100.0));
    let area = Area::text(frame, text.to_string()).with_traits(TraitSet {
        font_family: Some(family.to_string()),
        font_size: Some(point(100.0)),
        color: Some(fop_types::Color::rgb(0, 128, 0)),
        ..TraitSet::default()
    });
    let mut tree = AreaTree::new();
    let id = tree.add_area(area.clone());
    let lines = Lines::collect(conversion, &tree).expect("test: lines");
    let frame = Frame::new(10.0, 10.0, 120.0, 100.0);
    let run = lines.run(id, &area, frame).expect("test: run");
    let pixels = (PAGE.0 as u32, PAGE.1 as u32);
    let mut canvas = Canvas::new(pixels, PAGE).expect("test: canvas");
    canvas.fill_with(Color::WHITE);
    let mut glyphs = Glyphs::new(lines.conversion(), None, pictures);
    glyphs.paint(&run, &mut canvas).expect("test: paint");
    canvas.finish().expect("test: page")
}

fn assert_colors(page: &Pixmap, expected: &[((u32, u32), [u8; 3])], tolerance: u8) {
    for &((x, y), color) in expected {
        let found = page.pixel(x, y).expect("test: pixel");
        let found = [found.red(), found.green(), found.blue()];
        let is_near = found
            .iter()
            .zip(color)
            .all(|(a, b)| a.abs_diff(b) <= tolerance);
        assert!(is_near, "{x}, {y}: {found:?} instead of {color:?}");
    }
}

/// The box from 15 to 105 in red, and that of B from 15 to 55 in the colour of the text
#[test]
fn layers_of_version_0_are_painted_from_the_bottom() {
    let mut table = u16s(&[0, 1]);
    table.extend(u32s(&[14, 20]));
    table.extend(u16s(&[2]));
    table.extend(u16s(&[glyph('A').into(), 0, 2]));
    let layers = [glyph('C').into(), 0, glyph('B').into(), TEXT.into()];
    table.extend(u16s(&layers));
    let font = font().table(b"COLR", table).table(b"CPAL", cpal());
    let expected = [
        ((13, 50), WHITE),
        ((17, 50), GREEN),
        ((53, 50), GREEN),
        ((57, 17), RED),
        ((102, 83), RED),
        ((102, 87), WHITE),
        ((102, 12), WHITE),
        ((107, 50), WHITE),
    ];
    assert_colors(&page(&font, "A"), &expected, 0);
}

fn with_paint(paint: &[u8]) -> FontBuilder {
    let table = colr(glyph('A'), paint);
    font().table(b"COLR", table).table(b"CPAL", cpal())
}

/// From x = 0 to 1000 units, so 10 to 110 pixels. The middle of the pixel 34 is at 24.5 %.
#[test]
fn linear_gradients_go_from_the_first_point_to_the_second() {
    let gradient = gradient_paint(4, &u16s(&[0, 0, 1000, 0, 0, 1000]));
    let font = with_paint(&glyph_paint(glyph('C'), &gradient));
    let at = |part: f64| [255.0 * (1.0 - part), 0.0, 255.0 * part].map(|v: f64| v.round() as u8);
    let expected = [
        ((34, 20), at(0.245)),
        ((34, 80), at(0.245)),
        ((59, 50), at(0.495)),
        ((100, 50), at(0.905)),
        ((12, 50), WHITE),
    ];
    assert_colors(&page(&font, "A"), &expected, 2);
}

/// Counter-clockwise from the direction to the right, around the point 60, 50
#[test]
fn sweep_gradients_go_counter_clockwise() {
    let places = [
        &u16s(&[500, 350])[..],
        &f2dot14(-1.0),
        &f2dot14(1.0 - 1.0 / 16384.0),
    ]
    .concat();
    let font = with_paint(&glyph_paint(glyph('C'), &gradient_paint(8, &places)));
    let page = page(&font, "A");
    let part = |part: f64| [255.0 * (1.0 - part), 0.0, 255.0 * part].map(|v: f64| v.round() as u8);
    // To the right above and below, up, to the left, down
    let expected = [
        ((95, 46), part(0.017)),
        ((95, 53), part(0.984)),
        ((60, 20), part(0.25)),
        ((20, 50), part(0.5)),
        ((60, 80), part(0.75)),
    ];
    assert_colors(&page, &expected, 4);
}

/// The angles are in half turns, less one. In the glyph, counter-clockwise: right and a
/// little up, up, left, down, right and a little down.
#[test]
fn sweep_gradients_can_have_any_angles() {
    let halves = |part: f64| [255.0 * (1.0 - part), 0.0, 255.0 * part].map(|v| v.round() as u8);
    for ((start, end), expected) in [
        // From 180 to 360 degrees
        ((0.0, 1.0), [RED, RED, RED, halves(0.5), BLUE]),
        // From 270 to 360 degrees
        ((0.5, 1.0), [RED, RED, RED, RED, BLUE]),
        // From 0 to 180 degrees
        ((-1.0, 0.0), [RED, halves(0.5), BLUE, BLUE, BLUE]),
        // An edge at 135, 0 and 360 degrees
        ((-0.25, -0.25), [RED, RED, BLUE, BLUE, BLUE]),
        ((-1.0, -1.0), [BLUE; 5]),
        ((1.0, 1.0), [RED; 5]),
    ] {
        let places = [&u16s(&[500, 350])[..], &f2dot14(start), &f2dot14(end)].concat();
        let font = with_paint(&glyph_paint(glyph('C'), &gradient_paint(8, &places)));
        let places = [(103, 49), (60, 20), (20, 48), (60, 80), (103, 50)];
        let expected: Vec<_> = places.into_iter().zip(expected).collect();
        assert_colors(&page(&font, "A"), &expected, 8);
    }
}

/// Two circles around 60, 50 with the radii 0 and 30
#[test]
fn radial_gradients_go_from_circle_to_circle() {
    let gradient = gradient_paint(6, &u16s(&[500, 350, 0, 500, 350, 300]));
    let font = with_paint(&glyph_paint(glyph('C'), &gradient));
    let half = [128, 0, 128];
    let expected = [
        ((60, 34), half),
        ((60, 65), half),
        ((75, 50), half),
        ((60, 50), [249, 0, 6]),
        ((95, 50), BLUE),
    ];
    assert_colors(&page(&font, "A"), &expected, 6);
}

/// The blue box of B is under the red one of C. "Source out" leaves of the red one what
/// is not above blue, and nothing of the blue one.
#[test]
fn layers_are_composed_as_the_font_says() {
    let source = glyph_paint(glyph('C'), &solid_paint(0));
    let backdrop = glyph_paint(glyph('B'), &solid_paint(1));
    let compose = |mode: u8| {
        let end = 8 + source.len();
        let paint = [&[32][..], &u24(8), &[mode], &u24(end), &source, &backdrop].concat();
        page(&with_paint(&paint), "A")
    };
    // Source over
    assert_colors(&compose(3), &[((30, 50), RED), ((80, 50), RED)], 0);
    // Destination over
    assert_colors(&compose(4), &[((30, 50), BLUE), ((80, 50), RED)], 0);
    // Source out
    let expected = [((30, 50), WHITE), ((80, 50), RED), ((108, 50), WHITE)];
    assert_colors(&compose(7), &expected, 0);
}

/// The page and two layers do not fit where there is only room for two.
#[test]
fn layers_without_room_are_an_error() {
    use read_fonts::model::{Blob, Font};
    let paint = [
        &[32][..],
        &u24(8),
        &[3],
        &u24(8 + 11),
        &glyph_paint(glyph('C'), &solid_paint(0)),
        &glyph_paint(glyph('B'), &solid_paint(1)),
    ];
    let file = with_paint(&paint.concat()).build();
    let font = Font::new(Blob::Shared(Arc::new(file)), 0).expect("test: font");
    let glyphs = font.color_glyphs();
    let glyph = glyphs
        .get(u32::from(glyph('A')).into())
        .expect("test: glyph");
    let place = canvas::Area {
        left: 0,
        top: 0,
        right: 10,
        bottom: 20,
    };
    let scale = tiny_skia::Transform::from_scale(0.01, 0.01);
    let context = Context::default();
    let painted = |maximum| {
        let limits = (&context, maximum);
        layers::painted(&glyph, &font, (place, scale), Color::BLACK, limits)
    };
    assert!(painted(600).is_ok());
    let error = painted(200).expect_err("test: must fail").to_string();
    assert!(error.contains("10 x 20 pixels"), "{error}");
    assert!(error.contains("2 layers"), "{error}");
}

/// 200 units to the right and 100 up, and only what is in the box of C
#[test]
fn clips_and_transformations_are_nested() {
    let inner = glyph_paint(glyph('C'), &solid_paint(1));
    let moved = [&[14][..], &u24(8), &u16s(&[200, 100]), &inner].concat();
    let page = page(&with_paint(&glyph_paint(glyph('C'), &moved)), "A");
    let expected = [
        ((33, 50), WHITE),
        ((37, 50), BLUE),
        ((102, 50), BLUE),
        ((107, 50), WHITE),
        ((60, 73), BLUE),
        ((60, 77), WHITE),
        ((60, 17), BLUE),
        ((60, 13), WHITE),
    ];
    assert_colors(&page, &expected, 0);
}

/// A paint has a format that does not exist: the first one, which is like no paint at all,
/// or one inside of it. The outline is better than nothing.
#[test]
fn damaged_colours_leave_the_outline() {
    let unknown = [200, 0, 0, 0, 0, 0];
    let expected = [((17, 50), GREEN), ((102, 50), GREEN)];
    assert_colors(&page(&with_paint(&unknown), "A"), &expected, 0);

    let sink = Arc::new(CollectSink::default());
    let context = Context::builder().sink(Arc::clone(&sink) as _).build();
    let font = with_paint(&glyph_paint(glyph('C'), &unknown));
    let page = page_within(&font, "AA", context.expect("test: context"));
    assert_colors(&page, &expected, 0);
    let events = sink.take();
    let damaged = events.iter().filter(|e| e.id == events::GLYPH_DAMAGED);
    let subjects: Vec<_> = damaged.map(|event| event.param("subject")).collect();
    let expected = format!("colours of glyph {} of Colours", glyph('A'));
    assert_eq!(subjects, [Some(&*expected)]);
}

/// Four pixels in two rows: red above blue
fn picture() -> Vec<u8> {
    let rows = [[RED; 4], [BLUE; 4]].concat().concat();
    let (color, depth) = (oxiarc_png::ColorType::Rgb, oxiarc_png::BitDepth::Eight);
    png_file((4, 2), color, depth, None, &rows)
}

/// A strike of 10 pixels per em, so a pixel of the picture is 10 on the page. The glyph
/// has an outline whose left edge is at 50 units, and its picture is a pixel farther to
/// the right and a pixel lower: from 25 to 65 and from 75 to 95.
#[test]
fn pictures_of_sbix_are_placed_like_the_outline() {
    let font = with_sbix(&picture());
    let expected = [
        ((23, 85), WHITE),
        ((27, 77), RED),
        ((63, 77), RED),
        ((67, 77), WHITE),
        ((45, 73), WHITE),
        ((27, 93), BLUE),
        ((63, 93), BLUE),
        ((45, 97), WHITE),
        ((80, 50), WHITE),
    ];
    assert_colors(&page(&font, "A"), &expected, 2);
}

fn with_sbix(picture: &[u8]) -> FontBuilder {
    let mut table = u16s(&[1, 1]);
    table.extend(u32s(&[1, 12]));
    table.extend(u16s(&[10, 72]));
    let glyphs = 4;
    let data = 4 + 4 * (glyphs + 1);
    let length = 8 + picture.len();
    let own = usize::from(glyph('A'));
    let offsets = (0..=glyphs).map(|number| data + if number > own { length } else { 0 });
    table.extend(u32s(&offsets.collect::<Vec<_>>()));
    table.extend(u16s(&[1, -1]));
    table.extend(b"png ");
    table.extend(picture);
    font().table(b"sbix", table)
}

/// The limits of the job hold for the pictures in fonts, too.
#[test]
fn pictures_beyond_a_limit_leave_the_outline() {
    let font = with_sbix(&picture());
    let within = |pixels| {
        let mut limits = Context::default().limits().clone();
        limits.max_image_pixels = Some(pixels);
        let context = Context::builder().limits(limits).build();
        page_within(&font, "A", context.expect("test: context"))
    };
    assert_colors(&within(8), &[((27, 77), RED)], 2);
    let expected = [((17, 50), GREEN), ((102, 50), GREEN)];
    assert_colors(&within(7), &expected, 0);
    let damaged = with_sbix(&picture()[..40]);
    assert_colors(&page(&damaged, "A"), &expected, 0);
}

/// A font with pictures only, all with this one, in which an A and an N become one. The
/// em has 1000 units and 10 pixels, and the corner of a picture is 1 pixel to the right
/// and 5 pixels above the baseline.
fn picture_font(advance: u16) -> Vec<u8> {
    let builder = FontBuilder::new("Pictures").chars("\u{1F1E6}\u{1F1F3}", advance);
    let builder = builder.ligature("\u{1F1E6}\u{1F1F3}", advance);
    let picture = picture();
    let mut data = u16s(&[3, 0]);
    let entry = 9 + picture.len();
    for _ in 0..3 {
        // Height, width, bearings and advance
        data.extend([2, 4, 1, 5, 10]);
        data.extend(u32s(&[picture.len()]));
        data.extend(&picture);
    }
    let mut table = u16s(&[3, 0]);
    table.extend(u32s(&[1, 56, 8 + 24, 1, 0]));
    table.extend([0; 24]);
    table.extend(u16s(&[1, 3]));
    table.extend([10, 10, 32, 1]);
    table.extend(u16s(&[1, 3]));
    table.extend(u32s(&[8]));
    table.extend(u16s(&[1, 17]));
    table.extend(u32s(&[4, 0, entry, 2 * entry, 3 * entry]));
    let builder = builder.table(b"CBLC", table).table(b"CBDT", data);
    builder.without(b"glyf").without(b"loca").build()
}

/// The standard fonts lack the letters of flags. Layout gives each of them half an em, so
/// a flag gets the room from 10 to 110, and one letter that from 10 to 60.
#[test]
fn fonts_with_pictures_only_show_missing_characters() {
    let conversion = Conversion::standard();
    let page = |text: &str, advance| {
        let fonts = PictureFonts::of(vec![vec![0; 9], picture_font(advance)]);
        paint(&conversion, "Helvetica", text, Some(fonts))
    };
    // Helvetica 100: the baseline is at 10 + (100 + 71.8 - 20.7) / 2 = 85.55. The picture
    // begins 50 above it and 10 after the origin.
    let flag = page("\u{1F1E6}\u{1F1F3}", 1000);
    let expected = [
        ((17, 40), WHITE),
        ((23, 38), RED),
        ((57, 38), RED),
        ((63, 38), WHITE),
        ((40, 32), WHITE),
        ((40, 53), BLUE),
        ((40, 58), WHITE),
        // Only one
        ((90, 38), WHITE),
    ];
    assert_colors(&flag, &expected, 2);
    // Twice as wide as its room: half as large
    let letter = page("\u{1F1E6}", 1000);
    let expected = [
        ((13, 63), WHITE),
        ((17, 62), RED),
        ((33, 62), RED),
        ((37, 62), WHITE),
        ((25, 68), BLUE),
        ((25, 72), WHITE),
    ];
    // The two rows mix a little where they are 5 pixels high.
    assert_colors(&letter, &expected, 4);
    // Narrower than its room, so in the middle of it: 10 + (50 - 40) / 2 + 10 = 25
    let narrow = page("\u{1F1E6}", 400);
    assert_colors(&narrow, &[((23, 38), WHITE), ((27, 38), RED)], 2);
}
