//! Pages, the area tree made from them, and the loop over page sequences

use super::support::FONT_POLICY;
use crate::area::page::{
    self, Decoration, LeaderRun, LinkTarget, PageArea, PageNode, PageNodeKind, PagePoint, PageSink,
    TextRun,
};
use crate::area::{AreaId, AreaTree, AreaType, BorderStyle};
use crate::flow::compat::{AreaTreeSink, TRANSFORM_LOST};
use crate::flow::DocumentLayout;
use crate::Services;
use fop_context::{CollectSink, Context, Limits};
use fop_core::{ComputedStyle, FoNode, FoNodeData, FoTree, FoTreeBuilder, NodeId};
use fop_fonts::{FontRequest, FontSession, FontSet, JustifyRule, TextStyle};
use fop_resources::{DenyAll, ImageStore, ImageStoreOptions};
use fop_types::{Color, FopError, Length, Resource, Result, StopReason};
use std::sync::Arc;

pub(super) fn document(masters: &str, sequences: &str) -> FoTree {
    let document = format!(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"><fo:layout-master-set>{masters}</fo:layout-master-set>{sequences}</fo:root>"#
    );
    let tree = FoTreeBuilder::new().parse_str(&document);
    tree.expect("test: a valid document")
}

fn sequence(master: &str, content: &str) -> String {
    format!(
        r#"<fo:page-sequence master-reference="{master}"><fo:flow flow-name="xsl-region-body">{content}</fo:flow></fo:page-sequence>"#
    )
}

/// A document with this content on pages of some size
fn flow(content: &str) -> FoTree {
    document(
        r#"<fo:simple-page-master master-name="m"><fo:region-body/></fo:simple-page-master>"#,
        &sequence("m", content),
    )
}

fn node(tree: &FoTree, id: &str) -> NodeId {
    let node = tree.id_registry().lookup_id(id);
    node.expect("test: an object with this id")
}

/// The services of a job, with its events
struct Job {
    events: Arc<CollectSink>,
    ctx: Context,
    fonts: FontSession,
    images: ImageStore,
}

impl Job {
    fn new(limits: Limits) -> Self {
        let events = Arc::new(CollectSink::default());
        let ctx = Context::builder().sink(events.clone()).limits(limits);
        Self {
            events,
            ctx: ctx.build().expect("test: context"),
            fonts: FontSession::new(FontSet::standard_only(), FONT_POLICY),
            images: ImageStore::new(Arc::new(DenyAll), ImageStoreOptions::default()),
        }
    }

    fn services(&self) -> Services<'_> {
        Services {
            ctx: &self.ctx,
            fonts: &self.fonts,
            images: &self.images,
            base: None,
        }
    }

    /// The area tree of one page
    fn convert(&self, fo: &FoTree, page: PageArea) -> Result<AreaTree> {
        let mut sink = AreaTreeSink::new(fo, self.services());
        sink.page(page)?;
        sink.finish()
    }

    /// Text in 10pt type with its left end at `x`, justified by `extra`
    fn text(&self, style: &Arc<ComputedStyle>, text: Text<'_>) -> PageNode {
        let families = style.font.family.iter().map(|family| family.as_str());
        let request = FontRequest::new(&families.collect::<Vec<_>>().join(","));
        let mut font = TextStyle::new(request, Length::from_pt(10.0));
        font.letter_spacing = Length::from_millipoints(text.letter_spacing);
        let line = self.fonts.shape_line(&self.ctx, text.text, &font);
        let mut line = (*line.expect("test: shaped")).clone();
        let rule = JustifyRule {
            space: Length::from_pt(1.0),
            ideograph: Length::ZERO,
        };
        let rest = line.justify(Length::from_millipoints(text.extra), rule);
        assert_eq!(rest, Length::ZERO);
        let run = TextRun {
            baseline: text.baseline,
            style: Arc::clone(style),
            line: Arc::new(line),
        };
        // The width does not matter for the text.
        PageNode::new(None, [text.x, 0, 0, 0], PageNodeKind::Text(run))
    }
}

