//! Ids, citations, links and markers in tables and lists, also when these are broken or
//! repeated, and tables and lists in static content
//!
//! As in the tests for [references](super::references), Courier 10pt is 6pt wide in every
//! character, lines are 12pt high and the page is 10pt larger than its body on all sides.

use super::references::{
    alternating, before, document, events, flow, quiet, sequence, Pages, REGIONS,
};
use super::support::Rng;
use crate::area::page::{LinkTarget, PageNodeKind};
use std::fmt::Write;

/// The pages with the first and the last area of some objects, as a page sequence of its own
/// cites them
fn cited(names: &[&str]) -> String {
    let cite = |name: &&str| {
        format!(
            r#"<fo:block><fo:page-number-citation ref-id="{name}"/>-<fo:page-number-citation-last ref-id="{name}"/></fo:block>"#
        )
    };
    sequence("", "", &names.iter().map(cite).collect::<String>())
}

fn marker(text: &str) -> String {
    format!(r#"<fo:marker marker-class-name="m">{text}</fo:marker>"#)
}

fn row(attributes: &str, cells: &[&str]) -> String {
    let cell = |cell: &&str| match cell.strip_prefix('#') {
        // `#name:content` has an id.
        Some(cell) => {
            let (name, content) = cell.split_once(':').expect("test: a name");
            format!(r#"<fo:table-cell id="{name}">{content}</fo:table-cell>"#)
        }
        None => format!("<fo:table-cell>{cell}</fo:table-cell>"),
    };
    let cells: String = cells.iter().map(cell).collect();
    format!("<fo:table-row {attributes}>{cells}</fo:table-row>")
}

/// A table with two columns of 50pt
fn table(attributes: &str, content: &str) -> String {
    format!(
        r#"<fo:table table-layout="fixed" width="100pt" {attributes}><fo:table-column column-width="50pt" number-columns-repeated="2"/>{content}</fo:table>"#
    )
}

fn lines(count: usize) -> String {
    (0..count)
        .map(|n| format!("<fo:block>{n}</fo:block>"))
        .collect()
}

fn top_lines(pages: &Pages, page: usize) -> Vec<(String, f64, f64)> {
    let lines = pages.lines(page).into_iter();
    lines.map(|(text, x, _, y)| (text, x, y)).collect()
}

fn at(text: &str, x: u32, y: u32) -> (String, f64, f64) {
    (text.to_owned(), f64::from(x), f64::from(y))
}

/// Page numbers in a header are those of each page, and its citations are filled in on all
/// of them. What is bound to the header is only where it is for the first time.
#[test]
fn a_repeated_header_has_its_ids_once() {
    let head = row(
        r#"id="hr""#,
        &[
            r#"#hc:<fo:block id="hb">p<fo:page-number/></fo:block>"#,
            r#"<fo:block><fo:page-number-citation ref-id="r3"/>/<fo:page-number-citation-last ref-id="t"/></fo:block>"#,
        ],
    );
    let rows: String = (0..4)
        .map(|n| {
            row(
                &format!(r#"id="r{n}""#),
                &[
                    &format!("<fo:block>{n}</fo:block>"),
                    "<fo:block>x</fo:block>",
                ],
            )
        })
        .collect();
    let content = table(
        r#"id="t""#,
        &format!(
            r#"<fo:table-header id="h">{head}</fo:table-header><fo:table-body id="b">{rows}</fo:table-body>"#
        ),
    );
    let names = ["t", "h", "hr", "hc", "hb", "b", "r1", "r2"];
    let sequences = [sequence("", "", &content), cited(&names)].concat();
    // Room for the header and two rows
    let tree = document((100, 36), "<fo:region-body/>", &sequences);
    let pages = quiet(&tree);
    for (page, rows) in [["0", "1"], ["2", "3"]].iter().enumerate() {
        let mut expected = vec![at(&format!("p{}", page + 1), 10, 10), at("2/2", 60, 10)];
        for (row, y) in rows.iter().zip([22, 34]) {
            expected.extend([at(row, 10, y), at("x", 60, y)]);
        }
        assert_eq!(top_lines(&pages, page), expected);
    }
    for name in ["t", "h", "hr", "hc", "hb"] {
        assert_eq!(pages.id(name), (1, 10.0, 10.0), "{name}");
    }
    assert_eq!(pages.id("b"), (1, 10.0, 22.0));
    assert_eq!(pages.id("r1"), (1, 10.0, 34.0));
    assert_eq!(pages.id("r2"), (2, 10.0, 22.0));
    let found: Vec<_> = (2..pages.pages.len())
        .flat_map(|p| pages.texts(p))
        .collect();
    let expected = ["1-2", "1-1", "1-1", "1-1", "1-1", "1-2", "1-1", "2-2"];
    assert_eq!(found, expected);
}

/// The first place of a footer is the end of the first page, unless it is left out there.
#[test]
fn a_repeated_footer_has_its_ids_once() {
    let rows: String = (0..4)
        .map(|n| row("", &[&format!("<fo:block>{n}</fo:block>")]))
        .collect();
    for (attributes, texts, place, pages_of) in [
        ("", vec!["0", "1", "F"], (1, 10.0, 34.0), "1-1"),
        (
            r#"table-omit-footer-at-break="true""#,
            vec!["0", "1", "2"],
            (2, 10.0, 22.0),
            "2-2",
        ),
    ] {
        let content = table(
            attributes,
            &format!(
                r#"<fo:table-footer>{}</fo:table-footer><fo:table-body>{rows}</fo:table-body>"#,
                row("", &[r#"#f:<fo:block>F</fo:block>"#])
            ),
        );
        let sequences = [sequence("", "", &content), cited(&["f"])].concat();
        let pages = quiet(&document((100, 36), "<fo:region-body/>", &sequences));
        assert_eq!(pages.texts(0), texts);
        assert_eq!(pages.id("f"), place);
        assert_eq!(pages.texts(2), [pages_of]);
    }
}

/// The boxes of a row and its cells are on every page that the row is on, and blocks only
/// where they have something.
#[test]
fn ids_in_a_row_that_is_broken() {
    let inline = r#"<fo:block id="b2">0<fo:block>1</fo:block><fo:inline id="i">2<fo:block>3</fo:block>4</fo:inline></fo:block>"#;
    let content = table(
        "",
        &format!(
            r#"<fo:table-body>{}{}</fo:table-body>"#,
            row(
                r#"id="r""#,
                &[
                    r#"#c1:<fo:block id="b1">a</fo:block>"#,
                    &format!("#c2:{inline}")
                ]
            ),
            row("", &[r#"#c3:<fo:block>z</fo:block>"#]),
        ),
    );
    let names = ["r", "c1", "b1", "c2", "b2", "i", "c3"];
    let sequences = [sequence("", "", &content), cited(&names)].concat();
    let pages = quiet(&document((100, 36), "<fo:region-body/>", &sequences));
    assert_eq!(
        top_lines(&pages, 0),
        [
            at("a", 10, 10),
            at("0", 60, 10),
            at("1", 60, 22),
            at("2", 60, 34)
        ]
    );
    assert_eq!(
        top_lines(&pages, 1),
        [at("3", 60, 10), at("4", 60, 22), at("z", 10, 34)]
    );
    let first = [("r", 10), ("c1", 10), ("b1", 10), ("c2", 60), ("b2", 60)];
    for (name, x) in first {
        assert_eq!(pages.id(name), (1, x.into(), 10.0), "{name}");
    }
    assert_eq!(pages.id("i"), (1, 60.0, 34.0));
    assert_eq!(pages.id("c3"), (2, 10.0, 34.0));
    let found: Vec<_> = (2..pages.pages.len())
        .flat_map(|p| pages.texts(p))
        .collect();
    assert_eq!(found, ["1-2", "1-2", "1-1", "1-2", "1-2", "1-2", "2-2"]);
}

/// A cell in several rows ends with the last of them.
#[test]
fn ids_of_cells_that_span_rows() {
    let content = table(
        "",
        &format!(
            r#"<fo:table-body><fo:table-row id="r1"><fo:table-cell id="s" number-rows-spanned="4"><fo:block id="b">s</fo:block><fo:block>t</fo:block></fo:table-cell><fo:table-cell><fo:block>1</fo:block></fo:table-cell></fo:table-row>{}</fo:table-body>"#,
            [2, 3, 4]
                .map(|n| format!(r#"<fo:table-row id="r{n}"><fo:table-cell column-number="2" id="c{n}"><fo:block>{n}</fo:block></fo:table-cell></fo:table-row>"#))
                .concat()
        ),
    );
    let sequences = [
        sequence("", "", &content),
        cited(&["s", "b", "r1", "r3", "c4"]),
    ]
    .concat();
    let pages = quiet(&document((100, 24), "<fo:region-body/>", &sequences));
    assert_eq!(pages.id("s"), (1, 10.0, 10.0));
    assert_eq!(pages.id("c2"), (1, 60.0, 22.0));
    assert_eq!(pages.id("r3"), (2, 10.0, 10.0));
    let found: Vec<_> = (2..pages.pages.len())
        .flat_map(|p| pages.texts(p))
        .collect();
    assert_eq!(found, ["1-2", "1-1", "1-1", "2-2", "2-2"]);
}

const LIST: &str =
    r#"provisional-distance-between-starts="30pt" provisional-label-separation="6pt""#;

fn item(attributes: &str, label: &str, body: &str) -> String {
    format!(
        r#"<fo:list-item {attributes}><fo:list-item-label end-indent="label-end()" id="l">{label}</fo:list-item-label><fo:list-item-body start-indent="body-start()" id="b">{body}</fo:list-item-body></fo:list-item>"#
    )
}

/// Labels and bodies have no areas of their own: they are where their content is.
#[test]
fn ids_and_links_in_a_list_item_that_is_broken() {
    let body = format!(
        r#"{}<fo:block><fo:basic-link internal-destination="l">x<fo:block/>y</fo:basic-link></fo:block>"#,
        lines(2)
    );
    let content = format!(
        r#"<fo:list-block id="list" {LIST}>{}</fo:list-block>"#,
        item(
            r#"id="item""#,
            r#"<fo:block><fo:page-number-citation-last ref-id="item"/></fo:block>"#,
            &body
        )
    );
    let sequences = [
        sequence("", "", &content),
        cited(&["list", "item", "l", "b"]),
    ]
    .concat();
    let pages = quiet(&document((100, 36), "<fo:region-body/>", &sequences));
    assert_eq!(
        top_lines(&pages, 0),
        [
            at("2", 10, 10),
            at("0", 40, 10),
            at("1", 40, 22),
            at("x", 40, 34)
        ]
    );
    assert_eq!(top_lines(&pages, 1), [at("y", 40, 10)]);
    for (name, x) in [("list", 10), ("item", 10), ("l", 10), ("b", 40)] {
        assert_eq!(pages.id(name), (1, x.into(), 10.0), "{name}");
    }
    let found: Vec<_> = (2..pages.pages.len())
        .flat_map(|p| pages.texts(p))
        .collect();
    assert_eq!(found, ["1-2", "1-2", "1-1", "1-2"]);
    for (page, y) in [(0, 34_000), (1, 10_000)] {
        let nodes = pages.pages[page].nodes.iter();
        let links = nodes.filter_map(|node| match &node.kind {
            PageNodeKind::Link(target) => {
                Some((target.clone(), [node.rect[0], node.rect[2]], node.rect[1]))
            }
            _ => None,
        });
        let links: Vec<_> = links.collect();
        let [(target, inline, top)] = &links[..] else {
            panic!("test: one link on page {page}: {links:?}");
        };
        assert_eq!(target, &LinkTarget::Id("l".into()));
        assert_eq!(*inline, [40_000, 6_000]);
        // Courier reaches from 1.57 below the baseline to 6.29 above it, and the 4.14 that
        // are left of a line are half above and half below.
        assert_eq!(*top, y + 2_070);
    }
}

/// The markers of a header count only at its first place; those of a row and of its cells
/// on all of its pages.
#[test]
fn markers_of_tables() {
    let retrieve = |position: &str, boundary: &str| {
        format!(
            r#"<fo:retrieve-marker retrieve-class-name="m" retrieve-position="{position}" retrieve-boundary="{boundary}"/>"#
        )
    };
    let head = before(&format!(
        "<fo:block>{}|{}|{}</fo:block>",
        retrieve("first-including-carryover", "page"),
        retrieve("last-ending-within-page", "page"),
        retrieve("first-starting-within-page", "page-sequence"),
    ));
    let header = format!(
        r#"<fo:table-header>{}{}</fo:table-header>"#,
        marker("H"),
        row("", &["<fo:block>h</fo:block>"])
    );
    // One line of the body is left for the header, and two for rows.
    let long = format!("{}{}", marker("C"), lines(3));
    let body = format!(
        "<fo:table-body><fo:table-row><fo:table-cell>{long}</fo:table-cell><fo:table-cell>{}<fo:block>x</fo:block></fo:table-cell></fo:table-row>{}</fo:table-body>",
        marker("D"),
        row("", &["<fo:block>1</fo:block>"]).repeat(3)
    );
    let content = table("", &format!("{header}{body}"));
    let tree = document((100, 84), REGIONS, &sequence("", &head, &content));
    let pages = quiet(&tree);
    let heads: Vec<_> = (0..3).map(|page| pages.texts(page)[0].clone()).collect();
    // The box of the second cell goes on although its content has ended.
    assert_eq!(heads, ["H|H|H", "C|D|C", "||D"]);
}

/// Tables and lists around the body: a table with a marker and "page x of y", and a list
#[test]
fn tables_and_lists_in_static_content() {
    let retrieve = r#"<fo:block><fo:retrieve-marker retrieve-class-name="m"/></fo:block>"#;
    let number = r#"<fo:block text-align="end"><fo:page-number/>/<fo:page-number-citation-last ref-id="s"/></fo:block>"#;
    let table = table(
        "",
        &format!(
            r#"<fo:table-header>{}</fo:table-header><fo:table-body>{}</fo:table-body>"#,
            row("", &["<fo:block>T</fo:block>", number]),
            row(r#"id="hr""#, &[retrieve, "<fo:block>u</fo:block>"])
        ),
    );
    let list = format!(
        r#"<fo:list-block {LIST}>{}</fo:list-block>"#,
        item(
            "",
            "<fo:block>*</fo:block>",
            "<fo:block><fo:page-number/></fo:block>"
        )
    );
    let statics = [
        before(&table),
        format!(r#"<fo:static-content flow-name="xsl-region-after">{list}</fo:static-content>"#),
    ]
    .concat();
    let content = ["A", "B"].map(|name| {
        format!(
            r#"<fo:block break-before="page">{}{name}</fo:block>"#,
            marker(name)
        )
    });
    let own = sequence(r#"id="s""#, &statics, &content.concat());
    let sequences = [own, cited(&["hr", "l", "b"])].concat();
    let pages = quiet(&document((100, 84), REGIONS, &sequences));
    for (page, name) in ["A", "B"].iter().enumerate() {
        let number = (page + 1).to_string();
        assert_eq!(
            top_lines(&pages, page),
            [
                at("T", 10, 10),
                // 3 characters at the end of the second column
                at(&format!("{number}/2"), 92, 10),
                at(name, 10, 22),
                at("u", 60, 22),
                at("*", 10, 70),
                at(&number, 40, 70),
                at(name, 10, 34),
            ]
        );
    }
    assert_eq!(pages.id("hr"), (1, 10.0, 22.0));
    assert_eq!(pages.id("b"), (1, 40.0, 70.0));
    assert_eq!(pages.texts(2), ["1-2", "1-2", "1-2"]);
}

/// Something that is not allowed between the parts of a table is left out with a report, and
/// a reference to what is in it leads to the table.
#[test]
fn ids_in_what_a_table_leaves_out() {
    let block = r#"<fo:block><fo:inline id="x">X</fo:inline></fo:block>"#;
    let body = format!(
        "<fo:table-body>{}</fo:table-body>",
        row("", &["<fo:block>a</fo:block>"])
    );
    let own = table("", &format!("{body}{block}"));
    let around = format!(
        "<fo:table-and-caption>{block}{}</fo:table-and-caption>",
        table("", &body)
    );
    for content in [own, around] {
        let tree = flow((100, 36), &format!("<fo:block>0</fo:block>{content}"));
        let (pages, events) = events(&tree);
        assert_eq!(pages.texts(0), ["0", "a"], "{content}");
        assert_eq!(pages.id("x"), (1, 10.0, 22.0), "{content}");
        assert!(!events.is_empty());
        let mut events = events.iter();
        assert!(events.all(|(id, _)| id == "fo.unsupported-element"));
    }
}

/// An object of a random document
#[derive(Debug)]
struct Object {
    /// The words that decide on which pages it is
    words: Vec<usize>,
    /// Whether it is in a header or footer, so that it counts once
    is_once: bool,
}

/// A document with its objects and words, and the numbers of the words in headers and
/// footers
struct Random {
    rng: Rng,
    fo: String,
    objects: Vec<Object>,
    words: usize,
    is_once: bool,
    is_in_list: bool,
    /// Whether there are containers and floats as well
    has_containers: bool,
    /// Whether this is in a container that is never broken
    is_whole: bool,
}

impl Random {
    fn new(rng: Rng, has_containers: bool) -> Self {
        Self {
            rng,
            fo: String::new(),
            objects: Vec::new(),
            words: 0,
            is_once: false,
            is_in_list: false,
            has_containers,
            is_whole: false,
        }
    }

    fn write(&mut self, text: std::fmt::Arguments<'_>) {
        self.fo.write_fmt(text).expect("test: written");
    }

    /// Begins an object with an id and a marker. The result is its number.
    fn open(&mut self, element: &str, attributes: &str) -> usize {
        let name = self.objects.len();
        self.objects.push(Object {
            words: Vec::new(),
            is_once: self.is_once,
        });
        let marker = marker(&name.to_string());
        self.write(format_args!(
            r#"<fo:{element} id="b{name}" {attributes}>{marker}"#
        ));
        name
    }

    fn close(&mut self, element: &str, name: usize, start: usize) {
        self.write(format_args!("</fo:{element}>"));
        self.objects[name].words = (start..self.words).collect();
    }

    fn word(&mut self) {
        let word = self.words;
        self.words += 1;
        self.write(format_args!("<fo:block>w{word}</fo:block>"));
    }

    fn content(&mut self, depth: u32) {
        for n in 0..1 + self.rng.below(3) {
            if self.has_containers && self.rng.one_in(3) {
                match self.rng.below(5) {
                    0 | 1 if depth > 0 => self.container(depth - 1),
                    2 => self.float(),
                    _ => self.window(),
                }
                continue;
            }
            match self.rng.below(5) {
                0 if depth > 0 => self.table(depth - 1),
                1 if depth > 0 => self.list(depth - 1),
                2 => {
                    let start = self.words;
                    let forced = if n > 0 && !self.is_once && !self.is_whole && self.rng.one_in(6) {
                        r#"break-before="page""#
                    } else {
                        ""
                    };
                    let name = self.open("block", forced);
                    self.content(depth.saturating_sub(1));
                    self.close("block", name, start);
                }
                _ => self.word(),
            }
        }
    }

    /// A container that is as high as its content and broken with it
    fn container(&mut self, depth: u32) {
        let start = self.words;
        let name = self.open("block-container", r#"start-indent="0pt""#);
        self.content(depth);
        self.close("block-container", name, start);
    }

    /// A container of a fixed size, turned to any side, in the flow or at a place of its own.
    /// It has room for two lines of ten characters, or for five of four if it is turned.
    fn window(&mut self) {
        let start = self.words;
        let turn = 90 * self.rng.below(4);
        let place = [
            "",
            "",
            r#"absolute-position="absolute" left="6pt" top="3pt""#,
        ];
        let place = place[self.rng.below(3) as usize];
        let name = self.open(
            "block-container",
            &format!(r#"width="60pt" height="24pt" start-indent="0pt" overflow="hidden" reference-orientation="{turn}" {place}"#),
        );
        let was_whole = std::mem::replace(&mut self.is_whole, true);
        let is_turned = !turn.is_multiple_of(180);
        for _ in 0..if is_turned { 2 } else { 1 } {
            let first = self.words;
            let block = self.open("block", "");
            self.word();
            if self.rng.one_in(3) {
                let second = self.words;
                let inner = self.open("block-container", "");
                self.word();
                self.close("block-container", inner, second);
            }
            self.close("block", block, first);
        }
        self.is_whole = was_whole;
        self.close("block-container", name, start);
    }

    /// A block with a float and a line beside it
    fn float(&mut self) {
        let start = self.words;
        let around = self.open("block", "");
        let side = ["start", "end"][self.rng.below(2) as usize];
        self.write(format_args!(r#"<fo:float float="{side}">"#));
        let block = self.open("block", r#"start-indent="0pt""#);
        self.word();
        self.close("block", block, start);
        self.write(format_args!("</fo:float>"));
        self.word();
        self.close("block", around, start);
    }

    fn list(&mut self, depth: u32) {
        let start = self.words;
        let list = self.open(
            "list-block",
            r#"provisional-distance-between-starts="36pt" provisional-label-separation="6pt""#,
        );
        for _ in 0..1 + self.rng.below(3) {
            let first = self.words;
            let item = self.open("list-item", "");
            let label = self.open("list-item-label", r#"end-indent="label-end()""#);
            for _ in 0..1 + self.rng.below(3) {
                self.word();
            }
            self.close("list-item-label", label, first);
            let second = self.words;
            let body = self.open("list-item-body", r#"start-indent="body-start()""#);
            let was_in_list = std::mem::replace(&mut self.is_in_list, true);
            self.content(depth);
            self.is_in_list = was_in_list;
            self.close("list-item-body", body, second);
            self.close("list-item", item, first);
        }
        self.close("list-block", list, start);
    }

    fn row(&mut self, depth: u32, least: u64) {
        let start = self.words;
        let row = self.open("table-row", "");
        let mut cells = Vec::new();
        for _ in 0..2 {
            cells.push(self.open("table-cell", ""));
            if least == 0 {
                if self.has_containers && self.rng.one_in(3) {
                    self.window();
                } else {
                    self.word();
                }
            } else {
                self.content(depth);
            }
            self.write(format_args!("</fo:table-cell>"));
        }
        self.close("table-row", row, start);
        // The boxes of the cells are as high as the row.
        for cell in cells {
            self.objects[cell].words = (start..self.words).collect();
        }
    }

    fn table(&mut self, depth: u32) {
        let start = self.words;
        // In a list, all of the width would be more than there is beside the label. Without
        // a width the cells are made twice, to measure them and for their place.
        let attributes = if self.is_in_list || self.rng.one_in(3) {
            ""
        } else {
            r#"table-layout="fixed" width="100%""#
        };
        let table = self.open("table", attributes);
        let was_once = self.is_once;
        for (element, chance) in [("table-header", 2), ("table-footer", 3)] {
            if self.rng.one_in(chance) {
                self.is_once = true;
                let start = self.words;
                let part = self.open(element, "");
                self.row(0, 0);
                self.close(element, part, start);
                self.is_once = was_once;
            }
        }
        let first = self.words;
        let body = self.open("table-body", "");
        for _ in 0..1 + self.rng.below(3) {
            self.row(depth, 1);
        }
        self.close("table-body", body, first);
        self.close("table", table, start);
    }
}

/// Blocks, lists and tables in each other, each with an id `b...` and a marker, and how many
/// there are
pub(super) fn random_objects(rng: Rng, has_containers: bool) -> (String, usize) {
    let mut random = Random::new(rng, has_containers);
    while random.words < 40 {
        random.content(2);
    }
    (random.fo, random.objects.len())
}

/// Ids, last pages and markers follow from the words on each page, whatever is broken or
/// repeated around them.
#[test]
fn random_tables_and_lists_are_where_their_words_are() {
    let [broken, repeated] = check_random(false, 23);
    assert!(broken > 1_000, "{broken}");
    assert!(repeated > 100, "{repeated}");
}

/// The same with containers, turned ones as well, and floats, in all of these
#[test]
fn random_containers_and_floats_are_where_their_words_are() {
    let [broken, repeated] = check_random(true, 24);
    assert!(broken > 1_000, "{broken}");
    assert!(repeated > 100, "{repeated}");
}

/// How many objects are on several pages, and how many of these are repeated
fn check_random(has_containers: bool, seed: u64) -> [usize; 2] {
    let positions = [
        "first-starting-within-page",
        "first-including-carryover",
        "last-starting-within-page",
        "last-ending-within-page",
    ];
    let head = positions.map(|position| {
        format!(r#"<fo:retrieve-marker retrieve-class-name="m" retrieve-position="{position}"/>/"#)
    });
    let head = before(&format!("<fo:block>{}</fo:block>", head.concat()));
    let (mut broken, mut repeated) = (0, 0);
    let mut rng = Rng(seed);
    for round in 0..300 {
        let mut random = Random::new(Rng(rng.below(1 << 40) + 1), has_containers);
        // Everything is in a block with a marker, so that no page is without one.
        let around = random.open("block", "");
        while random.words < 20 {
            random.content(2);
        }
        random.close("block", around, 0);
        let Random {
            fo, objects, words, ..
        } = random;
        let names: Vec<String> = (0..objects.len()).map(|name| format!("b{name}")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let sequences = [
            sequence(r#"force-page-count="no-force""#, &head, &fo),
            cited(&names).replacen("master", r#"initial-page-number="1" master"#, 1),
        ];
        // Seven or eight lines, and at every second document another width as well. Headers
        // that are twice as high in tables in each other need more.
        let other = [480, 400][round % 2];
        let more = if has_containers { 60 } else { 0 };
        let sizes = [(480, 132 + more), (other, 144 + more)];
        let tree = alternating(sizes, REGIONS, &sequences.concat());
        let pages = quiet(&tree);
        // The first and the last page of every word; those of headers can be on others too.
        let mut extents = vec![[usize::MAX, 0]; words];
        let (mut heads, mut found) = (Vec::new(), Vec::new());
        for page in 0..pages.pages.len() {
            for (at, text) in pages.texts(page).into_iter().enumerate() {
                if let Some(word) = text.strip_prefix('w') {
                    let extent = &mut extents[word.parse::<usize>().expect("test: a number")];
                    *extent = [extent[0].min(page + 1), page + 1];
                } else if at == 0 && text.ends_with('/') {
                    heads.push(text);
                } else {
                    found.push(text);
                }
            }
        }
        let extents: Vec<[usize; 2]> = objects
            .iter()
            .map(|object| {
                let words = object.words.iter().map(|&word| extents[word]);
                let first = words.clone().map(|extent| extent[0]).min();
                let last = words.map(|extent| extent[1]).max();
                let [first, last] = [first, last].map(|page| page.expect("test: a word"));
                assert!(last > 0, "{round}: a word is lost: {fo}");
                broken += usize::from(first != last && !object.is_once);
                repeated += usize::from(first != last && object.is_once);
                [first, if object.is_once { first } else { last }]
            })
            .collect();
        let expected = extents
            .iter()
            .map(|[first, last]| format!("{first}-{last}"));
        assert_eq!(found, expected.collect::<Vec<_>>(), "{round}: {fo}");
        for (name, [first, _]) in names.iter().zip(&extents) {
            assert_eq!(pages.id(name).0 as usize, *first, "{round} {name}: {fo}");
        }
        for (page, head) in (1..).zip(heads) {
            let here = (0..objects.len()).filter(|&name| {
                let [first, last] = extents[name];
                (first..=last).contains(&page)
            });
            let here: Vec<usize> = here.collect();
            let starts = |name: &&usize| extents[**name][0] == page;
            let ends = |name: &&usize| extents[**name][1] == page;
            let [first, last] = [here.first(), here.last()];
            let expected = [
                here.iter().find(starts).or(first),
                first,
                here.iter().rfind(starts).or(last),
                here.iter().rfind(ends).or(last),
            ];
            let expected = expected.map(|name| format!("{}/", name.expect("test: a marker")));
            assert_eq!(head, expected.concat(), "{round}, page {page}: {fo}");
        }
    }
    [broken, repeated]
}
