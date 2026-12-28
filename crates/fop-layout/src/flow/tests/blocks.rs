//! Areas of blocks: indents, borders, spaces and breaks, and what the flow leaves out
//!
//! All lines are 12pt high. Lengths in the comments are points, those in the code
//! millipoints from the corner of the body.

use super::text::{document, events, lines, Job, EDGE};
use crate::area::page::{PageArea, PageNodeKind};
use crate::flow::block::Anchor;
use crate::flow::element::Elastic;
use crate::flow::inline::collect::WORK;
use crate::flow::Mpt;
use fop_core::xml::ParseLimits;
use fop_core::{FoTree, FoTreeBuilder, NodeId};
use fop_types::Color;

/// The left, top, right and bottom edge of the border rectangle of a block, and the
/// sides without a border: top, right, bottom, left
pub(super) type Area = ([i32; 4], [bool; 4]);

const CLOSED: [bool; 4] = [false; 4];

fn name(tree: &FoTree, node: Option<NodeId>) -> String {
    let node = node.and_then(|node| tree.get(node)).expect("test: a node");
    node.id.clone().unwrap_or_default()
}

/// The blocks on a page by their ids, in document order
pub(super) fn areas(tree: &FoTree, page: &PageArea) -> Vec<(String, Area)> {
    let blocks = page.nodes.iter().filter_map(|node| match &node.kind {
        PageNodeKind::Block(decoration) => {
            let [x, y, width, height] = node.rect;
            let (left, top) = (x - EDGE, y - EDGE);
            let area = ([left, top, left + width, top + height], decoration.open);
            Some((name(tree, node.node), area))
        }
        _ => None,
    });
    blocks.collect()
}

fn closed(id: &str, edges: [i32; 4]) -> (String, Area) {
    (id.into(), (edges, CLOSED))
}

/// The tops of all lines on the first page
fn tops(content: &str) -> Vec<i32> {
    let pages = Job::new().pages(&document((200, 400), content));
    lines(&pages[0]).iter().map(|line| line.top).collect()
}

/// 4.2.3, 4.4.1: indents lead to the content; border and padding are outside of it.
#[test]
fn borders_and_padding_are_around_the_content() {
    let tree = document(
        (200, 400),
        r#"<fo:block id="a" space-before="7pt" start-indent="20pt" end-indent="10pt" border="2pt solid black" padding="3pt">x<fo:block id="b" start-indent="40pt" padding-start="5pt">y</fo:block></fo:block><fo:block id="c">z</fo:block>"#,
    );
    let pages = Job::new().pages(&tree);
    // The space is discarded at the top of the page. a: 2 + 3, two lines, 3 + 2
    assert_eq!(
        areas(&tree, &pages[0]),
        [
            closed("a", [15_000, 0, 195_000, 34_000]),
            closed("b", [35_000, 17_000, 190_000, 29_000]),
            closed("c", [0, 34_000, 200_000, 46_000]),
        ]
    );
    let places: Vec<_> = lines(&pages[0]).iter().map(|l| (l.top, l.left)).collect();
    assert_eq!(places, [(5_000, 20_000), (17_000, 40_000), (34_000, 0)]);
    // What is inside of a block is painted after it.
    let nodes = &pages[0].nodes;
    assert_eq!(nodes[0].end, 6, "a: a line, b with its line, two texts");
    assert_eq!(nodes[3].end, 6, "b: a line and a text");
}

/// 5.3.2: start-indent = inherited value + margin + padding + border
#[test]
fn margins_are_outside_of_the_border() {
    let tree = document(
        (200, 400),
        r#"<fo:block id="a" start-indent="20pt"><fo:block id="b" margin-left="10pt" margin-top="4pt" border="2pt solid black" padding="3pt">x</fo:block></fo:block>"#,
    );
    let pages = Job::new().pages(&tree);
    let found = areas(&tree, &pages[0]);
    assert_eq!(found[1].1 .0[0], 30_000);
    assert_eq!(lines(&pages[0])[0].left, 35_000);
}

