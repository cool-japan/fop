//! Pixels of pages made by hand

use crate::raster::{RasterFormat, RasterRenderer};
use crate::sheet::{all, background, clip, give, late, page, png, turn_left, Nodes, Sheet};
use fop_layout::area::page::PageSink;

const WHITE: [u8; 3] = [255; 3];
const RED: [u8; 3] = [255, 0, 0];
const BLUE: [u8; 3] = [0, 0, 255];

/// A page at 72 dpi, so that points are pixels: 200 by 100
fn painted(sheet: &Sheet, nodes: Nodes) -> impl Fn(usize, usize) -> [u8; 3] {
    let mut files = Vec::new();
    let renderer = RasterRenderer::new(72).with_conversion(&sheet.conversion);
    let mut sink = renderer.stream(&sheet.fo, RasterFormat::Png, |_, file| {
        files.push(file);
        Ok(())
    });
    give(&mut sink, vec![page(0, nodes)]).expect("test: painted");
    sink.finish().expect("test: complete");
    let decoder = oxiarc_png::Decoder::new(std::io::Cursor::new(files.remove(0)));
    let mut reader = decoder.read_info().expect("test: PNG");
    let info = reader.info();
    assert_eq!((info.width, info.height), (200, 100));
    let channels = info.color_type.samples();
    let mut samples = vec![0; 200 * 100 * channels];
    reader.next_frame(&mut samples).expect("test: pixels");
    move |x, y| {
        let at = (y * 200 + x) * channels;
        [samples[at], samples[at + 1], samples[at + 2]]
    }
}

/// The same page as in the test with Ghostscript for PostScript
#[test]
fn images_are_turned_and_repeated() {
    let row: Vec<[u8; 3]> = (0..20).map(|x| if x < 10 { RED } else { BLUE }).collect();
    let file = png(20, &row.repeat(10));
    let repeated = background(&file);
    let sheet = Sheet::new(&[("i", &repeated)]);
    let tiles = sheet.block("i", [30.0, 10.0, 45.0, 15.0], Vec::new());
    let image = sheet.image(file, [10.0, 100.0, 40.0, 10.0]);
    let turned = clip([100.0, 0.0, 5.0, 100.0], turn_left(100.0, image));
    let at = painted(&sheet, all([tiles, turned]));
    let row = [28, 35, 45, 55, 65, 72, 78].map(|x| at(x, 22));
    assert_eq!(row, [WHITE, RED, BLUE, RED, BLUE, RED, WHITE]);
    assert_eq!([at(35, 8), at(35, 27)], [WHITE; 2]);
    let column = [95, 80, 60, 45].map(|y| at(102, y));
    assert_eq!(column, [WHITE, RED, BLUE, WHITE]);
    assert_eq!(at(107, 80), WHITE);
}

#[test]
fn boxes_are_turned() {
    let sheet = Sheet::new(&[(
        "b",
        r##"background-color="#ff0000" border-left="10pt solid #0000ff""##,
    )]);
    let block = sheet.block("b", [10.0, 20.0, 60.0, 8.0], Vec::new());
    let at = painted(&sheet, turn_left(100.0, block));
    // From x = 20 to 28 and, from the bottom, 10 to 70: first the border
    let column = [95, 85, 75, 35, 25].map(|y| at(24, y));
    assert_eq!(column, [WHITE, BLUE, RED, RED, WHITE]);
    assert_eq!([at(18, 50), at(30, 50)], [WHITE; 2]);
}

/// What is translucent is put together first: the red one hides the blue one in the group.
#[test]
fn groups_are_translucent_as_a_whole() {
    let sheet = Sheet::new(&[
        ("half", r##"background-color="#0000ff" opacity="0.5""##),
        ("b", r##"background-color="#ff0000""##),
    ]);
    let inside = sheet.block("b", [10.0, 0.0, 10.0, 20.0], Vec::new());
    let at = painted(&sheet, sheet.block("half", [0.0, 0.0, 20.0, 20.0], inside));
    let near = |found: [u8; 3], expected: [u8; 3]| {
        let differences = found.iter().zip(expected).map(|(a, b)| a.abs_diff(b));
        assert!(differences.max() <= Some(1), "{found:?} {expected:?}");
    };
    near(at(5, 10), [128, 128, 255]);
    near(at(15, 10), [255, 128, 128]);
}

#[test]
fn pages_without_their_content_are_an_error() {
    let sheet = Sheet::new(&[]);
    let renderer = RasterRenderer::new(72).with_conversion(&sheet.conversion);
    let format = RasterFormat::Png;
    let mut sink = renderer.stream(&sheet.fo, format, |_, _| panic!("test: not complete"));
    sink.page(page(0, late(2))).expect("test: waits");
    let error = sink.finish().expect_err("test: open").to_string();
    let expected = "Layout error: place 2 on the page with the index 0 has no content";
    assert_eq!(error, expected);
}
