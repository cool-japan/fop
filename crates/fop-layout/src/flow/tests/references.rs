//! Ids, page number citations, markers and static content on finished pages
//!
//! Courier 10pt is 6pt wide in every character. The page is 10pt larger than its body on
//! all sides, unless a test says something else.

use super::support::Rng;
use super::text::Job;
use crate::area::{PageArea, PageNode, PageNodeKind, PageSink};
use crate::flow::inline::collect::WORK;
use crate::flow::page::inserts::Inserts;
use crate::flow::page::master::PageMasters;
use crate::flow::page::regions::{separator, Statics};
use crate::flow::reference::References;
use crate::flow::tree::FrameIds;
use crate::flow::{DocumentLayout, LayoutContext};
use fop_core::{FoNode, FoNodeData, FoTree, FoTreeBuilder};
use fop_types::Result;
use std::collections::HashMap;
use std::fmt::Write;

/// The pages of a document, with the lines that came later in their places
#[derive(Default)]
pub(super) struct Pages {
    pub(super) pages: Vec<PageArea>,
    pub(super) late: HashMap<(u32, u32), Vec<PageNode>>,
}

impl PageSink for Pages {
    fn page(&mut self, page: PageArea) -> Result<()> {
        assert_eq!(page.index as usize, self.pages.len());
        self.pages.push(page);
        Ok(())
    }

    fn late(&mut self, page: u32, place: u32, nodes: Vec<PageNode>) -> Result<()> {
        assert!(self.pages[page as usize].late.contains(&place));
        assert!(self.late.insert((page, place), nodes).is_none());
        Ok(())
    }
}

/// A line: its text, the ends of its glyphs and its top, in points
pub(super) type Line = (String, f64, f64, f64);

impl Pages {
    pub(super) fn lines(&self, page: usize) -> Vec<Line> {
        let page = &self.pages[page];
        let mut nodes: Vec<&PageNode> = Vec::new();
        for node in &page.nodes {
            if let PageNodeKind::Late(place) = node.kind {
                nodes.extend(&self.late[&(page.index, place)]);
            } else {
                nodes.push(node);
            }
        }
        let mut lines: Vec<Line> = Vec::new();
        let points = |at: i32| f64::from(at) / 1000.0;
        for node in nodes {
            let [x, y, width, _] = node.rect;
            match &node.kind {
                PageNodeKind::Line { .. } => {
                    lines.push((String::new(), f64::MAX, f64::MIN, points(y)));
                }
                PageNodeKind::Text(run) => {
                    let line = lines.last_mut().expect("test: text is in a line");
                    let glyphs = run.line.positions().filter(|g| g.first_of_cluster);
                    line.0.extend(glyphs.map(|g| g.cluster_text));
                    line.1 = line.1.min(points(x));
                    line.2 = line.2.max(points(x + width));
                }
                _ => {}
            }
        }
        lines
    }

    pub(super) fn texts(&self, page: usize) -> Vec<String> {
        self.lines(page).into_iter().map(|line| line.0).collect()
    }

    /// The ids with their pages, from 1, and their places in points, by name
    pub(super) fn ids(&self) -> Vec<(String, u32, f64, f64)> {
        let ids = self.pages.iter().flat_map(|page| {
            page.ids.iter().map(|(id, point)| {
                assert_eq!((point.page, &point.label), (page.index, &page.label));
                let [x, y] = [point.at.0, point.at.1].map(|at| f64::from(at) / 1000.0);
                (id.to_string(), point.page + 1, x, y)
            })
        });
        let mut ids: Vec<_> = ids.collect();
        ids.sort_by(|a, b| a.0.cmp(&b.0));
        ids
    }

    pub(super) fn id(&self, name: &str) -> (u32, f64, f64) {
        let found = self.ids().into_iter().filter(|(id, ..)| id == name);
        let found: Vec<_> = found.map(|(_, page, x, y)| (page, x, y)).collect();
        assert_eq!(found.len(), 1, "{name}");
        found[0]
    }
}

pub(super) const REGIONS: &str = r#"<fo:region-body margin-top="24pt" margin-bottom="24pt"/><fo:region-before extent="24pt"/><fo:region-after extent="24pt"/>"#;

fn parse(document: &str) -> FoTree {
    let tree = FoTreeBuilder::new().parse_str(document);
    tree.expect("test: a valid document")
}

/// A document whose pages have room for `size` points and these regions
pub(super) fn document(size: (u32, u32), regions: &str, sequences: &str) -> FoTree {
    alternating([size; 2], regions, sequences)
}

/// The same with other sizes on odd and on even pages
pub(super) fn alternating(sizes: [(u32, u32); 2], regions: &str, sequences: &str) -> FoTree {
    with_last(sizes, None, regions, sequences)
}

/// The same with another size for the last page
pub(super) fn with_last(
    sizes: [(u32, u32); 2],
    last: Option<(u32, u32)>,
    regions: &str,
    sequences: &str,
) -> FoTree {
    let names = ["last", "odd", "even"].into_iter();
    let sizes = [last, Some(sizes[0]), Some(sizes[1])];
    let masters = names.zip(sizes).filter_map(|(name, size)| {
        // The names of the regions are the same, but an id can be there only once.
        let regions = if name == "odd" {
            regions.to_owned()
        } else {
            regions.replace(" id=", " role=")
        };
        Some((name, size?, regions))
    });
    with_masters(&masters.collect::<Vec<_>>(), sequences)
}