/// The start-edge is on the right.
#[test]
fn blocks_from_right_to_left_are_mirrored() {
    let tree = FoTreeBuilder::new().parse_str(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format" writing-mode="rl-tb"><fo:layout-master-set><fo:simple-page-master master-name="m" page-width="220pt" page-height="100pt" margin="10pt"><fo:region-body/></fo:simple-page-master></fo:layout-master-set><fo:page-sequence master-reference="m"><fo:flow flow-name="xsl-region-body" line-height="12pt"><fo:block id="a" start-indent="20pt" border-start-style="solid" border-start-width="2pt">x</fo:block></fo:flow></fo:page-sequence></fo:root>"#,
    );
    let tree = tree.expect("test: a valid document");
    let pages = Job::new().pages(&tree);
    // 200 - 20 + 2
    assert_eq!(
        areas(&tree, &pages[0]),
        [closed("a", [0, 0, 182_000, 12_000])]
    );
}

/// 4.3.1, from the properties to the joint: what is between two lines
#[test]
fn adjoining_spaces_are_resolved() {
    let rigid = |len: Mpt| Elastic::rigid(len * 1_000);
    for (content, expected) in [
        // Of equal optimums the greatest minimum and the least maximum
        (
            r#"<fo:block space-after.minimum="2pt" space-after.optimum="10pt" space-after.maximum="12pt">a</fo:block><fo:block space-before.minimum="4pt" space-before.optimum="10pt" space-before.maximum="20pt">b</fo:block>"#,
            Elastic {
                min: 4_000,
                opt: 10_000,
                max: 12_000,
            },
        ),
        // The larger optimum, with its own minimum and maximum
        (
            r#"<fo:block space-after.minimum="2pt" space-after.optimum="10pt" space-after.maximum="12pt">a</fo:block><fo:block space-before="9pt">b</fo:block>"#,
            Elastic {
                min: 2_000,
                opt: 10_000,
                max: 12_000,
            },
        ),
        // The higher precedence, although it is smaller
        (
            r#"<fo:block space-after="20pt">a</fo:block><fo:block space-before="5pt" space-before.precedence="1">b</fo:block>"#,
            rigid(5),
        ),
        // Forced ones suppress the others and add up.
        (
            r#"<fo:block space-after="8pt" space-after.precedence="force">a</fo:block><fo:block space-before="30pt"><fo:block space-before="5pt" space-before.precedence="force">b</fo:block></fo:block>"#,
            rigid(13),
        ),
        // The ends of parent and child meet,
        (
            r#"<fo:block space-after="10pt"><fo:block space-after="25pt">a</fo:block></fo:block><fo:block space-before="12pt">b</fo:block>"#,
            rigid(25),
        ),
        // but not through padding: 25, 1 and max(10, 12)
        (
            r#"<fo:block space-after="10pt" padding-after="1pt"><fo:block space-after="25pt">a</fo:block></fo:block><fo:block space-before="12pt">b</fo:block>"#,
            rigid(25 + 1 + 12),
        ),
        // A border at the side does not keep them apart.
        (
            r#"<fo:block space-after="10pt" border-start-style="solid" border-start-width="1pt"><fo:block space-after="25pt">a</fo:block></fo:block><fo:block space-before="12pt">b</fo:block>"#,
            rigid(25),
        ),
        // A line does.
        (
            r#"<fo:block space-before="50pt">a<fo:block space-before="6pt">b</fo:block></fo:block>"#,
            rigid(6),
        ),
        // Percentages refer to the width of the containing block, here 200 - 20.
        (
            r#"<fo:block start-indent="20pt">a<fo:block space-before="10%">b</fo:block></fo:block>"#,
            rigid(18),
        ),
    ] {
        let list = Job::new().boxes(&document((200, 400), content), 200_000);
        let joint = list.joint(1).expect("test: two lines");
        assert_eq!(joint.none, expected, "{content}");
    }
}

