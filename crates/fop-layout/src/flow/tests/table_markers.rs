//! Markers in table headers and footers (6.13.7)
//!
//! Every character is 6pt wide and every line 12pt high.

use super::breaks::document;
use super::lists::{block, on_pages, place, places, SAME};
use super::references::Pages;
use super::support::Rng;
use super::tables::{body, cell, grid_lines, plain, row, row as one_row, table};
use super::text::Job;
use crate::area::{PageArea, PageNodeKind};
use crate::flow::DocumentLayout;
use fop_core::style::BorderStyle;
use fop_core::{FoTree, FoTreeBuilder};
use fop_types::Color;
use std::fmt::Write as _;

/// The lines of each page, with one mark between them
fn texts(pages: &[PageArea]) -> Vec<String> {
    let of = |page| {
        let found: Vec<_> = places(page).into_iter().map(|(text, ..)| text).collect();
        found.join("|")
    };
    pages.iter().map(of).collect()
}

fn messages(job: &Job) -> Vec<String> {
    let events = job.events.take();
    let text = |event: &fop_context::Event| format!("{}: {}", event.id.as_str(), event.message);
    events.iter().map(text).collect()
}

/// The lines on the pages of a document without events
fn on(size: (u32, u32), content: &str) -> Vec<String> {
    let job = Job::new();
    let pages = on_pages(&job, size, content);
    assert_eq!(messages(&job), [""; 0], "{content}");
    texts(&pages)
}

