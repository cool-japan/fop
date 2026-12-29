//! The new layout engine in the harness: a page made by hand becomes a PDF file, and the
//! marks for the new engine work like the others.

use crate::expect::{self, Engine};
use crate::runner::{conversion_of, convert, convert_file, documents, judge, write, Case};
use crate::source::painted_words;
use crate::support::probe::{Probe, Target, Word};
use fop_core::{ComputedStyle, FoTree, FoTreeBuilder};
use fop_fonts::{FontRequest, TextStyle};
use fop_layout::area::page::{
    self, Decoration, LeaderRun, LinkTarget, PageArea, PageNode, PageNodeKind, PagePoint, TextRun,
};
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
        // The rounding of the PDF file
        assert!((a - b).abs() < 0.0011, "{what}: {found:?} != {expected:?}");
    }
}

/// Every expected number is a place of the page or one plus AFM widths.
#[test]
fn a_page_made_by_hand_is_painted_where_it_says() {
    let fo = FoTreeBuilder::new().parse_str(STYLES);
    let fo = fo.expect("test: a valid document");
    let mut pixel = Vec::new();
    let writer = oxiarc_png::Encoder::new(&mut pixel, 1, 1).write_header();
    let mut writer = writer.expect("test: header");
    writer.write_image_data(&[0]).expect("test: pixel");
    drop(writer);

    let conversion = conversion_of("");
    let services = conversion.services();
    let pdf = write(&fo, &conversion, |sink| {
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

        sink.page(first)?;
        sink.page(second)?;
        let late = vec![text("blue", 10.0, "late", [200_000, 120_000])];
        sink.late(0, 0, late)
    });
    let probe = Probe::load(&pdf.expect("test: painted")).expect("test: readable PDF");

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
    // Inside of the borders, of which there is none at the top (XSL-FO 1.1, 7.8)
    near("background", &background[0], &[52.0, 40.0, 248.0, 68.0]);
    let rule = fill(blue);
    let rule = rule.iter().find(|area| area[1] > 90.0);
    near(
        "rule",
        rule.expect("the rule"),
        &[60.0, 100.0, 150.0, 101.5],
    );
    // The box goes on above, so it has no border at 41. The centre of the other one is
    // at 69.
    let rules = page.rules.iter().filter(|r| r.horizontal && r.at < 90.0);
    let borders: Vec<f64> = rules.map(|r| r.at).collect();
    near("border", &borders, &[69.0]);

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
    let conversion = conversion_of("");
    let services = conversion.services();
    let load = |src| services.images.load(services.ctx, None, src);
    let info = load(gif).map(|image| services.images.info(image));
    let size = info.map(|info| info.map(|info| (info.width, info.height)));
    assert_eq!(size, Ok(Some((2, 1))));
    let denied = ImageError::Resource(ResourceError::Denied);
    assert_eq!(load("file:///logo.gif"), Err(denied));
}

const FO: &str = r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="p" page-width="300pt" page-height="200pt">
      <fo:region-body margin-right="280pt"/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="p">
    <fo:flow flow-name="xsl-region-body">
      <fo:block font="10pt Courier">Hello</fo:block>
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

/// The word is 30pt long and the body 20pt wide. The new engine breaks it, while the other one
/// lets it stick out, still on the page.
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

/// The visible text of a PDF file, or of a document, without white space and in order
fn letters<'w>(words: impl IntoIterator<Item = &'w str>) -> String {
    let letters = words.into_iter().flat_map(str::chars);
    // Dots can come from a leader, and a soft hyphen is seen only at the end of a line.
    let is_seen = |c: &char| !matches!(c, '.' | '\u{AD}');
    letters.filter(is_seen).collect()
}

fn painted(pdf: &[u8]) -> String {
    let probe = Probe::load(pdf).expect("test: read");
    let words = probe.pages.iter().flat_map(|page| &page.words);
    let words = words.filter(|word| word.visible);
    letters(words.map(|word| word.text.as_str()))
}

fn asked_for(fo: &str) -> String {
    let words = painted_words(fo).expect("test: words");
    letters(words.iter().map(String::as_str))
}

/// The elements of a document whose words are not looked for in the order of the document,
/// each as often as it is there: static content, whose words are in [`REPEATED`]
fn left_out(document: &str) -> Vec<&'static str> {
    match document {
        "invoice/sixty-rows" => vec!["static-content"; 3],
        "dita/topic" | "notes/footnotes" => vec!["static-content"],
        "column/notes-and-floats" | "notes/before-floats" => vec!["static-content"; 2],
        _ => Vec::new(),
    }
}

