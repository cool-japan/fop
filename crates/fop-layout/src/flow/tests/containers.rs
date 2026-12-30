//! Containers: where they and their content are on finished pages
//!
//! Courier 10pt is 6pt wide in every character, and lines are 12pt high. The page is 10pt
//! larger than its body on all sides. All places follow from these and the properties.

mod inline;
mod random;

use super::references::{before, document, event, events, flow, quiet, sequence, Pages, REGIONS};
use crate::area::PageNodeKind;
use fop_core::FoTree;

/// The rectangles of the boxes of an object on a page, in points
pub(super) fn boxes(tree: &FoTree, pages: &Pages, page: usize, id: &str) -> Vec<[f64; 4]> {
    let object = tree.id_registry().lookup_id(id).expect("test: an id");
    let nodes = pages.pages[page].nodes.iter();
    let nodes = nodes
        .filter(|node| node.node == Some(object) && matches!(node.kind, PageNodeKind::Block(_)));
    let rect = |rect: [i32; 4]| rect.map(|at| f64::from(at) / 1000.0);
    nodes.map(|node| rect(node.rect)).collect()
}

/// The windows on a page: their rectangles in points, their matrices and whether they clip
fn windows(pages: &Pages, page: usize) -> Vec<([f64; 4], Option<[f32; 6]>, bool)> {
    let nodes = pages.pages[page].nodes.iter();
    let windows = nodes.filter_map(|node| match node.kind {
        PageNodeKind::Viewport { transform, clip } => {
            Some((node.rect.map(|at| f64::from(at) / 1000.0), transform, clip))
        }
        _ => None,
    });
    windows.collect()
}

/// The text, left end and top of every line of a page
pub(super) fn starts(pages: &Pages, page: usize) -> Vec<(String, f64, f64)> {
    let lines = pages.lines(page).into_iter();
    lines.map(|(text, x, _, y)| (text, x, y)).collect()
}

pub(super) fn at(text: &str, x: f64, y: f64) -> (String, f64, f64) {
    (text.to_owned(), x, y)
}

/// Border and padding of 4pt are outside of the 36pt, in which six characters have room.
/// The page is full after "two"; no border is there where the container is broken.
#[test]
fn a_container_without_a_height_breaks_over_pages() {
    let tree = flow(
        (120, 48),
        r#"<fo:block>a</fo:block><fo:block-container id="c" margin-left="12pt" width="36pt" padding="3pt" border="1pt solid black"><fo:block id="b" start-indent="0pt">one two three four</fo:block></fo:block-container>"#,
    );
    let pages = quiet(&tree);
    assert_eq!(pages.pages.len(), 2);
    assert_eq!(
        starts(&pages, 0),
        [
            at("a", 10.0, 10.0),
            at("one", 26.0, 26.0),
            at("two", 26.0, 38.0)
        ]
    );
    assert_eq!(
        starts(&pages, 1),
        [at("three", 26.0, 10.0), at("four", 26.0, 22.0)]
    );
    assert_eq!(boxes(&tree, &pages, 0, "c"), [[22.0, 22.0, 44.0, 28.0]]);
    assert_eq!(boxes(&tree, &pages, 1, "c"), [[22.0, 10.0, 44.0, 28.0]]);
    assert_eq!(pages.id("c"), (1, 22.0, 22.0));
    assert_eq!(pages.id("b"), (1, 26.0, 26.0));
}

