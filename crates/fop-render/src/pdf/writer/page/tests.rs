//! Files that are written page by page, from pages made by hand

use super::seed;
use crate::pdf::{
    PdfCompliance, PdfDocument, PdfPermissions, PdfRenderer, PdfSecurity, PdfValidator,
    ValidationResult,
};
use crate::sheet::{all, background, clip, give, late, link, page, png, turn_left, with_id, Sheet};
use fop_layout::area::{LinkTarget, PageArea, PageNodeKind, PageSink};
use fop_types::Result;

fn sheet() -> Sheet {
    let image = background(&png(20, &[[255, 0, 0]; 200]));
    Sheet::new(&[
        ("t", r#"font="10pt Courier""#),
        ("b", r##"background-color="#ff0000""##),
        ("half", r##"background-color="#0000ff" opacity="0.5""##),
        ("i", &image),
    ])
}

/// The settings for a file that a test can read
fn plain() -> PdfDocument {
    let mut settings = PdfDocument::new();
    settings.compress = false;
    settings
}

fn written_with(
    sheet: &Sheet,
    settings: PdfDocument,
    fill: impl FnOnce(&mut dyn PageSink) -> Result<()>,
) -> Result<Vec<u8>> {
    let renderer = PdfRenderer::for_conversion(&sheet.conversion);
    let mut sink = renderer.stream(settings, &sheet.fo, Vec::new())?;
    fill(&mut sink)?;
    sink.finish()
}

/// The file as text, which the validator has found nothing wrong with
fn written(sheet: &Sheet, fill: impl FnOnce(&mut dyn PageSink) -> Result<()>) -> String {
    let file = written_with(sheet, plain(), fill).expect("test: written");
    assert_eq!(
        PdfValidator::new_strict().validate_pdf(&file),
        ValidationResult::Valid
    );
    String::from_utf8_lossy(&file).into_owned()
}

/// What is between `N 0 obj` and `endobj`
fn object(file: &str, number: &str) -> String {
    let start = format!("\n{number} 0 obj");
    let (_, rest) = file.split_once(&start).expect("test: an object");
    let (object, _) = rest.split_once("endobj").expect("test: endobj");
    object.to_string()
}

/// The number after `key` in a dictionary
fn reference<'a>(object: &'a str, key: &str) -> &'a str {
    let (_, rest) = object.split_once(key).expect("test: a key");
    let digits = rest.trim_start_matches([' ', '[']);
    digits.split(' ').next().expect("test: a number")
}

/// The dictionaries of the pages in the order of the file
fn pages(file: &str) -> Vec<&str> {
    let objects = file.split("endobj");
    objects
        .filter(|o| o.contains("/Type /Page\n") || o.contains("/Type /Page "))
        .collect()
}

/// The content of a page, whose parts are joined by an end of line (7.8.2)
fn content(file: &str, page: &str) -> String {
    let (_, contents) = page.split_once("/Contents").expect("test: /Contents");
    let list = contents.trim_start();
    let list = match list.strip_prefix('[') {
        Some(list) => list.split(']').next(),
        None => list.split('R').next(),
    };
    let words = list.expect("test: references").split_whitespace();
    let numbers: Vec<&str> = words.filter(|word| !matches!(*word, "0" | "R")).collect();
    let streams = numbers.iter().map(|number| {
        let object = object(file, number);
        let (_, rest) = object.split_once("stream\n").expect("test: a stream");
        let (data, _) = rest.split_once("\nendstream").expect("test: its end");
        data.to_string()
    });
    streams.collect::<Vec<_>>().join("\n")
}

fn position(content: &str, part: &str) -> usize {
    let at = content.find(part);
    at.unwrap_or_else(|| panic!("test: no {part:?} in {content}"))
}

/// Later parts of the content come into their places, with the clip that is around them.
#[test]
fn later_content_comes_into_its_place() {
    let sheet = sheet();
    let text = |text: &str, x: f64| sheet.text("t", text, (x, 20.0));
    let nodes = all([
        text("one", 0.0),
        clip(
            [0.0, 0.0, 60.0, 50.0],
            all([late(3), text("three", 80.0), late(4)]),
        ),
        text("five", 100.0),
    ]);
    let file = written(&sheet, |sink| {
        sink.page(page(0, nodes))?;
        sink.page(page(1, text("next", 0.0)))?;
        sink.late(0, 4, text("four", 90.0))?;
        sink.late(0, 3, text("two", 40.0))
    });
    // The second page is complete first, but it stays the second one.
    let tree = file.split("endobj").find(|o| o.contains("/Type /Pages"));
    let kids = tree
        .expect("test: page tree")
        .split_once("/Kids")
        .expect("test: /Kids")
        .1;
    let kids: Vec<&str> = kids.split_whitespace().collect();
    let first = object(&file, kids[0].trim_start_matches('['));
    let content = content(&file, &first);
    let at = [
        "(one)", " re W n", "(two)", "(three)", "(four)", "Q", "(five)",
    ];
    let mut last = 0;
    for part in at {
        let found = last + position(&content[last..], part);
        assert!(found >= last, "{content}");
        last = found;
    }
    let count = |operator: &str| content.lines().filter(|line| *line == operator).count();
    assert_eq!(count("q"), count("Q"));
}

/// Short parts between the places for page numbers are one stream together. A long one is in
/// the file before the page is known to the end, and so a stream of its own.
#[test]
fn short_parts_of_a_page_are_one_stream() {
    let sheet = sheet();
    let long = all::<100>(std::array::from_fn(|line| {
        sheet.text("t", "long", (0.0, line as f64))
    }));
    let line = |place: usize| all([sheet.text("t", "x", (0.0, 5.0)), late(place as u32)]);
    let lines = all::<200>(std::array::from_fn(line));
    for (nodes, streams) in [(lines.clone(), 1), (all([lines, long, line(200)]), 3)] {
        let places = nodes
            .iter()
            .filter(|node| matches!(node.kind, PageNodeKind::Late(_)));
        let places = places.count() as u32;
        let file = written(&sheet, |sink| {
            sink.page(page(0, nodes))?;
            (0..places).rev().try_for_each(|place| {
                sink.late(0, place, sheet.text("t", &format!("n{place}"), (9.0, 5.0)))
            })
        });
        let page = pages(&file)[0];
        let contents = page.split_once("/Contents").expect("test: /Contents").1;
        let contents = contents.trim_start();
        let count = match contents.strip_prefix('[') {
            Some(list) => list.split(']').next().map_or(0, |l| l.matches('R').count()),
            None => 1,
        };
        assert_eq!(count, streams);
        let content = content(&file, page);
        let numbers = (0..places).map(|place| position(&content, &format!("(n{place})")));
        assert!(numbers.is_sorted(), "{content}");
    }
}

#[test]
fn places_without_content_are_an_error() {
    let sheet = sheet();
    let result = written_with(&sheet, plain(), |sink| sink.page(page(0, late(5))));
    let expected = "Layout error: place 5 on the page with the index 0 has no content";
    assert_eq!(result.expect_err("test: open").to_string(), expected);

    let result = written_with(&sheet, plain(), |sink| {
        sink.page(page(0, late(5)))?;
        sink.late(0, 6, Vec::new())
    });
    let expected =
        "Layout error: content for place 6 on the page with the index 0, which waits for none";
    assert_eq!(result.expect_err("test: unknown").to_string(), expected);

    let lost = PageArea {
        late: vec![9],
        ..page(0, Vec::new())
    };
    let result = written_with(&sheet, plain(), |sink| sink.page(lost));
    let expected = "Layout error: place 9 is not on the page with the index 0, which waits for it";
    assert_eq!(result.expect_err("test: nowhere").to_string(), expected);

    let result = written_with(&sheet, plain(), |sink| sink.page(page(1, Vec::new())));
    let expected = "Layout error: the page with the index 1 is number 0";
    assert_eq!(result.expect_err("test: order").to_string(), expected);
}

/// On a page whose content is turned, the rectangle of a link is where the content is. A
/// destination on a later page is known only at the end.
#[test]
fn links_on_turned_pages() {
    let sheet = sheet();
    let to = LinkTarget::Id("later".into());
    let web = LinkTarget::Uri("http://example.com/ä".into());
    let content = all([
        link(to, [10.0, 20.0, 30.0, 5.0], Vec::new()),
        link(web, [50.0, 20.0, 60.0, 5.0], Vec::new()),
    ]);
    let file = written(&sheet, |sink| {
        let first = page(0, turn_left(100.0, content));
        let second = with_id(page(1, Vec::new()), "later", (12.0, 30.0));
        give(sink, vec![first, second])
    });
    let links: Vec<&str> = file
        .split("endobj")
        .filter(|object| object.contains("/Subtype /Link"))
        .collect();
    assert_eq!(links.len(), 2);
    // (x, y) of the content is x' = y and, from the bottom, y' = x. The second one ends at
    // the upper edge of the page.
    let web = links.iter().find(|link| link.contains("/URI"));
    let web = web.expect("test: a link to the web");
    assert!(web.contains("/Rect [20 50 25 100]"), "{web}");
    assert!(web.contains("(http://example.com/%C3%A4)"), "{web}");
    let inner = links.iter().find(|link| !link.contains("/URI"));
    let inner = inner.expect("test: an internal link");
    assert!(inner.contains("/Rect [20 10 25 40]"), "{inner}");
    let pages = pages(&file);
    let second = pages[1]
        .trim_start()
        .split(' ')
        .next()
        .expect("test: a number");
    // 100 - 30 from the bottom
    let target = format!("[{second} 0 R /XYZ 12 70 null]");
    assert!(inner.contains(&target), "{inner} {target}");
}

/// ISO 32000-1, table C.1. It is said once for a document.
#[test]
fn pages_that_viewers_do_not_show_are_reported() {
    for (side, expected) in [(14_400_000, 0), (14_400_001, 1)] {
        let sheet = sheet();
        let of_size = |index| PageArea {
            size: (side, 100_000),
            ..page(index, Vec::new())
        };
        written(&sheet, |sink| give(sink, vec![of_size(0), of_size(1)]));
        let reported = sheet.reported();
        let found = reported
            .iter()
            .filter(|(id, _)| id == "render.page-too-large");
        assert_eq!(found.count(), expected, "{side}");
    }
}

/// Finding pdf-v07: what is translucent is put together first (ISO 32000-1, 11.6.6), so the
/// red below the blue one is not to be seen through it alone.
#[test]
fn opacity_is_that_of_a_group() {
    let sheet = sheet();
    let inside = all([
        sheet.block("b", [10.0, 10.0, 20.0, 20.0], Vec::new()),
        sheet.text("t", "in", (10.0, 20.0)),
        late(1),
    ]);
    let nodes = turn_left(100.0, sheet.block("half", [0.0, 0.0, 50.0, 40.0], inside));
    let file = written(&sheet, |sink| {
        sink.page(page(0, nodes))?;
        sink.late(0, 1, sheet.text("t", "later", (0.0, 5.0)))
    });
    let page = pages(&file)[0];
    let outside = content(&file, page);
    assert!(outside.contains("/GS0 gs\n/Fm1 Do\nQ"), "{outside}");
    assert!(!outside.contains(" rg"), "{outside}");
    assert_eq!(outside.matches("gs").count(), 1);
    assert!(file.contains("/ca 0.5"));

    let group = object(&file, reference(page, "/Fm1"));
    assert!(group.contains("/S /Transparency"), "{group}");
    // The page, 200 wide and 100 high, is 100 wide and 200 high for the turned content. Its
    // y goes to the right, from 100 at the left edge to -100 at the right one.
    assert!(group.contains("/BBox [0 -100 100 100]"), "{group}");
    let parts = ["0 0 1 rg", "1 0 0 rg", "(in)", "/Fm0 Do"];
    let places = parts.map(|part| position(&group, part));
    assert!(places.is_sorted(), "{group}");
    assert!(!group.contains(" gs"), "{group}");

    // The text that comes later is in a form, because the group was written at once.
    let later = object(&file, reference(&group, "/Fm0"));
    assert!(
        later.contains("(later)") && !later.contains("/Group"),
        "{later}"
    );
}

#[test]
fn groups_without_content_leave_nothing() {
    let sheet = Sheet::new(&[("empty", r#"opacity="0.5""#)]);
    let nodes = sheet.block("empty", [0.0, 0.0, 50.0, 40.0], Vec::new());
    let file = written(&sheet, |sink| sink.page(page(0, nodes)));
    assert!(!file.contains("/Form") && !file.contains("/ExtGState"));
}

/// A pattern begins at the corner of the page or the form that it is in, whatever `cm` says
/// (8.7.3.1).
#[test]
fn repeated_images_are_patterns() {
    let sheet = sheet();
    let block = || sheet.block("i", [30.0, 10.0, 50.0, 25.0], Vec::new());
    let half = sheet.block("half", [0.0; 4], block());
    let nodes = all([block(), turn_left(100.0, all([block(), half]))]);
    let file = written(&sheet, |sink| sink.page(page(0, nodes)));
    let patterns = file
        .split("endobj")
        .filter(|o| o.contains("/Type /Pattern"));
    let patterns: Vec<&str> = patterns.collect();
    assert_eq!(patterns.len(), 3);
    for pattern in &patterns {
        assert!(pattern.contains("/XStep 20") && pattern.contains("/YStep 10"));
        assert!(pattern.contains("/BBox [0 0 20 10]"));
        assert!(pattern.contains("20 0 0 10 0 0 cm\n/Im0 Do"));
    }
    // The lower left corner of the first image is at (30, 20) from the top.
    assert!(patterns[0].contains("/Matrix [1 0 0 1 30 80]"));
    // Turned by 90 degrees that is (20, 30) from the bottom.
    assert!(
        patterns[1].contains("/Matrix [0 1 -1 0 20 30]"),
        "{}",
        patterns[1]
    );
    // In the group it is where it is before the turn.
    assert!(
        patterns[2].contains("/Matrix [1 0 0 1 30 80]"),
        "{}",
        patterns[2]
    );
    // The image is in the file once.
    assert_eq!(file.matches("/Subtype /Image").count(), 1);
}

#[test]
fn encrypted_files_are_written_page_by_page() {
    let sheet = sheet();
    let aes = PdfSecurity::new_aes256("owner", "user", PdfPermissions::default());
    let mut settings = plain();
    settings.encrypt(aes).expect("test: no PDF/A");
    let file = written_with(&sheet, settings, |sink| {
        sink.page(page(0, late(0)))?;
        sink.late(0, 0, sheet.text("t", "secret", (0.0, 20.0)))
    });
    let file = file.expect("test: written");
    assert!(!String::from_utf8_lossy(&file).contains("(secret)"));
    let validator = PdfValidator::new_strict().with_password("user");
    assert_eq!(validator.validate_pdf(&file), ValidationResult::Valid);
}

/// A standard font cannot be in the file, so PDF/A is not possible. What is known before
/// the first page is an error before anything is written.
#[test]
fn pdf_a_is_checked_at_both_ends() {
    let sheet = sheet();
    let mut settings = plain();
    let result = settings.set_compliance(PdfCompliance::PdfA1b);
    result.expect("test: possible");
    settings.version = "1.7".to_string();
    let renderer = PdfRenderer::for_conversion(&sheet.conversion);
    let result = renderer.stream(settings, &sheet.fo, Vec::new());
    let error = result.err().expect("test: another version").to_string();
    assert!(error.contains("nothing was written"), "{error}");

    let mut settings = plain();
    let result = settings.set_compliance(PdfCompliance::PdfA1b);
    result.expect("test: possible");
    let result = written_with(&sheet, settings, |sink| {
        sink.page(page(0, sheet.text("t", "x", (0.0, 20.0))))
    });
    let error = result.expect_err("test: no font").to_string();
    assert!(error.contains("the file is not complete"), "{error}");
    assert!(error.contains("Courier"), "{error}");
}

/// Pages can be complete in another order than they have in the file.
#[test]
fn obstacles_for_pdf_a_have_the_number_of_their_page() {
    let sheet = sheet();
    let mut settings = plain();
    let result = settings.set_compliance(PdfCompliance::PdfA1b);
    result.expect("test: possible");
    let result = written_with(&sheet, settings, |sink| {
        sink.page(page(0, all([sheet.text("t", "x", (0.0, 20.0)), late(0)])))?;
        sink.page(page(1, Vec::new()))?;
        sink.page(page(2, Vec::new()))?;
        sink.late(0, 0, Vec::new())
    });
    let error = result.expect_err("test: no font").to_string();
    let line = error.lines().find(|line| line.contains("Courier"));
    let line = line.expect("test: the font");
    assert!(
        line.contains("page 1") && !line.contains("page 3"),
        "{line}"
    );
}

#[test]
fn places_in_later_content_are_an_error() {
    let sheet = sheet();
    let result = written_with(&sheet, plain(), |sink| {
        sink.page(page(0, late(5)))?;
        sink.late(0, 5, late(6))
    });
    let expected = "Layout error: place 6 is in the content of another place for later content";
    assert_eq!(result.expect_err("test: nested").to_string(), expected);
}

/// 7.17.4: the line has the colour of the object with the property, so it can be seen through
/// or not whatever the colour of the text is.
#[test]
fn lines_have_their_own_opacity() {
    let sheet = Sheet::of(
        r##"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"><fo:layout-master-set>
        <fo:simple-page-master master-name="p"><fo:region-body/></fo:simple-page-master>
        </fo:layout-master-set><fo:page-sequence master-reference="p">
        <fo:flow flow-name="xsl-region-body"><fo:block color="#ff0000" font="10pt Courier"
        text-decoration="underline"><fo:inline id="t" color="#0000ff00">x</fo:inline></fo:block>
        </fo:flow></fo:page-sequence></fo:root>"##,
    );
    assert_eq!(sheet.style("t").text.color.a, 0);
    let file = written(&sheet, |sink| {
        sink.page(page(0, sheet.text("t", "x", (0.0, 20.0))))
    });
    let content = content(&file, pages(&file)[0]);
    assert!(content.contains("3 Tr"), "{content}");
    // One letter is 6 wide, and the line is below the baseline.
    let line = content.split_once("1 0 0 rg\n0 ");
    let (_, line) = line.unwrap_or_else(|| panic!("test: no line in {content}"));
    let numbers: Vec<&str> = line.split(' ').take(3).collect();
    let top: f64 = numbers[0].parse().expect("test: a number");
    assert!(top < 80.0 && numbers[1] == "6", "{line}");
    assert!(!content.contains(" gs"), "{content}");
}

/// The key of an encrypted file that has to be the same each time depends on this.
#[test]
fn documents_have_seeds_of_their_own() {
    let seeds = ["red", "red", "blue"].map(|color| {
        let sheet = Sheet::new(&[("a", &format!(r#"color="{color}""#))]);
        seed(&sheet.fo)
    });
    assert_eq!(seeds[0], seeds[1]);
    assert_ne!(seeds[0], seeds[2]);
}