/// A document of one page with its footnotes where they are read: after the text of the flow
fn notes_last(fo: &str) -> String {
    let (open, close) = ("<fo:footnote-body>", "</fo:footnote-body>");
    let (mut fo, mut notes) = (fo.to_owned(), String::new());
    while let Some(start) = fo.find(open) {
        let end = fo[start..].find(close).expect("test: closed") + start + close.len();
        notes += &fo[start + open.len()..end - close.len()];
        fo.replace_range(start..end, "");
    }
    fo.replace("</fo:flow>", &(notes + "</fo:flow>"))
}

/// The words of headers and footers that a table repeats after a page break, for all pages
/// but the first, and those of the static content that is [left out](left_out) of the
/// document, for all pages
const REPEATED: &[(&str, &[&str])] = &[
    ("column/breaks-and-tables", &["head"]),
    ("column/notes-and-floats", &["figures", "notes"]),
    ("table/page-breaks", &["KEY", "VALUE", "KEY", "VALUE"]),
    (
        "table/nested-on-alternating-pages",
        &["hen", "hog", "hen", "hog"],
    ),
    ("table/spans", &["HEAD", "LINE"]),
    (
        "invoice/sixty-rows",
        &[
            "Item Description Qty Amount",
            "Item Description Qty Amount",
            "Item Description Qty Amount",
            "Invoice 4711 continued",
            "Invoice 4711 continued",
            "Invoice 4711 continued",
            "Sender Ltd, 1 Road, City",
            "Customer & Sons",
            "Street 9",
            "Invoice no. 4711",
            "Page 1 of 4",
            "Page 2 of 4",
            "Page 3 of 4",
            "Page 4 of 4",
        ],
    ),
    ("dita/topic", &["Installing 1"]),
    ("notes/footnotes", &["notes", "notes", "notes"]),
    ("notes/before-floats", &["figures", "figures", "notes"]),
];

/// No text is lost, doubled or moved at a line or page end. Words that are broken at
/// the end of a line are whole here.
#[test]
fn corpus_documents_keep_their_text() {
    let mut count = 0;
    for name in documents() {
        let case = Case::load(&name).expect("test: a document");
        if !case.new_engine {
            continue;
        }
        let mut fo = notes_last(&case.fo);
        for element in left_out(&name) {
            let (before, rest) = fo
                .split_once(&format!("<fo:{element} "))
                .expect("test: open");
            let end = format!("</fo:{element}>");
            let (_, after) = rest.split_once(&end).expect("test: closed");
            fo = format!("{before}{after}");
        }
        // What these elements show depends on the pages; the checks of the document cover
        // it, page by page.
        if name == "docbook/article" {
            fo = fo.replacen("<fo:page-number/>", "1", 1);
        }
        let changes = ["<fo:page-number-citation", "<fo:retrieve-marker"];
        if changes.iter().any(|element| fo.contains(element)) {
            continue;
        }
        let pdf = convert_file(&case.path, Engine::New);
        let Ok(pdf) = pdf else {
            continue;
        };
        // Leaders of 60pt repeat their content every 20pt (7.22.5).
        for content in ["ab", "cd"].iter().filter(|_| name == "inline/leaders") {
            let once = format!(">{content}</fo:leader>");
            assert_eq!(fo.matches(&once).count(), 1, "{content}");
            fo = fo.replace(&once, &format!(">{}</fo:leader>", content.repeat(3)));
        }
        // The numbers of the pages, with their formats, prefixes and suffixes
        if name == "page/number-formats" {
            for affix in ["prefix", "suffix"] {
                let ends = [
                    format!("<fo:folio-{affix}>"),
                    format!("</fo:folio-{affix}>"),
                ];
                let [start, end] = ends.map(|end| fo.find(&end).expect("test: an affix"));
                fo.replace_range(start..end, "");
                fo = fo.replace(&format!("</fo:folio-{affix}>"), "");
            }
            let labels = [
                "i",
                "ii",
                "iii",
                "1",
                "2",
                "3",
                "X-(E)/z",
                "007",
                "1,234,567",
            ];
            for label in labels {
                fo = fo.replacen("<fo:page-number/>", label, 1);
            }
            assert!(!fo.contains("<fo:page-number/>"));
        }
        let is_beside = [
            "column/",
            "container/",
            "list/",
            "table/",
            "invoice/",
            "labels/",
            "dita/",
            "notes/",
        ];
        if is_beside.iter().any(|family| name.starts_with(family)) {
            // The cells of a row, or a label and its body, go on side by side on the next
            // page, so that the text is not in the order of the document. Containers with a
            // position are painted after the rest of their area. Footnotes and before-floats
            // are at the ends of their page.
            let probe = Probe::load(&pdf).expect("test: read");
            let words = probe.pages.iter().flat_map(|page| &page.words);
            let words = words.filter(|word| word.visible);
            let mut found: Vec<_> = words.map(|word| word.text.clone()).collect();
            let mut expected = painted_words(&fo).expect("test: words");
            // The rows that stand on every page of the table again
            for (document, words) in REPEATED {
                if name == *document {
                    let words = words.iter().flat_map(|words| words.split(' '));
                    expected.extend(words.map(str::to_owned));
                }
            }
            found.sort();
            expected.sort();
            assert_eq!(found, expected, "{name}");
        } else {
            assert_eq!(painted(&pdf), asked_for(&fo), "{name}");
        }
        count += 1;
    }
    assert!(count > 20, "{count}");
}