/// The background of a block begins at its border or at its content, not at its space.
#[test]
fn areas_do_not_contain_the_spaces_around_them() {
    let tree = document(
        (200, 400),
        r#"<fo:block id="a" space-after="10pt">a</fo:block><fo:block id="p" space-before="4pt" space-after="3pt"><fo:block id="b" space-before="15pt" space-after="9pt">b</fo:block><fo:block id="c">c</fo:block></fo:block><fo:block id="q" padding-before="1pt"><fo:block id="d" space-before="6pt">d</fo:block></fo:block>"#,
    );
    let pages = Job::new().pages(&tree);
    let area = |id, top, bottom| closed(id, [0, top * 1_000, 200_000, bottom * 1_000]);
    assert_eq!(
        areas(&tree, &pages[0]),
        [
            area("a", 0, 12),
            // max(10, 4, 15) = 15 is before p as well, because p has no border.
            area("p", 27, 60),
            area("b", 27, 39),
            area("c", 48, 60),
            // 3 before q, 1 for its padding, and 6 inside of it
            area("q", 63, 82),
            area("d", 70, 82),
        ]
    );
}

/// 4.5: half-leading belongs to the line that it stays with, and so to its block. Lines
/// of Times 10pt are 9 high, with 2.5 before and after them that can merge or vanish.
#[test]
fn leading_that_stays_is_inside_of_the_block() {
    let edges = |attributes: &str| {
        let height = r#"font-family="Times" line-height="14pt" line-height.precedence="1" line-height.conditionality="discard""#;
        let content = format!(
            r#"<fo:block id="a" {height} {attributes}>a</fo:block><fo:block id="b" {height} {attributes}>b</fo:block>"#
        );
        let tree = document((200, 400), &content);
        let found = areas(&tree, &Job::new().pages(&tree)[0]);
        let edges = found.iter().map(|(_, (area, _))| (area[1], area[3]));
        edges.collect::<Vec<_>>()
    };
    // Nothing at the top and at the end of the page, and once 2.5 between the lines
    assert_eq!(edges(""), [(0, 11_500), (11_500, 20_500)]);
    // Each padding of 1 keeps what is after it, and what is before that of the second
    // block; at the end of the page nothing keeps it.
    let padding = r#"padding-before="1pt""#;
    assert_eq!(edges(padding), [(0, 15_000), (15_000, 27_500)]);
}

/// Four lines and three spaces of 6 are 66 high, 6 too much: each space gives 2.
#[test]
fn elastic_spaces_shrink_with_the_blocks_around_them() {
    let block = |id: &str| {
        format!(
            r#"<fo:block id="{id}" space-before.minimum="0pt" space-before.optimum="6pt" space-before.maximum="6pt">x</fo:block>"#
        )
    };
    let tree = document((200, 60), &["a", "b", "c", "d"].map(block).concat());
    let pages = Job::new().pages(&tree);
    assert_eq!(pages.len(), 1);
    let found = areas(&tree, &pages[0]);
    let tops: Vec<_> = lines(&pages[0]).iter().map(|line| line.top).collect();
    assert_eq!(tops, [0, 16_000, 32_000, 48_000]);
    let edges: Vec<_> = found
        .iter()
        .map(|(_, (area, _))| (area[1], area[3]))
        .collect();
    assert_eq!(
        edges,
        tops.iter()
            .map(|top| (*top, top + 12_000))
            .collect::<Vec<_>>()
    );
}

/// Five lines in a block with a border of 2 and a padding of 3, on pages of 41
#[test]
fn edges_at_a_break_are_there_if_they_are_retained() {
    let pages = |attributes: &str| {
        let tree = document(
            (200, 41),
            &format!(
                r#"<fo:block border="2pt solid black" padding="3pt" orphans="1" widows="1" linefeed-treatment="preserve" {attributes}>1&#10;2&#10;3&#10;4&#10;5</fo:block>"#
            ),
        );
        let pages = Job::new().pages(&tree);
        let found = pages.iter().map(|page| {
            let areas = areas(&tree, page);
            assert_eq!(areas.len(), 1);
            let ([_, top, _, bottom], [before, _, after, _]) = areas[0].1;
            assert_eq!(top, 0);
            (
                lines(page).len(),
                lines(page)[0].top,
                bottom,
                [before, after],
            )
        });
        found.collect::<Vec<_>>()
    };
    // 5 + 36 fill the first page.
    assert_eq!(
        pages(""),
        [
            (3, 5_000, 41_000, [false, true]),
            (2, 0, 29_000, [true, false])
        ]
    );
    let border =
        r#"border-before-width.conditionality="retain" border-after-width.conditionality="retain""#;
    let padding = r#"padding-before.conditionality="retain" padding-after.conditionality="retain""#;
    assert_eq!(
        pages(&format!("{border} {padding}")),
        [
            (2, 5_000, 34_000, [false; 2]),
            (2, 5_000, 34_000, [false; 2]),
            (1, 5_000, 22_000, [false; 2])
        ]
    );
    assert_eq!(
        pages(padding),
        [
            (2, 5_000, 32_000, [false, true]),
            (2, 3_000, 30_000, [true, true]),
            (1, 3_000, 20_000, [true, false])
        ]
    );
}

