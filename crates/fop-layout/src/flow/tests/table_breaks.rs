//! Tables that go on over several pages
//!
//! Every character is 6pt wide and every line 12pt high.

use super::breaks::{document as pages_of, words, SIDES};
use super::lists::{on_pages, place, places};
use super::tables::{body, cell, grid_lines, plain, row, table};
use super::text::Job;
use crate::area::page::{PageArea, PageNodeKind};
use fop_core::style::BorderStyle;
use fop_types::Color;

/// The words of each page, with one mark between the lines
fn texts(pages: &[PageArea]) -> Vec<String> {
    let of = |page| {
        let found: Vec<_> = places(page).into_iter().map(|(text, ..)| text).collect();
        found.join(" ")
    };
    pages.iter().map(of).collect()
}

fn events(job: &Job) -> Vec<(String, String)> {
    let events = job.events.take();
    let events = events.iter();
    events
        .map(|event| (event.id.as_str().to_string(), event.message.clone()))
        .collect()
}

/// The words of the pages of a document without events
fn on(size: (u32, u32), content: &str) -> Vec<String> {
    let job = Job::new();
    let pages = on_pages(&job, size, content);
    assert_eq!(events(&job), [], "{content}");
    texts(&pages)
}

fn header(rows: &[String]) -> String {
    format!("<fo:table-header>{}</fo:table-header>", rows.concat())
}

fn footer(rows: &[String]) -> String {
    format!("<fo:table-footer>{}</fo:table-footer>", rows.concat())
}

fn numbered(count: usize) -> Vec<String> {
    (1..=count).map(|n| plain(&[&n.to_string()])).collect()
}