/// Random numbers that are the same in every run (xorshift)
struct Random(u64);

impl Random {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) % n
    }

    fn one_of<'t>(&mut self, choices: &[&'t str]) -> &'t str {
        choices[self.below(choices.len() as u64) as usize]
    }
}

/// Nested blocks on pages of two sizes. Every word has its number.
fn random_document(random: &mut Random) -> String {
    let mut masters = String::new();
    for name in ["odd", "even"] {
        let (width, height) = (160 + random.below(200), 90 + random.below(200));
        masters += &format!(
            r#"<fo:simple-page-master master-name="{name}" page-width="{width}pt" page-height="{height}pt" margin="20pt"><fo:region-body/></fo:simple-page-master>"#
        );
    }
    let (mut content, mut depth, mut number) = (String::new(), 0, 0);
    for _ in 0..4 + random.below(12) {
        let font = random.one_of(&["Times", "Helvetica", "Courier"]);
        let size = 7 + random.below(8);
        let limits = random.below(4) + 1;
        let others = [
            random.one_of(&["", r#"text-align="justify""#, r#"text-align="end""#]),
            random.one_of(&[
                "",
                "",
                "",
                r#"break-before="page""#,
                r#"break-before="even-page""#,
            ]),
            random.one_of(&["", "", r#"keep-together.within-page="always""#]),
            random.one_of(&["", "", r#"keep-with-next.within-page="7""#]),
            random.one_of(&["", r#"space-before="9pt""#, r#"space-after="4pt""#]),
            random.one_of(&["", "", r#"padding="3pt" border="1pt solid black""#]),
            random.one_of(&["", r#"start-indent="8%""#, r#"text-indent="9pt""#]),
        ];
        content += &format!(
            r#"<fo:block font-family="{font}" font-size="{size}pt" line-height="1.2" widows="{limits}" {}>"#,
            others.join(" ")
        );
        for _ in 0..random.below(80) {
            number += 1;
            content += &match random.below(8) {
                0 => format!("<fo:inline font-weight=\"bold\">b{number}</fo:inline> "),
                1 => format!("half<fo:inline>word{number}</fo:inline> "),
                2 => format!("two-parts{number} "),
                _ => format!("w{number} "),
            };
        }
        depth += 1;
        while depth > 0 && random.below(3) > 0 {
            content += "</fo:block>";
            depth -= 1;
        }
    }
    content += &"</fo:block>".repeat(depth);
    format!(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"><fo:layout-master-set>{masters}<fo:page-sequence-master master-name="both"><fo:repeatable-page-master-alternatives><fo:conditional-page-master-reference master-reference="odd" odd-or-even="odd"/><fo:conditional-page-master-reference master-reference="even"/></fo:repeatable-page-master-alternatives></fo:page-sequence-master></fo:layout-master-set><fo:page-sequence master-reference="both"><fo:flow flow-name="xsl-region-body">{content}</fo:flow></fo:page-sequence></fo:root>"#
    )
}

#[test]
fn random_documents_keep_their_text() {
    for seed in 1..=60 {
        let fo = random_document(&mut Random(seed * 0x9e37_79b9));
        let pdf = convert(&fo, Engine::New).expect("test: converted");
        assert_eq!(painted(&pdf), asked_for(&fo), "seed {seed}: {fo}");
    }
}
