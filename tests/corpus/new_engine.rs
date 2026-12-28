//! The new layout engine in the harness: a page made by hand goes through the area
//! tree into a PDF file, and the marks for the new engine work like the others.

use crate::expect::{self, Engine};
use crate::runner::{judge, paint, with_services, Case};
use crate::support::probe::{Probe, Target, Word};
use fop_core::{ComputedStyle, FoTree, FoTreeBuilder};
use fop_fonts::{FontRequest, TextStyle};
use fop_layout::area::page::{
    self, Decoration, LeaderRun, LinkTarget, PageArea, PageNode, PageNodeKind, PagePoint, PageSink,
    TextRun,
};
use fop_layout::flow::compat::AreaTreeSink;
use fop_resources::{ImageError, ResourceError};
use fop_types::Length;
use std::sync::Arc;

/// The styles for the page below. Its content is never laid out.
const STYLES: &str = r##"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="p"><fo:region-body/></fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="p">
    <fo:flow flow-name="xsl-region-body">
      <fo:block id="box" background-color="#00ff00" border="2pt solid #0000ff"/>
      <fo:block id="red" color="#ff0000" font="bold 12pt Times"/>
      <fo:block id="blue" color="#0000ff" font="10pt Courier"/>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"##;

fn style(fo: &FoTree, id: &str) -> Arc<ComputedStyle> {
    let node = fo.id_registry().lookup_id(id).and_then(|id| fo.get(id));
    Arc::clone(&node.expect("test: an object with this id").style)
}

fn near(what: &str, found: &[f64], expected: &[f64]) {
    assert_eq!(found.len(), expected.len(), "{what}");
    for (a, b) in found.iter().zip(expected) {
        // One millipoint for the area tree, and the rounding of the PDF file
        assert!((a - b).abs() < 0.0021, "{what}: {found:?} != {expected:?}");
    }
}