/// 6.7.6, 6.7.7, 7.28.17 and 7.28.18: five lines on a page
#[test]
fn headers_and_footers_are_repeated() {
    // The footer comes before the body in the document.
    let all = header(&[plain(&["H"])]) + &footer(&[plain(&["F"])]) + &body(&numbered(7));
    let content = |attributes: &str| table(attributes, &["50pt"], &all);
    let found = on((100, 60), &content(""));
    assert_eq!(found, ["H 1 2 3 F", "H 4 5 6 F", "H 7 F"]);
    let found = on((100, 60), &content(r#"table-omit-header-at-break="true""#));
    assert_eq!(found, ["H 1 2 3 F", "4 5 6 7 F"]);
    // The last page needs a line for the footer.
    let found = on((100, 60), &content(r#"table-omit-footer-at-break="true""#));
    assert_eq!(found, ["H 1 2 3 4", "H 5 6 7 F"]);
    let neither = r#"table-omit-header-at-break="true" table-omit-footer-at-break="true""#;
    assert_eq!(on((100, 60), &content(neither)), ["H 1 2 3 4", "5 6 7 F"]);

    // The repeated ones stand at the edges of the table.
    let job = Job::new();
    let pages = on_pages(&job, (100, 60), &content(""));
    let last = [place("H", 0, 0), place("7", 0, 12), place("F", 0, 24)];
    assert_eq!(places(&pages[2]), last);
    // They have the background of their section on every page.
    let colored = content("").replace(
        "<fo:table-header>",
        r##"<fo:table-header background-color="#000001">"##,
    );
    let pages = on_pages(&Job::new(), (100, 60), &colored);
    for page in &pages {
        let nodes = page.nodes.iter().filter(|node| match &node.kind {
            PageNodeKind::Block(d) => d.style.background.color == Color::rgb(0, 0, 1),
            _ => false,
        });
        let rects: Vec<_> = nodes.map(|node| node.rect).collect();
        assert_eq!(rects, [[10_000, 10_000, 50_000, 12_000]]);
    }
}

/// Where a header leaves no room for the rows, it is a row like others.
#[test]
fn a_header_that_fills_the_page_is_not_repeated() {
    let heads: Vec<_> = ["A", "B", "C"].iter().map(|text| plain(&[text])).collect();
    let content = table("", &["50pt"], &(header(&heads) + &body(&numbered(3))));
    let job = Job::new();
    let pages = on_pages(&job, (100, 36), &content);
    assert_eq!(texts(&pages), ["A B C", "1 2 3"]);
    let text = "the header and footer of a table are as high as a page or higher and are not \
                repeated";
    let expected = ("layout.header-not-repeated".to_string(), text.to_string());
    assert_eq!(events(&job), [expected]);
    // With one more line it is.
    assert_eq!(on((100, 48), &content), ["A B C 1", "A B C 2", "A B C 3"]);
}

/// The cells of a row go on beside each other, below the header.
#[test]
fn a_row_can_be_higher_than_a_page() {
    let long = row(
        "",
        &[
            cell(r#"id="a""#, &words(0, 12)),
            cell(r#"id="b""#, &words(50, 3)),
            cell("", "x"),
        ],
    );
    let rows = header(&[plain(&["H"])]) + &body(&[long, plain(&["y"])]);
    let content = table("", &["18pt", "18pt", "18pt"], &rows);
    let job = Job::new();
    let pages = on_pages(&job, (100, 60), &content);
    assert_eq!(events(&job), []);
    let column = |first: usize, count: usize, left: i32| {
        let lines = (0..count).map(move |n| {
            let top = 12 + 12 * n as i32;
            place(&words(first + n, 1), left, top)
        });
        lines.collect::<Vec<_>>()
    };
    let head = vec![place("H", 0, 0)];
    let one = [
        head.clone(),
        column(0, 4, 0),
        column(50, 3, 18),
        vec![place("x", 36, 12)],
    ];
    assert_eq!(places(&pages[0]), one.concat());
    assert_eq!(places(&pages[1]), [head.clone(), column(4, 4, 0)].concat());
    assert_eq!(places(&pages[2]), [head.clone(), column(8, 4, 0)].concat());
    assert_eq!(places(&pages[3]), [head, vec![place("y", 0, 12)]].concat());
    assert_eq!(pages.len(), 4);
}

/// Three pages of 36pt would have the same lines as one high page.
#[test]
fn a_cell_over_several_rows_is_broken() {
    let few = r#"orphans="1" widows="1""#;
    let first = [
        cell(r#"number-rows-spanned="3""#, &words(0, 7)),
        cell("", &words(20, 2)),
    ];
    let rows = [
        row("", &first),
        plain(&[&words(30, 2)]),
        plain(&[&words(40, 2)]),
        plain(&["end"]),
    ];
    let content = |attributes: &str| table(attributes, &["18pt", "18pt"], &body(&rows));
    let job = Job::new();
    let pages = on_pages(&job, (100, 36), &content(few));
    assert_eq!(events(&job), []);
    let lines = |lines: &[(&str, i32, i32)]| {
        let lines = lines
            .iter()
            .map(|&(text, left, top)| place(text, left, top));
        lines.collect::<Vec<_>>()
    };
    let one = [
        ("000", 0, 0),
        ("001", 0, 12),
        ("002", 0, 24),
        ("020", 18, 0),
        ("021", 18, 12),
        ("030", 18, 24),
    ];
    assert_eq!(places(&pages[0]), lines(&one));
    let two = [
        ("003", 0, 0),
        ("004", 0, 12),
        ("005", 0, 24),
        ("031", 18, 0),
        ("040", 18, 12),
        ("041", 18, 24),
    ];
    assert_eq!(places(&pages[1]), lines(&two));
    assert_eq!(places(&pages[2]), lines(&[("006", 0, 0), ("end", 0, 12)]));

    // Two orphans and two widows: no row begins without a line in one of its cells, so that
    // only the lines beside the first row are on its page.
    let found = on((100, 36), &content(""));
    let expected = [
        "000 001 020 021",
        "002 003 030 031",
        "004 005 006 040 041",
        "end",
    ];
    assert_eq!(found, expected);
}

/// Two orphans in a cell move the row, although other cells could be broken.
#[test]
fn orphans_in_a_cell_move_the_row() {
    let last = row("", &[cell("", &words(0, 2)), cell("", "x")]);
    let content = table(
        "",
        &["18pt", "18pt"],
        &body(&[plain(&["1"]), plain(&["2"]), last]),
    );
    assert_eq!(on((100, 36), &content), ["1 2", "000 001 x"]);
    let free = content.replace("<fo:block>000", r#"<fo:block orphans="1" widows="1">000"#);
    assert_eq!(on((100, 36), &free), ["1 2 000 x", "001"]);
}

/// 7.20.3 to 7.20.6 on rows
#[test]
fn rows_have_keeps_and_breaks() {
    let rows = |attributes: [&str; 4]| {
        let rows = attributes.iter().zip(1..);
        let rows = rows.map(|(attributes, n)| {
            let text = format!("{n}a {n}b");
            row(attributes, &[cell(r#"orphans="1" widows="1""#, &text)])
        });
        table("", &["12pt"], &body(&rows.collect::<Vec<_>>()))
    };
    // Every row has two lines, and a page three.
    let size = (100, 36);
    let found = on(size, &rows([""; 4]));
    assert_eq!(found, ["1a 1b 2a", "2b 3a 3b", "4a 4b"]);
    let found = on(
        size,
        &rows(["", r#"keep-together.within-page="always""#, "", ""]),
    );
    assert_eq!(found, ["1a 1b", "2a 2b 3a", "3b 4a 4b"]);
    let found = on(size, &rows(["", r#"break-before="page""#, "", ""]));
    assert_eq!(found, ["1a 1b", "2a 2b 3a", "3b 4a 4b"]);
    let found = on(size, &rows(["", "", r#"break-after="page""#, ""]));
    assert_eq!(found, ["1a 1b 2a", "2b 3a 3b", "4a 4b"]);
    let found = on(size, &rows(["", r#"break-after="page""#, "", ""]));
    assert_eq!(found, ["1a 1b 2a", "2b", "3a 3b 4a", "4b"]);
    let found = on(
        (100, 60),
        &rows([
            "",
            r#"keep-with-next.within-page="always""#,
            r#"keep-together.within-page="always""#,
            "",
        ]),
    );
    // The break in the second row is no break after it.
    assert_eq!(found, ["1a 1b 2a", "2b 3a 3b 4a 4b"]);
}

/// 17.6.2 at a break: cells that end there keep their borders, and a cell that goes on has
/// one only if it is retained.
#[test]
fn collapsed_borders_at_page_breaks() {
    let bordered = r#"border="2pt solid black""#;
    let rows: Vec<_> = (1..=4)
        .map(|n| row("", &[cell(bordered, &n.to_string())]))
        .collect();
    let content = table(
        r#"border="2pt solid red" border-collapse="collapse""#,
        &["50pt"],
        &body(&rows),
    );
    // 1 + 3 * (1 + 12 + 1) + 1
    let tree = pages_of(
        &[("a", 100, 44)],
        r#"<fo:repeatable-page-master-reference master-reference="a"/>"#,
        &content,
    );
    let pages = Job::new().pages(&tree);
    let horizontal = |page: &PageArea| {
        let lines = grid_lines(&tree, page).into_iter();
        let lines = lines.filter(|(_, _, [left, _, right, _])| right - left > 2_000);
        lines
            .map(|(color, style, [left, top, right, bottom])| {
                assert_eq!((style, left, right), (BorderStyle::Solid, -1_000, 51_000));
                (color, top / 1_000, bottom / 1_000)
            })
            .collect::<Vec<_>>()
    };
    let line = |top| (Color::BLACK, top, top + 2);
    assert_eq!(
        horizontal(&pages[0]),
        [line(0), line(14), line(28), line(42)]
    );
    assert_eq!(horizontal(&pages[1]), [line(0), line(14)]);
    let tops: Vec<_> = places(&pages[1]).iter().map(|line| line.2).collect();
    assert_eq!(tops, [2]);

    // A cell of four lines on pages for two
    let broken = |attributes: &str| {
        let cells = [cell(&format!("{bordered} {attributes}"), "a b c d")];
        let content = table("", &["12pt"], &body(&[row("", &cells)]));
        let tree = pages_of(
            &[("a", 100, 28)],
            r#"<fo:repeatable-page-master-reference master-reference="a"/>"#,
            &content,
        );
        let pages = Job::new().pages(&tree);
        let of = |page: &PageArea| {
            let lines = grid_lines(&tree, page).into_iter();
            let lines = lines.map(|(_, _, rect)| rect.map(|edge| edge / 1_000));
            let lines = lines.filter(|[left, _, right, _]| right - left > 2);
            (lines.map(|rect| rect[1]).collect::<Vec<_>>(), places(page))
        };
        pages.iter().map(of).collect::<Vec<_>>()
    };
    // 2 + 24 and no line at the break, then no line and 24 + 2. The room for the outer half
    // of a line, 1, is at every break.
    let found = broken("");
    assert_eq!(
        found[0],
        (vec![0], vec![place("a", 1, 2), place("b", 1, 14)])
    );
    assert_eq!(
        found[1],
        (vec![25], vec![place("c", 1, 1), place("d", 1, 13)])
    );
    let retained =
        r#"border-after-width.conditionality="retain" border-before-width.conditionality="retain""#;
    let found = broken(retained);
    assert_eq!(
        found[0],
        (vec![0, 26], vec![place("a", 1, 2), place("b", 1, 14)])
    );
    assert_eq!(
        found[1],
        (vec![0, 26], vec![place("c", 1, 2), place("d", 1, 14)])
    );
}

/// 17.6.2 where a repeated header or footer meets a row that it does not stand beside in the
/// document: a line that is there only on this page has room as well.
#[test]
fn collapsed_borders_beside_repeated_headers_and_footers() {
    let found = |content: &str| {
        let content = table(r#"border-collapse="collapse""#, &["50pt"], content);
        let same = r#"<fo:repeatable-page-master-reference master-reference="a"/>"#;
        let tree = pages_of(&[("a", 100, 45)], same, &content);
        let pages = Job::new().pages(&tree);
        let of = |page: &PageArea| {
            let lines = grid_lines(&tree, page).into_iter();
            let lines = lines.map(|(_, _, rect)| [rect[1] / 1_000, rect[3] / 1_000]);
            let texts = places(page).into_iter().map(|(text, _, top)| (text, top));
            (lines.collect::<Vec<_>>(), texts.collect::<Vec<_>>())
        };
        pages.iter().map(of).collect::<Vec<_>>()
    };
    let at = |text: &str, top| (text.to_string(), top);

    // The line above the third row is 3 in it and 3 in the second one, or in the header.
    let mut rows = numbered(5);
    rows[2] = row("", &[cell(r#"border-top="6pt solid black""#, "3")]);
    let pages = found(&(header(&[plain(&["H"])]) + &body(&rows)));
    assert_eq!(
        pages,
        [
            (vec![], vec![at("H", 0), at("1", 12), at("2", 24)]),
            (vec![[12, 18]], vec![at("H", 0), at("3", 18), at("4", 30)]),
            // The room is there at every break.
            (vec![], vec![at("H", 0), at("5", 15)]),
        ]
    );

    let mut rows = numbered(4);
    rows[1] = row("", &[cell(r#"border-bottom="6pt solid black""#, "2")]);
    let pages = found(&(footer(&[plain(&["F"])]) + &body(&rows)));
    assert_eq!(
        pages,
        [
            (vec![[24, 30]], vec![at("1", 0), at("2", 12), at("F", 30)]),
            // The third row has room for the line above it.
            (vec![], vec![at("3", 3), at("4", 15), at("F", 27)]),
        ]
    );
}

/// The room for such a line shows no stripe of the page: the rows on both sides fill it with
/// their backgrounds.
#[test]
fn rows_fill_the_room_at_breaks() {
    let mut rows = numbered(5);
    rows[2] = row("", &[cell(r#"border-top="6pt solid black""#, "3")]);
    let content = header(&[plain(&["H"])]) + &body(&rows);
    let content = content
        .replace(
            "<fo:table-header>",
            r#"<fo:table-header background-color="red">"#,
        )
        .replace(
            "<fo:table-body>",
            r#"<fo:table-body background-color="blue">"#,
        );
    let content = table(r#"border-collapse="collapse""#, &["50pt"], &content);
    let pages = on_pages(&Job::new(), (100, 45), &content);
    let of = |page: &PageArea| {
        let nodes = page.nodes.iter();
        let found = nodes.filter_map(|node| match &node.kind {
            PageNodeKind::Block(d)
                if [Color::RED, Color::BLUE].contains(&d.style.background.color) =>
            {
                let [_, y, _, height] = node.rect;
                Some([y - 10_000, y - 10_000 + height].map(|edge| edge / 1_000))
            }
            _ => None,
        });
        found.collect::<Vec<_>>()
    };
    let found: Vec<_> = pages.iter().map(of).collect();
    // The second row has room for the line below it, which is not there.
    assert_eq!(found[0], [[0, 12], [12, 39]]);
    assert_eq!(found[1], [[0, 15], [15, 42]]);
    assert_eq!(found[2], [[0, 15], [15, 27]]);
}

/// A border of the table that is retained is wider than what the rows at a break have for
/// the lines beside them.
#[test]
fn retained_borders_have_room_at_breaks() {
    let retained = r#"border-collapse="collapse" border-top="6pt solid red" border-bottom="6pt solid red" border-before-width.conditionality="retain" border-after-width.conditionality="retain""#;
    let content = table(retained, &["50pt"], &body(&numbered(3)));
    let same = r#"<fo:repeatable-page-master-reference master-reference="a"/>"#;
    // 6 + 24 + 6, and one line less on the last page
    let tree = pages_of(&[("a", 100, 36)], same, &content);
    let pages = Job::new().pages(&tree);
    let of = |page: &PageArea| {
        let lines = grid_lines(&tree, page).into_iter();
        let lines = lines.map(|(_, _, rect)| [rect[1] / 1_000, rect[3] / 1_000]);
        let texts = places(page).into_iter().map(|line| line.2);
        (lines.collect::<Vec<_>>(), texts.collect::<Vec<_>>())
    };
    let found: Vec<_> = pages.iter().map(of).collect();
    assert_eq!(
        found,
        [
            (vec![[0, 6], [30, 36]], vec![6, 18]),
            (vec![[0, 6], [18, 24]], vec![6]),
        ]
    );
}

/// The lines around separate cells are open at a break unless they are retained, and the
/// padding goes with them.
#[test]
fn separate_borders_at_page_breaks() {
    let broken = |attributes: &str| {
        let attributes = format!(
            r#"border="1pt solid black" padding="1pt" orphans="1" widows="1" {attributes}"#
        );
        let cells = [cell(&attributes, "a b c d")];
        let separate = r#"border-collapse="separate""#;
        let content = table(separate, &["14pt"], &body(&[row("", &cells)]));
        let pages = on_pages(&Job::new(), (100, 28), &content);
        let of = |page: &PageArea| {
            let nodes = page.nodes.iter();
            let mut boxes = nodes.filter_map(|node| match &node.kind {
                PageNodeKind::Block(d)
                    if d.style.border.sides.before.style == BorderStyle::Solid =>
                {
                    let [_, y, _, height] = node.rect;
                    Some((d.open, (y - 10_000) / 1_000, height / 1_000))
                }
                _ => None,
            });
            let found = boxes.next().expect("test: a cell");
            assert!(boxes.next().is_none());
            (found, places(page).len())
        };
        pages.iter().map(of).collect::<Vec<_>>()
    };
    // Top, right, bottom, left
    let (above, below) = ([true, false, false, false], [false, false, true, false]);
    assert_eq!(broken(""), [((below, 0, 26), 2), ((above, 0, 26), 2)]);
    let retained = r#"border-after-width.conditionality="retain" border-before-width.conditionality="retain" padding-after.conditionality="retain" padding-before.conditionality="retain""#;
    let whole = [false; 4];
    assert_eq!(broken(retained), [((whole, 0, 28), 2), ((whole, 0, 28), 2)]);
}

/// The rest of a table is as wide as its new page, with every line broken again.
#[test]
fn tables_on_pages_of_different_widths() {
    let long = row("", &[cell("", "x"), cell("", &words(0, 12))]);
    let rows = header(&[plain(&["h", &words(90, 2)])]) + &body(&[long]);
    let widths = ["20%", "proportional-column-width(1)"];
    let content = table("", &widths, &rows);
    // 80 and 40 for the second column: three words and one
    let tree = pages_of(&[("a", 100, 48), ("b", 50, 60)], SIDES, &content);
    let job = Job::new();
    let pages = job.pages(&tree);
    assert_eq!(events(&job), []);
    let one = [
        place("h", 0, 0),
        place("090 091", 20, 0),
        place("x", 0, 12),
        place("000 001 002", 20, 12),
        place("003 004 005", 20, 24),
        place("006 007 008", 20, 36),
    ];
    assert_eq!(places(&pages[0]), one);
    // The header has two lines here.
    let two = [
        place("h", 0, 0),
        place("090", 10, 0),
        place("091", 10, 12),
        place("009", 10, 24),
        place("010", 10, 36),
        place("011", 10, 48),
    ];
    assert_eq!(places(&pages[1]), two);
    assert_eq!(pages.len(), 2);
}

/// Both tables repeat their headers.
#[test]
fn nested_tables_are_broken() {
    let inner_rows = header(&[plain(&["h"])]) + &body(&numbered(5));
    let inner = table("", &["12pt"], &inner_rows);
    let cells = [
        cell(r#"orphans="1" widows="1""#, "a b c d"),
        format!("<fo:table-cell>{inner}</fo:table-cell>"),
    ];
    let rows = header(&[plain(&["H"])]) + &body(&[row("", &cells), plain(&["z"])]);
    let content = table("", &["6pt", "20pt"], &rows);
    let found = on((100, 48), &content);
    assert_eq!(found, ["H a b c h 1 2", "H d h 3 4", "H h 5 z"]);
}

/// Borders and captions of a table that ends on the next page
#[test]
fn a_caption_stays_in_front_of_its_table() {
    let inner = table("", &["50pt"], &body(&numbered(3)));
    let content = |keep: &str| {
        format!(
            r#"<fo:block>x</fo:block><fo:table-and-caption><fo:table-caption {keep}><fo:block>cap</fo:block></fo:table-caption>{inner}</fo:table-and-caption>"#
        )
    };
    assert_eq!(on((100, 24), &content("")), ["x cap", "1 2", "3"]);
}