/// 7.11.5: at the top and at the bottom of a page, also inside of a block that goes on
#[test]
fn spaces_at_the_ends_of_a_page() {
    let tree = document(
        (200, 100),
        r#"<fo:block id="p"><fo:block id="a" space-before="20pt" space-after="5pt" space-after.conditionality="retain">a</fo:block><fo:block id="b" break-before="page" space-before="30pt" space-before.conditionality="retain">b</fo:block><fo:block id="c" break-before="page" space-before="30pt">c</fo:block></fo:block>"#,
    );
    let pages = Job::new().pages(&tree);
    let area = |id: &str, top: i32, bottom: i32, [before, after]: [bool; 2]| {
        let edges = [0, top * 1_000, 200_000, bottom * 1_000];
        (id.to_owned(), (edges, [before, false, after, false]))
    };
    // Where p goes on, its area reaches from the top of the page to what follows the
    // last block.
    assert_eq!(
        areas(&tree, &pages[0]),
        [
            area("p", 0, 17, [false, true]),
            area("a", 0, 12, [false; 2])
        ]
    );
    assert_eq!(
        areas(&tree, &pages[1]),
        [area("p", 0, 42, [true; 2]), area("b", 30, 42, [false; 2])]
    );
    assert_eq!(
        areas(&tree, &pages[2]),
        [
            area("p", 0, 12, [true, false]),
            area("c", 0, 12, [false; 2])
        ]
    );
}