/// Every expected number is a place of the page or one plus AFM widths.
#[test]
fn a_page_made_by_hand_is_painted_where_it_says() {
    let fo = FoTreeBuilder::new().parse_str(STYLES);
    let fo = fo.expect("test: a valid document");
    let mut pixel = Vec::new();
    let writer = png::Encoder::new(&mut pixel, 1, 1).write_header();
    let mut writer = writer.expect("test: header");
    writer.write_image_data(&[0]).expect("test: pixel");
    drop(writer);

    let tree = with_services(|services| {
        let text = |id: &str, size: f64, text: &str, [x, baseline]: [i32; 2]| {
            let style = style(&fo, id);
            let mut font = FontRequest::new(style.font.family[0].as_str());
            font.weight = style.font.weight;
            let font = TextStyle::new(font, Length::from_pt(size));
            let line = services.fonts.shape_line(services.ctx, text, &font);
            let line = line.expect("test: shaped");
            let rect = [x, 0, line.width().millipoints(), 0];
            let run = TextRun {
                line,
                baseline,
                style,
            };
            PageNode::new(None, rect, PageNodeKind::Text(run))
        };
        let link = |rect, target| PageNode::new(None, rect, PageNodeKind::Link(target));

        let mut first = PageArea {
            label: "i".into(),
            size: (300_000, 200_500),
            ..PageArea::default()
        };
        let nodes = &mut first.nodes;
        let region = PageNodeKind::Viewport {
            transform: None,
            clip: true,
        };
        let region = page::open(
            nodes,
            PageNode::new(None, [40_000, 30_000, 220_000, 150_000], region),
        );
        let decoration = Decoration {
            style: style(&fo, "box"),
            open: [true, false, false, false],
        };
        let block = PageNodeKind::Block(decoration);
        let block = PageNode::new(None, [50_000, 40_000, 200_000, 30_000], block);
        let block = page::open(nodes, block);
        let line = PageNodeKind::Line { baseline: 57_500 };
        let line = PageNode::new(None, [52_000, 47_000, 196_000, 14_000], line);
        let line = page::open(nodes, line);
        page::open(nodes, text("red", 12.0, "Red word", [55_250, 57_500]));
        page::open(nodes, text("blue", 10.0, "x y", [150_000, 57_501]));
        let uri = LinkTarget::Uri("http://example.com/".into());
        page::open(nodes, link([78_914, 48_000, 26_664, 12_000], uri));
        let id = LinkTarget::Id("target".into());
        page::open(nodes, link([150_000, 49_000, 18_000, 11_000], id));
        page::close(nodes, line);
        page::close(nodes, block);
        let leader = PageNodeKind::Leader(LeaderRun {
            style: style(&fo, "blue"),
        });
        page::open(
            nodes,
            PageNode::new(None, [60_000, 100_000, 90_000, 1_500], leader),
        );
        page::open(nodes, PageNode::new(None, [0; 4], PageNodeKind::Late(0)));
        page::close(nodes, region);
        first.late = vec![0];

        let mut second = PageArea {
            index: 1,
            label: "ii".into(),
            size: (120_000, 90_000),
            ..PageArea::default()
        };
        let point = PagePoint {
            page: 1,
            label: Arc::clone(&second.label),
            at: (30_000, 70_000),
        };
        second.ids = vec![("target".into(), point)];
        let image = services.images.insert(services.ctx, pixel.into());
        let image = PageNodeKind::Image(image.expect("test: an image"));
        let image = PageNode::new(None, [10_000, 20_000, 50_000, 25_000], image);
        page::open(&mut second.nodes, image);

        let mut sink = AreaTreeSink::new(&fo, services);
        sink.page(first).expect("test: taken");
        sink.page(second).expect("test: taken");
        let late = vec![text("blue", 10.0, "late", [200_000, 120_000])];
        sink.late(0, 0, late).expect("test: taken");
        sink.finish().expect("test: complete")
    });
    let pdf = paint(&tree, &fo).expect("test: painted");
    let probe = Probe::load(&pdf).expect("test: readable PDF");

    let sizes = probe.pages.iter().flat_map(|p| [p.width, p.height]);
    let sizes: Vec<f64> = sizes.collect();
    near("pages", &sizes, &[300.0, 200.5, 120.0, 90.0]);
    let page = &probe.pages[0];
    // Times-Bold: R 722, e 444, d 556; space 250; w 722, o 500, r 444, d 556.
    // Courier: 600 for every character.
    let red = [1.0, 0.0, 0.0];
    let blue = [0.0, 0.0, 1.0];
    let expected = [
        ("Red", 55.25, 75.914, 57.5, 12.0, "Times-Bold", red),
        ("word", 78.914, 105.578, 57.5, 12.0, "Times-Bold", red),
        ("x", 150.0, 156.0, 57.501, 10.0, "Courier", blue),
        ("y", 162.0, 168.0, 57.501, 10.0, "Courier", blue),
        ("late", 200.0, 224.0, 120.0, 10.0, "Courier", blue),
    ];
    let words: Vec<&Word> = page.words.iter().collect();
    assert_eq!(words.len(), expected.len(), "{words:?}");
    for (word, (text, left, right, baseline, size, font, fill)) in words.iter().zip(expected) {
        assert_eq!((word.text.as_str(), word.font.as_str()), (text, font));
        let found = [word.x0, word.x1, word.baseline, word.size];
        near(text, &found, &[left, right, baseline, size]);
        assert_eq!(word.fill, fill, "{text}");
        assert!(word.visible, "{text}");
    }

    assert_eq!(page.links.len(), 2);
    near("link", &page.links[0].area, &[78.914, 48.0, 105.578, 60.0]);
    let uri = Target::Uri("http://example.com/".into());
    assert_eq!(page.links[0].target, uri);
    near("link", &page.links[1].area, &[150.0, 49.0, 168.0, 60.0]);
    assert_eq!(page.links[1].target, Target::Page(1, Some(70.0)));

    let fill = |colour: [f64; 3]| {
        let fills = page.fills.iter().filter(|(c, _)| *c == colour);
        fills.map(|(_, area)| *area).collect::<Vec<_>>()
    };
    let background = fill([0.0, 1.0, 0.0]);
    assert_eq!(background.len(), 1);
    near("background", &background[0], &[50.0, 40.0, 250.0, 70.0]);
    let rule = fill(blue);
    let rule = rule.iter().find(|area| area[1] > 90.0);
    near(
        "rule",
        rule.expect("the rule"),
        &[60.0, 100.0, 150.0, 101.5],
    );
    // The box goes on above, so it has no border at 41. The centre of the other one is
    // at 69, but the PDF writer paints it half of its width too far out (pdf-22).
    let rules = page.rules.iter().filter(|r| r.horizontal && r.at < 90.0);
    let borders: Vec<f64> = rules.map(|r| r.at).collect();
    assert_eq!(borders.len(), 1, "{borders:?}");
    assert!((borders[0] - 69.0).abs() <= 1.0, "{borders:?}");

    assert_eq!(probe.pages[1].images.len(), 1);
    near(
        "image",
        &probe.pages[1].images[0],
        &[10.0, 20.0, 60.0, 45.0],
    );
}

/// The letter of the corpus has its logo in a data: URI.
#[test]
fn the_new_engine_can_load_images_in_the_document_only() {
    let gif = "data:image/gif;base64,R0lGODlhAgABAIAAAP///wAAACwAAAAAAgABAAACAoRRADs=";
    with_services(|services| {
        let load = |src| services.images.load(services.ctx, None, src);
        let info = load(gif).map(|image| services.images.info(image));
        let size = info.map(|info| info.map(|info| (info.width, info.height)));
        assert_eq!(size, Ok(Some((2, 1))));
        let denied = ImageError::Resource(ResourceError::Denied);
        assert_eq!(load("file:///logo.gif"), Err(denied));
    });
}