#[derive(Default)]
struct Text<'a> {
    text: &'a str,
    x: i32,
    baseline: i32,
    letter_spacing: i32,
    extra: i32,
}

/// The style of a block with these attributes
fn style(attributes: &str) -> Arc<ComputedStyle> {
    let tree = flow(&format!(r#"<fo:block id="b" {attributes}/>"#));
    Arc::clone(&tree.get(node(&tree, "b")).expect("test: the block").style)
}

fn block(style: &Arc<ComputedStyle>, open: [bool; 4]) -> PageNodeKind {
    let style = Arc::clone(style);
    PageNodeKind::Block(Decoration { style, open })
}

/// Areas side by side
fn add(page: &mut PageArea, nodes: impl IntoIterator<Item = PageNode>) {
    for node in nodes {
        page::open(&mut page.nodes, node);
    }
}

fn plain() -> PageNodeKind {
    block(ComputedStyle::initial(), [false; 4])
}

fn viewport(transform: Option<[f32; 6]>, clip: bool) -> PageNodeKind {
    PageNodeKind::Viewport { transform, clip }
}

fn rect(tree: &AreaTree, id: AreaId) -> [i32; 4] {
    let rect = tree.get(id).expect("test: area").area.geometry;
    [rect.x, rect.y, rect.width, rect.height].map(Length::millipoints)
}

/// The type and rectangle of every area below the first page, in depth-first order
fn outline(tree: &AreaTree) -> Vec<(usize, AreaType, [i32; 4])> {
    fn walk(tree: &AreaTree, id: AreaId, depth: usize, out: &mut Vec<(usize, AreaType, [i32; 4])>) {
        for child in tree.children(id) {
            let area = &tree.get(child).expect("test: area");
            assert_eq!(area.parent, Some(id));
            out.push((depth, area.area.area_type, rect(tree, child)));
            walk(tree, child, depth + 1, out);
        }
    }
    let mut out = Vec::new();
    let (page, _) = tree.root().expect("test: a page");
    walk(tree, page, 0, &mut out);
    out
}

#[test]
fn places_on_the_page_become_relative_to_the_parent() {
    let fo = flow("<fo:block/>");
    let region = fo
        .iter()
        .find(|(_, node)| matches!(node.data, FoNodeData::RegionBody { .. }));
    let region = region.map(|(id, _)| id);
    let mut page = PageArea {
        size: (400_000, 600_000),
        ..PageArea::default()
    };
    let body = page::open(
        &mut page.nodes,
        PageNode::new(
            region,
            [10_000, 20_000, 300_000, 500_000],
            viewport(None, true),
        ),
    );
    let first = page::open(
        &mut page.nodes,
        PageNode::new(None, [15_000, 30_000, 90_000, 50_000], plain()),
    );
    let line = PageNodeKind::Line { baseline: 38_000 };
    add(
        &mut page,
        [PageNode::new(None, [16_000, 30_000, 80_000, 10_000], line)],
    );
    page::close(&mut page.nodes, first);
    add(
        &mut page,
        [PageNode::new(
            None,
            [15_000, 80_000, 90_000, 5_000],
            plain(),
        )],
    );
    page::close(&mut page.nodes, body);
    add(&mut page, [PageNode::new(None, [1, 2, 3, 4], plain())]);

    let tree = Job::new(Limits::default())
        .convert(&fo, page)
        .expect("test: converted");
    let (root, area) = tree.root().expect("test: a page");
    assert_eq!(area.area.area_type, AreaType::Page);
    assert_eq!(rect(&tree, root), [0, 0, 400_000, 600_000]);
    assert_eq!(
        outline(&tree),
        [
            (0, AreaType::Region, [10_000, 20_000, 300_000, 500_000]),
            (1, AreaType::Block, [5_000, 10_000, 90_000, 50_000]),
            (2, AreaType::Line, [1_000, 0, 80_000, 10_000]),
            (1, AreaType::Block, [5_000, 60_000, 90_000, 5_000]),
            (0, AreaType::Block, [1, 2, 3, 4]),
        ]
    );
    let region = tree.children(root)[0];
    let overflow = tree.get(region).expect("test: area").area.traits.overflow;
    assert!(overflow.is_some_and(|overflow| overflow.clips_content()));
}

/// The renderers put the baseline at `y + (height + (ascender + descender) of the first
/// font) / 2`, and the glyphs at their places from the left edge.
#[test]
fn text_keeps_its_glyphs_and_its_baseline() {
    let job = Job::new(Limits::default());
    // Ascender and descender in thousandths. A character that the font has not changes
    // neither.
    for (family, ascender, descender) in [("Courier", 629, -157), ("Times", 683, -217)] {
        for text in ["ab cde", "a\u{8A9E}b c", "\u{8A9E} b", "\u{5D0} (b"] {
            let style = style(&format!(r#"font-family="{family}" color="red""#));
            let node = job.text(
                &style,
                Text {
                    text,
                    x: 50_000,
                    baseline: 100_001,
                    letter_spacing: 500,
                    extra: 9_000,
                },
            );
            let PageNodeKind::Text(run) = &node.kind else {
                panic!("test: a text");
            };
            let mut page = PageArea::default();
            add(&mut page, [node.clone()]);
            let tree = job.convert(&FoTree::default(), page);
            let tree = tree.expect("test: converted");
            let page = tree.root().expect("test: a page").0;
            let [area] = tree.children(page)[..] else {
                panic!("test: one area");
            };
            let [x, y, width, height] = rect(&tree, area).map(f64::from);
            assert_eq!(x, 50_000.0);
            assert_eq!(width, f64::from(run.line.width().millipoints()));
            let baseline = y + (height + f64::from(ascender + descender) * 10.0) / 2.0;
            assert!((baseline - 100_001.0).abs() <= 0.5, "{family}: {baseline}");
            let area = &tree.get(area).expect("test: area").area;
            let line = area.shaped_line().expect("test: glyphs");
            assert!(Arc::ptr_eq(line, &run.line));
            assert_eq!(area.text_content(), Some(text));
            // They are in the places already.
            let traits = &area.traits;
            assert_eq!((traits.letter_spacing, traits.word_spacing), (None, None));
            assert_eq!(traits.color, Some(Color::RED));
            assert_eq!(traits.font_size, Some(Length::from_pt(10.0)));
        }
    }
}

/// Only those of the user come in a text; images are nodes of their own.
#[test]
fn a_typed_object_character_stays_in_the_text() {
    let mut page = PageArea::default();
    let job = Job::new(Limits::default());
    let style = style("");
    let texts = ["a\u{FFFC} b", "\u{FFFC}"];
    let node = |text| {
        let x = 1_000;
        let text = Text {
            text,
            x,
            ..Text::default()
        };
        job.text(&style, text)
    };
    add(&mut page, texts.map(node));
    let tree = job.convert(&FoTree::default(), page);
    let tree = tree.expect("test: converted");
    let found = tree.iter().filter_map(|(_, node)| node.area.text_content());
    assert_eq!(found.collect::<Vec<_>>(), texts);
}

#[test]
fn a_box_without_an_edge_has_no_border_and_no_corners_there() {
    let style = style(
        r##"border="2pt solid red" x-border-radius="3pt" background-color="#00ff00" opacity="0.5" font-size="8pt""##,
    );
    let mut page = PageArea::default();
    for open in [
        [false; 4],
        [true, false, false, false],
        [false, true, false, true],
    ] {
        add(
            &mut page,
            [PageNode::new(None, [0; 4], block(&style, open))],
        );
    }
    let tree = Job::new(Limits::default())
        .convert(&FoTree::default(), page)
        .expect("test: converted");
    let found: Vec<_> = tree
        .iter()
        .skip(1)
        .map(|(_, node)| {
            let traits = &node.area.traits;
            assert_eq!(traits.background_color, Some(Color::rgb(0, 255, 0)));
            assert_eq!(traits.border_style, Some([BorderStyle::Solid; 4]));
            assert_eq!(traits.border_color, Some([Color::RED; 4]));
            assert_eq!(traits.opacity, Some(0.5));
            assert_eq!(traits.font_size, None);
            let points = |sides: Option<[Length; 4]>| {
                sides.map(|sides| sides.map(|side| side.millipoints() / 1000))
            };
            (points(traits.border_width), points(traits.border_radius))
        })
        .collect();
    assert_eq!(
        found,
        [
            (Some([2, 2, 2, 2]), Some([3, 3, 3, 3])),
            (Some([0, 2, 2, 2]), Some([0, 0, 3, 3])),
            (Some([2, 0, 2, 0]), Some([0, 0, 0, 0])),
        ]
    );
}

#[test]
fn links_say_whether_they_lead_to_an_id() {
    let mut page = PageArea::default();
    for target in [
        LinkTarget::Id("chapter-1".into()),
        LinkTarget::Uri("https://example.org/a".into()),
        // Without the function it would be taken for an id.
        LinkTarget::Uri("page.html".into()),
    ] {
        add(
            &mut page,
            [PageNode::new(
                None,
                [1, 2, 3, 4],
                PageNodeKind::Link(target),
            )],
        );
    }
    let tree = Job::new(Limits::default())
        .convert(&FoTree::default(), page)
        .expect("test: converted");
    let found: Vec<_> = tree
        .iter()
        .filter_map(|(_, node)| node.area.traits.link_destination.as_deref())
        .collect();
    let expected = ["chapter-1", "https://example.org/a", "url(\"page.html\")"];
    assert_eq!(found, expected);
    assert_eq!(outline(&tree)[2], (0, AreaType::Inline, [1, 2, 3, 4]));
}

#[test]
fn rules_fill_their_rectangle() {
    let leader = |rule: &str| {
        let style = style(&format!(r#"color="blue" rule-style="{rule}""#));
        let kind = PageNodeKind::Leader(LeaderRun { style });
        PageNode::new(None, [0, 0, 50_000, 700], kind)
    };
    let mut page = PageArea::default();
    add(&mut page, ["solid", "none", "dotted"].map(leader));
    let tree = Job::new(Limits::default())
        .convert(&FoTree::default(), page)
        .expect("test: converted");
    let page = tree.root().expect("test: a page").0;
    let [solid, dotted] = tree.children(page)[..] else {
        panic!("test: a rule without a style is invisible");
    };
    let solid = &tree.get(solid).expect("test: area").area.traits;
    assert_eq!(solid.background_color, Some(Color::BLUE));
    let dotted = &tree.get(dotted).expect("test: area").area.traits;
    assert_eq!(dotted.is_leader.as_deref(), Some("rule"));
    assert_eq!(dotted.rule_style.as_deref(), Some("dotted"));
    let thickness = dotted.rule_thickness.map(Length::millipoints);
    assert_eq!((dotted.color, thickness), (Some(Color::BLUE), Some(700)));
}

#[test]
fn an_id_leads_to_its_first_place() {
    let point = |page: &PageArea, x, y| {
        let label = Arc::clone(&page.label);
        let page = page.index;
        PagePoint {
            page,
            label,
            at: (x, y),
        }
    };
    let job = Job::new(Limits::default());
    let fo = FoTree::default();
    let mut sink = AreaTreeSink::new(&fo, job.services());
    for index in 0..2 {
        let mut page = PageArea {
            index,
            ..PageArea::default()
        };
        page.ids = vec![
            ("a".into(), point(&page, 1_000, 2_000)),
            (format!("only-{index}").into(), point(&page, 3_000, 4_000)),
        ];
        sink.page(page).expect("test: taken");
    }
    let tree = sink.finish().expect("test: converted");
    let pages: Vec<AreaId> = tree
        .iter()
        .filter(|(_, node)| node.area.area_type == AreaType::Page)
        .map(|(id, _)| id)
        .collect();
    for (id, page, expected) in [
        ("a", 0, [1_000, 2_000, 0, 0]),
        ("only-0", 0, [3_000, 4_000, 0, 0]),
        ("only-1", 1, [3_000, 4_000, 0, 0]),
    ] {
        let area = tree.id_areas[id];
        assert_eq!(tree.find_page_ancestor(area), Some(pages[page]), "{id}");
        assert_eq!(rect(&tree, area), expected, "{id}");
    }
    assert_eq!(tree.id_areas.len(), 3);
}

#[test]
fn late_content_comes_to_the_place_that_was_kept_for_it() {
    let job = Job::new(Limits::default());
    let fo = FoTree::default();
    let mut sink = AreaTreeSink::new(&fo, job.services());
    let mut page = PageArea {
        late: vec![7],
        ..PageArea::default()
    };
    let moved = page::open(
        &mut page.nodes,
        PageNode::new(
            None,
            [100, 200, 900, 900],
            viewport(Some([1.0, 0.0, 0.0, 1.0, 100.0, 200.0]), false),
        ),
    );
    add(
        &mut page,
        [
            PageNode::new(None, [10, 20, 500, 50], PageNodeKind::Late(7)),
            PageNode::new(None, [10, 70, 500, 50], plain()),
        ],
    );
    page::close(&mut page.nodes, moved);
    sink.page(page).expect("test: taken");
    sink.page(PageArea {
        index: 1,
        ..PageArea::default()
    })
    .expect("test: taken");

    let line = || {
        let line = PageNodeKind::Line { baseline: 40 };
        let line = PageNode::new(None, [30, 25, 400, 40], line);
        let inner = PageNode::new(None, [31, 27, 5, 6], plain());
        vec![PageNode { end: 2, ..line }, PageNode { end: 2, ..inner }]
    };
    // Neither the page nor the number is right alone.
    for (page, place) in [(0, 8), (1, 7)] {
        let error = sink
            .late(page, place, line())
            .expect_err("test: nothing waits");
        assert!(matches!(error, FopError::Layout(_)), "{error}");
    }
    sink.late(0, 7, line()).expect("test: taken");
    sink.late(0, 7, line()).expect_err("test: only once");
    let tree = sink.finish().expect("test: complete");
    assert_eq!(
        outline(&tree),
        [
            (0, AreaType::Viewport, [100, 200, 900, 900]),
            (1, AreaType::Block, [10, 20, 500, 50]),
            (2, AreaType::Line, [20, 5, 400, 40]),
            (3, AreaType::Block, [1, 2, 5, 6]),
            (1, AreaType::Block, [10, 70, 500, 50]),
        ]
    );
    assert!(job.events.take().is_empty(), "a translation is exact");
}

#[test]
fn a_place_without_content_is_an_error() {
    let mut page = PageArea {
        index: 3,
        ..PageArea::default()
    };
    add(
        &mut page,
        [PageNode::new(None, [0; 4], PageNodeKind::Late(12))],
    );
    let result = Job::new(Limits::default()).convert(&FoTree::default(), page);
    assert_eq!(
        result.err().map(|error| error.to_string()).as_deref(),
        Some("Layout error: place 12 on the page with the index 3 has no content")
    );
}

#[test]
fn nodes_out_of_order_are_an_error() {
    let job = Job::new(Limits::default());
    let node = |end| PageNode {
        end,
        ..PageNode::new(None, [0; 4], plain())
    };
    let late = |end| PageNode {
        end,
        ..PageNode::new(None, [0; 4], PageNodeKind::Late(0))
    };
    for (what, nodes) in [
        ("ends before it begins", vec![node(1), node(1)]),
        ("beyond the page", vec![node(2)]),
        ("beyond the node around it", vec![node(2), node(3), node(3)]),
        ("a leaf with descendants", vec![late(2), node(2)]),
    ] {
        let page = PageArea {
            nodes,
            ..PageArea::default()
        };
        let error = job.convert(&FoTree::default(), page).err();
        assert!(matches!(error, Some(FopError::Layout(_))), "{what}");
    }
}

#[test]
fn a_turned_container_is_reported_where_it_is() {
    let fo = flow(
        r#"<fo:block-container id="c" reference-orientation="90"><fo:block/></fo:block-container>"#,
    );
    let container = node(&fo, "c");
    let mut page = PageArea::default();
    let turned = viewport(Some([0.0, -1.0, 1.0, 0.0, 50.0, 60.0]), false);
    let turned = page::open(
        &mut page.nodes,
        PageNode::new(Some(container), [50, 60, 10, 20], turned),
    );
    add(&mut page, [PageNode::new(None, [1, 2, 3, 4], plain())]);
    page::close(&mut page.nodes, turned);
    let job = Job::new(Limits::default());
    let tree = job.convert(&fo, page).expect("test: converted");
    assert_eq!(outline(&tree)[1], (1, AreaType::Block, [1, 2, 3, 4]));
    let events = job.events.take();
    let events: Vec<_> = events.iter().map(|e| (e.id, e.location)).collect();
    let location = fo.get(container).expect("test: container").location;
    assert_eq!(events, [(TRANSFORM_LOST, Some(location))]);
}

/// Keeps what it gets
#[derive(Default)]
struct Pages(Vec<PageArea>);

impl PageSink for Pages {
    fn page(&mut self, page: PageArea) -> Result<()> {
        self.0.push(page);
        Ok(())
    }

    fn late(&mut self, _: u32, _: u32, _: Vec<PageNode>) -> Result<()> {
        panic!("test: there are no citations");
    }
}

/// Two page sequences, the second one in a wrapper and with an unknown size
fn two_sequences() -> FoTree {
    document(
        r#"<fo:simple-page-master master-name="a" page-width="300pt" page-height="200pt"><fo:region-body/></fo:simple-page-master><fo:simple-page-master master-name="b" page-height="100pt"><fo:region-body/></fo:simple-page-master>"#,
        &format!(
            "{}<fo:page-sequence-wrapper>{}</fo:page-sequence-wrapper>",
            sequence("a", "<fo:block>text</fo:block>"),
            sequence("b", "<fo:block>text</fo:block>")
        ),
    )
}

#[test]
fn every_page_sequence_begins_a_page() {
    let fo = two_sequences();
    let job = Job::new(Limits::default());
    let mut pages = Pages::default();
    let layout = DocumentLayout::new(&fo, job.services());
    layout.run(&mut pages).expect("test: laid out");
    let found: Vec<_> = pages
        .0
        .iter()
        .map(|p| (p.index, &*p.label, p.size, p.nodes.len()))
        .collect();
    // A4 is 210mm wide, that is 595.276pt. On each page is a block, in it a line, and in
    // that a text.
    let expected = [
        (0, "1", (300_000, 200_000), 3),
        (1, "2", (595_276, 100_000), 3),
    ];
    assert_eq!(found, expected);

    assert!(job.events.take().is_empty());
}

/// What is missing on the pages is not lost in silence.
#[test]
fn what_is_not_laid_out_is_reported() {
    let fo = flow(
        "<fo:block>a</fo:block><fo:block-container/><fo:table-and-caption><fo:list-block/></fo:table-and-caption>",
    );
    let job = Job::new(Limits::default());
    let mut pages = Pages::default();
    let layout = DocumentLayout::new(&fo, job.services());
    layout.run(&mut pages).expect("test: laid out");
    assert_eq!(pages.0.len(), 1);
    let events = job.events.take();
    let found = events.iter().map(|e| (e.id.as_str(), e.param("element")));
    let id = "fo.unsupported-element";
    let expected = [(id, Some("list-block"))];
    assert_eq!(found.collect::<Vec<_>>(), expected);
    let is_list = |node: &FoNode| node.data.element_name() == "list-block";
    let list = fo.iter().find(|(_, node)| is_list(node));
    assert_eq!(events[0].location, list.map(|(_, node)| node.location));
}

/// Nor are masters and properties that have no effect yet
#[test]
fn page_masters_without_effect_are_reported() {
    let region = |attributes: &str| {
        format!(
            r#"<fo:simple-page-master master-name="a" page-width="300pt" page-height="200pt"><fo:region-body {attributes}/></fo:simple-page-master><fo:page-sequence-master master-name="s"><fo:single-page-master-reference master-reference="a"/></fo:page-sequence-master>"#
        )
    };
    for (attributes, master, expected) in [
        ("", "a", None),
        // 6.4.5: the flow has the writing mode of the page sequence.
        (
            r#"writing-mode="rl-tb""#,
            "a",
            Some(("property", "writing-mode")),
        ),
        (
            r#"writing-mode="tb-rl""#,
            "a",
            Some(("property", "writing-mode")),
        ),
        // 7.21.3: the content is turned.
        (r#"reference-orientation="90""#, "a", None),
        (
            // 6.4.14: this is an error, and the region has one column.
            r#"column-count="2" overflow="scroll""#,
            "a",
            Some(("property", "column-count")),
        ),
        (r#"column-count="2""#, "a", None),
        // No width is left for a column.
        (
            r#"column-count="3" column-gap="50%""#,
            "a",
            Some(("property", "column-count")),
        ),
        // The renderers paint it.
        (r#"background-image="url(a.png)""#, "a", None),
        (
            r#"overflow="hidden" clip="rect(1pt 1pt 1pt 1pt)""#,
            "a",
            Some(("property", "clip")),
        ),
        // Without a clip there is nothing that is missing.
        (r#"clip="rect(1pt 1pt 1pt 1pt)""#, "a", None),
        // 6.4.14: the values must be 0.
        (r#"padding="1pt""#, "a", Some(("property", "padding"))),
        (
            r#"border="1pt solid black""#,
            "a",
            Some(("property", "border-width")),
        ),
        // 6.4.9: the page masters of the sequence are used.
        ("", "s", None),
        ("", "t", Some(("element", "page-sequence-master"))),
    ] {
        let fo = document(
            &region(attributes),
            &sequence(master, "<fo:block>text</fo:block>"),
        );
        let job = Job::new(Limits::default());
        let layout = DocumentLayout::new(&fo, job.services());
        layout.run(&mut Pages::default()).expect("test: laid out");
        let events = job.events.take();
        let found: Vec<_> = events
            .iter()
            .map(|event| expected.and_then(|(name, _)| event.param(name)))
            .collect();
        let expected: Vec<_> = expected.iter().map(|(_, value)| Some(*value)).collect();
        assert_eq!(found, expected, "{attributes} {master}");
    }
}

#[test]
fn pages_are_counted_against_the_limit() {
    let fo = two_sequences();
    let job = Job::new(Limits::default().with_max_pages(Some(1)));
    let mut pages = Pages::default();
    let result = DocumentLayout::new(&fo, job.services()).run(&mut pages);
    let expected = StopReason::LimitExceeded {
        resource: Resource::Pages,
        maximum: 1,
    };
    assert!(matches!(result, Err(FopError::Stopped(reason)) if reason == expected));
    assert_eq!(pages.0.len(), 1);
}

#[test]
fn many_areas_keep_their_order() {
    let mut page = PageArea::default();
    let nodes = (0..1_000).map(|x| PageNode::new(None, [x, 0, 1, 1], plain()));
    add(&mut page, nodes);
    let tree = Job::new(Limits::default())
        .convert(&FoTree::default(), page)
        .expect("test: converted");
    let places = outline(&tree).into_iter().map(|(_, _, [x, ..])| x);
    assert!(places.eq(0..1_000));
}

#[test]
fn images_are_the_bytes_of_the_store() {
    let mut png = Vec::new();
    let writer = oxiarc_png::Encoder::new(&mut png, 1, 1).write_header();
    let mut writer = writer.expect("test: header");
    writer.write_image_data(&[0]).expect("test: pixel");
    drop(writer);
    let job = Job::new(Limits::default());
    let id = job.images.insert(&job.ctx, png.clone().into());
    let id = id.expect("test: an image");
    let page = || {
        let mut page = PageArea::default();
        let image = PageNode::new(None, [1, 2, 3, 4], PageNodeKind::Image(id));
        add(&mut page, [image]);
        page
    };
    let fo = FoTree::default();
    let tree = job.convert(&fo, page()).expect("test: converted");
    assert_eq!(outline(&tree), [(0, AreaType::Viewport, [1, 2, 3, 4])]);
    let bytes = tree.iter().find_map(|(_, node)| node.area.image_data());
    assert_eq!(bytes, Some(&png[..]));
    // The number of an image of another job
    let error = Job::new(Limits::default()).convert(&fo, page()).err();
    assert!(matches!(error, Some(FopError::Image(_))));
}