/// 4.2.5, rule 3d: an empty block has no area, and all spaces around it are one
/// sequence.
#[test]
fn empty_blocks_do_not_separate_spaces() {
    let ten = r#"space-before="10pt" space-after="10pt""#;
    for (between, second) in [
        // max(10, 10, 10)
        (format!("<fo:block {ten}/>"), 22_000),
        (format!("<fo:block {ten}> <fo:block/> </fo:block>"), 22_000),
        (
            format!("<fo:block {ten}><fo:wrapper/></fo:block>").repeat(3),
            22_000,
        ),
        // One of them is higher.
        (r#"<fo:block space-before="14pt"/>"#.into(), 26_000),
        // With a border it is an area: 10, 1 + 1, 10.
        (
            format!(r#"<fo:block {ten} border="1pt solid black"/>"#),
            34_000,
        ),
        // A border at the side has nothing to stand beside.
        (
            format!(r#"<fo:block {ten} border-start-style="solid" border-start-width="1pt"/>"#),
            22_000,
        ),
        // The space inside of a border is inside: 10, 1, 7, 1, 10
        (
            format!(
                r#"<fo:block {ten} border="1pt solid black"><fo:block space-before="7pt" space-after="6pt"/></fo:block>"#
            ),
            41_000,
        ),
        // A space that is preserved is a line: 10, 12, 10.
        (
            format!(
                r#"<fo:block {ten} white-space-treatment="preserve" white-space-collapse="false"> </fo:block>"#
            ),
            44_000,
        ),
        (format!("<fo:block {ten}>&#160;</fo:block>"), 44_000),
    ] {
        let content = format!("<fo:block {ten}>a</fo:block>{between}<fo:block {ten}>b</fo:block>");
        let found = tops(&content);
        assert_eq!((found[0], found.last()), (0, Some(&second)), "{between}");
    }
}

/// A border around nothing is painted, and an empty block without one is not.
#[test]
fn areas_of_empty_blocks() {
    let tree = document(
        (200, 400),
        r#"<fo:block id="a">x</fo:block><fo:block id="e" space-before="5pt"/><fo:block id="r" border-before-style="solid" border-before-width="2pt" space-before="8pt"/><fo:block id="s" padding="3pt"><fo:block id="t" space-before="4pt"/></fo:block>"#,
    );
    let pages = Job::new().pages(&tree);
    let area = |id, top: i32, bottom: i32, side: i32| {
        let edges = [
            -side * 1_000,
            top * 1_000,
            (200 + side) * 1_000,
            bottom * 1_000,
        ];
        closed(id, edges)
    };
    assert_eq!(
        areas(&tree, &pages[0]),
        [
            area("a", 0, 12, 0),
            area("r", 20, 22, 0),
            // 3, the 4 inside, 3
            area("s", 22, 32, 3),
        ]
    );
}

/// A block that holds only empty blocks has no area, also if a page ends in it. What
/// follows is not inside of it and does not get its background.
#[test]
fn a_break_between_empty_blocks_does_not_open_the_block_around_them() {
    let tree = document(
        (200, 400),
        r#"<fo:block id="a">a</fo:block><fo:block id="p" background-color="red"><fo:block/><fo:block break-before="page"/></fo:block><fo:block id="b">b</fo:block>"#,
    );
    let pages = Job::new().pages(&tree);
    let found: Vec<_> = pages.iter().map(|page| areas(&tree, page)).collect();
    let line = |id| vec![closed(id, [0, 0, 200_000, 12_000])];
    assert_eq!(found, [line("a"), line("b")]);
    assert_eq!(pages[1].nodes.len(), 3, "b with its line and text");
}

/// 6.11.2: wrappers give properties and an id, but neither areas nor spaces.
#[test]
fn wrappers_leave_no_trace_in_the_layout() {
    let tree = document(
        (200, 400),
        r#"<fo:wrapper id="w" color="red" space-before="50pt" break-before="page"><fo:block id="a" space-after="10pt">a</fo:block> <fo:wrapper><fo:block id="b" space-before="15pt">b<fo:wrapper color="blue"><fo:block id="c">c</fo:block>d</fo:wrapper></fo:block></fo:wrapper></fo:wrapper><fo:block id="e">e</fo:block>"#,
    );
    let job = Job::new();
    let pages = job.pages(&tree);
    assert_eq!(pages.len(), 1);
    let area = |id, top: i32, bottom: i32| closed(id, [0, top * 1_000, 200_000, bottom * 1_000]);
    assert_eq!(
        areas(&tree, &pages[0]),
        [
            area("a", 0, 12),
            area("b", 27, 63),
            area("c", 39, 51),
            area("e", 63, 75),
        ]
    );
    let colours = pages[0].nodes.iter().filter_map(|node| match &node.kind {
        PageNodeKind::Text(run) => Some(run.style.text.color),
        _ => None,
    });
    let expected = [
        Color::RED,
        Color::RED,
        Color::BLUE,
        Color::BLUE,
        Color::BLACK,
    ];
    assert_eq!(colours.collect::<Vec<_>>(), expected);
    // A link to the wrapper leads to the first block in it.
    let list = job.boxes(&tree, 200_000);
    let first = list.get(0).expect("test: a box");
    let wrapper = tree.id_registry().lookup_id("w").expect("test: the id");
    assert!(first
        .payload
        .anchors
        .iter()
        .any(|bound| bound.anchor == Anchor::Id(wrapper)));
    assert!(events(&job).is_empty());
}

const OBJECTS: [(&str, &str); 1] = [(
    "block",
    "<fo:table-and-caption><fo:block id=\"o\">X</fo:block></fo:table-and-caption>",
)];

/// Every kind of object that the flow leaves out is reported once, where it is, and
/// what is around it stays.
#[test]
fn objects_that_are_left_out_are_reported() {
    for (element, object) in OBJECTS {
        for (before, after) in [("", ""), ("<fo:block>", "</fo:block>")] {
            let tree = document(
                (200, 400),
                &format!("<fo:block>a</fo:block>{before}{object}{after}<fo:block>b</fo:block>"),
            );
            let job = Job::new();
            let pages = job.pages(&tree);
            let texts: Vec<_> = lines(&pages[0])
                .into_iter()
                .map(|l| (l.text, l.top))
                .collect();
            assert_eq!(texts, [("a".to_owned(), 0), ("b".to_owned(), 12_000)]);
            let found = events(&job);
            assert_eq!(found.len(), 1, "{element}: {found:?}");
            assert_eq!(found[0].id.as_str(), "fo.unsupported-element");
            assert_eq!(found[0].param("element"), Some(element));
            let start = format!("fo:{element} is left out: ");
            assert!(found[0].message.starts_with(&start), "{}", found[0].message);
            let id = tree.id_registry().lookup_id("o").expect("test: the id");
            let location = tree.get(id).map(|node| node.location);
            assert_eq!(found[0].location, location);
            // A link to it leads to what follows it.
            let list = job.boxes(&tree, 200_000);
            let next = list.get(1).expect("test: a box");
            assert!(
                next.payload
                    .anchors
                    .iter()
                    .any(|bound| bound.anchor == Anchor::Id(id)),
                "{element}"
            );
        }
    }
}

/// Whatever is in a flow, its text is on the page or there is an event.
#[test]
fn nothing_disappears_in_silence() {
    let objects = OBJECTS.map(|(_, object)| object);
    let others = [
        "<fo:block>X</fo:block>",
        "<fo:table id=\"o\"><fo:table-body><fo:table-row><fo:table-cell><fo:block>X</fo:block></fo:table-cell></fo:table-row></fo:table-body></fo:table>",
        "<fo:table-and-caption id=\"o\"><fo:table><fo:table-body><fo:table-row><fo:table-cell><fo:block>X</fo:block></fo:table-cell></fo:table-row></fo:table-body></fo:table></fo:table-and-caption>",
        "<fo:list-block id=\"o\" space-before=\"9pt\"><fo:list-item><fo:list-item-label><fo:block>X</fo:block></fo:list-item-label><fo:list-item-body><fo:block>X</fo:block></fo:list-item-body></fo:list-item></fo:list-block>",
        "<fo:block-container height=\"20pt\"><fo:block>X</fo:block></fo:block-container>",
        "<fo:block-container absolute-position=\"absolute\"><fo:block>X</fo:block></fo:block-container>",
        "<fo:list-item><fo:list-item-body><fo:block>X</fo:block></fo:list-item-body></fo:list-item>",
        "<fo:list-item-label><fo:block>X</fo:block></fo:list-item-label>",
        "<fo:list-block><fo:list-item><fo:block>X</fo:block></fo:list-item></fo:list-block>",
        "<fo:wrapper>X</fo:wrapper>",
        "<fo:wrapper><fo:block>X</fo:block></fo:wrapper>",
        "<fo:inline>X</fo:inline>",
        "<fo:inline><fo:block>X</fo:block></fo:inline>",
        "<fo:character character=\"X\"/>",
        "<fo:bidi-override>X</fo:bidi-override>",
        "<fo:basic-link internal-destination=\"o\">X</fo:basic-link>",
        "<fo:leader leader-pattern=\"use-content\">X</fo:leader>",
        "<fo:page-number/>",
        "<fo:page-number-citation ref-id=\"o\"/>",
        "<fo:page-number-citation-last ref-id=\"o\"/>",
        "<fo:external-graphic src=\"x.png\"/>",
        "<fo:instream-foreign-object><math xmlns=\"http://www.w3.org/1998/Math/MathML\"/></fo:instream-foreign-object>",
        "<fo:inline-container><fo:block>X</fo:block></fo:inline-container>",
        "<fo:float><fo:block>X</fo:block></fo:float>",
        "<fo:float float=\"before\" id=\"o\"><fo:block>X</fo:block></fo:float>",
        "<fo:footnote><fo:inline>1</fo:inline><fo:footnote-body><fo:block>X</fo:block></fo:footnote-body></fo:footnote>",
        "<fo:multi-switch><fo:multi-case starting-state=\"show\"><fo:block>X</fo:block></fo:multi-case></fo:multi-switch>",
        "<fo:multi-properties><fo:multi-property-set active-state=\"link\"/><fo:wrapper>X</fo:wrapper></fo:multi-properties>",
    ];
    for object in objects.into_iter().chain(others) {
        let tree = document(
            (200, 400),
            &format!(r#"<fo:block id="o">a</fo:block><fo:block>{object}</fo:block>"#),
        );
        let job = Job::new();
        let pages = job.pages(&tree);
        let text: String = lines(&pages[0]).into_iter().map(|line| line.text).collect();
        let shown = if object.starts_with("<fo:page-number") {
            text == "a1"
        } else {
            text.contains('X')
        };
        assert!(shown || !events(&job).is_empty(), "{object}: {text:?}");
    }
}

/// The steps that the generators, the line breaker and the builder take
pub(super) fn work(tree: &FoTree) -> (u64, usize) {
    WORK.with(|work| work.set(0));
    let pages = Job::new().pages(tree);
    let nodes = pages.iter().map(|page| page.nodes.len()).sum();
    (WORK.with(std::cell::Cell::get), nodes)
}

pub(super) fn assert_linear(what: &str, document: impl Fn(usize) -> FoTree) {
    let (one, few) = work(&document(2_500));
    let (four, many) = work(&document(10_000));
    assert!(
        few >= 2_500 && many.abs_diff(4 * few) < few / 10,
        "{what}: {few} {many}"
    );
    assert!(four < 4 * one + one / 10, "{what}: {one} {four}");
}

fn many_blocks(count: usize) -> FoTree {
    let block =
        r#"<fo:block space-before="3pt" space-after="2pt" padding-before="1pt">word</fo:block>"#;
    document((200, 700), &block.repeat(count))
}

fn many_inlines(count: usize) -> FoTree {
    let inline = r#"<fo:inline color="red">word</fo:inline> "#;
    document(
        (200, 700),
        &format!("<fo:block>{}</fo:block>", inline.repeat(count)),
    )
}

#[test]
fn many_blocks_and_inlines_take_linear_work() {
    assert_linear("blocks", many_blocks);
    assert_linear("inlines", many_inlines);
    let nested = |count: usize| {
        let content = r#"<fo:block>a<fo:block border="1pt solid black"/><fo:block/></fo:block>"#;
        let content = content.repeat(count);
        document(
            (200, 700),
            &format!("<fo:wrapper><fo:block>{content}</fo:block></fo:wrapper>"),
        )
    };
    assert_linear("nested and empty blocks", nested);
    let breaks = |count: usize| {
        let content = r#"<fo:block break-before="page"/>"#.repeat(count);
        document((200, 700), &format!("<fo:block>{content}</fo:block>"))
    };
    assert_linear("empty blocks with breaks", breaks);
}

/// Neither the generators nor the builder nor the end of the frames uses the stack of
/// the thread for the depth of the document.
#[test]
fn blocks_can_be_nested_deeper_than_the_stack() {
    let depth = 10_000;
    let limits = ParseLimits {
        max_element_depth: depth + 100,
        ..ParseLimits::default()
    };
    let (open, close) = ("<fo:block>".repeat(depth), "</fo:block>".repeat(depth));
    let text = format!(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"><fo:layout-master-set><fo:simple-page-master master-name="m" page-width="220pt" page-height="100pt" margin="10pt"><fo:region-body/></fo:simple-page-master></fo:layout-master-set><fo:page-sequence master-reference="m"><fo:flow flow-name="xsl-region-body">{open}core{close}</fo:flow></fo:page-sequence></fo:root>"#
    );
    let tree = FoTreeBuilder::new().with_limits(limits).parse_str(&text);
    let tree = tree.expect("test: a valid document");
    let layout = || {
        let pages = Job::new().pages(&tree);
        assert_eq!(pages.len(), 1);
        assert_eq!(pages[0].nodes.len(), depth + 2);
        assert_eq!(lines(&pages[0])[0].text, "core");
    };
    std::thread::scope(|scope| {
        let thread = std::thread::Builder::new().stack_size(512 << 10);
        let thread = thread.spawn_scoped(scope, layout).expect("test: a thread");
        thread.join().expect("test: laid out");
    });
}

/// For the time that it takes, in a release build
#[test]
#[ignore = "measures time"]
fn a_hundred_thousand_blocks() {
    for (what, tree) in [
        ("100,000 blocks", many_blocks(100_000)),
        ("10,000 inlines", many_inlines(10_000)),
        ("100,000 inlines", many_inlines(100_000)),
    ] {
        let start = std::time::Instant::now();
        let pages = Job::new().pages(&tree);
        println!("{what}: {} pages in {:?}", pages.len(), start.elapsed());
        assert!(start.elapsed().as_secs_f64() < 5.0, "{what}");
    }
}
