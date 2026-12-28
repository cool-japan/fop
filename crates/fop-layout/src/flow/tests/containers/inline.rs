//! `fo:inline-container`
//!
//! Courier 10pt reaches 6.29pt above the baseline and 1.57pt below it, so that a line of
//! 12pt has 2.07pt above and below its text. With the usual line stacking these are added
//! to what the highest object needs.

use super::{at, boxes, starts, windows};
use crate::area::page::PageNodeKind;
use crate::flow::tests::references::{event, events, flow, quiet, Pages};
use fop_core::FoTree;

const LEADING: f64 = 2.07;

/// The line, as rounded as the numbers of [`starts`]
fn near(found: &[(String, f64, f64)], expected: &[(String, f64, f64)]) {
    let texts = |lines: &[(String, f64, f64)]| -> Vec<String> {
        lines.iter().map(|line| line.0.clone()).collect()
    };
    // A line with nothing but a container has no text.
    let found: Vec<_> = found
        .iter()
        .filter(|line| !line.0.is_empty())
        .cloned()
        .collect();
    let found = &found[..];
    assert_eq!(texts(found), texts(expected));
    for (found, expected) in found.iter().zip(expected) {
        let is_near = (found.1 - expected.1).abs() < 0.002 && (found.2 - expected.2).abs() < 0.002;
        assert!(is_near, "{found:?} {expected:?}");
    }
}

fn inline_box(tree: &FoTree, pages: &Pages, id: &str) -> [f64; 4] {
    let object = tree.id_registry().lookup_id(id).expect("test: an id");
    let mut nodes = pages.pages[0].nodes.iter();
    let node = nodes
        .find(|node| node.node == Some(object) && matches!(node.kind, PageNodeKind::InlineBox(_)));
    let rect = node.expect("test: a box").rect;
    rect.map(|at| f64::from(at) / 1000.0)
}

/// The first line of the container stands on the baseline of the line around it. That one
/// has 24pt for the container and the leading of its own text.
#[test]
fn its_first_line_is_on_the_baseline() {
    let tree = flow(
        (120, 96),
        r#"<fo:block>ab<fo:inline-container id="c" width="24pt"><fo:block id="b">xy zw</fo:block></fo:inline-container>c</fo:block><fo:block>z</fo:block>"#,
    );
    let pages = quiet(&tree);
    near(
        &starts(&pages, 0),
        &[
            at("abc", 10.0, 10.0),
            at("xy", 22.0, 10.0 + LEADING),
            at("zw", 22.0, 22.0 + LEADING),
            at("z", 10.0, 10.0 + 24.0 + 2.0 * LEADING),
        ],
    );
    let ends: Vec<_> = pages.lines(0).into_iter().map(|line| line.2).collect();
    assert_eq!(ends[0], 10.0 + 12.0 + 24.0 + 6.0);
    assert_eq!(boxes(&tree, &pages, 0, "b"), [[22.0, 12.07, 24.0, 24.0]]);
    assert_eq!(pages.id("c").1, 22.0);
}

/// "x yz" is 24pt wide. Border and padding of 2pt are around that, and a space before it.
#[test]
fn it_is_as_wide_as_its_content() {
    let tree = flow(
        (120, 96),
        r#"<fo:block>ab<fo:inline-container id="c" border="1pt solid black" padding="1pt" space-start="3pt"><fo:block>x yz</fo:block></fo:inline-container>c</fo:block>"#,
    );
    let pages = quiet(&tree);
    let found = pages.lines(0);
    assert_eq!(
        (found[0].1, found[0].2),
        (10.0, 10.0 + 12.0 + 3.0 + 28.0 + 6.0)
    );
    near(&starts(&pages, 0)[1..], &[at("x yz", 27.0, 14.07)]);
    assert_eq!(inline_box(&tree, &pages, "c"), [25.0, 12.07, 28.0, 16.0]);
    // More than the block is wide: it gets the width of that, and its own line.
    let tree = flow(
        (60, 96),
        r#"<fo:block>ab <fo:inline-container><fo:block>one two three</fo:block></fo:inline-container></fo:block>"#,
    );
    let pages = quiet(&tree);
    near(
        &starts(&pages, 0),
        &[
            at("ab", 10.0, 10.0),
            at("one two", 10.0, 22.0 + LEADING),
            at("three", 10.0, 34.0 + LEADING),
        ],
    );
}