fn marker(class: &str, content: &str) -> String {
    format!(r#"<fo:marker marker-class-name="{class}">{content}</fo:marker>"#)
}

fn retrieve(class: &str, attributes: &str) -> String {
    format!(r#"<fo:retrieve-table-marker retrieve-class-name="{class}" {attributes}/>"#)
}

fn position(name: &str) -> String {
    format!(r#"retrieve-position-within-table="{name}""#)
}

fn header(content: &str) -> String {
    format!("<fo:table-header>{content}</fo:table-header>")
}

fn footer(content: &str) -> String {
    format!("<fo:table-footer>{content}</fo:table-footer>")
}

/// A row with a marker of the class `m` and one cell with a line
fn marked(value: &str, text: &str) -> String {
    row("", &[marker("m", value), cell("", text)])
}

/// A document whose pages have this many columns
fn in_columns(count: u32, (width, height): (u32, u32), content: &str) -> FoTree {
    let (page_width, page_height) = (width * count + 20, height + 20);
    let document = format!(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"><fo:layout-master-set><fo:simple-page-master master-name="m" page-width="{page_width}pt" page-height="{page_height}pt" margin="10pt"><fo:region-body column-count="{count}" column-gap="0pt"/></fo:simple-page-master></fo:layout-master-set><fo:page-sequence master-reference="m"><fo:flow flow-name="xsl-region-body" font-family="Courier" font-size="10pt" line-height="12pt" orphans="1" widows="1">{content}</fo:flow></fo:page-sequence></fo:root>"#
    );
    let tree = FoTreeBuilder::new().parse_str(&document);
    tree.expect("test: a valid document")
}

const POSITIONS: [&str; 4] = [
    "first-starting",
    "first-including-carryover",
    "last-starting",
    "last-ending",
];
const BOUNDARIES: [&str; 3] = ["table", "table-fragment", "page"];

/// The second example of 6.13.1.1.2: 14 cells on two pages with two columns, of which the
/// fourth and the eleventh are broken. The four tables there have the results.
#[test]
fn the_fragments_of_the_specification() {
    let rows: Vec<_> = (1..=14)
        .map(|number| {
            let lines = if [4, 11].contains(&number) { "a b" } else { "a" };
            let marker = marker("m", &format!("={number}"));
            let content = format!(
                r#"<fo:table-cell>{marker}<fo:block wrap-option="wrap">{lines}</fo:block></fo:table-cell>"#
            );
            row("", &[content])
        })
        .collect();
    let expected = [[1, 5, 8, 12], [1, 4, 8, 11], [4, 7, 11, 14], [3, 7, 10, 14]];
    for (name, expected) in POSITIONS.iter().zip(expected) {
        for boundary in BOUNDARIES {
            let attributes = format!(
                r#"{} retrieve-boundary-within-table="{boundary}""#,
                position(name)
            );
            let end = footer(&row("", &[cell("", &retrieve("m", &attributes))]));
            // "a b" does not fit a column of 24pt with a padding of 3pt.
            let content = table("", &["24pt"], &(end + &body(&rows)));
            let content =
                content.replace("<fo:block wrap", r#"<fo:block margin-right="12pt" wrap"#);
            let job = Job::new();
            let pages = job.pages(&in_columns(2, (24, 60), &content));
            assert_eq!(messages(&job), [""; 0]);
            assert_eq!(pages.len(), 2);
            let found = pages.iter().flat_map(|page| {
                let mut found = places(page);
                found.retain(|(text, ..)| text.starts_with('='));
                // The footers are the fifth lines of the columns.
                let columns: Vec<_> = found.iter().map(|&(_, left, top)| (left, top)).collect();
                assert_eq!(columns, [(0, 48), (24, 48)]);
                found.into_iter().map(|(text, ..)| text)
            });
            let expected = expected.map(|number: u32| format!("={number}"));
            assert_eq!(found.collect::<Vec<_>>(), expected, "{name} {boundary}");
        }
    }
}

/// The first example of 6.13.1.1.2: a subtotal and "Table continued..." below the table on
/// every page but the last, which has the total and one row less in its footer
#[test]
fn subtotals_and_whole_rows() {
    let last = &position("last-ending");
    let sums = retrieve("subtotal-caption", last) + "\n" + &retrieve("subtotal", last);
    let end = footer(&(row("", &[cell("", &sums)]) + &retrieve("continued", last)));
    let continued = marker("continued", &plain(&["Table continued..."]));
    let caption = marker("subtotal-caption", "\n Subtotal:\n ");
    let mut rows = vec![continued + &caption];
    let mut sum = 0;
    for number in 1..=12 {
        sum += number;
        let mut markers = marker("subtotal", &sum.to_string());
        if number == 12 {
            markers += &marker("continued", "");
            markers += &marker("subtotal-caption", " Total: ");
        }
        rows.push(row("", &[markers, cell("", &number.to_string())]));
    }
    let content = table("", &["120pt"], &(end + &body(&rows)));
    let job = Job::new();
    let pages = on_pages(&job, (120, 84), &content);
    assert_eq!(messages(&job), [""; 0]);
    // Seven lines: five rows and two of the footer. At the end of the table the footer has
    // one, so that six rows are together with it on a page.
    let expected = [
        "1|2|3|4|5|Subtotal: 15|Table continued...",
        "6|7|8|9|10|Subtotal: 55|Table continued...",
        "11|12|Total: 78",
    ];
    assert_eq!(texts(&pages), expected);
    assert_eq!(places(&pages[2])[2], place("Total: 78", 0, 24));
}

/// The sum of the rows before the page above them, and nothing on the first page
#[test]
fn a_total_is_carried_forward() {
    let mut sum = 0;
    let mut rows = Vec::new();
    for number in 1..=9 {
        let before = if number == 1 {
            String::new()
        } else {
            plain(&["from before", &sum.to_string()])
        };
        sum += number * 10;
        let markers = marker("before", &before) + &marker("sum", &sum.to_string());
        let cells = [
            markers,
            cell("", "row"),
            cell("", &(number * 10).to_string()),
        ];
        rows.push(row("", &cells));
    }
    let head = header(&(plain(&["what", "sum"]) + &retrieve("before", "")));
    let sums = retrieve("sum", &position("last-ending"));
    let end = footer(&row("", &[cell("", "to here"), cell("", &sums)]));
    let content = table("", &["72pt", "24pt"], &(head + &end + &body(&rows)));
    let job = Job::new();
    let pages = on_pages(&job, (96, 72), &content);
    assert_eq!(messages(&job), [""; 0]);
    // Six lines on a page: one is of the footer, and one of the header on the first page,
    // but two on the others.
    let expected = [
        "what|sum|row|10|row|20|row|30|row|40|to here|100",
        "what|sum|from before|100|row|50|row|60|row|70|to here|280",
        "what|sum|from before|280|row|80|row|90|to here|450",
    ];
    assert_eq!(texts(&pages), expected);
    let second = places(&pages[1]);
    assert_eq!(
        second[2..4],
        [place("from before", 0, 12), place("100", 72, 12)]
    );
    assert_eq!(
        second[10..],
        [place("to here", 0, 60), place("280", 72, 60)]
    );
}

/// Without a marker there is nothing, and the header is as high as it is without.
#[test]
fn nothing_can_be_retrieved() {
    let head = |class: &str| {
        let retriever = retrieve(class, "");
        header(&row("", &[cell("", &format!("H{retriever}"))]))
    };
    let rows = body(&[marked("one", "a"), marked("two", "b")]);
    let content = table("", &["60pt"], &(head("other") + &rows));
    assert_eq!(on((60, 36), &content), ["H|a|b"]);
    // Neither those of the header itself nor those of the table count.
    let own = head("m").replace(
        "<fo:table-row >",
        &format!("<fo:table-row >{}", marker("m", "x")),
    );
    let all = marker("m", "y") + &own + &body(&[plain(&["a"])]);
    let content =
        table("", &["60pt"], &all).replace(r#"<fo:table-column column-width="60pt"/>"#, "");
    let content = content.replacen(
        &marker("m", "y"),
        &(marker("m", "y") + r#"<fo:table-column column-width="60pt"/>"#),
        1,
    );
    assert_eq!(on((60, 36), &content), ["H|a"]);
}

/// A whole header can come from a marker (6.7.3, 6.13.7), and its styles are those of the
/// table, not of the marker.
#[test]
fn a_whole_header_can_be_retrieved() {
    let whole = |text: &str| header(&plain(&[text]));
    let row = |text: &str, value: &str| {
        let content = marker("m", &whole(value));
        let content = content.replace("<fo:marker", r#"<fo:marker font-size="20pt""#);
        one_row("", &[content, cell("", text)])
    };
    let rows = body(&[row("1", "A"), row("2", "B"), row("3", "C")]);
    let content = table("", &["60pt"], &(retrieve("m", "") + &rows));
    // Three lines
    assert_eq!(on((60, 36), &content), ["A|1|2", "C|3"]);
}

/// The markers of a table in a cell count for the table around it, but not the other way
/// round. Its header retrieves its own.
#[test]
fn tables_in_tables() {
    let inner = |name: &str| {
        let head = header(&row("", &[cell("", &format!("h{}", retrieve("m", "")))]));
        let rows = body(&[
            marked(&format!("{name}1"), "x"),
            marked(&format!("{name}2"), "x"),
        ]);
        table("", &["60pt"], &(head + &rows))
    };
    let rows: Vec<_> = ["a", "b"]
        .iter()
        .map(|name| {
            row(
                "",
                &[format!("<fo:table-cell>{}</fo:table-cell>", inner(name))],
            )
        })
        .collect();
    let head = |name: &str| {
        let retriever = retrieve("m", &position(name));
        header(&row("", &[cell("", &format!("H{retriever}"))]))
    };
    let content = |name: &str| table("", &["60pt"], &(head(name) + &body(&rows)));
    // Four lines: the outer header, the inner one and two rows
    let first = on((60, 48), &content("first-starting"));
    assert_eq!(first, ["Ha1|ha1|x|x", "Hb1|hb1|x|x"]);
    let last = on((60, 48), &content("last-ending"));
    assert_eq!(last, ["Ha2|ha1|x|x", "Hb2|hb1|x|x"]);
    // With three lines both are broken.
    let broken = on((60, 36), &content("last-starting"));
    assert_eq!(broken, ["Ha1|ha1|x", "Ha2|ha2|x", "Hb1|hb1|x", "Hb2|hb2|x"]);
}

/// The room at a break is that for the longest marker. What needs less of it has a last row
/// that is higher, so that nothing is between the header and the rows.
#[test]
fn the_last_row_fills_the_room() {
    let head = cell(r##"background-color="#000001""##, &retrieve("m", ""));
    let rows = ["a", "b", "c", "dd dd"].map(|value| marked(value, "x"));
    let content = table("", &["18pt"], &(header(&row("", &[head])) + &body(&rows)));
    let job = Job::new();
    // The first header has one of three lines, the others two.
    let pages = on_pages(&job, (18, 36), &content);
    assert_eq!(messages(&job), [""; 0]);
    assert_eq!(texts(&pages), ["a|x|x", "c|x", "dd|dd|x"]);
    let backgrounds = |page: &PageArea| {
        let nodes = page.nodes.iter().filter_map(|node| match &node.kind {
            PageNodeKind::Block(d) if d.style.background.color == Color::rgb(0, 0, 1) => {
                Some(node.rect[3] / 1_000)
            }
            _ => None,
        });
        nodes.collect::<Vec<_>>()
    };
    let heights: Vec<_> = pages.iter().flat_map(backgrounds).collect();
    assert_eq!(heights, [12, 24, 24]);
    assert_eq!(places(&pages[1])[1], place("x", 0, 24));
}

/// Two markers of which one has more blocks and the other more text: the higher one counts.
#[test]
fn what_does_not_fit_is_reported() {
    let head = header(&row(
        "",
        &[format!(
            "<fo:table-cell>{}</fo:table-cell>",
            retrieve("m", "")
        )],
    ));
    // Three lines, but the shortest text
    let three = ["a", "b", "c"].map(|text| block("", text)).concat();
    let rows = [
        marked(&block("", "x"), "1"),
        marked(&three, "2"),
        marked(&block("", "hhhhhhhhhhhhhhh"), "3"),
    ];
    let content = table("", &["120pt"], &(head + &body(&rows)));
    let job = Job::new();
    // The header at a break has the room for one line.
    let pages = on_pages(&job, (120, 24), &content);
    assert_eq!(texts(&pages)[1], "a|b|c|2");
    let expected = "layout.content-overflow: the header of a table is 24pt higher with the \
                    markers that it retrieves here than the room for it";
    assert_eq!(messages(&job), [expected]);
}

/// A header that is as high as the page is not repeated, so that it retrieves nothing.
#[test]
fn a_header_that_is_not_repeated_retrieves_nothing() {
    let cells = [cell("", &format!("H{}", retrieve("m", "")))];
    let head = header(&(row("", &cells) + &plain(&["I"])));
    let content = table(
        "",
        &["60pt"],
        &(head + &body(&[marked("1", "a"), marked("2", "b")])),
    );
    let job = Job::new();
    let pages = on_pages(&job, (60, 24), &content);
    assert_eq!(texts(&pages), ["H|I", "a|b"]);
    let expected = [
        "layout.header-not-repeated: fo:retrieve-table-marker retrieves nothing in a header or \
         footer that is not repeated",
        "layout.header-not-repeated: the header and footer of a table are as high as a page or \
         higher and are not repeated",
    ];
    assert_eq!(messages(&job), expected);
}

/// `table-omit-header-at-break` and `table-omit-footer-at-break`: the header is only where
/// the table begins, the footer only where it ends. What the footer retrieves can be on a
/// page before.
#[test]
fn headers_and_footers_that_are_omitted_at_breaks() {
    let one = |name: &str| {
        row(
            "",
            &[cell("", &format!("R{}", retrieve("m", &position(name))))],
        )
    };
    let ends = header(&one("last-ending")) + &footer(&one("first-starting"));
    let mut rows: Vec<_> = (1..=3).map(|n| marked(&n.to_string(), "x")).collect();
    rows.extend((0..3).map(|_| plain(&["y"])));
    let omit = r#"table-omit-header-at-break="true" table-omit-footer-at-break="true""#;
    let content = table(omit, &["60pt"], &(ends + &body(&rows)));
    // Four lines on a page
    assert_eq!(on((60, 48), &content), ["R3|x|x|x", "y|y|y|R3"]);
}

/// Every id that is in a marker has its place where it is retrieved first.
#[test]
fn ids_and_references_in_what_is_retrieved() {
    let rows: Vec<_> = (1..=4)
        .map(|n| marked(&format!(r#"<fo:inline id="i{n}">{n}</fo:inline>"#), "x"))
        .collect();
    let here = r#"p<fo:page-number/>/<fo:page-number-citation ref-id="end"/>:"#;
    let head = header(&row(
        "",
        &[cell("", &format!("{here}{}", retrieve("m", "")))],
    ));
    let cited = (1..=4).map(|n| format!(r#"<fo:page-number-citation ref-id="i{n}"/>,"#));
    let cited = block(
        r#"break-before="page" id="end""#,
        &cited.collect::<String>(),
    );
    let content = table("", &["60pt"], &(head + &body(&rows))) + &cited;
    let job = Job::new();
    let tree = document(&[("a", 120, 36)], SAME, &content);
    let mut pages = Pages::default();
    let layout = DocumentLayout::new(&tree, job.services());
    layout.run(&mut pages).expect("test: laid out");
    // Those of the second and the fourth row are on no page. The line with the last page
    // comes later in the headers.
    let found: Vec<_> = (0..3).map(|page| pages.texts(page).join("|")).collect();
    assert_eq!(found, ["p1/3:1|x|x", "p2/3:3|x|x", "1,??,2,??,"]);
    assert_eq!(pages.id("i3").0, 2);
    let found = messages(&job);
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found.iter().all(|text| text.contains("is not on any page")));
}

/// 6.13.5 allows footnotes and before-floats in a marker. Which one is retrieved is known when
/// the breaks are chosen, so that they cannot go to an end of the page. Each stands in the
/// header of its own page, and an event tells so.
#[test]
fn footnotes_and_floats_in_what_is_retrieved() {
    let note = |n: usize| {
        format!(
            r#"<fo:footnote><fo:inline>*</fo:inline><fo:footnote-body><fo:block>N{n}</fo:block></fo:footnote-body></fo:footnote>"#
        )
    };
    let float =
        |n: usize| format!(r#"*<fo:float float="before"><fo:block>N{n}</fo:block></fo:float>"#);
    for (name, away) in [
        ("footnote", &note as &dyn Fn(usize) -> String),
        ("before-float", &float),
    ] {
        let rows: Vec<_> = (1..=4)
            .map(|n| marked(&format!("{n}{}", away(n)), "x"))
            .collect();
        let head = header(&row("", &[cell("", &format!("H{}", retrieve("m", "")))]));
        let content = table("", &["60pt"], &(head + &body(&rows)));
        let job = Job::new();
        // Two lines of the header and two rows
        let pages = on_pages(&job, (60, 48), &content);
        assert_eq!(texts(&pages), ["H1*|N1|x|x", "H3*|N3|x|x"], "{name}");
        let found = messages(&job);
        let expected = format!("a {name} is not allowed there");
        assert!(!found.is_empty());
        assert!(
            found.iter().all(|text| text.ends_with(&expected)),
            "{found:?}"
        );
    }
    // One of the header itself is a footnote of the page where the table begins.
    let head = header(&row(
        "",
        &[cell("", &format!("H{}{}", note(0), retrieve("m", "")))],
    ));
    let rows: Vec<_> = (1..=4).map(|n| marked(&n.to_string(), "x")).collect();
    let content = table("", &["60pt"], &(head + &body(&rows)));
    assert_eq!(on((60, 48), &content), ["H*1|x|x|N0", "H*3|x|x"]);
}

/// Collapsed borders beside retrieved rows are those of the rows that are on the page.
#[test]
fn collapsed_borders_of_retrieved_rows() {
    let line = |color: &str| format!(r#"border-bottom="2pt solid {color}""#);
    let of = |color: &str, text: &str| row("", &[cell(&line(color), text)]);
    let value = |n: usize| {
        let color = ["", "#000001", "#000002", "#000003"][n];
        row(
            "",
            &[
                marker("m", &of(color, &format!("h{n}"))),
                cell("", &format!("{n}")),
            ],
        )
    };
    let head = header(&retrieve("m", ""));
    let rows = body(&[value(1), value(2), value(3)]);
    let content = table(r#"border-collapse="collapse""#, &["60pt"], &(head + &rows));
    let job = Job::new();
    let tree = document(&[("a", 60, 26)], SAME, &content);
    let pages = job.pages(&tree);
    assert_eq!(messages(&job), [""; 0]);
    assert_eq!(texts(&pages), ["h1|1", "h2|2", "h3|3"]);
    for (number, page) in (1..).zip(&pages) {
        let found = grid_lines(&tree, page);
        // The line is between the header and the row: its middle is 13pt from the top.
        let color = Color::rgb(0, 0, number);
        let expected = (color, BorderStyle::Solid, [0, 12_000, 60_000, 14_000]);
        assert_eq!(found, [expected]);
        let lines = places(page);
        assert_eq!(lines[0].2, 0);
        assert_eq!(lines[1].2, 14);
    }
}

/// An area with a marker: its class and value, the fragment, the page, and whether it is the
/// first and the last one of its object
#[derive(Clone, Debug)]
struct Attached {
    class: usize,
    value: usize,
    fragment: usize,
    page: usize,
    is_first: bool,
    is_last: bool,
}

/// 6.13.7 word by word: the areas in the hierarchy are ranked, and the best one wins.
/// `areas` are in the order of the area tree.
fn chosen(
    areas: &[Attached],
    class: usize,
    (position, boundary): (&str, &str),
    (fragment, page): (usize, usize),
) -> Option<usize> {
    let is_in_scope = |area: &&Attached| {
        area.class == class
            && match boundary {
                "table" => area.fragment <= fragment,
                "table-fragment" => area.fragment == fragment,
                _ => area.fragment <= fragment && area.page == page,
            }
    };
    let areas: Vec<&Attached> = areas.iter().filter(is_in_scope).collect();
    // A greater rank is better, and of equal ranks the later one.
    let count = areas.len();
    let ranks = areas.iter().enumerate().map(|(at, area)| {
        let is_primary = area.fragment == fragment;
        let first = count - at;
        match position {
            "first-starting" if is_primary && area.is_first => (3, first),
            "first-starting" | "first-including-carryover" if is_primary => (2, first),
            "last-starting" if area.is_first => (3, at),
            "last-ending" if area.is_last => (3, at),
            _ => (1, at),
        }
    });
    let best = ranks.zip(&areas).max_by_key(|(rank, _)| *rank);
    best.map(|(_, area)| area.value)
}

fn below(rng: &mut Rng, end: u64) -> usize {
    usize::try_from(rng.below(end)).expect("test: a small number")
}

/// Random tables on pages with columns: every header and footer has what the areas on the
/// pages ask for. Where these are is read from the text of the rows.
#[test]
fn random_tables_retrieve_what_the_specification_says() {
    let mut rng = Rng(20);
    let mut fragments = 0;
    for round in 0..200 {
        let columns = below(&mut rng, 2) + 1;
        let height = 12 * (below(&mut rng, 6) + 5) as u32;
        let mut value = 0;
        // The number of lines of every row, and the class and value of its markers. Those of
        // the row are before that of its cell.
        let mut all: Vec<(usize, Vec<(usize, usize)>)> = Vec::new();
        let mut rows = Vec::new();
        for number in 0..below(&mut rng, 24) + 1 {
            let lines = [1, 1, 1, 2, 3, 7][below(&mut rng, 6)];
            let mut markers = Vec::new();
            let mut one = |rng: &mut Rng, classes: &[usize]| {
                let mut text = String::new();
                for &class in classes {
                    if below(rng, 3) == 0 {
                        value += 1;
                        markers.push((class, value));
                        text += &marker(["a", "b"][class], &value.to_string());
                    }
                }
                text
            };
            let in_row = one(&mut rng, &[0, 1]);
            let in_cell = one(&mut rng, &[0]);
            let in_block = one(&mut rng, &[1]);
            let text: Vec<_> = (0..lines).map(|line| format!("r{number}l{line}")).collect();
            let text = text.join("&#xA;");
            rows.push(row(
                "",
                &[
                    in_row,
                    format!(
                        r#"<fo:table-cell>{in_cell}<fo:block linefeed-treatment="preserve">{in_block}{text}</fo:block></fo:table-cell>"#
                    ),
                ],
            ));
            all.push((lines, markers));
        }
        let mut asked = Vec::new();
        let mut end = |rng: &mut Rng, name: &str| {
            let of = (POSITIONS[below(rng, 4)], BOUNDARIES[below(rng, 3)]);
            let class = below(rng, 2);
            asked.push((class, of));
            let attributes = format!(
                r#"{} retrieve-boundary-within-table="{}""#,
                position(of.0),
                of.1
            );
            let retriever = retrieve(["a", "b"][class], &attributes);
            row("", &[cell("", &format!("{name}{retriever}"))])
        };
        let content = header(&end(&mut rng, "H")) + &footer(&end(&mut rng, "F")) + &body(&rows);
        let content = table("", &["60pt"], &content);
        let job = Job::new();
        let pages = job.pages(&in_columns(columns as u32, (60, height), &content));
        assert_eq!(messages(&job), [""; 0], "{round}: {content}");

        // The lines of every fragment
        let mut found: Vec<(usize, Vec<String>)> = Vec::new();
        for (page, area) in pages.iter().enumerate() {
            for (text, _, _) in places(area) {
                if text.starts_with('H') {
                    found.push((page, Vec::new()));
                }
                let last = found.last_mut().expect("test: a header");
                last.1.push(text);
            }
        }
        let mut areas = Vec::new();
        for (fragment, (page, lines)) in found.iter().enumerate() {
            for (number, (count, markers)) in all.iter().enumerate() {
                let has = |line: usize| lines.contains(&format!("r{number}l{line}"));
                if (0..*count).any(has) {
                    areas.extend(markers.iter().map(|&(class, value)| Attached {
                        class,
                        value,
                        fragment,
                        page: *page,
                        is_first: has(0),
                        is_last: has(count - 1),
                    }));
                }
            }
        }
        for (fragment, (page, lines)) in found.iter().enumerate() {
            let ends = [("H", lines.first()), ("F", lines.last())];
            for ((name, line), &(class, of)) in ends.into_iter().zip(&asked) {
                let value = chosen(&areas, class, of, (fragment, *page));
                let mut expected = name.to_string();
                if let Some(value) = value {
                    let _ = write!(expected, "{value}");
                }
                let context = format!("{round}, {fragment}, {of:?}: {found:?}\n{content}");
                assert_eq!(line, Some(&expected), "{context}");
            }
            fragments += 1;
        }
    }
    assert!(fragments > 500, "{fragments}");
}

/// The same with whole rows in the markers, up to two of them, in tables with borders and
/// with cells that span rows: the header and the footer have these rows, and no two lines of
/// a page are over each other.
#[test]
fn random_tables_retrieve_whole_rows() {
    let mut rng = Rng(21);
    let mut fragments = 0;
    for round in 0..200 {
        let rng = &mut rng;
        let height = 12 * (below(rng, 6) + 9) as u32;
        // How many rows each marker has
        let mut sizes = vec![0];
        let mut rows = Vec::new();
        let count = below(rng, 24) + 1;
        for number in 0..count {
            let mut markers = String::new();
            for class in ["h", "f"] {
                let size = below(rng, 3);
                let value = sizes.len();
                let first = plain(&[&format!("{class}{value}"), ""]);
                let second = plain(&[&format!("{class}+"), ""]);
                markers += &marker(class, &[first, second][..size].concat());
                sizes.push(size);
            }
            let spans = below(rng, 3) == 0 && number + 1 < count;
            let mut cells = vec![markers, cell("", &format!("r{number}"))];
            // The cell of the row before can still be there.
            cells.push(format!(
                r#"<fo:table-cell number-rows-spanned="{}"><fo:block/></fo:table-cell>"#,
                if spans { 2 } else { 1 }
            ));
            rows.push((row("", &cells), spans));
        }
        for number in 1..rows.len() {
            if rows[number - 1].1 {
                let end = rows[number]
                    .0
                    .rfind("<fo:table-cell")
                    .expect("test: a cell");
                rows[number].0.truncate(end);
                rows[number].0 += "</fo:table-row>";
                rows[number].1 = false;
            }
        }
        let rows: Vec<_> = rows.into_iter().map(|(row, _)| row).collect();
        let last = position("last-starting");
        let ends = header(&(plain(&["H", ""]) + &retrieve("h", "")))
            + &footer(&(plain(&["F", ""]) + &retrieve("f", &last)));
        let model = [
            "",
            r#"border-collapse="collapse" border="2pt solid black""#,
            r#"border-collapse="collapse-with-precedence" border="1pt solid black""#,
        ];
        let content = table(
            model[below(rng, 3)],
            &["60pt", "20pt"],
            &(ends + &body(&rows)),
        );
        let job = Job::new();
        let pages = on_pages(&job, (80, height), &content);
        assert_eq!(messages(&job), [""; 0], "{round}: {content}");
        for page in &pages {
            let lines = places(page);
            let tops: Vec<_> = lines.iter().map(|line| line.2).collect();
            let context = format!("{round}: {lines:?}\n{content}");
            assert!(
                tops.windows(2).all(|two| two[1] >= two[0] + 12),
                "{context}"
            );
            assert!(
                tops.last().is_some_and(|top| top + 12 <= height as i32),
                "{context}"
            );
            let numbers = lines.iter().filter_map(|line| line.0.strip_prefix('r'));
            let numbers: Vec<usize> = numbers.map(|n| n.parse().expect("test: a row")).collect();
            let of = |name: &str, class: &str, value: usize| {
                let mut lines = vec![name.to_string()];
                lines.extend((0..sizes[value]).map(|at| match at {
                    0 => format!("{class}{value}"),
                    _ => format!("{class}+"),
                }));
                lines
            };
            // The first and the last row of the page have the markers.
            let (first, last) = (numbers[0], numbers[numbers.len() - 1]);
            let mut expected = of("H", "h", 2 * first + 1);
            expected.extend(numbers.iter().map(|number| format!("r{number}")));
            expected.extend(of("F", "f", 2 * last + 2));
            let found: Vec<_> = lines.into_iter().map(|line| line.0).collect();
            assert_eq!(found, expected, "{context}");
            fragments += 1;
        }
    }
    assert!(fragments > 300, "{fragments}");
}
