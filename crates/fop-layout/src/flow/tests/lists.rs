//! Lists: labels and bodies side by side, on one page and on several
//!
//! Every character is 6pt wide and every line 12pt high. By default a body begins 24pt
//! after its label, and a label ends 6pt before its body (7.30.11, 7.30.12).

use super::blocks::{areas, Area};
use super::breaks::{document as pages_of, ids, words, FIRST, LAST, SIDES};
use super::support::Rng;
use super::text::{document, lines, Found, Job, EDGE};
use crate::area::{LinkTarget, PageArea, PageNodeKind};
use crate::flow::inline::collect::WORK;
use fop_core::{FoTree, NodeId};
use std::collections::BTreeMap;
use std::fmt::Write as _;

/// A list item with the usual indents
pub(super) fn item(attributes: &str, label: &str, body: &str) -> String {
    format!(
        r#"<fo:list-item {attributes}><fo:list-item-label end-indent="label-end()">{label}</fo:list-item-label><fo:list-item-body start-indent="body-start()">{body}</fo:list-item-body></fo:list-item>"#
    )
}

pub(super) fn block(attributes: &str, text: &str) -> String {
    format!("<fo:block {attributes}>{text}</fo:block>")
}

pub(super) fn list(attributes: &str, items: &[String]) -> String {
    format!(
        "<fo:list-block {attributes}>{}</fo:list-block>",
        items.concat()
    )
}

/// The text of the lines with their left end and top in points
pub(super) fn places(page: &PageArea) -> Vec<(String, i32, i32)> {
    let found = lines(page).into_iter();
    let found = found.map(|l| (l.text.trim_end().to_string(), l.left / 1_000, l.top / 1_000));
    found.collect()
}

pub(super) fn place(text: &str, left: i32, top: i32) -> (String, i32, i32) {
    (text.into(), left, top)
}

fn first(content: &str) -> Vec<(String, i32, i32)> {
    let job = Job::new();
    let pages = job.pages(&document((200, 400), content));
    assert_eq!(ids(&job), [""; 0], "{content}");
    places(&pages[0])
}

/// Pages of one size
pub(super) const SAME: &str = r#"<fo:repeatable-page-master-reference master-reference="a"/>"#;

pub(super) fn on_pages(job: &Job, (width, height): (u32, u32), content: &str) -> Vec<PageArea> {
    job.pages(&pages_of(&[("a", width, height)], SAME, content))
}

/// How many lines begin at the left edge, and how many further in, on every page
fn shares(pages: &[PageArea]) -> Vec<[usize; 2]> {
    let of = |page| {
        let found = lines(page);
        let labels = found.iter().filter(|line| line.left < 24_000).count();
        [labels, found.len() - labels]
    };
    pages.iter().map(of).collect()
}

/// 6.8.3: the first lines of label and body are at the same height, and the item is as
/// high as the higher one of them.
#[test]
fn labels_and_bodies_stand_side_by_side() {
    let items = [
        item("", &block("", "1."), &block("", "one")),
        // Two lines of the label, whose words need 30pt together
        item("", &block("", "ab cd"), &block("", "two")),
        item(
            "",
            &block("", "3."),
            &[block("", "a"), block("", "b")].concat(),
        ),
        item("", &block("", "4."), &block("", "end")),
    ];
    let expected = [
        place("1.", 0, 0),
        place("one", 24, 0),
        place("ab", 0, 12),
        place("cd", 0, 24),
        place("two", 24, 12),
        place("3.", 0, 36),
        place("a", 24, 36),
        place("b", 24, 48),
        place("4.", 0, 60),
        place("end", 24, 60),
        place("after", 0, 72),
    ];
    let content = list("", &items) + &block("", "after");
    assert_eq!(first(&content), expected);
}