const FO: &str = r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="p" page-width="300pt" page-height="200pt">
      <fo:region-body/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="p">
    <fo:flow flow-name="xsl-region-body">
      <fo:block-container><fo:block>Hello</fo:block></fo:block-container>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"#;

/// `{count}` and `{words}` stand for marks.
const EXPECTATIONS: &str = r#"summary = "s"
new_engine = true
[recall]
known_failure_new = ["S4-I2"]
[[check]]
kind = "page-size"
width = 300
height = 200
derivation = "x"
[[check]]
kind = "page-count"
expect = 1
{count}
derivation = "x"
[[check]]
kind = "words"
expect = "Hello"
{words}
derivation = "x"
"#;

const MARK: &str = r#"known_failure_new = ["S4-I2"]"#;

fn expectations(count: &str, words: &str) -> String {
    EXPECTATIONS
        .replace("{count}", count)
        .replace("{words}", words)
}

/// Converts a document as the tests of the corpus do.
fn run(expectations: &str) -> crate::runner::Report {
    let directory = tempfile::tempdir().expect("test: temporary directory");
    let path = directory.path().join("demo.fo");
    std::fs::write(&path, FO).expect("test: write");
    std::fs::write(path.with_extension("expect.toml"), expectations).expect("test: write");
    let case = Case::read("demo", path).unwrap_or_else(|e| panic!("{e}"));
    case.run()
}

/// The new engine leaves the container out, so that the page is empty; the other one
/// paints the word on it.
#[test]
fn a_document_is_judged_for_both_engines() {
    let report = run(&expectations("", MARK));
    let expected = "demo: 7 passed, 0 known failures, 0 blocked, 0 problems\n\
                    demo (new engine): 5 passed, 2 known failures, 0 blocked, 0 problems\n  \
                    known recall [S4-I2]: ";
    assert!(report.text.starts_with(expected), "{}", report.text);
    assert_eq!(report.problems, 0);

    let shipped_only = expectations("", "")
        .replace(MARK, "")
        .replace("true", "false");
    let report = run(&shipped_only);
    let expected = "demo: 7 passed, 0 known failures, 0 blocked, 0 problems\n";
    assert_eq!(report.text, expected);
}

#[test]
fn known_failures_of_the_new_engine_must_keep_failing() {
    let report = run(&expectations(MARK, MARK));
    assert_eq!(report.problems, 1, "{}", report.text);
    let expected = "UNEXPECTED PASS page-count#1 (line 10): remove known_failure_new [S4-I2]";
    assert!(report.text.contains(expected), "{}", report.text);

    // A failure without a mark
    let report = run(&expectations("", ""));
    assert_eq!(report.problems, 1, "{}", report.text);
    assert!(report.text.contains("FAIL words#1"), "{}", report.text);
}

#[test]
fn a_mark_is_for_one_engine_only() {
    let problems = |key: &str, engine| {
        let text = expectations("", &format!(r#"{key} = ["table-01"]"#));
        let checks = expect::parse(&text).expect("test: expectations").checks;
        let words: Vec<_> = checks
            .into_iter()
            .filter(|check| check.name.starts_with("words"))
            .collect();
        // An empty page
        let pdf = crate::harness_tests::fixtures::page("");
        let probe = Probe::load(&pdf).map_err(expect::Failure::Unreadable);
        judge("demo", FO, &words, &probe, engine).problems
    };
    assert_eq!(problems("known_failure", Engine::Shipped), 0);
    assert_eq!(problems("known_failure", Engine::New), 1);
    assert_eq!(problems("known_failure_new", Engine::Shipped), 1);
    assert_eq!(problems("known_failure_new", Engine::New), 0);
}

#[test]
fn marks_of_the_new_engine_are_checked() {
    let error = |text: &str| expect::parse(text).expect_err("test: must be rejected");
    let good = expectations("", MARK);
    assert!(expect::parse(&good).expect("test: valid").new_engine);
    let without = good.replace("new_engine = true", "");
    assert!(error(&without).contains("recall: known_failure_new"));
    let without = without.replacen(MARK, "", 1);
    assert!(error(&without).contains("words#1"));
    assert!(error(&good.replace("= true", "= 1")).contains("true or false"));
    for (mark, message) in [
        ("[]", "known_failure_new needs at least one"),
        (r#"["later"]"#, "finding id"),
        (r#"["S4-"]"#, "finding id"),
        (r#"["S-I2"]"#, "finding id"),
        (r#"["S4-i2"]"#, "finding id"),
    ] {
        let text = good.replace(r#"["S4-I2"]"#, mark);
        assert!(error(&text).contains(message), "{mark}");
    }
    // The shipped engine has no units that are to come.
    let shipped = good.replace(MARK, r#"known_failure = ["S4-I2"]"#);
    assert!(error(&shipped).contains("finding id"));
    let finding = good.replace("S4-I2", "table-01");
    assert!(expect::parse(&finding).is_ok());
}
