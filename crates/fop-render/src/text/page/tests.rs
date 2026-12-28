//! The text of pages made by hand

use crate::sheet::{all, clip, late, page, png, turn_left, Nodes, Sheet};
use crate::text::TextRenderer;
use fop_layout::area::page::PageSink;
use fop_types::Result;

fn written(sheet: &Sheet, fill: impl FnOnce(&mut dyn PageSink) -> Result<()>) -> String {
    let mut sink = TextRenderer::new().stream(&sheet.fo, &sheet.conversion, Vec::new());
    fill(&mut sink).expect("test: written");
    let file = sink.finish().expect("test: complete");
    String::from_utf8(file).expect("test: UTF-8")
}

fn words(text: &str) -> Vec<&str> {
    text.split_whitespace().collect()
}

fn sheet() -> Sheet {
    Sheet::new(&[
        ("t", r#"font="10pt Courier""#),
        ("h", r#"font="10pt Courier" visibility="hidden""#),
    ])
}

#[test]
fn what_is_hidden_or_cut_off_is_left_out() {
    let sheet = sheet();
    let text = |id, text: &str, x, y| sheet.text(id, text, (x, y));
    let nodes = all([
        text("t", "seen", 0.0, 10.0),
        text("h", "hidden", 0.0, 30.0),
        clip(
            [0.0, 40.0, 60.0, 20.0],
            all([
                text("t", "inside", 0.0, 52.0),
                text("t", "below", 0.0, 90.0),
            ]),
        ),
        text("t", "outside", 300.0, 90.0),
    ]);
    let found = written(&sheet, |sink| sink.page(page(0, nodes)));
    assert_eq!(words(&found), ["seen", "inside"]);
}

/// Turned text is upright below the text around it, line by line.
#[test]
fn turned_text_is_readable() {
    let sheet = sheet();
    let line = |text: &str, x, y| sheet.text("t", text, (x, y));
    let turned = turn_left(
        100.0,
        all([line("up one", 5.0, 50.0), line("up two", 5.0, 62.0)]),
    );
    let nodes = all([turned, line("first", 0.0, 10.0), line("last", 0.0, 90.0)]);
    let found = written(&sheet, |sink| sink.page(page(0, nodes)));
    let mut lines: Vec<&str> = found.lines().map(str::trim).collect();
    lines.retain(|line| !line.is_empty());
    lines.sort_unstable();
    assert_eq!(lines, ["first", "last", "up one", "up two"]);
    let at = |word| found.find(word).expect("test: there");
    assert!(at("up one") < at("up two") && at("first") < at("last"));
}

#[test]
fn pages_are_separated_and_wait_for_later_content() {
    let sheet = sheet();
    let text = |text: &str| -> Nodes { sheet.text("t", text, (0.0, 20.0)) };
    let image = sheet.image(png(1, &[[255, 0, 0]]), [10.0, 10.0, 20.0, 20.0]);
    let found = written(&sheet, |sink| {
        sink.page(page(0, late(0)))?;
        sink.page(page(1, image))?;
        sink.page(page(2, text("end")))?;
        sink.late(0, 0, text("1 of 3"))
    });
    let pages: Vec<Vec<&str>> = found.split('\u{C}').map(words).collect();
    assert_eq!(pages, [vec!["1", "of", "3"], vec!["[IMAGE]"], vec!["end"]]);
}