/// The middle of a turned one is on the baseline. 18pt are above and below that.
#[test]
fn a_turned_one_is_centred() {
    let tree = flow(
        (120, 96),
        r#"<fo:block>ab<fo:inline-container width="12pt" height="36pt" reference-orientation="90"><fo:block>xy</fo:block></fo:inline-container></fo:block><fo:block>z</fo:block><fo:block>q<fo:inline-container reference-orientation="270"><fo:block>abc</fo:block></fo:inline-container></fo:block>"#,
    );
    let pages = quiet(&tree);
    let found = windows(&pages, 0);
    assert_eq!(found[0].0, [22.0, 12.07, 12.0, 36.0]);
    // From the bottom to the top
    assert_eq!(found[0].1, Some([0.0, -1.0, 1.0, 0.0, 22_000.0, 48_070.0]));
    let z = 10.0 + 36.0 + 2.0 * LEADING;
    let lines = starts(&pages, 0);
    let place = lines.iter().find(|line| line.0 == "z").expect("test: z");
    assert!((place.2 - z).abs() < 0.002, "{place:?}");
    // Without sizes it is as large as its one line of three letters.
    let expected = [16.0, z + 12.0 + LEADING, 12.0, 18.0];
    for (found, expected) in found[1].0.iter().zip(expected) {
        assert!((found - expected).abs() < 0.002, "{found} {expected}");
    }
}

/// One without lines stands on the baseline: 20pt are above it, 1.57pt of the text below.
#[test]
fn without_a_line_its_after_edge_is_on_the_baseline() {
    let tree = flow(
        (120, 96),
        r#"<fo:block>a<fo:inline-container id="c" width="12pt" height="20pt" background-color="red"><fo:block/></fo:inline-container></fo:block><fo:block>z</fo:block>"#,
    );
    let pages = quiet(&tree);
    assert_eq!(inline_box(&tree, &pages, "c"), [16.0, 12.07, 12.0, 20.0]);
    let z = 10.0 + 20.0 + 1.57 + 2.0 * LEADING;
    near(&starts(&pages, 0)[1..], &[at("z", 10.0, z)]);
}

/// The middle of the container (12pt from its edges) is at half the height of the letter x,
/// 0.426 of the size.
#[test]
fn alignment_moves_it() {
    let tree = flow(
        (120, 96),
        r#"<fo:block>a<fo:inline-container id="c" width="12pt" height="24pt" alignment-baseline="middle" background-color="red"><fo:block>x</fo:block></fo:inline-container></fo:block>"#,
    );
    let pages = quiet(&tree);
    let [_, top, _, height] = inline_box(&tree, &pages, "c");
    assert_eq!((top, height), (12.07, 24.0));
    let line = &pages.lines(0)[0];
    assert_eq!(line.3, 10.0);
    let mut nodes = pages.pages[0].nodes.iter();
    let baseline = nodes.find_map(|node| match node.kind {
        PageNodeKind::Line { baseline } => Some(f64::from(baseline) / 1000.0),
        _ => None,
    });
    let expected = 12.07 + 12.0 + 4.26 / 2.0;
    assert!((baseline.expect("test: a line") - expected).abs() < 0.002);
}

/// Numbers in a container and beside one that are known only later
#[test]
fn citations_beside_and_inside() {
    let tree = flow(
        (120, 48),
        r#"<fo:block><fo:page-number-citation ref-id="z"/><fo:inline-container width="24pt"><fo:block><fo:page-number-citation ref-id="z"/><fo:basic-link internal-destination="z" id="l">x</fo:basic-link></fo:block></fo:inline-container></fo:block><fo:block id="z" break-before="page">z</fo:block>"#,
    );
    let pages = quiet(&tree);
    let mut texts = pages.texts(0);
    texts.sort();
    assert_eq!(texts, ["2", "2x"]);
    assert_eq!(pages.id("l").0, 1);
}

#[test]
fn what_is_too_large_is_reported() {
    let tree = flow(
        (120, 96),
        r#"<fo:block>a<fo:inline-container width="24pt" height="12pt" overflow="hidden"><fo:block>x</fo:block><fo:block>y</fo:block></fo:inline-container></fo:block>"#,
    );
    let (pages, found) = events(&tree);
    assert_eq!(
        found,
        [event("layout.content-overflow", "inline-container")]
    );
    assert_eq!(
        windows(&pages, 0),
        [([16.0, 12.07, 24.0, 12.0], None, true)]
    );
    let tree = flow(
        (120, 96),
        r#"<fo:block>a<fo:leader leader-pattern="use-content" leader-length="24pt">b<fo:inline-container><fo:block>x</fo:block></fo:inline-container></fo:leader></fo:block>"#,
    );
    let (pages, found) = events(&tree);
    assert_eq!(found, [event("fo.unsupported-element", "inline-container")]);
    assert_eq!(pages.texts(0), ["abbbb"]);
}

/// Every level is laid out for the width of the one around it, and then once more for its
/// own width.
#[test]
fn nested_ones() {
    let depth = 60;
    let content = format!(
        "{}x{}",
        "<fo:block><fo:inline-container>".repeat(depth) + "<fo:block>",
        "</fo:block>".to_owned() + &"</fo:inline-container></fo:block>".repeat(depth)
    );
    let tree = flow((120, 600), &content);
    let pages = quiet(&tree);
    assert_eq!(pages.texts(0).concat(), "x");
}