/// Without a margin, the border is outside of the area, for a container as for a block (5.3.2).
/// Only a content-rectangle that is wider than the area is reported.
#[test]
fn a_border_outside_of_the_area_is_no_overflow() {
    let container = |properties: &str| {
        let border = r#"border="1pt solid red""#;
        let content = format!(
            r#"<fo:block-container id="x" {border} {properties}><fo:block>a</fo:block></fo:block-container>"#
        );
        let tree = flow((120, 60), &content);
        let (pages, events) = events(&tree);
        (boxes(&tree, &pages, 0, "x"), events)
    };
    // The body is 120pt wide from 10pt on.
    let around = vec![[9.0, 10.0, 122.0, 14.0]];
    assert_eq!(container(""), (around.clone(), Vec::new()));
    assert_eq!(container(r#"width="100%""#), (around, Vec::new()));
    let (_, found) = container(r#"width="121pt""#);
    assert_eq!(found, [event("layout.content-overflow", "block-container")]);
    // With a margin, the border is inside of the area, and the content does not fit.
    let (_, found) = container(r#"width="100%" margin="0pt""#);
    assert_eq!(found, [event("layout.content-overflow", "block-container")]);
}

/// Columns of 80pt and 80pt leave nothing of 120pt for one that has only a share. All get a third
/// then, which the document has not said.
#[test]
fn columns_that_lose_width_are_reported() {
    let table = |last: &str| {
        let column = r#"<fo:table-column column-width="80pt"/>"#;
        let cell = "<fo:table-cell><fo:block>a</fo:block></fo:table-cell>";
        flow(
            (200, 60),
            &format!(
                r#"<fo:table table-layout="fixed" width="{last}">{column}{column}<fo:table-column column-width="proportional-column-width(1)"/><fo:table-body><fo:table-row>{cell}{cell}{cell}</fo:table-row></fo:table-body></fo:table>"#
            ),
        )
    };
    let found = |width| {
        let (pages, events) = events(&table(width));
        let starts = starts(&pages, 0).into_iter().map(|(_, x, _)| x);
        (starts.collect::<Vec<_>>(), events.len())
    };
    assert_eq!(found("120pt"), (vec![10.0, 50.0, 90.0], 1));
    assert_eq!(found("170pt"), (vec![10.0, 90.0, 170.0], 0));
}

/// `margin="auto"` shares the room beside a box with a width (CSS2, 10.3.3): 120pt less 40pt
/// and 10pt of padding leave 35pt on both sides, or 70pt on one.
#[test]
fn auto_margins_share_the_room() {
    let table = |margins: &str| {
        format!(
            r#"<fo:table id="x" table-layout="fixed" width="40pt" border-collapse="separate" padding="5pt" {margins}><fo:table-column column-width="40pt"/><fo:table-body><fo:table-row><fo:table-cell><fo:block>x</fo:block></fo:table-cell></fo:table-row></fo:table-body></fo:table>"#
        )
    };
    let container = |margins: &str| {
        format!(
            r#"<fo:block-container id="x" width="40pt" padding="5pt" {margins}><fo:block>x</fo:block></fo:block-container>"#
        )
    };
    let rl = |content: &str| {
        format!(r#"<fo:block-container writing-mode="rl-tb">{content}</fo:block-container>"#)
    };
    // A margin of nothing at the other side; without one the padding would stick out (5.3.2).
    let left = r#"margin-left="auto" margin-right="0pt""#;
    let right = r#"margin-left="0pt" margin-right="auto""#;
    let both = r#"margin-left="auto" margin-right="auto""#;
    for (content, x) in [
        (container(both), 35.0),
        (container(r#"margin="0 auto""#), 35.0),
        (container(left), 70.0),
        (container(right), 0.0),
        (table(both), 35.0),
        (table(left), 70.0),
        (table(right), 0.0),
        (rl(&container(both)), 35.0),
        (rl(&container(right)), 0.0),
        (rl(&container(left)), 70.0),
        (rl(&table(right)), 0.0),
    ] {
        let tree = flow((120, 60), &content);
        let found = boxes(&tree, &quiet(&tree), 0, "x");
        assert_eq!(found, [[10.0 + x, 10.0, 50.0, 22.0]], "{content}");
    }
}

/// Lines whose direction changes from one to the next (7.29.7) are set in one direction,
/// with a warning.
#[test]
fn alternating_writing_modes_are_reported() {
    for mode in ["lr-alternating-rl-tb", "lr-inverting-rl-tb"] {
        let content = format!(
            r#"<fo:block-container writing-mode="{mode}"><fo:block>a</fo:block></fo:block-container>"#
        );
        let (pages, events) = events(&flow((120, 60), &content));
        assert_eq!(starts(&pages, 0), [at("a", 10.0, 10.0)]);
        assert_eq!(
            events,
            [event("fo.unsupported-property-value", "writing-mode")]
        );
    }
}

/// Percentages of the width refer to the block around the container, and indents in it
/// count from its own edges: 50% of 100pt from 20pt on, and 25% of 50pt in that.
#[test]
fn containers_in_containers_count_from_their_own_edges() {
    let tree = flow(
        (120, 60),
        r#"<fo:block start-indent="20pt"><fo:block-container id="o" width="50%"><fo:block start-indent="6pt">x</fo:block><fo:block-container id="i" start-indent="25%"><fo:block start-indent="0pt" text-align="end">y</fo:block><fo:block start-indent="0pt">abcdef gh</fo:block></fo:block-container></fo:block-container>z</fo:block>"#,
    );
    let pages = quiet(&tree);
    // The outer one is 50pt wide from 30pt on, the inner one 37.5pt from 42.5pt on.
    assert_eq!(boxes(&tree, &pages, 0, "o"), [[30.0, 10.0, 50.0, 48.0]]);
    assert_eq!(boxes(&tree, &pages, 0, "i"), [[42.5, 22.0, 37.5, 36.0]]);
    assert_eq!(
        starts(&pages, 0),
        [
            at("x", 36.0, 10.0),
            at("y", 74.0, 22.0),
            at("abcdef", 42.5, 34.0),
            at("gh", 42.5, 46.0),
            at("z", 30.0, 58.0),
        ]
    );
}

/// The content is 12pt high in a window of 36pt.
#[test]
fn content_is_aligned_in_a_window() {
    for (align, top) in [("before", 22.0), ("center", 34.0), ("after", 46.0)] {
        let content = format!(
            r#"<fo:block>a</fo:block><fo:block-container id="c" height="36pt" display-align="{align}"><fo:block id="b">x</fo:block></fo:block-container><fo:block>z</fo:block>"#
        );
        let tree = flow((120, 72), &content);
        let pages = quiet(&tree);
        assert_eq!(
            starts(&pages, 0),
            [at("a", 10.0, 10.0), at("x", 10.0, top), at("z", 10.0, 58.0)],
            "{align}"
        );
        assert_eq!(boxes(&tree, &pages, 0, "c"), [[10.0, 22.0, 120.0, 36.0]]);
        assert_eq!(pages.id("b"), (1, 10.0, top));
    }
}

/// A window is never broken: it goes to the next page as a whole.
#[test]
fn a_window_is_one_box() {
    let tree = flow(
        (120, 48),
        r#"<fo:block>a</fo:block><fo:block>b</fo:block><fo:block-container height="30pt"><fo:block>x</fo:block><fo:block>y</fo:block></fo:block-container><fo:block>z</fo:block>"#,
    );
    let pages = quiet(&tree);
    assert_eq!(pages.texts(0), ["a", "b"]);
    assert_eq!(
        starts(&pages, 1),
        [
            at("x", 10.0, 10.0),
            at("y", 10.0, 22.0),
            at("z", 10.0, 40.0)
        ]
    );
}

/// 7.21.2: what is higher than the window is reported, and hidden only if that is asked
/// for.
#[test]
fn content_that_is_too_high_is_reported() {
    use fop_context::Severity;
    for (overflow, is_hidden, severity) in [
        ("auto", false, Severity::Warning),
        ("visible", false, Severity::Warning),
        ("scroll", false, Severity::Warning),
        ("hidden", true, Severity::Warning),
        ("error-if-overflow", true, Severity::Error),
    ] {
        let content = format!(
            r#"<fo:block-container height="18pt" padding="2pt" overflow="{overflow}"><fo:block>x</fo:block><fo:block>y</fo:block></fo:block-container><fo:block>z</fo:block>"#
        );
        let tree = flow((120, 72), &content);
        let job = super::text::Job::new();
        let mut pages = Pages::default();
        let layout = crate::flow::DocumentLayout::new(&tree, job.services());
        layout.run(&mut pages).expect("test: laid out");
        let found = job.events.take();
        let found: Vec<_> = found.iter().map(|e| (e.id.as_str(), e.severity)).collect();
        assert_eq!(found, [("layout.content-overflow", severity)], "{overflow}");
        assert_eq!(
            starts(&pages, 0),
            [
                // Without a margin, the padding is outside of the area (5.3.2).
                at("x", 10.0, 12.0),
                at("y", 10.0, 24.0),
                at("z", 10.0, 32.0)
            ]
        );
        let clipped = [([10.0, 12.0, 120.0, 18.0], None, true)];
        assert_eq!(
            windows(&pages, 0),
            if is_hidden { &clipped[..] } else { &[] }
        );
    }
}

/// 7.21.1: the sides of what can be seen are moved inwards.
#[test]
fn a_window_can_be_clipped_further() {
    let tree = flow(
        (120, 48),
        r#"<fo:block-container width="60pt" height="24pt" overflow="hidden" clip="rect(1pt, 20pt, 3pt, 4pt)"><fo:block>x</fo:block></fo:block-container>"#,
    );
    let pages = quiet(&tree);
    assert_eq!(windows(&pages, 0), [([14.0, 11.0, 36.0, 20.0], None, true)]);
}

/// The lines of the content are as long as the window is high, and the first one is at the
/// left (90), at the bottom (180) or at the right (270). `s` begins 12pt and 6pt inwards. An id
/// is where the upper left corner of the turned block is seen, not where its text begins: a
/// link shows the page from there on.
#[test]
fn turned_containers() {
    for (degrees, matrix, first, second) in [
        (
            90,
            [0.0, -1.0, 1.0, 0.0, 10_000.0, 82_000.0],
            (10.0, 22.0),
            (22.0, 22.0),
        ),
        (
            180,
            [-1.0, 0.0, 0.0, -1.0, 40_000.0, 82_000.0],
            (10.0, 70.0),
            (10.0, 58.0),
        ),
        (
            270,
            [0.0, 1.0, -1.0, 0.0, 40_000.0, 22_000.0],
            (28.0, 22.0),
            (16.0, 28.0),
        ),
    ] {
        let content = format!(
            r#"<fo:block>a</fo:block><fo:block-container id="c" width="30pt" height="60pt" reference-orientation="{degrees}"><fo:block id="f">one</fo:block><fo:block id="s" start-indent="6pt">two</fo:block></fo:block-container><fo:block>z</fo:block>"#
        );
        let tree = flow((120, 96), &content);
        let pages = quiet(&tree);
        let window = [10.0, 22.0, 30.0, 60.0];
        assert_eq!(windows(&pages, 0), [(window, Some(matrix), false)]);
        assert_eq!(boxes(&tree, &pages, 0, "c"), [window]);
        assert_eq!(pages.id("f"), (1, first.0, first.1), "{degrees}");
        assert_eq!(pages.id("s"), (1, second.0, second.1), "{degrees}");
        // Inside, the coordinates are those of the turned content.
        assert_eq!(
            starts(&pages, 0),
            [
                at("a", 10.0, 10.0),
                at("one", 0.0, 0.0),
                at("two", 6.0, 12.0),
                at("z", 10.0, 82.0)
            ]
        );
    }
}

/// Without a height, turned lines are as long as they need to be: 5 characters are 30pt.
/// Two quarter turns make a half: the inner window is at (0, 12) in the outer one, 12pt wide
/// and 18pt high there. The outer one leads (x, y) to (10 + y, 40 - x), the inner one (x, y)
/// to (y, 30 - x). The block is 18pt by 12pt there, so its corners are at (40, 40) and
/// (10 + 30 - 18, 40 - 12).
#[test]
fn turned_containers_in_each_other() {
    let tree = flow(
        (120, 96),
        r#"<fo:block-container width="40pt" reference-orientation="90"><fo:block>abcde</fo:block><fo:block-container width="12pt" height="18pt" reference-orientation="90"><fo:block id="i">xy</fo:block></fo:block-container></fo:block-container><fo:block>z</fo:block>"#,
    );
    let pages = quiet(&tree);
    let found = windows(&pages, 0);
    assert_eq!(found[0].0, [10.0, 10.0, 40.0, 30.0]);
    assert_eq!(found[1].0, [0.0, 12.0, 12.0, 18.0]);
    assert_eq!(pages.id("i"), (1, 22.0, 28.0));
    assert_eq!(pages.lines(0)[2].3, 40.0);
}

/// The first page of `tests/corpus/container/turned.fo`, 40pt further to the upper left. The
/// container with "half" is from (0, 24) to (36, 54) in the one around it, which leads (x, y)
/// to (10 + y, 130 - x): it begins at (0, 54) there. All of the blocks are as wide as the
/// windows allow and 12pt high, and the ids are at the upper left corners that they have after
/// the turn.
#[test]
fn turned_containers_below_each_other() {
    let tree = flow(
        (300, 200),
        r#"<fo:block-container width="200pt" height="60pt" display-align="center"><fo:block id="centre">centre</fo:block></fo:block-container><fo:block-container width="100pt" height="60pt" reference-orientation="90"><fo:block id="up">up</fo:block><fo:block text-align="end" id="end">end</fo:block><fo:block-container width="36pt" height="30pt" reference-orientation="90"><fo:block id="half">half</fo:block></fo:block-container></fo:block-container><fo:block-container width="120pt" height="40pt" reference-orientation="180"><fo:block id="down">down</fo:block></fo:block-container><fo:block-container width="48pt" height="36pt" reference-orientation="270"><fo:block id="right">right</fo:block></fo:block-container>"#,
    );
    let pages = quiet(&tree);
    for (id, x, y) in [
        ("centre", 10.0, 34.0),
        ("up", 10.0, 70.0),
        ("end", 22.0, 70.0),
        ("half", 34.0, 118.0),
        ("down", 10.0, 158.0),
        ("right", 46.0, 170.0),
    ] {
        assert_eq!(pages.id(id), (1, x, y), "{id}");
    }
}

/// 7.15.3: a percentage of the height counts where the height around it is given.
#[test]
fn percentages_of_heights() {
    let block = r#"<fo:block>x</fo:block>"#;
    let content = format!(
        r#"<fo:block-container height="50%" id="a"><fo:block-container height="50%" id="b">{block}</fo:block-container></fo:block-container><fo:block><fo:block-container height="50%" id="c">{block}</fo:block-container></fo:block>"#
    );
    let tree = flow((120, 96), &content);
    let pages = quiet(&tree);
    assert_eq!(boxes(&tree, &pages, 0, "a"), [[10.0, 10.0, 120.0, 48.0]]);
    assert_eq!(boxes(&tree, &pages, 0, "b"), [[10.0, 10.0, 120.0, 24.0]]);
    assert_eq!(boxes(&tree, &pages, 0, "c"), [[10.0, 58.0, 120.0, 12.0]]);
}

/// The least and the greatest height
#[test]
fn heights_within_limits() {
    let content = |given: &str, lines: usize| {
        let lines = "<fo:block>x</fo:block>".repeat(lines);
        format!(r#"<fo:block-container id="c" {given}>{lines}</fo:block-container>"#)
    };
    for (given, lines, height) in [
        (r#"min-height="30pt""#, 1, 30.0),
        (r#"min-height="30pt""#, 3, 36.0),
        (r#"max-height="30pt""#, 2, 24.0),
        (
            r#"block-progression-dimension.optimum="20pt" block-progression-dimension.maximum="40pt""#,
            3,
            36.0,
        ),
        (
            r#"block-progression-dimension.optimum="20pt" block-progression-dimension.maximum="40pt""#,
            1,
            20.0,
        ),
    ] {
        let tree = flow((120, 96), &content(given, lines));
        let pages = quiet(&tree);
        assert_eq!(
            boxes(&tree, &pages, 0, "c")[0][3],
            height,
            "{given} {lines}"
        );
    }
}

/// A letter: the address stands 45mm from the top in the window of the envelope and takes no
/// room. The content-rectangle of a container with a position is 20pt and 30pt from the
/// edges of the body.
#[test]
fn an_absolute_position_takes_no_room() {
    let tree = flow(
        (200, 120),
        r#"<fo:block>a</fo:block><fo:block-container id="w" absolute-position="absolute" left="20pt" top="30pt" width="60pt" height="24pt" padding="2pt"><fo:block id="n">Name</fo:block><fo:block>Street</fo:block></fo:block-container><fo:block>b</fo:block>"#,
    );
    let pages = quiet(&tree);
    assert_eq!(
        starts(&pages, 0),
        [
            at("a", 10.0, 10.0),
            at("b", 10.0, 22.0),
            at("Name", 30.0, 40.0),
            at("Street", 30.0, 52.0),
        ]
    );
    assert_eq!(boxes(&tree, &pages, 0, "w"), [[28.0, 38.0, 64.0, 28.0]]);
    assert_eq!(pages.id("n"), (1, 30.0, 40.0));
    assert_eq!(pages.id("w"), (1, 28.0, 38.0));
}

/// 7.6: the area is 100pt by 60pt, from (10, 10) on. Where both sides are given, they
/// decide on the size. Without any, the container is where it stands in the flow.
#[test]
fn sizes_from_positions() {
    for (given, rect) in [
        (
            r#"left="10pt" right="20pt" top="5pt" bottom="15pt""#,
            [20.0, 15.0, 70.0, 40.0],
        ),
        (
            r#"right="20pt" bottom="15pt" width="30pt" height="12pt""#,
            [60.0, 43.0, 30.0, 12.0],
        ),
        (
            r#"left="10%" top="25%" width="50%" height="50%""#,
            [20.0, 25.0, 50.0, 30.0],
        ),
        (r#"left="10pt""#, [20.0, 22.0, 90.0, 12.0]),
        (r#"top="24pt" width="30pt""#, [10.0, 34.0, 30.0, 12.0]),
        // Too much is given: the right side and the bottom give way.
        (
            r#"left="10pt" right="0pt" width="30pt" top="0pt" bottom="0pt" height="20pt""#,
            [20.0, 10.0, 30.0, 20.0],
        ),
    ] {
        let content = format!(
            r#"<fo:block>a</fo:block><fo:block-container id="c" absolute-position="absolute" {given}><fo:block>x</fo:block></fo:block-container><fo:block>b</fo:block>"#
        );
        let tree = flow((100, 60), &content);
        let pages = quiet(&tree);
        assert_eq!(boxes(&tree, &pages, 0, "c"), [rect], "{given}");
    }
}

/// The height that `top` and `bottom` leave is the length of turned lines, and what
/// percentages in the container refer to. The body is 100pt by 200pt.
#[test]
fn a_height_from_positions_counts_inside() {
    let place = r#"absolute-position="absolute" left="0pt" width="24pt""#;
    let content = format!(
        r#"<fo:block-container {place} top="0pt" bottom="0pt" reference-orientation="90"><fo:block text-align="center">abcd</fo:block><fo:block text-align="end">e</fo:block></fo:block-container><fo:block-container {place} top="50pt" bottom="50pt"><fo:block-container height="50%"><fo:block>a</fo:block></fo:block-container><fo:block>b</fo:block></fo:block-container>"#
    );
    let pages = quiet(&flow((100, 200), &content));
    assert_eq!(
        starts(&pages, 0),
        [
            // Half of what 200pt leave beside 24pt, and all of what they leave beside 6pt
            at("abcd", 88.0, 0.0),
            at("e", 194.0, 12.0),
            at("a", 10.0, 60.0),
            at("b", 10.0, 110.0),
        ]
    );
    // The container around it is as high as its text, 36pt. That is known too late.
    let content = format!(
        r#"<fo:block-container><fo:block-container {place} top="0pt" bottom="0pt" reference-orientation="90"><fo:block>ab</fo:block></fo:block-container><fo:block>1</fo:block><fo:block>2</fo:block><fo:block>3</fo:block></fo:block-container>"#
    );
    let (_, found) = events(&flow((100, 200), &content));
    assert_eq!(found, [event("fo.unsupported-property-value", "bottom")]);
}

/// The nearest reference-area counts: a container, the cell of a table, or the region. A
/// part of a list is none.
#[test]
fn positions_count_from_the_nearest_reference_area() {
    let placed = |id: &str| {
        format!(
            r#"<fo:block-container id="{id}" absolute-position="absolute" right="0pt" bottom="0pt" width="12pt"><fo:block start-indent="0pt">{id}</fo:block></fo:block-container>"#
        )
    };
    let content = format!(
        r#"<fo:block-container width="60pt"><fo:block>1</fo:block><fo:block>2</fo:block>{}</fo:block-container><fo:table table-layout="fixed" width="80pt"><fo:table-column column-width="40pt" number-columns-repeated="2"/><fo:table-body><fo:table-row height="30pt"><fo:table-cell><fo:block>3</fo:block></fo:table-cell><fo:table-cell>{}<fo:block>4</fo:block></fo:table-cell></fo:table-row></fo:table-body></fo:table><fo:list-block><fo:list-item><fo:list-item-label end-indent="60pt"><fo:block>5</fo:block></fo:list-item-label><fo:list-item-body start-indent="30pt"><fo:block>6{}</fo:block></fo:list-item-body></fo:list-item></fo:list-block>"#,
        placed("c"),
        placed("t"),
        placed("l"),
    );
    let tree = flow((100, 90), &content);
    let pages = quiet(&tree);
    assert_eq!(boxes(&tree, &pages, 0, "c"), [[58.0, 22.0, 12.0, 12.0]]);
    // The second cell is from 40pt to 80pt, and 24pt to 54pt from the top.
    assert_eq!(boxes(&tree, &pages, 0, "t"), [[78.0, 52.0, 12.0, 12.0]]);
    assert_eq!(boxes(&tree, &pages, 0, "l"), [[98.0, 88.0, 12.0, 12.0]]);
}

/// A container that holds only another one with a position has an area without height
/// where it stands.
#[test]
fn a_container_with_nothing_but_a_placed_one() {
    let tree = flow(
        (100, 60),
        r#"<fo:block>a</fo:block><fo:block-container margin-left="10pt"><fo:block-container id="c" absolute-position="absolute" left="5pt" top="3pt" width="24pt"><fo:block start-indent="0pt">x</fo:block></fo:block-container></fo:block-container><fo:block>b</fo:block>"#,
    );
    let pages = quiet(&tree);
    assert_eq!(boxes(&tree, &pages, 0, "c"), [[25.0, 25.0, 24.0, 12.0]]);
    assert_eq!(
        starts(&pages, 0),
        [
            at("a", 10.0, 10.0),
            at("x", 25.0, 25.0),
            at("b", 10.0, 22.0)
        ]
    );
}

/// The page is 140pt by 80pt. A fixed container counts from its edges, also in a turned
/// container and on the area of a region.
#[test]
fn fixed_containers_are_placed_on_the_page() {
    let fixed = r#"<fo:block-container id="f" absolute-position="fixed" right="8pt" bottom="6pt" width="24pt"><fo:block id="t">x</fo:block></fo:block-container>"#;
    let turned = format!(
        r#"<fo:block-container width="30pt" height="40pt" reference-orientation="90"><fo:block>a</fo:block>{fixed}</fo:block-container>"#
    );
    for content in [fixed.to_owned() + "<fo:block>a</fo:block>", turned] {
        let tree = flow((120, 60), &content);
        let pages = quiet(&tree);
        assert_eq!(boxes(&tree, &pages, 0, "f"), [[108.0, 62.0, 24.0, 12.0]]);
        assert_eq!(pages.id("t"), (1, 108.0, 62.0));
    }
}

/// Static content with containers is on every page, and those with a position count from
/// the edges of the region.
#[test]
fn containers_in_static_content() {
    let place = |attributes: &str, text: &str| {
        format!(
            r#"<fo:block-container absolute-position="{attributes}" width="60pt"><fo:block>{text}</fo:block></fo:block-container>"#
        )
    };
    let statics = before(&format!(
        "{}{}<fo:block>p<fo:page-number/></fo:block>",
        place(r#"absolute" left="30pt" top="40pt"#, "address"),
        place(r#"fixed" left="5pt" top="1pt"#, "mark"),
    ));
    let content = r#"<fo:block>a</fo:block><fo:block break-before="page">b</fo:block>"#;
    let tree = document((120, 96), REGIONS, &sequence("", &statics, content));
    let pages = quiet(&tree);
    for (page, (number, text)) in [("p1", "a"), ("p2", "b")].into_iter().enumerate() {
        assert_eq!(
            starts(&pages, page),
            [
                at(number, 10.0, 10.0),
                at("address", 40.0, 50.0),
                at("mark", 5.0, 1.0),
                at(text, 10.0, 34.0),
            ]
        );
    }
}

/// Of a container that goes on over a page, each part is an area of its own: what is in
/// the second part counts from the edges of that.
#[test]
fn a_position_in_a_broken_container() {
    let tree = flow(
        (120, 36),
        r#"<fo:block-container id="o"><fo:block>1</fo:block><fo:block>2</fo:block><fo:block>3</fo:block><fo:block>4</fo:block><fo:block-container id="c" absolute-position="absolute" bottom="2pt" left="20pt" width="12pt"><fo:block>x</fo:block></fo:block-container><fo:block>5</fo:block></fo:block-container>"#,
    );
    let pages = quiet(&tree);
    assert_eq!(pages.pages.len(), 2);
    assert_eq!(boxes(&tree, &pages, 1, "o"), [[10.0, 10.0, 120.0, 24.0]]);
    // 24pt less 2pt and its own 12pt
    assert_eq!(boxes(&tree, &pages, 1, "c"), [[30.0, 20.0, 12.0, 12.0]]);
}

/// From right to left: the margin at the left is at the end, lines begin at the right edge
/// of the container, which is 60pt wide from 20pt on.
#[test]
fn the_writing_mode_of_a_container() {
    let tree = flow(
        (120, 60),
        r#"<fo:block-container id="c" writing-mode="rl-tb" width="60pt" margin-left="10pt"><fo:block id="b" start-indent="6pt" end-indent="0pt">x</fo:block></fo:block-container><fo:block>z</fo:block>"#,
    );
    let pages = quiet(&tree);
    assert_eq!(boxes(&tree, &pages, 0, "c"), [[20.0, 10.0, 60.0, 12.0]]);
    assert_eq!(boxes(&tree, &pages, 0, "b"), [[20.0, 10.0, 54.0, 12.0]]);
    assert_eq!(
        starts(&pages, 0),
        [at("x", 68.0, 10.0), at("z", 10.0, 22.0)]
    );
}

/// What containers cannot do yet
#[test]
fn what_containers_cannot_do_is_reported() {
    let id = "fo.unsupported-property-value";
    for (given, expected) in [
        (r#"writing-mode="tb-rl""#, event(id, "writing-mode")),
        (r#"overflow="repeat""#, event(id, "overflow")),
        (
            r#"width="130pt""#,
            event("layout.content-overflow", "block-container"),
        ),
        (
            r#"reference-orientation="90" height="60pt""#,
            event("fo.invalid-property-value", "inline-progression-dimension"),
        ),
    ] {
        let content =
            format!(r#"<fo:block-container {given}><fo:block>x</fo:block></fo:block-container>"#);
        let (pages, found) = events(&flow((120, 60), &content));
        assert_eq!(found, [expected], "{given}");
        assert_eq!(pages.texts(0), ["x"]);
    }
}

/// Odd pages are 60pt wide and 24pt high, even ones 120pt wide. What comes after the break is
/// laid out again: the container and the window in it are half as wide as the page, and
/// the one with a position ends at the right edge.
#[test]
fn containers_on_pages_of_other_widths() {
    let placed = r#"<fo:block-container id="p" absolute-position="absolute" left="30pt" right="0pt" top="36pt"><fo:block>abcd ef</fo:block></fo:block-container>"#;
    let tree = super::references::alternating(
        [(60, 24), (120, 60)],
        "<fo:region-body/>",
        &sequence(
            "",
            "",
            &format!(
                r#"<fo:block>1</fo:block><fo:block>2</fo:block><fo:block-container id="o" width="50%"><fo:block-container id="w" height="24pt"><fo:block>abcde fgh</fo:block></fo:block-container>{placed}</fo:block-container>{placed}<fo:block>z</fo:block>"#
            )
            .replacen("id=\"p\"", "id=\"q\"", 1),
        ),
    );
    let pages = quiet(&tree);
    assert_eq!(pages.pages.len(), 2);
    assert_eq!(pages.texts(0), ["1", "2"]);
    assert_eq!(boxes(&tree, &pages, 1, "o"), [[10.0, 10.0, 60.0, 24.0]]);
    assert_eq!(boxes(&tree, &pages, 1, "w"), [[10.0, 10.0, 60.0, 24.0]]);
    // 60pt less 30pt, and "abcd ef" needs 42pt.
    assert_eq!(boxes(&tree, &pages, 1, "q"), [[40.0, 46.0, 30.0, 24.0]]);
    assert_eq!(boxes(&tree, &pages, 1, "p"), [[40.0, 46.0, 90.0, 12.0]]);
}

/// A container in a cell is as wide as its column; one that is turned gives a column with
/// automatic width what it needs.
#[test]
fn containers_in_cells() {
    let tree = flow(
        (120, 96),
        r#"<fo:table table-layout="fixed" width="100pt"><fo:table-column column-width="40pt"/><fo:table-column column-width="60pt"/><fo:table-body><fo:table-row><fo:table-cell><fo:block-container id="t" width="12pt" height="36pt" reference-orientation="90"><fo:block>abc</fo:block></fo:block-container></fo:table-cell><fo:table-cell padding="2pt"><fo:block-container id="c" margin-left="6pt"><fo:block start-indent="0pt">x</fo:block></fo:block-container></fo:table-cell></fo:table-row></fo:table-body></fo:table>"#,
    );
    let pages = quiet(&tree);
    assert_eq!(boxes(&tree, &pages, 0, "t"), [[10.0, 10.0, 12.0, 36.0]]);
    assert_eq!(boxes(&tree, &pages, 0, "c"), [[58.0, 12.0, 50.0, 12.0]]);
    let tree = flow(
        (120, 96),
        r#"<fo:table><fo:table-body><fo:table-row><fo:table-cell id="a"><fo:block-container width="12pt" height="36pt" reference-orientation="90"><fo:block>abc</fo:block></fo:block-container></fo:table-cell><fo:table-cell id="b"><fo:block-container start-indent="8pt"><fo:block start-indent="0pt">abcd ef</fo:block></fo:block-container></fo:table-cell></fo:table-row></fo:table-body></fo:table>"#,
    );
    let pages = quiet(&tree);
    // The second one needs 8pt and 7 characters.
    assert_eq!(boxes(&tree, &pages, 0, "a"), [[10.0, 10.0, 12.0, 36.0]]);
    assert_eq!(boxes(&tree, &pages, 0, "b"), [[22.0, 10.0, 50.0, 36.0]]);
}

/// Links, citations and markers in a window and in one with a position work like others.
#[test]
fn references_in_windows() {
    let statics = before(
        r#"<fo:block><fo:retrieve-marker retrieve-class-name="m" retrieve-position="last-starting-within-page"/></fo:block>"#,
    );
    let content = r#"<fo:block-container height="24pt"><fo:block><fo:marker marker-class-name="m">one</fo:marker><fo:page-number-citation ref-id="z"/></fo:block></fo:block-container><fo:block-container absolute-position="absolute" top="40pt"><fo:block><fo:marker marker-class-name="m">two</fo:marker><fo:basic-link internal-destination="z">go</fo:basic-link></fo:block></fo:block-container><fo:block id="z" break-before="page">z</fo:block>"#;
    let tree = document((120, 120), REGIONS, &sequence("", &statics, content));
    let pages = quiet(&tree);
    assert_eq!(
        starts(&pages, 0),
        [
            at("two", 10.0, 10.0),
            at("2", 10.0, 34.0),
            at("go", 10.0, 74.0)
        ]
    );
    let link = pages.pages[0].nodes.iter();
    let link = link.filter(|node| matches!(node.kind, PageNodeKind::Link(_)));
    let link: Vec<_> = link.map(|node| node.rect[0]).collect();
    assert_eq!(link, [10_000]);
}

/// Those that have content of their own, as deep as the parser allows. An optimised module for
/// a browser has a stack of 1 MiB.
#[test]
fn deep_windows_fit_into_the_stack() {
    let size = if cfg!(debug_assertions) {
        4 << 20
    } else {
        1 << 20
    };
    for (begin, end, depth) in [
        (
            r#"<fo:block-container height="20pt">"#,
            "</fo:block-container>",
            190,
        ),
        (
            r#"<fo:block-container width="20pt" reference-orientation="90">"#,
            "</fo:block-container>",
            190,
        ),
        (
            r#"<fo:block-container absolute-position="absolute">"#,
            "</fo:block-container>",
            190,
        ),
        (
            "<fo:block><fo:inline-container>",
            "</fo:inline-container></fo:block>",
            95,
        ),
    ] {
        let content = format!(
            "{}<fo:block>x</fo:block>{}",
            begin.repeat(depth),
            end.repeat(depth)
        );
        let tree = flow((120, 600), &content);
        let thread = std::thread::Builder::new().stack_size(size);
        std::thread::scope(|scope| {
            let handle = thread.spawn_scoped(scope, || {
                // An inline-container stands in a line of its own.
                let texts = quiet(&tree).texts(0);
                assert_eq!(texts.last().map(|text| &**text), Some("x"));
            });
            handle
                .expect("test: a thread")
                .join()
                .expect("test: laid out");
        });
    }
}

/// As deep as the parser allows
#[test]
fn deep_containers_need_no_stack() {
    let depth = 190;
    let content = format!(
        "{}<fo:block>x</fo:block>{}",
        "<fo:block-container>".repeat(depth),
        "</fo:block-container>".repeat(depth)
    );
    let tree = flow((120, 24), &content);
    let thread = std::thread::Builder::new().stack_size(1 << 18);
    std::thread::scope(|scope| {
        let handle = thread.spawn_scoped(scope, || assert_eq!(quiet(&tree).texts(0), ["x"]));
        handle
            .expect("test: a thread")
            .join()
            .expect("test: laid out");
    });
}

/// An id in a turned line points to the upper left corner of its characters as they are seen.
/// The container has its corners at 10 and 50 from the left and at 10 and 70 from the top. The
/// object begins 12pt after the begin of the first line, or of the second one, and is 18pt long.
#[test]
fn ids_of_inlines_in_turned_containers() {
    for (turn, [first, second]) in [
        // Upwards, the lines from the left to the right
        ("90", [(10.0, 40.0), (22.0, 40.0)]),
        // To the left, the lines upwards: 50 - 12 - 18 and 70 - 12
        ("180", [(20.0, 58.0), (20.0, 46.0)]),
        // Downwards, the lines from the right to the left
        ("270", [(38.0, 22.0), (26.0, 22.0)]),
    ] {
        for object in [
            r#"<fo:inline id="ID">cde</fo:inline>"#,
            r#"<fo:leader id="ID" leader-length="18pt" leader-pattern="rule"/>"#,
            r#"<fo:basic-link id="ID" internal-destination="a">cde</fo:basic-link>"#,
        ] {
            let line = |id: &str| format!("<fo:block>ab{}</fo:block>", object.replace("ID", id));
            let content = format!(
                r#"<fo:block-container width="40pt" height="60pt" reference-orientation="{turn}">{}{}</fo:block-container>"#,
                line("a"),
                line("b")
            );
            let pages = quiet(&flow((120, 96), &content));
            let point = |id: &str| {
                let (_, x, y) = pages.id(id);
                (x, y)
            };
            assert_eq!(
                [point("a"), point("b")],
                [first, second],
                "{turn}: {object}"
            );
        }
    }
}

/// The corner is that of the whole object, not of its first line. The container has its corners
/// at 10 and 70 from the left and at 10 and 106 from the top. Every object has three lines and
/// begins one line, 12pt, after the begin of the content, which is as wide as the container. An
/// `fo:wrapper` has no area of its own: its id stays at its first line.
#[test]
fn ids_of_objects_with_several_lines_in_turned_containers() {
    let three = "<fo:block>a</fo:block><fo:block>b</fo:block><fo:block>c</fo:block>";
    let table = |of: [&str; 4]| {
        let [table, body, row, cell] = of;
        format!(
            r#"<fo:table table-layout="fixed" width="100%" {table}><fo:table-body {body}><fo:table-row {row}><fo:table-cell {cell}>{three}</fo:table-cell></fo:table-row></fo:table-body></fo:table>"#
        )
    };
    let list = |of: [&str; 3]| {
        let [list, item, part] = of;
        format!(
            r#"<fo:list-block {list}><fo:list-item {item}><fo:list-item-label><fo:block/></fo:list-item-label><fo:list-item-body {part}>{three}</fo:list-item-body></fo:list-item></fo:list-block>"#
        )
    };
    let id = r#"id="i""#;
    let objects = [
        ("block", format!("<fo:block {id}>{three}</fo:block>")),
        (
            "lines",
            format!(
                r#"<fo:block linefeed-treatment="preserve" {id}>{}</fo:block>"#,
                "a\nb\nc"
            ),
        ),
        (
            "container",
            format!("<fo:block-container {id}>{three}</fo:block-container>"),
        ),
        ("table", table([id, "", "", ""])),
        ("body", table(["", id, "", ""])),
        ("row", table(["", "", id, ""])),
        ("cell", table(["", "", "", id])),
        ("list", list([id, "", ""])),
        ("item", list(["", id, ""])),
        ("part", list(["", "", id])),
    ];
    for (turn, corner) in [
        ("0", (10.0, 22.0)),
        ("90", (22.0, 10.0)),
        // 106 - 12 - 36
        ("180", (10.0, 58.0)),
        // 70 - 12 - 36
        ("270", (22.0, 10.0)),
    ] {
        for (name, object) in &objects {
            let content = format!(
                r#"<fo:block-container width="60pt" height="96pt" reference-orientation="{turn}"><fo:block>x</fo:block>{object}</fo:block-container>"#
            );
            let (_, x, y) = quiet(&flow((120, 120), &content)).id("i");
            assert_eq!((x, y), corner, "{turn}: {name}");
        }
    }
}
