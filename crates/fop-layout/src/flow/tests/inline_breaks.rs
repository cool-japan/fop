//! Inline objects in paragraphs that go on on a page of another width
//!
//! The text is that of the tests in `inline`: every character is 6pt wide, and a line has
//! its text 2.07pt below its top.

use super::breaks::{document, FIRST, LAST, SIDES};
use super::inline::{
    area, areas, check_boxes, check_content, check_lines, png, random_objects, text,
};
use super::support::Rng;
use super::text::{lines, Job, EDGE};
use crate::area::page::{PageArea, PageNode, PageNodeKind};

/// The bottom of every line, from the top of the body
fn bottoms(page: &PageArea) -> impl Iterator<Item = i32> + '_ {
    let is_line = |node: &&PageNode| matches!(node.kind, PageNodeKind::Line { .. });
    let lines = page.nodes.iter().filter(is_line);
    lines.map(|line| line.rect[1] + line.rect[3] - EDGE)
}

/// 7.8: an inline that is broken has no edge at the break, and all of it is one object on
/// both pages.
#[test]
fn a_border_is_open_where_the_page_ends() {
    let content = |attributes: &str| {
        format!(
            r#"<fo:block orphans="1" widows="1">aaa bbb <fo:inline border="1pt solid black" padding="1pt" {attributes}>ccc ddd eee fff ggg</fo:inline> hh</fo:block>"#
        )
    };
    let masters = [("a", 60, 24), ("b", 96, 24)];
    let job = Job::new();
    let pages = job.pages(&document(&masters, FIRST, &content("")));
    assert_eq!(pages.len(), 2);
    // 42 + 6 + 2 + 18 are too much for 60, as are 2 + 42 + 24.
    assert_eq!(
        areas(&pages[0]),
        [
            text("aaa bbb", 0, 0),
            area("box right", [0, 12_070, 44_000, 11_860]),
            text("ccc ddd", 2_000, 12_000),
        ]
    );
    assert_eq!(
        areas(&pages[1]),
        [
            area("box left", [0, 70, 68_000, 11_860]),
            text("eee fff ggg", 0, 0),
            text(" hh", 68_000, 0),
        ]
    );
    assert!(job.events.take().is_empty());

    // Edges that are retained take their room on both pages.
    let retain = r#"border-start-width.conditionality="retain" border-end-width.conditionality="retain" padding-start.conditionality="retain" padding-end.conditionality="retain""#;
    let pages = job.pages(&document(&masters, FIRST, &content(retain)));
    assert_eq!(areas(&pages[0])[1].0, "box");
    assert_eq!(areas(&pages[0])[1].1[2], 46_000);
    assert_eq!(
        areas(&pages[1])[..2],
        [
            area("box", [0, 70, 70_000, 11_860]),
            text("eee fff ggg", 2_000, 0),
        ]
    );
}

/// A link around a block has all lines of it, also those made again at another width.
#[test]
fn links_go_on_at_another_width() {
    let content = r#"<fo:block id="t" orphans="1" widows="1">aa <fo:basic-link internal-destination="t"><fo:block text-align="end">bbb ccc ddd eee fff ggg</fo:block></fo:basic-link></fo:block>"#;
    let job = Job::new();
    let tree = document(&[("a", 60, 24), ("b", 96, 24)], FIRST, content);
    let pages = job.pages(&tree);
    assert_eq!(pages.len(), 2);
    assert_eq!(
        areas(&pages[0]),
        [
            text("aa", 0, 0),
            area("link #t", [18_000, 14_070, 42_000, 7_860]),
            text("bbb ccc", 18_000, 12_000),
        ]
    );
    assert_eq!(
        areas(&pages[1]),
        [
            area("link #t", [6_000, 2_070, 90_000, 7_860]),
            text("ddd eee fff ggg", 6_000, 0),
        ]
    );
    assert!(job.events.take().is_empty());
}

/// Leaders fill the width of the page that they are on, the number is that of this page,
/// and the image is there once.
#[test]
fn objects_after_a_break_belong_to_their_page() {
    let content = format!(
        r#"<fo:block text-align-last="justify" orphans="1" widows="1">aaa bbb ccc<fo:external-graphic src="{}"/><fo:leader leader-pattern="rule" rule-thickness="1pt"/><fo:page-number/></fo:block>"#,
        png(30, 10, None)
    );
    let job = Job::new();
    let pages = job.pages(&document(&[("a", 60, 12), ("b", 96, 40)], FIRST, &content));
    let places = |page| -> Vec<(String, i32, i32)> {
        let areas = areas(page).into_iter();
        areas
            .map(|(name, [x, _, width, _])| (name, x, width))
            .collect()
    };
    let place = |name: &str, x, width| (name.to_owned(), x, width);
    assert_eq!(pages.len(), 2);
    // Only the last line is justified.
    assert_eq!(places(&pages[0]), [place("aaa bbb", 0, 42_000)]);
    assert_eq!(
        places(&pages[1]),
        [
            place("ccc", 0, 18_000),
            place("image", 18_000, 30_000),
            // 96 - 18 - 30 - 6
            place("rule", 48_000, 42_000),
            place("2", 90_000, 6_000),
        ]
    );
    // The image is 10pt above the baseline: 2.07 + 10 + 1.57 + 2.07
    assert_eq!(lines(&pages[1])[0].height, 15_710);
    assert!(job.events.take().is_empty());
}

/// Any mixture of inline objects on pages of two sizes: nothing is lost or doubled at a
/// break, and lines fill the width of their own page.
#[test]
fn random_objects_on_pages_of_two_sizes() {
    let mut rng = Rng(11);
    let (mut breaks, mut boxes, mut justified) = (0, 0, 0);
    for number in 0..300 {
        let block = random_objects(&mut rng, number, 200);
        let mut size = |name| {
            let width = 60 + 6 * rng.below(12) as u32;
            (name, width, 24 + 4 * rng.below(8) as u32)
        };
        let masters = [size("a"), size("b")];
        let sequence = [FIRST, SIDES, LAST][number % 3];
        let pages = Job::new().pages(&document(&masters, sequence, &block));
        breaks += pages.len() - 1;
        check_content(&pages, &block);
        for (at, page) in pages.iter().enumerate() {
            let [width, height] = [page.size.0, page.size.1].map(|side| side - 2 * EDGE);
            let is_last = at + 1 == pages.len();
            justified += check_lines(&page.nodes, (width / 1_000, is_last), &block);
            boxes += check_boxes(&page.nodes, &block);
            // A page has one line at least, which can be higher if shifts add up.
            for line in bottoms(page).skip(1) {
                assert!(line <= height, "{line} on {height}: {block}");
            }
        }
    }
    let found = (breaks, boxes, justified);
    assert!(
        breaks > 500 && boxes > 1_000 && justified > 200,
        "{found:?}"
    );
}