/// A document with masters for `odd`, `even` and `last` pages, each with the size of the room on
/// its pages and its regions
pub(super) fn with_masters(kinds: &[(&str, (u32, u32), String)], sequences: &str) -> FoTree {
    let mut masters = String::new();
    let mut choices = String::new();
    for (name, (width, height), regions) in kinds {
        let (width, height) = (width + 20, height + 20);
        write!(masters, r#"<fo:simple-page-master master-name="{name}" page-width="{width}pt" page-height="{height}pt" margin="10pt">{regions}</fo:simple-page-master>"#)
            .expect("test: written");
        let which = if *name == "last" {
            "page-position"
        } else {
            "odd-or-even"
        };
        write!(
            choices,
            r#"<fo:conditional-page-master-reference master-reference="{name}" {which}="{name}"/>"#
        )
        .expect("test: written");
    }
    parse(&format!(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format" font-family="Courier" font-size="10pt" line-height="12pt"><fo:layout-master-set>{masters}<fo:page-sequence-master master-name="m"><fo:repeatable-page-master-alternatives>{choices}</fo:repeatable-page-master-alternatives></fo:page-sequence-master></fo:layout-master-set>{sequences}</fo:root>"#
    ))
}

pub(super) fn sequence(attributes: &str, statics: &str, content: &str) -> String {
    format!(
        r#"<fo:page-sequence master-reference="m" {attributes}>{statics}<fo:flow flow-name="xsl-region-body">{content}</fo:flow></fo:page-sequence>"#
    )
}

/// One page sequence with nothing but a body
pub(super) fn flow(size: (u32, u32), content: &str) -> FoTree {
    document(size, "<fo:region-body/>", &sequence("", "", content))
}

pub(super) fn before(content: &str) -> String {
    format!(r#"<fo:static-content flow-name="xsl-region-before">{content}</fo:static-content>"#)
}

fn run(job: &Job, tree: &FoTree) -> Pages {
    let mut pages = Pages::default();
    let layout = DocumentLayout::new(tree, job.services());
    layout.run(&mut pages).expect("test: laid out");
    let places: usize = pages.pages.iter().map(|page| page.late.len()).sum();
    assert_eq!(pages.late.len(), places, "every place gets its line");
    pages
}

/// The pages of a document without any event
pub(super) fn quiet(tree: &FoTree) -> Pages {
    let job = Job::new();
    let pages = run(&job, tree);
    let events = job.events.take();
    assert!(events.is_empty(), "{events:?}");
    pages
}

/// The events of a document: their ids and the values of their first parameters
pub(super) fn events(tree: &FoTree) -> (Pages, Vec<(String, String)>) {
    let job = Job::new();
    let pages = run(&job, tree);
    let events = job.events.take().into_iter().map(|event| {
        let param = event.params.first().map(|(_, value)| value.clone());
        assert!(event.location.is_some(), "{event:?}");
        (event.id.as_str().to_owned(), param.unwrap_or_default())
    });
    (pages, events.collect())
}

pub(super) fn event(id: &str, param: &str) -> (String, String) {
    (id.to_owned(), param.to_owned())
}

/// An id is where the border rectangle of a block begins, or an inline object in its line.
#[test]
fn ids_are_at_the_first_area_of_their_object() {
    let tree = flow(
        (120, 48),
        r#"<fo:block id="a">one <fo:inline id="b">two <fo:inline id="c" border="1pt solid black" padding="1pt">x</fo:inline></fo:inline></fo:block><fo:wrapper id="d"><fo:block id="e" border-top="2pt solid black" start-indent="20pt" space-before="3pt">y</fo:block></fo:wrapper><fo:block break-before="page">z<fo:wrapper id="f"/><fo:block id="g">w</fo:block></fo:block>"#,
    );
    let pages = quiet(&tree);
    let at = |name: &str, page, x, y| (name.to_owned(), page, x, y);
    assert_eq!(
        pages.ids(),
        [
            at("a", 1, 10.0, 10.0),
            // "one " has 4 characters, "two " as many
            at("b", 1, 34.0, 10.0),
            at("c", 1, 58.0, 10.0),
            // The wrapper has no area. Its id is where that of the first block in it is.
            at("d", 1, 30.0, 25.0),
            at("e", 1, 30.0, 25.0),
            at("f", 2, 16.0, 10.0),
            at("g", 2, 10.0, 22.0),
        ]
    );
}

/// The page sequence, its flow, the regions and the objects around it have places as well.
#[test]
fn ids_of_objects_around_the_flow() {
    let regions = r#"<fo:region-body id="body" margin-top="24pt"/><fo:region-before id="head" extent="24pt"/>"#;
    let content = r#"<fo:block id="s">x</fo:block><fo:block break-before="page">y</fo:block>"#;
    let one = sequence(r#"id="one""#, "", content).replace("<fo:flow ", r#"<fo:flow id="flow" "#);
    let two = sequence(r#"id="two""#, "", "<fo:block>z</fo:block>");
    let tree = document(
        (100, 72),
        regions,
        &format!(r#"<fo:page-sequence-wrapper id="both">{one}{two}</fo:page-sequence-wrapper>"#),
    );
    let pages = quiet(&tree);
    assert_eq!(pages.id("both"), (1, 0.0, 0.0));
    assert_eq!(pages.id("one"), (1, 0.0, 0.0));
    assert_eq!(pages.id("two"), (3, 0.0, 0.0));
    assert_eq!(pages.id("head"), (1, 10.0, 10.0));
    assert_eq!(pages.id("body"), (1, 10.0, 34.0));
    assert_eq!(pages.id("flow"), (1, 10.0, 34.0));
}

/// In a turned region the place is the upper left corner of the area as it is seen: a link to
/// it shows the page from there on.
#[test]
fn ids_in_turned_regions() {
    let regions = r#"<fo:region-body margin-top="24pt"/><fo:region-before extent="24pt" reference-orientation="180"/>"#;
    let head = before(r#"<fo:block start-indent="6pt" id="h">x</fo:block>"#);
    let tree = document(
        (100, 72),
        regions,
        &sequence("", &head, "<fo:block>z</fo:block>"),
    );
    // The region is [10, 10, 100, 24]; its content begins in the corner at (110, 34). The
    // block is 100 - 6 wide and 12 high.
    assert_eq!(quiet(&tree).id("h"), (1, 10.0, 22.0));
}

/// Empty blocks and loose ids stay on their side of a page break.
#[test]
fn ids_without_an_area_are_on_the_right_page() {
    let tree = flow(
        (100, 48),
        r#"<fo:block>a</fo:block><fo:block id="old" keep-with-previous="always"/><fo:block id="new" break-before="page"/><fo:block>b</fo:block><fo:wrapper id="around"><fo:block>c</fo:block></fo:wrapper><fo:wrapper id="next"/><fo:block break-before="page">d</fo:block><fo:block id="outer"><fo:block id="inner"/></fo:block><fo:block id="lone" break-before="page"/><fo:block break-before="page">e <fo:page-number-citation-last ref-id="around"/><fo:page-number-citation-last ref-id="outer"/></fo:block><fo:block id="end"/>"#,
    );
    let pages = quiet(&tree);
    let found: Vec<_> = pages
        .ids()
        .into_iter()
        .map(|(id, page, ..)| (id, page))
        .collect();
    let expected = [
        ("around", 2),
        ("end", 5),
        ("inner", 3),
        ("lone", 4),
        ("new", 2),
        // It follows the break, as the text after it does.
        ("next", 3),
        ("old", 1),
        ("outer", 3),
    ];
    assert_eq!(found, expected.map(|(id, page)| (id.to_owned(), page)));
    assert_eq!(pages.texts(4), ["e 23"]);
}

/// The same when what follows an empty block is made again at another width
#[test]
fn ids_without_an_area_go_on_at_another_width() {
    let empty = |id: &str| format!(r#"<fo:block id="{id}" break-before="page"/>"#);
    let content = format!(
        r#"<fo:block>a</fo:block>{}<fo:block id="b2"/>{}<fo:block id="c2"/>{}<fo:wrapper id="d2"/><fo:block break-before="page">e</fo:block>"#,
        empty("b"),
        empty("c"),
        empty("d")
    );
    let tree = alternating(
        [(60, 24), (90, 24)],
        "<fo:region-body/>",
        &sequence("", "", &content),
    );
    let ids: Vec<_> = quiet(&tree)
        .ids()
        .into_iter()
        .map(|(id, page, ..)| (id, page))
        .collect();
    let expected = [
        ("b", 2),
        ("b2", 2),
        ("c", 3),
        ("c2", 3),
        ("d", 4),
        ("d2", 5),
    ];
    assert_eq!(ids, expected.map(|(id, page)| (id.to_owned(), page)));
}

/// Everything in a before-float is where it is seen, at the top of the page, and objects that
/// are left out have a place for all ids in them.
#[test]
fn ids_in_objects_that_are_left_out() {
    let row = r#"<fo:table-row id="r"><fo:table-cell id="c"><fo:block id="b">X</fo:block></fo:table-cell></fo:table-row>"#;
    let tree = flow(
        (200, 60),
        &format!(
            r#"<fo:block>a</fo:block><fo:float float="before"><fo:table id="t"><fo:table-body>{row}</fo:table-body></fo:table></fo:float><fo:block>b<fo:inline-container><fo:block id="i">X</fo:block></fo:inline-container> <fo:leader leader-pattern="use-content" leader-length="12pt"><fo:inline id="l">x</fo:inline></fo:leader> <fo:page-number-citation ref-id="c"/><fo:page-number-citation ref-id="i"/><fo:page-number-citation ref-id="l"/></fo:block>"#
        ),
    );
    let (pages, events) = events(&tree);
    assert!(
        events.iter().all(|(id, _)| id == "fo.unsupported-element"),
        "{events:?}"
    );
    for id in ["t", "r", "c", "b"] {
        assert_eq!(pages.id(id), (1, 10.0, 10.0), "{id}");
    }
    // An inline-container is laid out: its content begins below the half-leading of the
    // line, (12 - 7.86) / 2, and "X" is 6pt wide. Above it are the float and "a".
    assert_eq!(pages.id("i"), (1, 16.0, 36.07));
    assert_eq!(pages.id("l"), (1, 28.0, 34.0));
    assert!(
        pages.texts(0).iter().any(|text| text.ends_with(" 111")),
        "{:?}",
        pages.texts(0)
    );
}

/// "Pages 3 to 7": both numbers are known only after the page with the line, and the line
/// is as long as with them alone.
#[test]
fn a_line_waits_for_two_pages() {
    let parts: Vec<_> = (0..5)
        .map(|n| format!("<fo:block>{n}</fo:block>"))
        .collect();
    let parts = parts.join(r#"<fo:block break-after="page"/>"#);
    let tree = flow(
        (100, 24),
        &format!(
            r#"<fo:block text-align="end">pages <fo:page-number-citation ref-id="t"/> to <fo:page-number-citation-last ref-id="t"/></fo:block><fo:block break-before="page">x</fo:block><fo:block id="t" break-before="page">{parts}</fo:block>"#
        ),
    );
    let pages = quiet(&tree);
    assert_eq!(pages.pages.len(), 7);
    let line = ("pages 3 to 7".to_owned(), 110.0 - 72.0, 110.0, 10.0);
    assert_eq!(pages.lines(0), [line]);
    assert_eq!(pages.pages[0].late.len(), 1, "it waits once");
}

/// An entry of a contents list ends at the margin, and its dots fill the room (7.22).
#[test]
fn contents_lists_end_at_the_margin() {
    let entry = |id: &str| {
        format!(
            r#"<fo:block text-align-last="justify">{id}<fo:leader leader-pattern="dots"/><fo:page-number-citation ref-id="{id}"/></fo:block>"#
        )
    };
    let chapters: String = (0..12)
        .map(|n| format!(r#"<fo:block break-before="page" id="c{n}">x</fo:block>"#))
        .collect();
    let tree = flow(
        (120, 36),
        &format!("{}{}{chapters}", entry("c0"), entry("c11")),
    );
    let pages = quiet(&tree);
    for (line, number) in pages.lines(0).into_iter().zip(["2", "13"]) {
        assert!(line.0.ends_with(number), "{line:?}");
        assert_eq!((line.1, line.2), (10.0, 130.0), "{line:?}");
    }
}

/// 6.6.11: the number has the format of the page sequence that it leads to.
#[test]
fn a_citation_has_the_format_of_the_cited_page() {
    let cite = |id: &str| format!(r#"<fo:page-number-citation ref-id="{id}"/>"#);
    let last = |id: &str, strategy: &str| {
        format!(
            r#"<fo:page-number-citation-last ref-id="{id}" page-citation-strategy="{strategy}"/>"#
        )
    };
    let arabic = format!(
        "<fo:block id=\"a\">{} {} {} {}.</fo:block>",
        cite("r"),
        last("s", "all"),
        last("s", "normal"),
        last("s", "non-blank")
    );
    let roman = format!(
        r#"<fo:block>{}</fo:block><fo:block id="r" break-before="page">x</fo:block><fo:block break-before="page">x</fo:block>"#,
        cite("a")
    );
    let tree = document(
        (200, 24),
        "<fo:region-body/>",
        &[
            sequence(r#"force-page-count="no-force""#, "", &arabic),
            sequence(
                r#"id="s" format="i" initial-page-number="1" force-page-count="even""#,
                "",
                &roman,
            ),
        ]
        .concat(),
    );
    let pages = quiet(&tree);
    assert_eq!(pages.texts(0), ["ii iv iii iii."]);
    assert_eq!(pages.texts(1), ["1"]);
    assert!(pages.pages[1].late.is_empty(), "it is known at once");
    assert!(pages.pages[4].blank);
}

/// R18: within a page sequence the width of a number is reserved wherever it is, because
/// the breaks must not depend on how far the breaker has got.
#[test]
fn only_other_page_sequences_are_known_when_lines_are_broken() {
    // "aaa 1 bbb" would fit 9 characters, "aaa 000 bbb" does not.
    let line = r#"<fo:block>aaa <fo:page-number-citation ref-id="t"/> bbb</fo:block>"#;
    let first =
        format!(r#"<fo:block id="t">x</fo:block><fo:block break-before="page">y</fo:block>{line}"#);
    let tree = document(
        (54, 48),
        "<fo:region-body/>",
        &[sequence("", "", &first), sequence("", "", line)].concat(),
    );
    let pages = quiet(&tree);
    assert_eq!(pages.texts(1), ["y", "aaa 1", "bbb"]);
    assert_eq!(pages.texts(2), ["aaa 1 bbb"]);
}

/// A number that needs more than its reserved room is reported with the place of its block.
#[test]
fn a_number_that_is_too_long_is_reported() {
    let cite = r#"<fo:block>aa <fo:page-number-citation ref-id="r"/></fo:block>"#;
    let roman = sequence(
        r#"format="i" initial-page-number="3888""#,
        "",
        r#"<fo:block id="r">x</fo:block>"#,
    );
    let tree = document(
        (60, 24),
        "<fo:region-body/>",
        &[sequence(r#"force-page-count="no-force""#, "", cite), roman].concat(),
    );
    // "aa xxxviii" has the 10 characters that there is room for.
    let (pages, events) = events(&tree);
    assert_eq!(pages.texts(0), ["aa mmmdccclxxxviii"]);
    let number = "mmmdccclxxxviii";
    assert_eq!(events, [event("layout.content-overflow", number)]);
}

/// White space around an id is no part of it, also when the room for the number is measured.
#[test]
fn white_space_around_a_ref_id_does_not_count() {
    let tree = document(
        (60, 48),
        "<fo:region-body/>",
        &[
            sequence(
                "",
                "",
                r#"<fo:block>aaa <fo:page-number-citation ref-id=" r "/> b</fo:block>"#,
            ),
            sequence(r#"format="i""#, "", r#"<fo:block id="r">x</fo:block>"#),
        ]
        .concat(),
    );
    // "aaa xxxviii" has 11 characters, and there is room for 10.
    assert_eq!(quiet(&tree).texts(0), ["aaa", "ii b"]);
}

/// Text before an object that begins with a block can be on another page, and so can text
/// after one that ends with a block.
#[test]
fn objects_around_a_block_are_on_its_page() {
    let head = before(
        r#"<fo:block>[<fo:retrieve-marker retrieve-class-name="m" retrieve-boundary="page"/>]</fo:block>"#,
    );
    let content = r#"<fo:block>a
        <fo:wrapper id="w">
          <fo:marker marker-class-name="m">M</fo:marker>
          <fo:block break-before="page" border-top="1pt solid black" id="b">b</fo:block>
          c
          <fo:block break-before="page" break-after="page">d</fo:block>
        </fo:wrapper>
        e <fo:page-number-citation ref-id="w"/> <fo:page-number-citation-last ref-id="w"/>
      </fo:block>"#;
    // There is room for two lines and the border.
    let tree = document((100, 73), REGIONS, &sequence("", &head, content));
    let pages = quiet(&tree);
    let texts: Vec<_> = (0..4).map(|page| pages.texts(page)).collect();
    let expected = [
        &["[]", "a"][..],
        &["[M]", "b", "c"],
        &["[M]", "d"],
        &["[]", "e 2 3"],
    ];
    assert_eq!(texts, expected);
    // Below the 10pt of the margin and the 24pt of the region before
    assert_eq!(pages.id("w"), (2, 10.0, 34.0));
    assert_eq!(pages.id("b"), (2, 10.0, 34.0));
}

/// A marker is known on a page that begins between two blocks of its parent.
#[test]
fn markers_go_on_between_blocks() {
    let head = before(
        r#"<fo:block>[<fo:retrieve-marker retrieve-class-name="m" retrieve-boundary="page"/>]</fo:block>"#,
    );
    let content = r#"<fo:block orphans="1" widows="1"><fo:inline><fo:marker marker-class-name="m">M</fo:marker>a<fo:block>b</fo:block>c1 c2 c3 c4<fo:block>d</fo:block></fo:inline></fo:block>"#;
    // Two lines on a page, and one pair of characters in a line
    let tree = document((18, 72), REGIONS, &sequence("", &head, content));
    let pages = quiet(&tree);
    let texts: Vec<_> = (0..4).map(|page| pages.texts(page)).collect();
    let expected = [
        &["[M]", "a", "b"][..],
        &["[M]", "c1", "c2"],
        &["[M]", "c3", "c4"],
        &["[M]", "d"],
    ];
    assert_eq!(texts, expected);
}

/// What cannot be resolved is `??`, and is reported once where it is.
#[test]
fn unresolved_references_are_reported() {
    let tree = document(
        (200, 72),
        REGIONS,
        &sequence(
            "",
            &before(r#"<fo:block>h<fo:page-number-citation ref-id="none"/></fo:block>"#),
            r#"<fo:block>a<fo:page-number-citation ref-id="none"/>b<fo:page-number-citation-last ref-id="hidden"/>c<fo:basic-link internal-destination="gone">l</fo:basic-link><fo:basic-link internal-destination="gone" external-destination="url(x:y)">m</fo:basic-link></fo:block><fo:block break-before="page"><fo:multi-switch><fo:multi-case starting-state="hide"><fo:block id="hidden">X</fo:block></fo:multi-case></fo:multi-switch>z</fo:block>"#,
        ),
    );
    let (pages, events) = events(&tree);
    assert_eq!(pages.texts(0), ["h??", "a??b??clm"]);
    assert_eq!(pages.texts(1), ["h??", "z"]);
    let id = "layout.unresolved-reference";
    assert_eq!(
        events,
        [event(id, "none"), event(id, "hidden"), event(id, "gone")]
    );
}

/// The first object with an id has it. The parser reports the others.
#[test]
fn the_first_of_two_equal_ids_counts() {
    let tree = flow(
        (100, 24),
        r#"<fo:block><fo:page-number-citation-last ref-id="t"/></fo:block><fo:block id="t" break-before="page">x</fo:block><fo:block id="t" break-before="page">y</fo:block>"#,
    );
    let pages = quiet(&tree);
    assert_eq!(pages.texts(0), ["2"]);
    assert_eq!(pages.id("t").0, 2);
}

/// A line that waits keeps its place in a turned and clipped region and on a page of its own
/// side of the binding.
#[test]
fn lines_wait_in_static_content() {
    let regions = r#"<fo:region-body margin-top="24pt"/><fo:region-before extent="24pt" reference-orientation="180" overflow="hidden"/>"#;
    let head = before(
        r#"<fo:block text-align="outside"><fo:page-number/> of <fo:page-number-citation-last ref-id="s"/></fo:block>"#,
    );
    let content = r#"<fo:block>x</fo:block><fo:block break-before="page">y</fo:block>"#;
    let tree = document((100, 72), regions, &sequence(r#"id="s""#, &head, content));
    let pages = quiet(&tree);
    // Inside of the viewport; "1 of 2" is 36 wide.
    assert_eq!(pages.lines(0)[0], ("1 of 2".into(), 64.0, 100.0, 0.0));
    assert_eq!(pages.lines(1)[0], ("2 of 2".into(), 0.0, 36.0, 0.0));
}

/// Two retrievers for each position, in a chapter over three pages
#[test]
fn markers_go_on_in_inlines_wrappers_and_blocks() {
    let head = before(
        r#"<fo:block><fo:retrieve-marker retrieve-class-name="m"/>,<fo:retrieve-marker retrieve-class-name="m" retrieve-position="last-ending-within-page"/>,<fo:retrieve-marker retrieve-class-name="m" retrieve-boundary="page"/>,<fo:retrieve-marker retrieve-class-name="other" retrieve-boundary="document"/></fo:block>"#,
    );
    let marker = |text: &str| format!(r#"<fo:marker marker-class-name="m">{text}</fo:marker>"#);
    for (open, close) in [
        ("<fo:block>", "</fo:block>"),
        ("<fo:block><fo:inline>", "</fo:inline></fo:block>"),
        ("<fo:block><fo:wrapper>", "</fo:wrapper></fo:block>"),
        ("<fo:wrapper>", "</fo:wrapper>"),
        ("<fo:block><fo:inline>", "</fo:inline>w</fo:block>"),
    ] {
        // 12 lines of one word on pages with 4 lines, or as many blocks
        for (word, body) in [
            ("lines", "aaaaaaaa ".repeat(12)),
            ("blocks", "<fo:block>x</fo:block>".repeat(12)),
        ] {
            // Text has to be in a block.
            if (open, word) == ("<fo:wrapper>", "lines") {
                continue;
            }
            let content = format!(
                "{open}{}{body}{close}<fo:block>{}end</fo:block>",
                marker("A"),
                marker("B")
            );
            let tree = document((60, 96), REGIONS, &sequence("", &head, &content));
            let pages = quiet(&tree);
            let heads: Vec<_> = (0..pages.pages.len())
                .map(|page| pages.texts(page)[0].clone())
                .collect();
            // On the last page both are there if A ends there.
            let all = ["A,A,A,", "A,A,A,", "A,A,A,", "B,B,B,"];
            assert_eq!(heads, all, "{open} {word}");
        }
    }
}

/// 6.13.6: a marker has no `fo:retrieve-marker` in it. One that is there finds nothing
/// instead of itself.
#[test]
fn a_marker_does_not_retrieve_itself() {
    let retrieve = r#"<fo:retrieve-marker retrieve-class-name="m"/>"#;
    let head = before(&format!("<fo:block>[{retrieve}]</fo:block>"));
    let marker = format!(r#"<fo:marker marker-class-name="m">A{retrieve}</fo:marker>"#);
    let content = format!("<fo:block>{marker}x</fo:block>");
    let tree = document((100, 72), REGIONS, &sequence("", &head, &content));
    let (pages, _) = events(&tree);
    assert_eq!(pages.texts(0), ["[A]", "x"]);
}

/// `retrieve-boundary`, and the last marker of a class is carried over blank pages.
#[test]
fn markers_are_carried_as_far_as_their_boundary() {
    let retrieve = |boundary: &str| {
        format!(r#"<fo:retrieve-marker retrieve-class-name="m" retrieve-boundary="{boundary}"/>"#)
    };
    let head = before(&format!(
        "<fo:block>[{}|{}|{}]</fo:block>",
        retrieve("page"),
        retrieve("page-sequence"),
        retrieve("document")
    ));
    let marker = r#"<fo:marker marker-class-name="m">M</fo:marker>"#;
    let one =
        format!(r#"<fo:block>{marker}x</fo:block><fo:block break-before="odd-page">y</fo:block>"#);
    let tree = document(
        (100, 72),
        REGIONS,
        &[
            sequence("", &head, &one),
            sequence("", &head, "<fo:block>z</fo:block>"),
        ]
        .concat(),
    );
    let pages = quiet(&tree);
    let heads: Vec<_> = (0..4).map(|page| pages.texts(page)[0].clone()).collect();
    assert_eq!(heads, ["[M|M|M]", "[|M|M]", "[|M|M]", "[||M]"]);
    assert!(pages.pages[1].blank);
}

/// Static content that depends on nothing is the same on all pages; the first page has its
/// ids, and its last page is that of the document.
#[test]
fn static_content_is_on_every_page() {
    let head = before(
        r#"<fo:block id="h">head <fo:page-number-citation-last ref-id="h2"/></fo:block>"#,
    ) + r#"<fo:static-content flow-name="xsl-region-after"><fo:block id="h2">foot</fo:block></fo:static-content>"#;
    let content = r#"<fo:block>x</fo:block><fo:block break-before="page">y</fo:block><fo:block break-before="page">z</fo:block>"#;
    let tree = document((100, 72), REGIONS, &sequence("", &head, content));
    let pages = quiet(&tree);
    for (page, text) in ["x", "y", "z"].into_iter().enumerate() {
        let tops: Vec<_> = pages
            .lines(page)
            .into_iter()
            .map(|(t, .., top)| (t, top))
            .collect();
        let expected = [("head 3", 10.0), ("foot", 58.0), (text, 34.0)];
        assert_eq!(tops, expected.map(|(text, top)| (text.to_owned(), top)));
    }
    assert_eq!(pages.id("h"), (1, 10.0, 10.0));
    assert_eq!(pages.id("h2"), (1, 10.0, 58.0));
}

#[test]
fn static_content_without_a_place_is_reported() {
    let other = |name: &str, text: &str| {
        format!(
            r#"<fo:static-content flow-name="{name}"><fo:block>{text}</fo:block></fo:static-content>"#
        )
    };
    let statics = [
        before("<fo:block>1</fo:block><fo:block>2</fo:block><fo:block>3</fo:block>"),
        other("xsl-region-before", "again"),
        other("nowhere", "lost"),
        other("xsl-footnote-separator", "-"),
    ]
    .concat();
    let tree = document(
        (100, 72),
        REGIONS,
        &sequence("", &statics, "<fo:block>x</fo:block>"),
    );
    let (pages, events) = events(&tree);
    assert_eq!(pages.texts(0), ["1", "2", "3", "x"]);
    assert_eq!(
        events,
        [
            event("layout.repeated-flow-name", "xsl-region-before"),
            event("layout.unknown-flow-name", "nowhere"),
            event("layout.content-overflow", "xsl-region-before"),
        ]
    );
}

/// The room above the footnotes is what `xsl-footnote-separator` needs.
#[test]
fn the_footnote_separator_has_the_height_of_its_content() {
    let rule = r#"<fo:static-content flow-name="xsl-footnote-separator"><fo:block border-top="1pt solid black">a</fo:block></fo:static-content>"#;
    for (statics, height) in [(rule, 13_000), ("", 0)] {
        let tree = document(
            (100, 72),
            REGIONS,
            &sequence("", statics, "<fo:block>x</fo:block>"),
        );
        let is_sequence = |node: &FoNode| matches!(node.data, FoNodeData::PageSequence { .. });
        let mut nodes = tree.iter();
        let (id, node) = nodes
            .find(|(_, node)| is_sequence(node))
            .expect("test: a page sequence");
        let masters = PageMasters::compile(&tree);
        let choices = masters.select(&node.style, "m", Some("xsl-region-body"));
        let job = Job::new();
        let services = job.services();
        let statics = Statics::new(&tree, id, None, &choices, services).expect("test: compiled");
        let (mut ids, references) = (FrameIds::default(), References::new(&tree));
        let mut cx = LayoutContext {
            tree: &tree,
            services,
            inserts: &mut Inserts::default(),
            ids: &mut ids,
            markers: &HashMap::new(),
            numbers: references.numbers(),
        };
        let found = statics.separators()[0]
            .map(|node| separator(node, 100_000, [100_000, 72_000], &mut cx))
            .map(|found| found.expect("test: laid out").1);
        assert_eq!(found.unwrap_or(0), height);
        assert!(job.events.take().is_empty());
    }
}

/// A block of a random document with its page of the first and the last word in it
struct Block {
    name: usize,
    words: std::ops::Range<usize>,
}

/// Adds random blocks. Every word is a line and has a number.
fn random(rng: &mut Rng, depth: u32, fo: &mut String, words: &mut usize, blocks: &mut Vec<Block>) {
    for _ in 0..1 + rng.below(4) {
        let name = blocks.len();
        blocks.push(Block { name, words: 0..0 });
        let start = *words;
        let forced = if rng.one_in(9) {
            r#" break-before="page""#
        } else {
            ""
        };
        let space = 3 * rng.below(3);
        let element = if rng.one_in(5) { "wrapper" } else { "block" };
        write!(
            fo,
            r#"<fo:{element} id="b{name}"{forced} space-before="{space}pt"><fo:marker marker-class-name="m">{name}</fo:marker>"#
        )
        .expect("test: written");
        if depth > 0 && !rng.one_in(3) {
            random(rng, depth - 1, fo, words, blocks);
        }
        let has_empty = rng.one_in(3);
        if has_empty {
            let forced = if rng.one_in(4) {
                r#" break-before="page""#
            } else {
                ""
            };
            write!(fo, r#"<fo:block id="e{name}"{forced}/>"#).expect("test: written");
        }
        // Without a word there is no telling where the block is or where it ends.
        let least = u64::from(has_empty || *words == start);
        for _ in 0..least.max(rng.below(3)) {
            write!(fo, "<fo:block>w{words}</fo:block>").expect("test: written");
            *words += 1;
        }
        write!(fo, "</fo:{element}>").expect("test: written");
        blocks[name].words = start..*words;
    }
}

/// The pages of blocks and markers follow from the words that are on each page.
#[test]
fn random_blocks_and_markers_are_where_their_words_are() {
    let mut rng = Rng(11);
    let positions = [
        "first-starting-within-page",
        "first-including-carryover",
        "last-starting-within-page",
        "last-ending-within-page",
    ];
    let head: String = positions
        .iter()
        .map(|position| {
            format!(
                r#"<fo:retrieve-marker retrieve-class-name="m" retrieve-position="{position}"/>/"#
            )
        })
        .collect();
    let head = before(&format!("<fo:block>{head}</fo:block>"));
    let (mut broken, mut carried) = (0, 0);
    for round in 0..120 {
        let (mut fo, mut words, mut blocks) = (String::new(), 0, Vec::new());
        random(&mut rng, 3, &mut fo, &mut words, &mut blocks);
        let cite: String = blocks
            .iter()
            .map(|block| {
                let name = block.name;
                format!(
                    r#"<fo:block><fo:page-number-citation ref-id="b{name}"/>-<fo:page-number-citation-last ref-id="b{name}"/></fo:block>"#
                )
            })
            .collect();
        // The content is made again at every other width.
        let other = [200, 170][round % 2];
        let tree = alternating(
            [(200, 96), (other, 108)],
            REGIONS,
            &[
                sequence(r#"force-page-count="no-force""#, &head, &fo),
                sequence(r#"initial-page-number="1""#, "", &cite),
            ]
            .concat(),
        );
        let pages = quiet(&tree);
        let mut page_of = vec![usize::MAX; words];
        let mut heads = Vec::new();
        let mut cited = Vec::new();
        for page in 0..pages.pages.len() {
            for (at, text) in pages.texts(page).into_iter().enumerate() {
                if let Some(word) = text.strip_prefix('w') {
                    page_of[word.parse::<usize>().expect("test: a number")] = page + 1;
                } else if at == 0 && text.ends_with('/') {
                    heads.push(text);
                } else {
                    cited.push(text);
                }
            }
        }
        let extent = |block: &Block| [page_of[block.words.start], page_of[block.words.end - 1]];
        let expected: Vec<_> = blocks
            .iter()
            .map(|block| {
                let [first, last] = extent(block);
                broken += usize::from(first != last);
                assert_eq!(
                    pages.id(&format!("b{}", block.name)).0 as usize,
                    first,
                    "{round}: {fo}"
                );
                format!("{first}-{last}")
            })
            .collect();
        assert_eq!(cited, expected, "{round}: {fo}");
        // Empty blocks have no word, but they are in the order of the document as well.
        let ids = fo.match_indices(" id=\"").map(|(at, start)| {
            let name = fo[at + start.len()..].split('"').next();
            pages.id(name.expect("test: a name")).0
        });
        let ids: Vec<u32> = ids.collect();
        assert!(ids.is_sorted(), "{round}: {ids:?} {fo}");
        let mut last = None;
        for (page, head) in (1..).zip(heads) {
            let here = |block: &&Block| {
                let [first, last] = extent(block);
                (first..=last).contains(&page)
            };
            let here: Vec<&Block> = blocks.iter().filter(here).collect();
            let starts = |block: &&&Block| extent(block)[0] == page;
            let ends = |block: &&&Block| extent(block)[1] == page;
            let (first, end) = (here.first(), here.last());
            let found = [
                here.iter().find(starts).or(first),
                first,
                here.iter().rfind(starts).or(end),
                here.iter().rfind(ends).or(end),
            ];
            let found = found.map(|block| block.map(|block| block.name).or(last));
            carried += usize::from(end.is_none());
            last = end.map(|block| block.name).or(last);
            let expected = found.map(|name| name.map_or(String::new(), |name| name.to_string()));
            assert_eq!(head, expected.join("/") + "/", "{round}, page {page}: {fo}");
        }
    }
    assert!(broken > 200, "{broken}");
    // Every word is in a block with a marker.
    assert_eq!(carried, 0);
}

/// Ids, citations and markers take no more work than their number.
#[test]
fn many_references_take_linear_work() {
    let head = before(r#"<fo:block><fo:retrieve-marker retrieve-class-name="m"/></fo:block>"#);
    let work = |count: usize| {
        let blocks: String = (0..count)
            .map(|n| {
                let other = count - 1 - n;
                format!(r#"<fo:block id="b{n}"><fo:marker marker-class-name="m">{n}</fo:marker><fo:page-number-citation ref-id="b{other}"/></fo:block><fo:block id="e{n}"/>"#)
            })
            .collect();
        let tree = document((100, 72), REGIONS, &sequence("", &head, &blocks));
        WORK.with(|work| work.set(0));
        let pages = quiet(&tree);
        assert_eq!(pages.ids().len(), 2 * count);
        WORK.with(std::cell::Cell::get)
    };
    let (one, four) = (work(1_000), work(4_000));
    assert!(four < one * 9 / 2, "{one} {four}");
}

/// Adds random inline objects with words in them, and now and then a block.
fn inlines(rng: &mut Rng, depth: u32, fo: &mut String, words: &mut usize, found: &mut Vec<Block>) {
    for _ in 0..1 + rng.below(3) {
        let name = found.len();
        found.push(Block { name, words: 0..0 });
        let start = *words;
        let (element, attributes) = match rng.below(6) {
            0 | 1 => ("inline", ""),
            2 => ("wrapper", ""),
            3 => ("basic-link", r#" internal-destination="b0""#),
            4 => ("block", ""),
            _ => ("block", r#" break-before="page""#),
        };
        // White space for the eye is no content.
        let space = if rng.one_in(2) { "\n  " } else { "" };
        write!(fo, r#"{space}<fo:{element} id="b{name}"{attributes}><fo:marker marker-class-name="m">{name}</fo:marker>{space}"#).expect("test: written");
        if depth > 0 && !rng.one_in(3) {
            inlines(rng, depth - 1, fo, words, found);
        }
        for _ in 0..rng.below(4).max(u64::from(*words == start)) {
            write!(fo, "w{:03} ", words).expect("test: written");
            *words += 1;
        }
        write!(fo, "{space}</fo:{element}>{space}").expect("test: written");
        found[name].words = start..*words;
    }
}

/// Ids and markers of inline objects are where their first and last words are.
#[test]
fn random_inlines_and_markers_are_where_their_words_are() {
    let mut rng = Rng(5);
    let head: String = [
        "first-starting-within-page",
        "first-including-carryover",
        "last-starting-within-page",
        "last-ending-within-page",
    ]
    .iter()
    .map(|position| {
        format!(r#"<fo:retrieve-marker retrieve-class-name="m" retrieve-position="{position}"/>/"#)
    })
    .collect();
    let head = before(&format!("<fo:block>{head}</fo:block>"));
    let mut broken = 0;
    for round in 0..400 {
        let (mut fo, mut words, mut blocks) = (String::new(), 0, Vec::new());
        inlines(&mut rng, 3, &mut fo, &mut words, &mut blocks);
        let fo = format!(r#"<fo:block orphans="1" widows="1">{fo}</fo:block>"#);
        let cite: String = blocks.iter().map(|block| { let name = block.name; format!(r#"<fo:block><fo:page-number-citation ref-id="b{name}"/>-<fo:page-number-citation-last ref-id="b{name}"/></fo:block>"#) }).collect();
        let other = [100, 130][round % 2];
        let tree = alternating(
            [(100, 84), (other, 96)],
            REGIONS,
            &[
                sequence(r#"force-page-count="no-force""#, &head, &fo),
                sequence(r#"initial-page-number="1""#, "", &cite),
            ]
            .concat(),
        );
        let pages = quiet(&tree);
        let mut at = vec![(0, 0.0, 0.0); words];
        let (mut heads, mut cited) = (Vec::new(), Vec::new());
        for page in 0..pages.pages.len() {
            for (n, (text, left, _, top)) in pages.lines(page).into_iter().enumerate() {
                if text.starts_with('w') {
                    for (i, _) in text.match_indices('w') {
                        at[text[i + 1..i + 4].parse::<usize>().expect("test: number")] =
                            (page + 1, left + 6.0 * i as f64, top);
                    }
                } else if n == 0 && text.ends_with('/') {
                    heads.push(text)
                } else {
                    cited.push(text)
                }
            }
        }
        let extent = |b: &Block| [at[b.words.start].0, at[b.words.end - 1].0];
        for b in &blocks {
            let (page, x, y) = pages.id(&format!("b{}", b.name));
            let e = at[b.words.start];
            assert_eq!((page as usize, x, y), e, "{round} b{}: {fo}", b.name);
            broken += usize::from(extent(b)[0] != extent(b)[1]);
        }
        let expected: Vec<_> = blocks
            .iter()
            .map(|b| {
                let [a, z] = extent(b);
                format!("{a}-{z}")
            })
            .collect();
        assert_eq!(cited, expected, "{round}: {fo}");
        for (page, head) in (1..).zip(heads) {
            let here: Vec<&Block> = blocks
                .iter()
                .filter(|b| {
                    let [a, z] = extent(b);
                    (a..=z).contains(&page)
                })
                .collect();
            let starts = |b: &&&Block| extent(b)[0] == page;
            let ends = |b: &&&Block| extent(b)[1] == page;
            let (first, end) = (here.first(), here.last());
            let found = [
                here.iter().find(starts).or(first),
                first,
                here.iter().rfind(starts).or(end),
                here.iter().rfind(ends).or(end),
            ];
            let expected = found.map(|b| b.map_or(String::new(), |b| b.name.to_string()));
            assert_eq!(head, expected.join("/") + "/", "{round}, page {page}: {fo}");
        }
    }
    assert!(broken > 200, "{broken}");
}