/// 7.30.11, 7.30.12: `label-end()` and `body-start()` count from the indents of the list.
#[test]
fn distances_of_labels_and_bodies() {
    let content = |attributes: &str| {
        let label = block(r#"text-align="end""#, "1.");
        list(attributes, &[item("", &label, &block("", "x"))])
    };
    // The label ends at 60 - 12.
    let wide = r#"provisional-distance-between-starts="60pt" provisional-label-separation="12pt""#;
    assert_eq!(
        first(&content(wide)),
        [place("1.", 48 - 12, 0), place("x", 60, 0)]
    );
    let indented = format!(r#"{wide} start-indent="10pt""#);
    assert_eq!(
        first(&content(&indented)),
        [place("1.", 58 - 12, 0), place("x", 70, 0)]
    );
    // Percentages of the 200pt
    let percent = r#"provisional-distance-between-starts="20%" provisional-label-separation="5%""#;
    assert_eq!(
        first(&content(percent)),
        [place("1.", 30 - 12, 0), place("x", 40, 0)]
    );
}

/// A number may reach into `provisional-label-separation`, which is there for nothing else, but
/// not to the body: a word that needs more is broken, as in any other narrow place.
#[test]
fn a_number_reaches_into_the_separation() {
    // The label is 24 - 8 = 16 wide and the body begins at 24, which is where 4 letters end.
    let widths = r#"provisional-distance-between-starts="24pt" provisional-label-separation="8pt""#;
    let made = |label: &str| {
        let job = Job::new();
        let list = list(widths, &[item("", label, &block("", "x"))]);
        let pages = job.pages(&document((200, 400), &list));
        let ids: Vec<String> = ids(&job).iter().map(ToString::to_string).collect();
        (places(&pages[0]), ids)
    };
    let over = vec!["layout.content-overflow".to_string()];
    let broken = vec!["layout.word-broken".to_string()];
    let body = || place("x", 24, 0);
    let (found, events) = made(&block("", "10."));
    assert_eq!(
        (found, events),
        (vec![place("10.", 0, 0), body()], over.clone())
    );
    let (found, events) = made(&block("", "100."));
    assert_eq!(
        (found, events),
        (vec![place("100.", 0, 0), body()], over.clone())
    );
    // Percentages of the 200pt of the page are the same lengths.
    let shares = r#"provisional-distance-between-starts="12%" provisional-label-separation="4%""#;
    let job = Job::new();
    let list_of_shares = list(shares, &[item("", &block("", "100."), &block("", "x"))]);
    let pages = job.pages(&document((200, 400), &list_of_shares));
    assert_eq!(places(&pages[0]), [place("100.", 0, 0), body()]);
    // The words of a label are in lines as before.
    let (found, events) = made(&block("", "a 10."));
    let expected = vec![place("a", 0, 0), place("10.", 0, 12), body()];
    assert_eq!((found, events), (expected, over));
    let (found, events) = made(&block("", "1000."));
    let expected = vec![
        place("10", 0, 0),
        place("00", 0, 12),
        place(".", 0, 24),
        body(),
    ];
    assert_eq!((found, events), (expected, broken.clone()));
    // A container has edges of its own, and what is in the body has no gap beside it.
    let container = format!(
        "<fo:block-container>{}</fo:block-container>",
        block("", "10.")
    );
    assert_eq!(made(&container).1, broken);
    let job = Job::new();
    let narrow = list(widths, &[item("", &block("", "1"), &block("", "abc"))]);
    let pages = job.pages(&document((40, 400), &narrow));
    let expected = [place("1", 0, 0), place("ab", 24, 0), place("c", 24, 12)];
    assert_eq!(places(&pages[0]), expected);
}

/// The owner's decision about 7.15.7: percentages in a label or body are shares of the room
/// between its indents, not of the list item. The page is 200pt wide; the label has 0 to 40,
/// the body 60 to 190.
#[test]
fn percentages_in_a_part_refer_to_its_room() {
    // What is in a box of its own inherits the indents (5.3.2), but counts them from there.
    let aligned = |text: &str| {
        let attributes = r#"text-align="end" start-indent="0pt" end-indent="0pt""#;
        block(attributes, text)
    };
    let table = |attributes: &str, text: &str| {
        format!(
            r#"<fo:table table-layout="fixed" {attributes}><fo:table-body><fo:table-row><fo:table-cell>{}</fo:table-cell></fo:table-row></fo:table-body></fo:table>"#,
            aligned(text)
        )
    };
    let container = |attributes: &str, text: &str| {
        let content = aligned(text);
        format!("<fo:block-container {attributes}>{content}</fo:block-container>")
    };
    let distances = r#"provisional-distance-between-starts="60pt" provisional-label-separation="20pt" end-indent="10pt""#;
    let of = |label: String, body: String| list(distances, &[item("", &label, &body)]);
    let label = |content: String| of(content, block("", "x"));
    let body = |content: String| of(block("", "x"), content);
    // Every text is one letter, 6pt wide, at the end of its box.
    let end = |content: &str| {
        let found = first(content).into_iter();
        let mut found = found.filter(|(text, ..)| text == "e");
        found.next().map(|(_, left, _)| left + 6)
    };
    let (whole, half) = (r#"width="100%""#, r#"width="50%""#);
    for make in [&table as &dyn Fn(&str, &str) -> String, &container] {
        assert_eq!(end(&body(make(whole, "e"))), Some(190));
        assert_eq!(end(&body(make(half, "e"))), Some(60 + 65));
        assert_eq!(end(&label(make(whole, "e"))), Some(40));
        assert_eq!(end(&label(make(half, "e"))), Some(20));
        // In a block it has always been so.
        assert_eq!(end(&body(block("", &make(half, "e")))), Some(60 + 65));
        // An own indent moves the box, but does not change its width: it can stick out, as
        // outside of a list.
        let moved = r#"width="50%" start-indent="30pt""#;
        assert_eq!(end(&body(make(moved, "e"))), Some(30 + 65));
        // A list in the body has 130 again, and its own body 70 of them.
        assert_eq!(end(&body(body(make(whole, "e")))), Some(190));
        assert_eq!(end(&body(body(make(half, "e")))), Some(120 + 35));
        // Outside of lists nothing is different.
        assert_eq!(end(&make(half, "e")), Some(100));
        assert_eq!(
            end(&block(r#"start-indent="60pt""#, &make(half, "e"))),
            Some(60 + 70)
        );
    }
    // Spaces are shares of the same: 10% of 130 after a line of 12
    let spaced = [block("", "a"), block(r#"space-before="10%""#, "b")].concat();
    let found = first(&body(spaced));
    assert_eq!(found[1..], [place("a", 60, 0), place("b", 60, 25)]);
    // Leaders and pictures are always in a block.
    let rule = r#"<fo:leader leader-length="50%" leader-pattern="space"/>e"#;
    assert_eq!(end(&body(block("", rule))), Some(60 + 65 + 6));
}

/// Borders, padding and spaces of the list and its items; the parts have no areas.
#[test]
fn lists_and_items_have_areas() {
    let tree = document(
        (200, 400),
        &format!(
            "{}{}{}",
            block("", "before"),
            list(
                r#"id="l" border="1pt solid black" padding="2pt" space-before="10pt" space-after="7pt""#,
                &[
                    item(
                        r#"id="a" space-after="4pt" background-color="red""#,
                        &block(r#"id="al""#, "1."),
                        &block(r#"id="ab""#, "x")
                    ),
                    item(
                        r#"id="b" space-before="6pt" border="1pt solid black""#,
                        &block(r#"id="bl""#, "2."),
                        &block(r#"id="bb""#, "y")
                    ),
                ]
            ),
            block(r#"id="z" space-before="3pt""#, "z")
        ),
    );
    let pages = Job::new().pages(&tree);
    let closed = |id: &str, edges: [i32; 4]| -> (String, Area) {
        (id.into(), (edges.map(|e| e * 1_000), [false; 4]))
    };
    assert_eq!(
        areas(&tree, &pages[0]),
        [
            closed("", [0, 0, 200, 12]),
            // 12 + 10; the borders are outside of the content.
            closed("l", [-3, 22, 203, 60]),
            closed("a", [0, 25, 200, 37]),
            closed("al", [0, 25, 18, 37]),
            closed("ab", [24, 25, 200, 37]),
            // The larger one of 4 and 6 (4.3.1)
            closed("b", [-1, 43, 201, 57]),
            closed("bl", [0, 44, 18, 56]),
            closed("bb", [24, 44, 200, 56]),
            // The larger one of 7 and 3
            closed("z", [0, 67, 200, 79]),
        ]
    );
}

/// 6.8.3: "the space-before and space-after of the child areas have no effect on the
/// spacing of the list item", whatever their conditionality and precedence. 7.14.6: the
/// first areas of both parts begin where that of the item begins.
#[test]
fn spaces_at_the_ends_of_a_part() {
    let of = |body: &str| {
        first(&list(
            "",
            &[
                item("", &block("", "1."), body),
                item("", &block("", "2."), &block("", "y")),
            ],
        ))
    };
    let plain = [
        place("1.", 0, 0),
        place("x", 24, 0),
        place("2.", 0, 12),
        place("y", 24, 12),
    ];
    let spaces = r#"space-before="5pt" space-after="8pt""#;
    let retained = format!(
        r#"{spaces} space-before.conditionality="retain" space-after.conditionality="retain""#
    );
    let forced =
        format!(r#"{retained} space-before.precedence="force" space-after.precedence="force""#);
    for attributes in [spaces, &retained, &forced] {
        assert_eq!(of(&block(attributes, "x")), plain, "{attributes}");
        // Those of the first and last blocks in another block meet its own.
        let nested = block("", &block(attributes, "x"));
        assert_eq!(of(&nested), plain, "{attributes}");
    }
    // A border keeps them inside: 1 + 5 above the line and 8 + 1 below.
    let inside = block(r#"border="1pt solid black""#, &block(&retained, "x"));
    assert_eq!(
        of(&inside),
        [
            place("1.", 0, 0),
            place("x", 24, 6),
            place("2.", 0, 27),
            place("y", 24, 27)
        ]
    );
}

/// The same holds for each area of an item that is broken, but not for a flow.
#[test]
fn spaces_at_breaks_in_a_part() {
    let retained = r#"space-before="5pt" space-before.conditionality="retain""#;
    let blocks = block("", &words(0, 9)) + &block(retained, "x");
    let job = Job::new();
    for (content, left, top) in [
        (list("", &[item("", &block("", "1."), &blocks)]), 24, 0),
        (block(r#"start-indent="24pt""#, &blocks), 24, 5),
    ] {
        // Three lines are on the first page.
        let pages = on_pages(&job, (90, 47), &content);
        assert_eq!(places(&pages[1]), [place("x", left, top)]);
        assert_eq!(ids(&job), [""; 0]);
    }
}

/// 7.14.6. Courier has 6.29 above and 1.57 below the baseline for 10pt.
#[test]
fn labels_can_share_the_baseline_of_the_body() {
    let of = |align: &str, label: &str, body: &str| -> Vec<Found> {
        let content = list(align, &[item("", label, body)]) + &block("", "z");
        lines(&Job::new().pages(&document((200, 400), &content))[0])
    };
    let large = block(r#"font-size="20pt" line-height="24pt""#, "X");
    let small = block("", "1.");
    let found = of("", &small, &large);
    assert_eq!((found[0].top, found[1].top), (0, 0));
    for (label, body) in [(&small, &large), (&large, &small)] {
        let found = of(r#"relative-align="baseline""#, label, body);
        // (24 + 12.58 - 3.14) / 2
        assert_eq!((found[0].baseline, found[1].baseline), (16_720, 16_720));
        // The small one reaches down to 16.72 + 12 - 8.36, the large one to 24.
        assert_eq!(found[2].top, 24_000);
    }
    // The baseline of a nested list is that of its first label.
    let nested = list("", &[item("", &large, &small)]);
    let found = of(r#"relative-align="baseline""#, &small, &nested);
    assert_eq!((found[0].baseline, found[1].baseline), (16_720, 16_720));
    // A part without any line
    let empty = block("", "");
    let found = of(r#"relative-align="baseline""#, &empty, &large);
    assert_eq!((found[0].top, found[1].top), (0, 24_000));
}

/// Numbers, bullets and lists in lists. Their indents add up.
#[test]
fn lists_can_be_nested() {
    let inner = list(
        r#"provisional-distance-between-starts="12pt""#,
        &[
            item("", &block("", "-"), &block("", "a")),
            item("", &block("", "-"), &block("", "b")),
        ],
    );
    let body = [block("", "one"), inner, block("", "end")].concat();
    let content = list(
        "",
        &[
            item("", &block("", "1."), &body),
            item("", &block("", "2."), &block("", "two")),
        ],
    );
    assert_eq!(
        first(&content),
        [
            place("1.", 0, 0),
            place("one", 24, 0),
            place("-", 24, 12),
            place("a", 36, 12),
            place("-", 24, 24),
            place("b", 36, 24),
            place("end", 24, 36),
            place("2.", 0, 48),
            place("two", 24, 48),
        ]
    );
}

/// Pages of five lines; bodies have three words in a line of 66pt, labels one.
#[test]
fn an_item_goes_on_over_several_pages() {
    let of = |label: usize, body: usize| {
        let job = Job::new();
        let label = block("", &words(0, label));
        let body = block("", &words(100, 3 * body));
        let content = list("", &[item("", &label, &body)]) + &block("", "after");
        let pages = on_pages(&job, (90, 60), &content);
        assert_eq!(ids(&job), [""; 0]);
        shares(&pages)
    };
    // The block after the list counts as a label.
    assert_eq!(of(1, 8), [[1, 5], [1, 3]]);
    assert_eq!(of(1, 12), [[1, 5], [0, 5], [1, 2]]);
    assert_eq!(of(7, 12), [[5, 5], [2, 5], [1, 2]]);
    // The label is longer than the body.
    assert_eq!(of(12, 3), [[5, 3], [5, 0], [3, 0]]);
    // One line of the body would be alone on page 2. It takes another one with it, but
    // the label needs all five lines.
    assert_eq!(of(12, 6), [[5, 4], [5, 2], [3, 0]]);
    // The other way round
    assert_eq!(of(6, 12), [[4, 5], [2, 5], [1, 2]]);
}

/// What is on a page is where it would be on a page of its own, and the areas of the
/// list, the item and the blocks go on.
#[test]
fn areas_of_an_item_go_on() {
    let edges = r#"border="1pt solid black" padding="1pt""#;
    let label = block(r#"id="lb""#, &words(0, 4));
    let body = block(&format!(r#"id="bb" {edges}"#), &words(100, 15));
    let content = list(
        &format!(r#"id="l" {edges}"#),
        &[item(r#"id="i""#, &label, &body)],
    );
    let tree = pages_of(&[("a", 90, 60)], SAME, &content);
    let job = Job::new();
    let pages = job.pages(&tree);
    assert_eq!(pages.len(), 2);
    let (up, down) = ([true, false, false, false], [false, false, true, false]);
    let of = |page: &PageArea| -> Vec<(String, [i32; 4], [bool; 4])> {
        let found = areas(&tree, page).into_iter();
        let points = |edges: [i32; 4]| edges.map(|edge| edge / 1_000);
        found
            .map(|(id, (edges, open))| (id, points(edges), open))
            .collect()
    };
    // Four lines of the label below the 2 of the list. The body has 2 more, and three of
    // its five lines, since one alone would be a widow.
    assert_eq!(
        of(&pages[0]),
        [
            ("l".into(), [-2, 0, 92, 50], down),
            ("i".into(), [0, 2, 90, 50], down),
            ("lb".into(), [0, 2, 18, 50], [false; 4]),
            ("bb".into(), [22, 2, 92, 40], down),
        ]
    );
    // Without the edges at the top, which are discarded
    assert_eq!(
        of(&pages[1]),
        [
            ("l".into(), [-2, 0, 92, 28], up),
            ("i".into(), [0, 0, 90, 26], up),
            ("bb".into(), [22, 0, 92, 26], up),
        ]
    );
    assert_eq!(places(&pages[1])[0], place("109 110 111", 24, 0));
}

/// Pages of 90pt and 66pt by turns: three words of a body in a line, or two.
#[test]
fn both_sides_go_on_at_another_width() {
    let label = block("", &words(0, 7));
    let body = block("", &words(100, 24));
    let content = list(
        r#"id="l" background-color="red""#,
        &[item("", &label, &body)],
    ) + &block("", "after");
    for (sequence, expected) in [
        // 9, 6 and 9 words of the body. After three lines of the label, three of the other
        // four would leave a widow. The block after the list counts as a label.
        (SIDES, vec![[3, 3], [2, 3], [2, 3], [1, 0]]),
        // 9, 6, 6 and 3 words
        (FIRST, vec![[3, 3], [2, 3], [2, 3], [1, 2]]),
    ] {
        let job = Job::new();
        let tree = pages_of(&[("a", 90, 47), ("b", 66, 47)], sequence, &content);
        let pages = job.pages(&tree);
        let found = shares(&pages);
        assert_eq!(ids(&job), [""; 0], "{found:?}");
        let text = by_block(&pages);
        let texts: Vec<_> = text.values().map(String::as_str).collect();
        assert_eq!(texts, [&words(0, 7), &words(100, 24), "after"]);
        assert_eq!(found, expected, "{sequence}");
        let widths: Vec<_> = pages
            .iter()
            .filter_map(|page| Some(areas(&tree, page).first()?.1 .0[2] / 1_000))
            .collect();
        assert_eq!(widths[..2], [90, 66]);
    }
}

/// The words of every block over all pages, in the order of the document
pub(super) fn by_block(pages: &[PageArea]) -> BTreeMap<NodeId, String> {
    let mut found: BTreeMap<NodeId, String> = BTreeMap::new();
    for page in pages {
        let nodes = page.nodes.iter();
        let blocks = nodes.filter(|node| matches!(node.kind, PageNodeKind::Line { .. }));
        for (block, line) in blocks.zip(lines(page)) {
            let text = found.entry(block.node.expect("test: a block")).or_default();
            for word in line.text.split_whitespace() {
                if !text.is_empty() {
                    text.push(' ');
                }
                text.push_str(word);
            }
        }
    }
    found
}

/// Widows are counted at the width that the body has after the break.
#[test]
fn widows_in_a_body_are_counted_at_the_new_width() {
    // Lines of three words, then of six
    for (count, widows, first) in [
        // Two lines are left on the narrow page, but only one on the wide one.
        (3 * 5, 2, 2),
        (3 * 5 + 1, 2, 3),
        (3 * 5, 1, 3),
    ] {
        let job = Job::new();
        let body = block(&format!(r#"widows="{widows}""#), &words(0, count));
        let content = list("", &[item("", &block("", "1."), &body)]);
        let masters = [("a", 90, 36), ("b", 24 + 138, 100)];
        let pages = job.pages(&pages_of(&masters, FIRST, &content));
        assert_eq!(ids(&job), [""; 0]);
        assert_eq!(shares(&pages)[0], [1, first], "{count}, {widows}");
        assert_eq!(pages.len(), 2);
    }
}

/// The first page is high enough for the whole item, but the others are not.
#[test]
fn items_can_be_broken_for_the_lowest_page() {
    let kept = block(r#"keep-together.within-page="5""#, &words(0, 3 * 8));
    let body = format!(
        r#"<fo:block keep-together.within-page="3">{}{kept}</fo:block>"#,
        block("", "x")
    );
    let content = block("", "0")
        + &list(
            "",
            &[item(r#"break-before="page""#, &block("", "1."), &body)],
        );
    let job = Job::new();
    let masters = [("a", 90, 200), ("b", 90, 60)];
    let pages = job.pages(&pages_of(&masters, FIRST, &content));
    assert_eq!(shares(&pages), [[1, 0], [1, 5], [0, 4]]);
    assert_eq!(ids(&job), [""; 0]);
}

/// 4.8: keeps on an item, in its parts, and across its edges
#[test]
fn keeps_and_breaks_of_items() {
    let text = |n: usize| words(0, 3 * n);
    let four = block("", &words(500, 16));
    let one = |attributes: &str, body: &str| {
        list("", &[item(attributes, &block("", "1."), body)]) + &block("", "after")
    };
    let orphans = r#"orphans="1" widows="1""#;
    for (content, expected, events) in [
        // Pages of six lines: four before the list, and an item of four lines
        (
            four.clone() + &one("", &block("", &text(4))),
            vec![6, 3],
            vec![],
        ),
        (
            four.clone()
                + &one(
                    r#"keep-together.within-page="always""#,
                    &block("", &text(4)),
                ),
            vec![4, 5],
            vec![],
        ),
        // The keep of the last block in the body is one of the item, too.
        (
            block("", &words(500, 6))
                + &one(
                    "",
                    &[
                        block("", &text(3)),
                        block(r#"keep-with-next.within-page="always""#, "x"),
                    ]
                    .concat(),
                ),
            vec![5, 2],
            vec![],
        ),
        // So are breaks before the first block and after the last one,
        (
            block("", "0") + &one("", &block(r#"break-before="page""#, "x")),
            vec![1, 2],
            vec![],
        ),
        (
            one("", &block(r#"break-after="page""#, "x")),
            vec![1, 1],
            vec![],
        ),
        // and one inside of a body breaks the item.
        (
            one(
                "",
                &[block("", "x"), block(r#"break-before="page""#, "y")].concat(),
            ),
            vec![1, 2],
            vec![],
        ),
        (
            one(
                r#"keep-together.within-page="always""#,
                &block(orphans, &text(7)),
            ),
            vec![6, 2],
            vec!["layout.keep-broken"],
        ),
        (
            one("", &block(r#"orphans="6" widows="2""#, &text(7))),
            vec![6, 2],
            vec!["layout.too-few-lines"],
        ),
    ] {
        let job = Job::new();
        let pages = on_pages(&job, (90, 72), &content);
        // Rows of lines, with the label beside a line of the body
        let rows = |page: &PageArea| {
            let tops: std::collections::BTreeSet<_> =
                lines(page).iter().map(|line| line.top).collect();
            tops.len()
        };
        let found: Vec<_> = pages.iter().map(rows).collect();
        assert_eq!(found, expected, "{content}");
        assert_eq!(ids(&job), events, "{content}");
    }
}

/// An event about a break in a body is at the block with the break, not at the item.
#[test]
fn events_have_the_place_of_the_block() {
    let body = block("id=\"b\" orphans=\"6\"", &words(0, 21));
    let content = list("", &[item("\n", &block("", "1."), &format!("\n{body}"))]);
    let tree = pages_of(&[("a", 90, 72)], SAME, &content);
    let job = Job::new();
    job.pages(&tree);
    let events = job.events.take();
    let id = tree.id_registry().lookup_id("b").expect("test: the id");
    let location = tree.get(id).map(|node| node.location);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].location, location);
    // A word that is broken in a label is reported once.
    let content = list("", &[item("", &block("", "abcdefgh"), &block("", "x"))]);
    let job = Job::new();
    let pages = on_pages(&job, (90, 72), &content);
    assert_eq!(lines(&pages[0]).len(), 4, "3 + 3 + 2 letters");
    assert_eq!(ids(&job), ["layout.word-broken"]);
}

/// A link around a list is around the lines in it.
#[test]
fn links_lead_into_lists() {
    let content = format!(
        r#"<fo:block id="t"><fo:basic-link internal-destination="t">{}</fo:basic-link></fo:block>"#,
        list(
            "",
            &[item(
                "",
                &block("", "1."),
                &list("", &[item("", &block("", "-"), &block("", "x"))])
            )]
        )
    );
    let pages = Job::new().pages(&document((200, 400), &content));
    let links: Vec<_> = pages[0]
        .nodes
        .iter()
        .filter_map(|node| match &node.kind {
            PageNodeKind::Link(LinkTarget::Id(id)) => {
                Some((id.to_string(), (node.rect[0] - EDGE) / 1_000))
            }
            _ => None,
        })
        .collect();
    assert_eq!(links, [("t".into(), 0), ("t".into(), 24), ("t".into(), 48)]);
}

/// From right to left, the labels are on the right.
#[test]
fn lists_from_right_to_left() {
    let content = list("", &[item("", &block("", "1"), &block("", "x"))]);
    let tree = |mode: &str| {
        let document = format!(
            r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"><fo:layout-master-set><fo:simple-page-master master-name="m" page-width="220pt" page-height="120pt" margin="10pt"><fo:region-body writing-mode="{mode}"/></fo:simple-page-master></fo:layout-master-set><fo:page-sequence master-reference="m" writing-mode="{mode}"><fo:flow flow-name="xsl-region-body" font-family="Courier" font-size="10pt" line-height="12pt">{content}</fo:flow></fo:page-sequence></fo:root>"#
        );
        fop_core::FoTreeBuilder::new()
            .parse_str(&document)
            .expect("test: a valid document")
    };
    let right = |mode: &str| -> Vec<i32> {
        let pages = Job::new().pages(&tree(mode));
        lines(&pages[0]).iter().map(|line| line.right).collect()
    };
    assert_eq!(right("lr-tb"), [6_000, 30_000]);
    assert_eq!(right("rl-tb"), [200_000, 176_000]);
}

/// Wrappers and markers in an item; an item without parts is an empty block.
#[test]
fn unusual_items() {
    let label = r#"<fo:list-item-label end-indent="label-end()"><fo:block>1.</fo:block></fo:list-item-label>"#;
    let body = r#"<fo:list-item-body start-indent="body-start()"><fo:block>x</fo:block></fo:list-item-body>"#;
    let both = [place("1.", 0, 0), place("x", 24, 0), place("z", 0, 12)];
    let z = block("", "z");
    for inside in [
        format!("<fo:wrapper id=\"w\">{label}</fo:wrapper>{body}"),
        format!(
            r#"<fo:marker marker-class-name="m"><fo:block>m</fo:block></fo:marker> {label} {body} "#
        ),
    ] {
        let content =
            format!("<fo:list-block><fo:list-item>{inside}</fo:list-item></fo:list-block>{z}");
        assert_eq!(first(&content), both, "{inside}");
    }
    let wrapped = format!("<fo:list-block><fo:wrapper><fo:list-item>{label}{body}</fo:list-item></fo:wrapper></fo:list-block>{z}");
    assert_eq!(first(&wrapped), both);
    let alone = |part: &str| {
        first(&format!(
            "<fo:list-block><fo:list-item>{part}</fo:list-item></fo:list-block>{z}"
        ))
    };
    assert_eq!(alone(label), [place("1.", 0, 0), place("z", 0, 12)]);
    assert_eq!(alone(body), [place("x", 24, 0), place("z", 0, 12)]);
    assert_eq!(alone(""), [place("z", 0, 0)]);
}

/// What random blocks, lists and items can have
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Kind {
    Everything,
    /// No attributes, so that every page is as full as it can be
    Plain,
}

/// The attributes of random blocks, lists and items
fn random_attributes(rng: &mut Rng, kind: Kind, content: &mut String) {
    for (chance, name, values) in [
        (6, "padding", &["3pt", "1pt"][..]),
        (6, "border", &["1pt solid black", "2pt solid black"]),
        (9, "border-before-width.conditionality", &["retain"]),
        (4, "space-before", &["6pt", "14pt"]),
        (9, "space-before.conditionality", &["retain"]),
        (5, "space-after", &["5pt", "12pt"]),
        (8, "keep-together.within-page", &["always", "3"]),
        (7, "keep-with-next.within-page", &["always", "2"]),
        (9, "keep-with-previous.within-column", &["always", "5"]),
        (14, "break-before", &["page", "even-page", "odd-page"]),
        (14, "break-after", &["page", "odd-page"]),
        (6, "orphans", &["1", "3", "4"]),
        (6, "widows", &["1", "3", "5"]),
        (8, "relative-align", &["baseline", "before"]),
        (9, "line-height", &["15pt", "10pt"]),
    ] {
        if kind == Kind::Everything && rng.one_in(chance) {
            let value = values[rng.below(values.len() as u64) as usize];
            let _ = write!(content, r#" {name}="{value}""#);
        }
    }
}

/// Random text, blocks and lists. Every block that has text has an id of its own.
pub(super) fn random_blocks(
    rng: &mut Rng,
    depth: u32,
    kind: Kind,
    texts: &mut Vec<String>,
    content: &mut String,
) {
    for _ in 0..1 + rng.below(3) {
        if texts.len() > 40 {
            // That is enough for one document.
            return;
        }
        if depth > 0 && rng.one_in(2) {
            content.push_str("<fo:list-block");
            random_attributes(rng, kind, content);
            let distance = 24 + 6 * rng.below(3);
            let _ = write!(
                content,
                r#" provisional-distance-between-starts="{distance}pt">"#
            );
            for _ in 0..1 + rng.below(4) {
                content.push_str("<fo:list-item");
                random_attributes(rng, kind, content);
                content.push_str(r#"><fo:list-item-label end-indent="label-end()">"#);
                random_blocks(rng, 0, kind, texts, content);
                content.push_str(
                    r#"</fo:list-item-label><fo:list-item-body start-indent="body-start()">"#,
                );
                random_blocks(rng, depth - 1, kind, texts, content);
                content.push_str("</fo:list-item-body></fo:list-item>");
            }
            content.push_str("</fo:list-block>");
            continue;
        }
        content.push_str("<fo:block");
        random_attributes(rng, kind, content);
        let most = [4, 12, 60][rng.below(3) as usize];
        let count = if rng.one_in(8) {
            0
        } else {
            1 + rng.below(most) as usize
        };
        let number = texts.len() * 7 % 900;
        let text = words(number, count);
        let _ = write!(content, r#" id="t{}">{text}</fo:block>"#, texts.len());
        texts.push(text);
    }
}

fn check_random(tree: &FoTree, pages: &[PageArea], texts: &[String], seed: u64) {
    let found = by_block(pages);
    let mut count = 0;
    for (block, text) in found {
        let id = tree.get(block).and_then(|node| node.id.clone());
        let id = id.expect("test: only blocks with an id have text");
        let number: usize = id[1..].parse().expect("test: a number");
        assert_eq!(text, texts[number], "seed {seed}, {id}");
        count += 1;
    }
    let filled = texts.iter().filter(|text| !text.is_empty()).count();
    assert_eq!(count, filled, "seed {seed}");
}

/// No text is lost or doubled, no line stands on another one, and none is below a page.
#[test]
fn random_nested_lists_keep_their_text() {
    let (mut turned, mut broken) = (0, 0);
    for seed in 1..=100 {
        let mut rng = Rng(seed * 0x9e37_79b9);
        let (mut content, mut texts) = (String::new(), Vec::new());
        random_blocks(&mut rng, 3, Kind::Everything, &mut texts, &mut content);
        let sequence = [FIRST, SIDES, LAST][rng.below(3) as usize];
        let mut size = |name| {
            let width = 180 + 6 * rng.below(20) as u32;
            (name, width, 60 + 5 * rng.below(20) as u32)
        };
        let masters = [size("a"), size("b")];
        let job = Job::new();
        let tree = pages_of(&masters, sequence, &content);
        let pages = job.pages(&tree);
        check_random(&tree, &pages, &texts, seed);
        let widths: Vec<_> = pages.iter().map(|page| page.size.0).collect();
        turned += usize::from(widths.windows(2).any(|pair| pair[0] != pair[1]));
        for (n, page) in pages.iter().enumerate() {
            check_page(page, &format!("seed {seed}, page {n}"));
        }
        let nodes = pages.iter().flat_map(|page| &page.nodes);
        broken += nodes
            .filter(|node| matches!(&node.kind, PageNodeKind::Block(d) if d.open[0]))
            .count();
    }
    assert!(turned > 25 && broken > 300, "{turned}, {broken}");
}

/// No line is outside of the page or the blocks around it, or on another one.
pub(super) fn check_page(page: &PageArea, place: &str) {
    let mut boxes: Vec<[i32; 4]> = Vec::new();
    let mut around: Vec<(u32, [i32; 4])> = Vec::new();
    for (index, node) in page.nodes.iter().enumerate() {
        around.retain(|(end, _)| *end > index as u32);
        let [x, y, w, h] = node.rect;
        match &node.kind {
            PageNodeKind::Block(_) => around.push((node.end, node.rect)),
            PageNodeKind::Line { .. } => {
                for (_, [_, top, _, height]) in &around {
                    assert!(*top <= y && y + h <= top + height, "{place}");
                }
                boxes.push([x, y, x + w, y + h]);
            }
            _ => {}
        }
    }
    for (n, a) in boxes.iter().enumerate() {
        for b in &boxes[..n] {
            let apart = a[0] >= b[2] || b[0] >= a[2] || a[1] >= b[3] || b[1] >= a[3];
            assert!(apart, "{place}: {a:?} and {b:?}");
        }
    }
    let found = lines(page);
    let width = page.size.0 - 2 * EDGE;
    assert!(
        found
            .iter()
            .all(|line| line.left >= 0 && line.right <= width),
        "{place}"
    );
    let height = page.size.1 - 2 * EDGE;
    let is_inside = |line: &Found| line.top >= 0 && line.top + line.height <= height;
    assert!(found.iter().all(is_inside), "{place}");
}

/// The steps for a list of `count` items on pages of one or two widths
fn steps(count: usize, sequence: &str) -> u64 {
    let items: Vec<_> = (0..count)
        .map(|_| item("", &block("", "1."), &block("", "abc abc abc abc")))
        .collect();
    let tree = pages_of(
        &[("a", 120, 120), ("b", 90, 120)],
        sequence,
        &list("", &items),
    );
    let job = Job::new();
    WORK.with(|work| work.set(0));
    let pages = job.pages(&tree);
    let steps = WORK.with(std::cell::Cell::get);
    let found = by_block(&pages);
    assert_eq!(found.len(), 2 * count);
    assert_eq!(ids(&job), [""; 0]);
    steps
}

#[test]
fn many_items_take_linear_work() {
    for sequence in [SAME, SIDES] {
        let (few, many) = (steps(1_000, sequence), steps(4_000, sequence));
        assert!(many < few * 5, "{few} and {many} steps");
        assert!(many < 4_000 * 400, "{many} steps");
    }
}

/// The exit check of the list unit: 20,000 items
#[test]
#[ignore = "measures time"]
fn twenty_thousand_items() {
    for sequence in [SAME, SIDES] {
        for count in [5_000, 20_000] {
            let start = super::cpu_time::CpuTime::start();
            let steps = steps(count, sequence);
            let time = start.elapsed();
            println!("{count} items: {steps} steps in {time:?}");
            start.assert_below(10);
        }
    }
}

/// As deep as the parser allows it
#[test]
fn deeply_nested_lists() {
    let mut content = block("", "end");
    // Three levels for each list, and six around all of them
    for _ in 0..60 {
        content = list(
            r#"provisional-distance-between-starts="3pt" provisional-label-separation="0pt""#,
            &[item("", &block("", ""), &content)],
        );
    }
    assert_eq!(first(&content), [place("end", 180, 0)]);
}
