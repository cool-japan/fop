//! Footnotes and before-floats of whole documents: where they are on finished pages
//!
//! Courier 10pt is 6pt wide in every character, and lines are 12pt high. The page is 10pt
//! larger than its body on all sides. All places follow from these and the properties.

mod before;
mod random;

pub(super) use random::{random_columns, random_notes, random_together};

use super::blocks::assert_linear;
use super::containers::{at, boxes, starts};
use super::references::{
    alternating, before, document, event, events, flow, quiet, sequence, with_last, with_masters,
    Pages, REGIONS,
};
use crate::area::page::{LinkTarget, PageNodeKind};
use fop_core::FoTree;

/// A footnote that is cited with `mark` and has a block for each of these lines
fn note(mark: &str, lines: &[&str]) -> String {
    let lines: String = lines
        .iter()
        .map(|line| format!("<fo:block>{line}</fo:block>"))
        .collect();
    format!("<fo:footnote><fo:inline>{mark}</fo:inline><fo:footnote-body>{lines}</fo:footnote-body></fo:footnote>")
}

/// Static content for one of the separators
fn separator(name: &str, content: &str) -> String {
    format!(r#"<fo:static-content flow-name="xsl-{name}-separator">{content}</fo:static-content>"#)
}

fn block(content: &str) -> String {
    format!("<fo:block>{content}</fo:block>")
}

/// A document with only a body and these separators
fn with(size: (u32, u32), statics: &str, content: &str) -> FoTree {
    document(size, "<fo:region-body/>", &sequence("", statics, content))
}

/// The left ends and widths of the links to an id. The lines wait for the number of its page.
fn links(pages: &Pages, target: &str) -> Vec<[i32; 2]> {
    let nodes = pages.late.values().flatten();
    let links = nodes.filter(
        |node| matches!(&node.kind, PageNodeKind::Link(LinkTarget::Id(id)) if &**id == target),
    );
    links.map(|node| [node.rect[0], node.rect[2]]).collect()
}

fn every_page(pages: &Pages) -> Vec<Vec<(String, f64, f64)>> {
    (0..pages.pages.len())
        .map(|page| starts(pages, page))
        .collect()
}

/// The three cases of the design: a body of 200pt, lines of 20pt, a separator of 10pt and a
/// footnote with lines of 20pt. The notes end where the body does.
#[test]
fn a_footnote_that_does_not_fit() {
    // The line that cites, the lines of the note, and of each page: the lines of the text and
    // those of the note
    type Case = (usize, usize, &'static [(usize, usize)]);
    let cases: [Case; 3] = [
        // Beside line 9 the note cannot be complete: 180 + 10 + 60. Without that line 40pt are
        // left over, which is less than the 60 that a torn note costs.
        (9, 3, &[(8, 0), (2, 3)]),
        // It fits no page with its line. 60 + 10 + 120 and 20 + 10 + 160 fill the first two.
        (3, 14, &[(3, 6), (1, 8), (6, 0)]),
        // Nor here, but the text ends on the second page: 40 + 10 + 140 and 10 + 140.
        (9, 14, &[(8, 0), (2, 7), (0, 7)]),
    ];
    for (cites, count, expected) in cases {
        let words: Vec<String> = (0..count).map(|line| format!("n{line}")).collect();
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        let text = (1..=10).map(|line| {
            let note = if line == cites {
                note("*", &words)
            } else {
                String::new()
            };
            block(&format!("t{line}{note}"))
        });
        let text: String = text.collect();
        let content = format!(r#"<fo:block line-height="20pt">{text}</fo:block>"#);
        let line = r#"<fo:block line-height="10pt">-</fo:block>"#;
        let tree = with((120, 200), &separator("footnote", line), &content);
        let (pages, found) = events(&tree);
        assert!(found.is_empty(), "{found:?}");
        let (mut text, mut note) = (1, 0);
        let mut all = Vec::new();
        for &(lines, notes) in expected {
            let mut page = Vec::new();
            for number in 0..lines {
                let star = if text == cites { "*" } else { "" };
                let top = 10.0 + 20.0 * number as f64;
                page.push(at(&format!("t{text}{star}"), 10.0, top));
                text += 1;
            }
            let top = 210.0 - 20.0 * notes as f64;
            for number in 0..notes {
                page.push(at(&format!("n{note}"), 10.0, top + 20.0 * number as f64));
                note += 1;
            }
            if notes > 0 {
                page.push(at("-", 10.0, top - 10.0));
            }
            all.push(page);
        }
        assert_eq!(every_page(&pages), all, "{count} lines in line {cites}");
    }
}

/// The page ends right after the citation because the next block asks for it. The note is on
/// the page of its citation, or begins there: what follows the break waits for nothing.
#[test]
fn a_footnote_right_before_a_forced_break() {
    let content = |lines: &[&str]| {
        let note = note("*", lines);
        format!(r#"<fo:block>a{note}</fo:block><fo:block break-before="page">b</fo:block>"#)
    };
    let pages = quiet(&flow((120, 48), &content(&["n"])));
    assert_eq!(
        every_page(&pages),
        [
            vec![at("a*", 10.0, 10.0), at("n", 10.0, 46.0)],
            vec![at("b", 10.0, 10.0)]
        ]
    );
    // Three of its five lines are below "a*", and the others below "b".
    let pages = quiet(&flow((120, 48), &content(&["n1", "n2", "n3", "n4", "n5"])));
    assert_eq!(
        every_page(&pages),
        [
            vec![
                at("a*", 10.0, 10.0),
                at("n1", 10.0, 22.0),
                at("n2", 10.0, 34.0),
                at("n3", 10.0, 46.0)
            ],
            vec![
                at("b", 10.0, 10.0),
                at("n4", 10.0, 34.0),
                at("n5", 10.0, 46.0)
            ]
        ]
    );
}

/// Two cells side by side with three lines each. The first one cites A in line 1 and B in
/// line 3, the second one C in line 2.
fn two_cells() -> String {
    let [a, b, c] = ["A", "B", "C"].map(|name| note(&name.to_lowercase(), &[name]));
    let first = format!(
        "{}{}{}",
        block(&format!("1{a}")),
        block("2"),
        block(&format!("3{b}"))
    );
    let second = format!("{}{}{}", block("4"), block(&format!("5{c}")), block("6"));
    format!(
        r#"<fo:table table-layout="fixed" width="120pt"><fo:table-column column-width="60pt" number-columns-repeated="2"/><fo:table-body><fo:table-row><fo:table-cell>{first}</fo:table-cell><fo:table-cell>{second}</fo:table-cell></fo:table-row></fo:table-body></fo:table>"#
    )
}

/// The row breaks after its second line: with the third one, 36 + 36 are more than 60pt. What
/// the lines of a page cite is below them, although B comes before C in the document.
#[test]
fn footnotes_of_two_cells_of_a_row_that_breaks() {
    let pages = quiet(&flow((120, 60), &two_cells()));
    assert_eq!(
        every_page(&pages),
        [
            vec![
                at("1a", 10.0, 10.0),
                at("2", 10.0, 22.0),
                at("4", 70.0, 10.0),
                at("5c", 70.0, 22.0),
                at("A", 10.0, 46.0),
                at("C", 10.0, 58.0)
            ],
            vec![
                at("3b", 10.0, 10.0),
                at("6", 70.0, 10.0),
                at("B", 10.0, 58.0)
            ]
        ]
    );
    // If all of them are on one page, they are in the order of the document.
    let pages = quiet(&flow((120, 72), &two_cells()));
    let notes: Vec<_> = starts(&pages, 0).split_off(6);
    assert_eq!(
        notes,
        [
            at("A", 10.0, 46.0),
            at("B", 10.0, 58.0),
            at("C", 10.0, 70.0)
        ]
    );
}

/// Cells of an automatic table are laid out to measure them, and again for the page. Their
/// notes are there once, those of a header on the first page only.
#[test]
fn footnotes_of_measured_cells_and_repeated_headers() {
    let (h, c) = (note("*", &["H"]), note("+", &["N"]));
    let cell = |text: &str| {
        format!("<fo:table-row><fo:table-cell><fo:block>{text}</fo:block></fo:table-cell></fo:table-row>")
    };
    let content = format!(
        "<fo:table><fo:table-header>{}</fo:table-header><fo:table-body>{}{}{}</fo:table-body></fo:table>",
        cell(&format!("h{h}")),
        cell("1"),
        cell("2"),
        cell(&format!("3{c}"))
    );
    let pages = quiet(&flow((120, 48), &content));
    assert_eq!(
        every_page(&pages),
        [
            vec![
                at("h*", 10.0, 10.0),
                at("1", 10.0, 22.0),
                at("2", 10.0, 34.0),
                at("H", 10.0, 46.0)
            ],
            vec![
                at("h*", 10.0, 10.0),
                at("3+", 10.0, 22.0),
                at("N", 10.0, 46.0)
            ]
        ]
    );
}

/// In a list, in containers with a height of their own or turned, and in an inline-container.
/// The notes are not turned and stand in the area of the body, but indents are inherited: 24pt
/// from the body of the list and 6pt from the container.
#[test]
fn footnotes_in_other_objects() {
    let one = |name: &str| note(&name.to_lowercase(), &[name]);
    let content = format!(
        r#"<fo:list-block provisional-distance-between-starts="24pt"><fo:list-item><fo:list-item-label end-indent="label-end()"><fo:block>1{}</fo:block></fo:list-item-label><fo:list-item-body start-indent="body-start()"><fo:block>2{}</fo:block></fo:list-item-body></fo:list-item></fo:list-block><fo:block-container height="24pt" start-indent="6pt"><fo:block>3{}</fo:block></fo:block-container><fo:block-container width="12pt" height="18pt" reference-orientation="90"><fo:block>4{}</fo:block></fo:block-container><fo:block>5<fo:inline-container width="24pt"><fo:block>6{}</fo:block></fo:inline-container></fo:block>"#,
        one("A"),
        one("B"),
        one("C"),
        one("D"),
        one("E")
    );
    let pages = quiet(&flow((120, 144), &content));
    assert_eq!(pages.pages.len(), 1);
    let lines = starts(&pages, 0);
    let notes = &lines[lines.len() - 5..];
    let names = [
        ("A", 10.0),
        ("B", 34.0),
        ("C", 16.0),
        ("D", 10.0),
        ("E", 10.0),
    ];
    let expected = names.iter().zip([94.0, 106.0, 118.0, 130.0, 142.0]);
    let expected: Vec<_> = expected.map(|((name, x), top)| at(name, *x, top)).collect();
    assert_eq!(notes, expected);
}

/// 6.12.3: a footnote is allowed only in the flow, and not in a container with an absolute
/// position, in another footnote or in a float. There its body stands behind the text around
/// it, and an event tells so.
#[test]
fn footnotes_where_there_are_none() {
    let inner = note("i", &["I"]);
    let misplaced = [event("layout.misplaced-note", "footnote")];
    let head = before(&format!("<fo:block>h{inner}</fo:block>"));
    let tree = document((120, 96), REGIONS, &sequence("", &head, &block("x")));
    let (pages, found) = events(&tree);
    assert_eq!(found, misplaced);
    assert_eq!(
        starts(&pages, 0),
        [
            at("hi", 10.0, 10.0),
            at("I", 10.0, 22.0),
            at("x", 10.0, 34.0)
        ]
    );

    let placed = format!(
        r#"<fo:block>x</fo:block><fo:block-container absolute-position="absolute" left="60pt" top="0pt" width="60pt" height="36pt"><fo:block>p{inner}</fo:block></fo:block-container>"#
    );
    let (pages, found) = events(&flow((120, 48), &placed));
    assert_eq!(found, misplaced);
    assert_eq!(
        starts(&pages, 0),
        [
            at("x", 10.0, 10.0),
            at("pi", 70.0, 10.0),
            at("I", 70.0, 22.0)
        ]
    );

    let outer = note("o", &[&format!("O{inner}")]);
    let (pages, found) = events(&flow((120, 48), &block(&format!("x{outer}"))));
    assert_eq!(found, misplaced);
    assert_eq!(
        starts(&pages, 0),
        [
            at("xo", 10.0, 10.0),
            at("Oi", 10.0, 34.0),
            at("I", 10.0, 46.0)
        ]
    );

    for side in ["before", "start"] {
        let content = format!(
            r#"<fo:block><fo:float float="{side}"><fo:block>f{inner}</fo:block></fo:float>x</fo:block>"#
        );
        let (pages, found) = events(&flow((120, 48), &content));
        assert_eq!(found, misplaced, "{side}");
        let lines = starts(&pages, 0);
        assert!(lines.contains(&at("fi", 10.0, 10.0)), "{side}: {lines:?}");
        assert!(lines.contains(&at("I", 10.0, 22.0)), "{side}: {lines:?}");
    }
}

/// Ids in a note have places, a link in it leads on, a citation in it gets its number, and a
/// marker in it is found by the header. The page of an object is the one where the note is.
#[test]
fn references_in_footnotes() {
    let head = before(r#"<fo:block><fo:retrieve-marker retrieve-class-name="m"/></fo:block>"#);
    let body = r#"<fo:footnote id="f"><fo:inline id="c">*</fo:inline><fo:footnote-body id="n"><fo:block id="b" start-indent="6pt"><fo:marker marker-class-name="m">mark</fo:marker><fo:basic-link internal-destination="z">to</fo:basic-link> <fo:page-number-citation ref-id="z"/></fo:block></fo:footnote-body></fo:footnote>"#;
    let content = format!(
        r#"<fo:block>aa{body}</fo:block><fo:block break-before="page" id="z">z <fo:page-number-citation ref-id="b"/></fo:block>"#
    );
    let tree = document((120, 96), REGIONS, &sequence("", &head, &content));
    let pages = quiet(&tree);
    // The body is from 34 to 82. The indent is inherited only from the page sequence.
    assert_eq!(pages.id("c"), (1, 22.0, 34.0));
    // The area of the body itself is as wide as that of the flow.
    assert_eq!(pages.id("n"), (1, 10.0, 70.0));
    assert_eq!(pages.id("b"), (1, 16.0, 70.0));
    assert_eq!(pages.id("f").0, 1);
    assert_eq!(
        starts(&pages, 0),
        [
            at("mark", 10.0, 10.0),
            at("aa*", 10.0, 34.0),
            at("to 2", 16.0, 70.0)
        ]
    );
    assert_eq!(pages.texts(1), ["mark", "z 1"]);
    assert_eq!(links(&pages, "z"), [[16_000, 12_000]]);
}

/// The separator is static content: it can show the page and what its markers say. It is there
/// only on pages with footnotes.
#[test]
fn the_separator_is_made_for_every_page() {
    let line =
        r#"<fo:block>-<fo:page-number/>-<fo:retrieve-marker retrieve-class-name="m"/></fo:block>"#;
    let page = |name: &str, note: &str| {
        format!(
            r#"<fo:block break-before="page"><fo:marker marker-class-name="m">{name}</fo:marker>{name}{note}</fo:block>"#
        )
    };
    let content = [
        page("a", &note("*", &["A"])),
        page("b", ""),
        page("c", &note("*", &["C"])),
    ];
    let tree = with((120, 48), &separator("footnote", line), &content.concat());
    assert_eq!(
        every_page(&quiet(&tree)),
        [
            vec![
                at("a*", 10.0, 10.0),
                at("A", 10.0, 46.0),
                at("-1-a", 10.0, 34.0)
            ],
            vec![at("b", 10.0, 10.0)],
            vec![
                at("c*", 10.0, 10.0),
                at("C", 10.0, 46.0),
                at("-3-c", 10.0, 34.0)
            ]
        ]
    );
}

/// The rest of a note is broken again for a page of another width: 10 characters on the first
/// one, 20 on the second.
#[test]
fn a_footnote_goes_on_at_another_width() {
    let words = "aaaa bbbb cccc dddd eeee ffff gggg hhhh";
    let note = note("*", &[words]).replace("<fo:block>", r#"<fo:block orphans="1" widows="1">"#);
    let tree = alternating(
        [(60, 36), (120, 36)],
        "<fo:region-body/>",
        &sequence("", "", &block(&format!("x{note}"))),
    );
    assert_eq!(
        every_page(&quiet(&tree)),
        [
            vec![
                at("x*", 10.0, 10.0),
                at("aaaa bbbb", 10.0, 22.0),
                at("cccc dddd", 10.0, 34.0)
            ],
            vec![at("eeee ffff gggg hhhh", 10.0, 34.0)]
        ]
    );
}

/// `space-before` of a note counts between it and the one before, and `display-align` is for
/// the room above the notes: 96 - 12 - 32 are left, half of them above the text.
#[test]
fn spaces_between_footnotes() {
    let spaced = note("+", &["B"]).replace("<fo:block>", r#"<fo:block space-before="8pt">"#);
    let content = block(&format!("x{}{spaced}", note("*", &["A"])));
    let regions = r#"<fo:region-body display-align="center"/>"#;
    let tree = document((120, 96), regions, &sequence("", "", &content));
    assert_eq!(
        starts(&quiet(&tree), 0),
        [
            at("x*+", 10.0, 36.0),
            at("A", 10.0, 74.0),
            at("B", 10.0, 94.0)
        ]
    );
}

/// A page that is as high as its content has room for the notes as well.
#[test]
fn a_page_without_a_height_grows_with_its_footnotes() {
    let content = format!(
        "{}{}",
        block(&format!("x{}", note("*", &["A", "B"]))),
        block("y")
    );
    let master = r#"<fo:simple-page-master master-name="m" page-width="140pt" page-height="indefinite" margin="10pt"><fo:region-body/></fo:simple-page-master>"#;
    let tree = fop_core::FoTreeBuilder::new().parse_str(&format!(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format" font-family="Courier" font-size="10pt" line-height="12pt"><fo:layout-master-set>{master}</fo:layout-master-set>{}</fo:root>"#,
        sequence("", "", &content)
    ));
    let pages = quiet(&tree.expect("test: a valid document"));
    assert_eq!(pages.pages[0].size, (140_000, 68_000));
    assert_eq!(
        starts(&pages, 0),
        [
            at("x*", 10.0, 10.0),
            at("y", 10.0, 22.0),
            at("A", 10.0, 34.0),
            at("B", 10.0, 46.0)
        ]
    );
}

/// Lines of 30pt in a body of 48pt: the page of the citation has 36pt left at most, but the
/// note must not lose its first two lines from each other. It begins on the next page, which an
/// event tells.
#[test]
fn a_late_footnote_is_reported() {
    let note = note("*", &["aaaa aaaa aaaa aaaa aaaa"]).replace(
        "<fo:block>",
        r#"<fo:block id="n" orphans="2" widows="1" line-height="20pt">"#,
    );
    let tree = flow((60, 48), &block(&format!("x{note}")));
    let (pages, found) = events(&tree);
    assert_eq!(found, [event("layout.late-footnote", "")]);
    assert_eq!(pages.id("n"), (2, 10.0, 18.0));
    assert_eq!(boxes(&tree, &pages, 1, "n"), [[10.0, 18.0, 60.0, 40.0]]);
    assert_eq!(starts(&pages, 0), [at("x*", 10.0, 10.0)]);
}

/// A line of a note that is higher than the page sticks out at the bottom, and is reported as
/// such. It does not cover the text.
#[test]
fn a_footnote_that_is_too_high_is_reported() {
    let note = note("*", &["A"]).replace("<fo:block>", r#"<fo:block line-height="60pt">"#);
    let (pages, found) = events(&flow((120, 48), &block(&format!("x{note}"))));
    let expected = ["content-overflow", "late-footnote"];
    let mut ids: Vec<_> = found.iter().map(|(id, _)| id.as_str()).collect();
    ids.sort_unstable();
    assert_eq!(ids, expected.map(|id| format!("layout.{id}")));
    assert_eq!(starts(&pages, 0), [at("x*", 10.0, 10.0)]);
    assert_eq!(starts(&pages, 1), [at("A", 10.0, 10.0)]);
}

/// A note that is cited in a line that hyphenates or in the footer of a table, which stands
/// below the rows, or by text that nothing follows
#[test]
fn footnotes_of_a_footer_that_is_not_repeated() {
    let foot = note("*", &["F"]);
    let cell = |text: &str| {
        format!("<fo:table-row><fo:table-cell><fo:block>{text}</fo:block></fo:table-cell></fo:table-row>")
    };
    let content = format!(
        r#"<fo:table table-omit-footer-at-break="true" table-layout="fixed" width="60pt"><fo:table-footer>{}</fo:table-footer><fo:table-body>{}{}{}{}</fo:table-body></fo:table>"#,
        cell(&format!("f{foot}")),
        cell("1"),
        cell("2"),
        cell("3"),
        cell("4")
    );
    let pages = quiet(&flow((120, 36), &content));
    assert_eq!(
        every_page(&pages),
        [
            vec![
                at("1", 10.0, 10.0),
                at("2", 10.0, 22.0),
                at("3", 10.0, 34.0)
            ],
            vec![
                at("4", 10.0, 10.0),
                at("f*", 10.0, 22.0),
                at("F", 10.0, 34.0)
            ]
        ]
    );
}

/// Every block has a footnote, every tenth one a longer one and a before-float.
#[test]
fn footnotes_and_floats_take_linear_work() {
    let separators = separator("footnote", &block("-")) + &separator("before-float", &block("="));
    assert_linear("notes", |count| {
        let short = block(&format!("word{}", note("*", &["note"])));
        let long = block(&format!(
            r#"word{}<fo:float float="before">{}</fo:float>"#,
            note("*", &["note"; 5]),
            block("float")
        ));
        let content = (short.repeat(9) + &long).repeat(count / 10);
        with((200, 700), &separators, &content)
    });
    // One that is longer than all pages of its text
    assert_linear("a long note", |count| {
        let content = block(&format!("word{}", note("*", &vec!["note"; count / 2])));
        with(
            (200, 700),
            &separators,
            &(content + &block("word").repeat(count / 2)),
        )
    });
}

/// A footnote and a before-float that no page of the lookahead has the end of: both are begun
/// where they are cited, and go on on every page until they end. The text waits, or has the
/// one line that every page takes.
#[test]
fn footnotes_and_floats_of_many_pages_do_not_wait() {
    let words: Vec<String> = (0..60).map(|line| format!("n{line}")).collect();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let text = |away: &str| block(&format!("t{away}")) + &block("t").repeat(80);
    let long = with((120, 48), "", &text(&note("*", &words)));
    let pages = quiet(&long);
    // One line and three of the note, twenty times
    for page in 0..20 {
        let lines = every_page(&pages)[page].clone();
        assert_eq!(lines[0].0.trim_end_matches('*'), "t", "page {page}");
        let notes: Vec<_> = lines[1..].iter().map(|line| line.0.clone()).collect();
        let expected: Vec<_> = (0..3).map(|n| format!("n{}", 3 * page + n)).collect();
        assert_eq!(notes, expected, "page {page}");
    }

    let blocks: String = words.iter().map(|word| block(word)).collect();
    let float = format!(r#"<fo:float float="before">{blocks}</fo:float>"#);
    let pages = every_page(&quiet(&with((120, 48), "", &text(&float))));
    assert!(pages[0].iter().all(|line| line.0 == "t"));
    // Four lines on each of the next fifteen pages
    for (page, lines) in pages[1..16].iter().enumerate() {
        let floats: Vec<_> = lines.iter().map(|line| line.0.clone()).collect();
        let expected: Vec<_> = (0..4).map(|n| format!("n{}", 4 * page + n)).collect();
        assert_eq!(floats, expected);
    }
}

/// The next line of the text takes all of the second page. The footnote goes on on the third
/// one, and the page between them has no separator without a footnote.
#[test]
fn a_page_without_a_part_of_the_footnote_has_no_separator() {
    let content = format!(
        r#"<fo:block>a{}</fo:block><fo:block line-height="60pt">b</fo:block>"#,
        note("*", &["n1", "n2", "n3", "n4", "n5"])
    );
    let tree = with((120, 60), &separator("footnote", &block("-")), &content);
    let pages = every_page(&quiet(&tree));
    let texts = |page: usize| -> Vec<&str> { pages[page].iter().map(|l| l.0.as_str()).collect() };
    assert_eq!(pages.len(), 3);
    assert_eq!(texts(0), ["a*", "n1", "n2", "n3", "-"]);
    assert_eq!(texts(1), ["b"]);
    assert_eq!(texts(2), ["n4", "n5", "-"]);
}

/// A footnote goes where its citation is, and cannot begin a page by itself.
#[test]
fn breaks_in_footnotes_are_reported() {
    let forced =
        note("*", &["n1", "n2"]).replace("<fo:block>n2", r#"<fo:block break-before="page">n2"#);
    let (pages, found) = events(&flow((120, 48), &block(&format!("a{forced}"))));
    assert_eq!(found, [event("layout.break-ignored", "footnote-body")]);
    assert_eq!(
        every_page(&pages),
        [[
            at("a*", 10.0, 10.0),
            at("n1", 10.0, 34.0),
            at("n2", 10.0, 46.0)
        ]]
    );
}

/// Thousands of notes and floats wait at the same time, or one that needs as many pages. Four
/// times as many take a little more than four times the work, because the first pages, before
/// so many states are open, take less.
#[test]
fn waiting_footnotes_and_floats_take_linear_work() {
    let float = |lines: usize| {
        let lines = block("f").repeat(lines);
        format!(r#"<fo:float float="before">{lines}</fo:float>"#)
    };
    let kinds: [(&str, &dyn Fn(usize) -> String); 3] = [
        ("notes", &|count| note("*", &["n"]).repeat(count)),
        ("floats", &|count| float(9).repeat(count / 9)),
        ("a long float", &float),
    ];
    for (name, away) in kinds {
        let [one, four] = [2_500, 10_000].map(|count| {
            let content = block(&format!("x{}", away(count))) + &block("t").repeat(count);
            super::blocks::work(&with((200, 192), "", &content)).0
        });
        assert!(four < 5 * one, "{name}: {one} {four}");
    }
}

/// Hundreds of notes that one line cites: every page takes one line of the text and as many
/// notes as have room beside it, until all are there. A line is 12pt high and a page 192pt.
#[test]
fn many_waiting_footnotes_come_as_soon_as_they_can() {
    let notes: String = (0..600).map(|n| note("", &[&format!("n{n}")])).collect();
    let content = block(&format!("t{notes}")) + &block("t").repeat(700);
    let (pages, found) = events(&with((120, 192), "", &content));
    // All but those of the first page
    assert_eq!(found, vec![event("layout.late-footnote", ""); 585]);
    let pages = every_page(&pages);
    for (page, lines) in pages[..40].iter().enumerate() {
        let texts: Vec<&str> = lines.iter().map(|line| line.0.as_str()).collect();
        let expected: Vec<String> = (15 * page..15 * page + 15)
            .map(|n| format!("n{n}"))
            .collect();
        assert_eq!(texts[0], "t");
        assert_eq!(texts[1..], expected, "page {page}");
    }
}

/// Every page has another width than the one before, so that what waits is laid out again on
/// each of them. Only what can be on the next pages is.
#[test]
fn waiting_footnotes_and_floats_take_linear_work_at_alternating_widths() {
    let float = |lines: usize| {
        let lines = block("f").repeat(lines);
        format!(r#"<fo:float float="before">{lines}</fo:float>"#)
    };
    let kinds: [(&str, &dyn Fn(usize) -> String); 4] = [
        ("notes", &|count| {
            block(&note("*", &["n"]).repeat(20)).repeat(count / 20)
        }),
        ("a long note", &|count| block(&note("*", &vec!["n"; count]))),
        ("floats", &|count| block(&float(5).repeat(count / 5))),
        ("a long float", &|count| block(&float(count))),
    ];
    for (name, away) in kinds {
        let [one, four] = [500, 2_000].map(|count| {
            let content = sequence("", "", &(away(count) + &block("t").repeat(count)));
            let tree = alternating([(200, 96), (160, 96)], "<fo:region-body/>", &content);
            super::blocks::work(&tree).0
        });
        assert!(four < 5 * one, "{name}: {one} {four}");
    }
}

/// A footnote and a float whose rest is laid out again for every page keep all of their
/// content, also behind a container that is higher than all that is laid out at once.
#[test]
fn nothing_of_a_long_footnote_is_lost_at_alternating_widths() {
    let words: Vec<String> = (0..60).map(|n| format!("n{n}")).collect();
    let lines = |from: usize, to: usize| words[from..to].iter().map(|word| block(word));
    let high =
        r#"<fo:block-container height="400pt"><fo:block>high</fo:block></fo:block-container>"#;
    let body: String = lines(0, 30)
        .chain([high.to_owned()])
        .chain(lines(30, 60))
        .collect();
    let mut expected = words.clone();
    expected.insert(30, "high".to_owned());
    let kinds = [
        format!("<fo:footnote><fo:inline>*</fo:inline><fo:footnote-body>{body}</fo:footnote-body></fo:footnote>"),
        format!(r#"<fo:float float="before">{body}</fo:float>"#),
    ];
    for away in kinds {
        let content = block(&format!("t{away}")) + &block("t").repeat(100);
        let tree = alternating(
            [(200, 60), (160, 60)],
            "<fo:region-body/>",
            &sequence("", "", &content),
        );
        let (pages, _) = events(&tree);
        let found: Vec<String> = every_page(&pages)
            .into_iter()
            .flatten()
            .map(|line| line.0)
            .filter(|text| !text.starts_with('t'))
            .collect();
        assert_eq!(found, expected);
    }
}

/// Six words fit a line, and two on the last page. A page has five lines.
#[test]
fn a_footnote_and_floats_end_on_a_narrower_last_page() {
    let on_pages = |away: &str| -> Vec<Vec<String>> {
        let tree = with_last(
            [(180, 60); 2],
            Some((60, 60)),
            "<fo:region-body/>",
            &sequence("", "", &block(&format!("t{away}"))),
        );
        let pages = every_page(&quiet(&tree)).into_iter();
        let texts = pages.map(|page| page.into_iter().map(|line| line.0).collect());
        texts.collect()
    };
    let lines = |words: std::ops::Range<usize>, count: usize| -> Vec<String> {
        let words: Vec<String> = words.map(|n| format!("n{n:02}n")).collect();
        words.chunks(count).map(|line| line.join(" ")).collect()
    };
    let words = |count: usize| lines(0..count, count)[0].clone();
    let with = |first: &str, others: Vec<String>| [vec![first.to_owned()], others].concat();

    // What is left after the first page would take eight lines on the last one, which has five.
    // It ends one line later on a page of the other kind. Every part has at least two lines.
    let found = on_pages(&note("*", &[&words(46)]));
    let expected = [
        with("t*", lines(0..24, 6)),
        lines(24..36, 6),
        lines(36..46, 2),
    ];
    assert_eq!(found, expected);

    // The rest of the first float and the second one do not fit the last page together.
    let float = |text: &str| format!(r#"<fo:float float="before">{}</fo:float>"#, block(text));
    let found = on_pages(&(float(&words(34)) + &float("f")));
    let expected = [
        vec!["t".to_owned()],
        lines(0..24, 6),
        lines(24..34, 6),
        vec!["f".to_owned()],
    ];
    assert_eq!(found, expected);
}
