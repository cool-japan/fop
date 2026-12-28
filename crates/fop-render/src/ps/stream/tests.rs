//! PostScript of pages made by hand

use crate::ps::tests::ghostscript;
use crate::ps::PsRenderer;
use crate::sheet::{all, background, clip, give, late, page, png, turn_left, Sheet};
use fop_layout::area::page::PageSink;
use fop_types::Result;

fn written(sheet: &Sheet, fill: impl FnOnce(&mut dyn PageSink) -> Result<()>) -> String {
    let renderer = PsRenderer::for_conversion(&sheet.conversion);
    let mut sink = renderer
        .stream(&sheet.fo, Vec::new())
        .expect("test: header");
    fill(&mut sink).expect("test: painted");
    let file = sink.finish().expect("test: complete");
    String::from_utf8(file).expect("test: ASCII")
}

/// Document Structuring Conventions 3.0: a program can print some of the pages, so what a
/// page needs is said for each, and what is known at the end comes at the end.
#[test]
fn every_page_stands_for_itself() {
    let sheet = Sheet::new(&[
        ("t", r#"font="10pt Courier""#),
        ("u", r#"font="bold 10pt Times""#),
    ]);
    let file = written(&sheet, |sink| {
        sink.page(page(0, late(0)))?;
        let second = all([
            sheet.text("t", "b", (0.0, 20.0)),
            sheet.text("u", "c", (0.0, 40.0)),
        ]);
        sink.page(page(1, second))?;
        sink.late(0, 0, sheet.text("t", "a", (0.0, 20.0)))
    });
    let (header, rest) = file.split_once("%%Page: 1 1\n").expect("test: page 1");
    let (first, rest) = rest.split_once("%%Page: 2 2\n").expect("test: page 2");
    let (second, trailer) = rest.split_once("%%Trailer\n").expect("test: trailer");
    assert!(header.contains("%%Pages: (atend)"));
    assert!(trailer.contains("%%Pages: 2"));
    assert!(trailer.contains("%%EOF"));
    for page in [first, second] {
        assert!(page.contains("%%PageBoundingBox: 0 0 200 100"));
        assert!(page.contains("showpage"));
        assert!(page.contains("/Courier-FopWinAnsi 10 FN"));
    }
    assert!(first.contains("(a)") && second.contains("(b)"));
    assert!(!first.contains("Times-Bold"));
    assert!(second.contains("Times-Bold"));
}

/// The pixel at (x, y) of a page of 200 by 100
fn pixel(samples: &[u8], x: usize, y: usize) -> [u8; 3] {
    let at = (y * 200 + x) * 3;
    [samples[at], samples[at + 1], samples[at + 2]]
}

const WHITE: [u8; 3] = [255; 3];
const RED: [u8; 3] = [255, 0, 0];
const BLUE: [u8; 3] = [0, 0, 255];

/// The image is red on its left half and blue on the right one, and 20 by 10.
#[test]
fn ghostscript_shows_turned_and_repeated_images() {
    let row: Vec<[u8; 3]> = (0..20).map(|x| if x < 10 { RED } else { BLUE }).collect();
    let file = png(20, &row.repeat(10));
    let repeated = background(&file);
    let sheet = Sheet::new(&[("i", &repeated)]);
    // From x = 30 to 75 and from y = 10 to 25
    let tiles = sheet.block("i", [30.0, 10.0, 45.0, 15.0], Vec::new());
    // (x, y) becomes (100 + y, 100 - x) with the clip from x = 100 to 105.
    let image = sheet.image(file, [10.0, 100.0, 40.0, 10.0]);
    let turned = clip([100.0, 0.0, 5.0, 100.0], turn_left(100.0, image));
    let program = written(&sheet, |sink| sink.page(page(0, all([tiles, turned]))));
    // The images are not painted one by one: of the smallest there are half a million on a page.
    assert_eq!(program.matches("makepattern").count(), 1);
    let Some((width, height, samples)) = ghostscript("turned-tiles", &program) else {
        return;
    };
    assert_eq!((width, height), (200, 100));
    let at = |x, y| pixel(&samples, x, y);
    // Tiles begin at 30, 50 and 70, with 5 of the third one.
    let row = [28, 35, 45, 55, 65, 72, 78].map(|x| at(x, 22));
    assert_eq!(row, [WHITE, RED, BLUE, RED, BLUE, RED, WHITE]);
    assert_eq!([at(35, 8), at(35, 27)], [WHITE; 2]);
    // The left end of the image is at the bottom.
    let column = [95, 80, 60, 45].map(|y| at(102, y));
    assert_eq!(column, [WHITE, RED, BLUE, WHITE]);
    // Behind the clip
    assert_eq!(at(107, 80), WHITE);
}

/// PostScript has no transparency. That is said once for a document.
#[test]
fn transparency_is_mixed_with_white() {
    let sheet = Sheet::new(&[("half", r##"background-color="#0000ff" opacity="0.5""##)]);
    let block = || sheet.block("half", [0.0, 0.0, 10.0, 10.0], Vec::new());
    let file = written(&sheet, |sink| {
        give(sink, vec![page(0, block()), page(1, block())])
    });
    assert_eq!(file.matches("0.5 0.5 1 RGB").count(), 2);
    let reported = sheet.reported();
    let ids: Vec<&str> = reported.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(ids, ["render.transparency-flattened"]);
}
