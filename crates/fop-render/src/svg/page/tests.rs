//! SVG images of pages made by hand

use crate::sheet::{all, background, give, late, link, page, png, turn_left, with_id, Sheet};
use crate::svg::SvgRenderer;
use fop_layout::area::page::{LinkTarget, PageSink};
use fop_types::Result;

fn written(sheet: &Sheet, fill: impl FnOnce(&mut dyn PageSink) -> Result<()>) -> Vec<String> {
    let mut files = Vec::new();
    let renderer = SvgRenderer::for_conversion(&sheet.conversion);
    let mut sink = renderer.stream(&sheet.fo, |index, page| {
        assert_eq!(index, files.len());
        files.push(page.to_document());
        Ok(())
    });
    fill(&mut sink).expect("test: painted");
    sink.finish().expect("test: complete");
    for file in &files {
        check_nesting(file);
    }
    files
}

/// Every element has its end, in the right order.
fn check_nesting(file: &str) {
    let mut open = Vec::new();
    for tag in file.split('<').skip(1).map(|part| part.split('>').next()) {
        let tag = tag.expect("test: a tag");
        if let Some(name) = tag.strip_prefix('/') {
            assert_eq!(open.pop(), Some(name), "{file}");
        } else if !tag.ends_with(['/', '?']) {
            open.push(tag.split(' ').next().unwrap_or_default());
        }
    }
    assert!(open.is_empty(), "{open:?}");
}

fn lines(file: &str) -> Vec<&str> {
    file.lines().map(str::trim).collect()
}

#[test]
fn turned_content_is_in_a_group_with_its_matrix() {
    let sheet = Sheet::new(&[("b", r##"background-color="#ff0000""##)]);
    let block = sheet.block("b", [10.0, 20.0, 30.0, 5.5], Vec::new());
    let files = written(&sheet, |sink| sink.page(page(0, turn_left(100.0, block))));
    let expected = [
        r#"<g transform="matrix(0 -1 1 0 0 100)">"#,
        r##"<rect x="10" y="20" width="30" height="5.5" fill="#ff0000" />"##,
        "</g>",
    ];
    let lines = lines(&files[0]);
    assert!(lines.windows(3).any(|part| part == expected), "{lines:#?}");
}

/// A page is an image of its own, so only links to it and to the web are possible.
#[test]
fn links_go_to_the_same_page_or_to_the_web() {
    let sheet = Sheet::new(&[]);
    let id = |id: &str| LinkTarget::Id(id.into());
    let uri = |uri: &str| LinkTarget::Uri(uri.into());
    let place = [1.0, 2.0, 3.0, 4.0];
    let to = |target| link(target, place, Vec::new());
    let first = all([
        to(id("here")),
        to(uri("http://example.com/?a&b")),
        to(id("there")),
        to(id("nowhere")),
        to(uri("javascript:alert(1)")),
        to(uri("javascript:alert(1)")),
    ]);
    let files = written(&sheet, |sink| {
        let first = with_id(page(0, first), "here", (50.0, 60.0));
        give(
            sink,
            vec![first, with_id(page(1, Vec::new()), "there", (0.0, 0.0))],
        )
    });
    let starts: Vec<&str> = lines(&files[0])
        .into_iter()
        .filter(|line| line.starts_with("<a "))
        .collect();
    let expected = [
        r##"<a xlink:href="#p1-id-here">"##,
        r#"<a xlink:href="http://example.com/?a&amp;b">"#,
    ];
    assert_eq!(starts, expected);
    let target = r#"<rect id="p1-id-here" x="50" y="60" width="0" height="0" fill="none" />"#;
    assert!(lines(&files[0]).contains(&target));
    // The rectangle of the link can be clicked.
    let clickable = r#"<rect x="1" y="2" width="3" height="4" fill="none" pointer-events="all" />"#;
    assert_eq!(files[0].matches(clickable).count(), 2);
    assert!(!files[0].contains("javascript"));

    let reported = sheet.reported();
    let ids: Vec<&str> = reported.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(ids, ["render.link-left-out"; 2]);
    assert!(reported[0].1.contains("other pages"));
    assert!(reported[1].1.contains("\"javascript:alert(1)\""));
}

/// Viewers do not agree where the content of a pattern begins that has an `x` and a `y`.
#[test]
fn repeated_images_are_patterns_from_the_origin() {
    let image = background(&png(20, &[[255, 0, 0]; 200]));
    let sheet = Sheet::new(&[("i", &image)]);
    let block = || sheet.block("i", [30.0, 10.0, 50.0, 25.0], Vec::new());
    let files = written(&sheet, |sink| {
        give(
            sink,
            vec![page(0, all([block(), block()])), page(1, block())],
        )
    });
    let pattern = r##"<pattern id="p1-pattern-1" patternUnits="userSpaceOnUse" x="0" y="0" width="20" height="10" patternTransform="translate(30 10)"><use xlink:href="#image-1" transform="translate(0 0) scale(20 10)" /></pattern>"##;
    assert!(lines(&files[0]).contains(&pattern), "{}", files[0]);
    let area = |number| {
        format!(r#"<rect x="30" y="10" width="50" height="25" fill="url(#p1-pattern-{number})" />"#)
    };
    assert!(files[0].contains(&area(1)) && files[0].contains(&area(2)));
    // Each file has the image, and has it once.
    for file in &files {
        assert_eq!(file.matches("<image ").count(), 1);
    }
}

#[test]
fn pages_wait_for_later_content() {
    let sheet = Sheet::new(&[("t", r#"font="10pt Courier""#)]);
    let text = |text: &str| sheet.text("t", text, (5.0, 20.0));
    let files = written(&sheet, |sink| {
        sink.page(page(0, late(0)))?;
        sink.page(page(1, text("second")))?;
        sink.late(0, 0, text("first"))
    });
    assert_eq!(files.len(), 2);
    assert!(files[0].contains(">first</text>") && files[1].contains(">second</text>"));

    let renderer = SvgRenderer::for_conversion(&sheet.conversion);
    let mut sink = renderer.stream(&sheet.fo, |_, _| panic!("test: not complete"));
    sink.page(page(0, late(0))).expect("test: waits");
    let error = sink.finish().expect_err("test: open").to_string();
    let expected = "Layout error: place 0 on the page with the index 0 has no content";
    assert_eq!(error, expected);
}
