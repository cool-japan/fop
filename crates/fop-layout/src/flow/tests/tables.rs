//! Tables on pages: widths, spans, borders, backgrounds and heights
//!
//! Every character is 6pt wide and every line 12pt high.

use super::blocks::areas;
use super::lists::{place, places};
use super::text::{document, events, lines, Job, EDGE};
use crate::area::{LinkTarget, PageArea, PageNodeKind};
use crate::flow::block::Anchor;
use fop_core::style::BorderStyle;
use fop_core::FoTree;
use fop_types::Color;

pub(super) fn cell(attributes: &str, text: &str) -> String {
    format!("<fo:table-cell {attributes}><fo:block>{text}</fo:block></fo:table-cell>")
}

pub(super) fn row(attributes: &str, cells: &[String]) -> String {
    let cells = cells.concat();
    format!("<fo:table-row {attributes}>{cells}</fo:table-row>")
}

/// A row of cells without attributes
pub(super) fn plain(texts: &[&str]) -> String {
    let cells: Vec<_> = texts.iter().map(|text| cell("", text)).collect();
    row("", &cells)
}

pub(super) fn body(rows: &[String]) -> String {
    format!("<fo:table-body>{}</fo:table-body>", rows.concat())
}

/// A table with a fixed layout and columns of these widths
pub(super) fn table(attributes: &str, widths: &[&str], content: &str) -> String {
    let columns = widths.iter();
    let columns = columns.map(|width| format!(r#"<fo:table-column column-width="{width}"/>"#));
    let columns = columns.collect::<String>();
    format!(r#"<fo:table table-layout="fixed" {attributes}>{columns}{content}</fo:table>"#)
}

fn messages(job: &Job) -> Vec<String> {
    let events = job.events.take();
    events.iter().map(|event| event.message.clone()).collect()
}

/// The lines on the only page of a document without events: text, left end and top
fn first(content: &str) -> Vec<(String, i32, i32)> {
    let job = Job::new();
    let pages = job.pages(&document((200, 400), content));
    assert_eq!(messages(&job), [""; 0], "{content}");
    assert_eq!(pages.len(), 1);
    places(&pages[0])
}

fn lefts(content: &str) -> Vec<i32> {
    first(content)
        .into_iter()
        .map(|(_, left, _)| left)
        .collect()
}

/// A column with a container or a table of 50pt is 50pt wide, however long the text in them
/// is: 200 are left over in the ratio of 50 to 24.
#[test]
fn columns_have_the_widths_of_containers_and_tables_in_them() {
    let long = "aa bb cc dd ee ff gg hh";
    let container = format!(
        r#"<fo:block-container width="50pt"><fo:block>{long}</fo:block></fo:block-container>"#
    );
    let share = ["proportional-column-width(1)"];
    let inner = |widths: &[&str]| table(r#"width="50pt""#, widths, &body(&[plain(&[long])]));
    for content in [container, inner(&share), inner(&[])] {
        let content = format!(
            r#"<fo:table table-layout="auto"><fo:table-body><fo:table-row><fo:table-cell>{content}</fo:table-cell>{}</fo:table-row></fo:table-body></fo:table>"#,
            cell("", "text")
        );
        let right = first(&content).into_iter().find(|line| line.0 == "text");
        assert_eq!(right, Some(("text".into(), 50, 0)), "{content}");
    }
}

/// 6.7.4, 7.28.9, 7.28.13 and 5.10.4 (proportional-column-width)
#[test]
fn columns_have_the_widths_that_are_asked_for() {
    let four = body(&[plain(&["a", "b", "c", "d"])]);
    let fixed = |attributes: &str, widths: &[&str]| lefts(&table(attributes, widths, &four));
    // 200 - 50 - 50 = 100 for four shares
    let shares = [
        "50pt",
        "25%",
        "proportional-column-width(1)",
        "proportional-column-width(3)",
    ];
    assert_eq!(fixed(r#"width="200pt""#, &shares), [0, 50, 100, 125]);
    // Half of that, moved by 20
    let narrow = r#"width="100pt" start-indent="20pt""#;
    // 100 - 50 - 25 = 25; the cells inherit the indent (5.3.2), which refers to them.
    let table_of = |content: &str| {
        let content = content.replace("<fo:table-body>", r#"<fo:table-body start-indent="0pt">"#);
        lefts(&content)
    };
    let found = table_of(&table(narrow, &shares, &four));
    assert_eq!(found, [20, 70, 95, 101]);
    // Without a width the table is as wide as its columns, if they do not depend on it.
    assert_eq!(
        fixed("", &["30pt", "20pt", "30pt", "40pt"]),
        [0, 30, 50, 80]
    );
    // Equal columns without fo:table-column
    assert_eq!(fixed(r#"width="100%""#, &[]), [0, 50, 100, 150]);
    // 6.7.3: a table without a width has the automatic layout, whatever is asked for.
    // Every column is as wide as its content, and no word is wider than 6.
    assert_eq!(fixed("", &[]), [0, 6, 12, 18]);
    assert_eq!(fixed(r#"width="50%""#, &[]), [0, 25, 50, 75]);

    let repeated = r#"<fo:table-column column-width="30pt" number-columns-repeated="3"/><fo:table-column column-width="proportional-column-width(1)"/>"#;
    let content = format!("{repeated}{four}");
    assert_eq!(lefts(&table("", &[], &content)), [0, 30, 60, 90]);
    // 7.28.9: a width for more than one column is ignored, and each of them can have an
    // object of its own (the number of the next one is 1 more, 7.28.8).
    let spanned = r#"<fo:table-column column-width="60pt" number-columns-spanned="2"/><fo:table-column column-width="60pt"/><fo:table-column column-width="10pt" number-columns-repeated="2"/>"#;
    let content = format!("{spanned}{four}");
    let content = table(r#"width="200pt""#, &[], &content);
    assert_eq!(lefts(&content), [0, 120, 180, 190]);
    // The numbers count, not the order.
    let numbered = r#"<fo:table-column column-number="2" column-width="70pt"/><fo:table-column column-number="1" column-width="10pt"/><fo:table-column column-number="3" column-width="20pt" number-columns-repeated="2"/>"#;
    let content = format!("{numbered}{four}");
    assert_eq!(lefts(&table("", &[], &content)), [0, 10, 80, 100]);

    // CSS 2.1, 17.5.2.1: the first row has widths for the columns that have none, its
    // borders and padding included.
    let first = row(
        "",
        &[
            cell(r#"width="30pt" padding-end="6pt""#, "a"),
            cell("", "b"),
            cell("", "c"),
        ],
    );
    let second = plain(&["d", "e", "f"]);
    let found = lefts(&table(r#"width="200pt""#, &[], &body(&[first, second])));
    assert_eq!(found, [0, 36, 118, 0, 36, 118]);
}

/// CSS 2.1, 17.5.2.2: words that cannot be broken are the least that a column needs.
#[test]
fn columns_have_the_widths_of_their_content() {
    let auto = |attributes: &str, content: &str| {
        lefts(&format!("<fo:table {attributes}>{content}</fo:table>"))
    };
    let two = body(&[plain(&["aa", "bbbb"]), plain(&["aaaaa", "b"])]);
    // 30 for "aaaaa"
    assert_eq!(auto("", &two), [0, 30, 0, 30]);
    // "aaa aaa aaa" needs 18 to 66, "bb" 12, and 60 are there: two words in a line.
    let narrow = body(&[plain(&["aaa aaa aaa", "bb"])]);
    let block = |width: u32| {
        let end = 200 - width;
        let content =
            format!(r#"<fo:block end-indent="{end}pt"><fo:table>{narrow}</fo:table></fo:block>"#);
        first(&content.replace("<fo:table-body>", r#"<fo:table-body end-indent="0pt">"#))
    };
    assert_eq!(
        block(60),
        [
            place("aaa aaa", 0, 0),
            place("aaa", 0, 12),
            place("bb", 48, 0)
        ]
    );
    assert_eq!(block(200), [place("aaa aaa aaa", 0, 0), place("bb", 66, 0)]);
    // Padding is added: 5 + 12 + 5.
    let padded = body(&[row("", &[cell(r#"padding="5pt""#, "aa"), cell("", "b")])]);
    assert_eq!(auto("", &padded), [5, 22]);
    // A given width stays, and the cell over both columns makes the other one wider:
    // 60 - 20.
    let column = r#"<fo:table-column column-width="20pt"/><fo:table-column/><fo:table-column/>"#;
    let wide = row(
        "",
        &[
            cell(r#"number-columns-spanned="2""#, "aaaaaaaaaa"),
            cell("", "c"),
        ],
    );
    let content = format!("{column}{}", body(&[plain(&["a", "b", "c"]), wide]));
    assert_eq!(auto("", &content), [0, 20, 60, 0, 60]);
    // The content of a nested table counts: 6 + 24.
    let inner = format!("<fo:table>{}</fo:table>", body(&[plain(&["a", "bbbb"])]));
    let outer = format!("<fo:table-cell>{inner}</fo:table-cell>{}", cell("", "c"));
    assert_eq!(auto("", &body(&[row("", &[outer])])), [0, 6, 30]);
}

/// 5.10.4: the value of the column in which the cell begins
#[test]
fn cells_can_take_values_from_their_column() {
    let columns = r#"<fo:table-column column-width="60pt" text-align="end"/><fo:table-column column-width="60pt" text-align="center"/>"#;
    let taken = r#"text-align="from-table-column()""#;
    let rows = body(&[
        row("", &[cell(taken, "a"), cell(taken, "b")]),
        plain(&["c", "d"]),
    ]);
    let content = table("", &[], &format!("{columns}{rows}"));
    // 60 - 6; 60 + (60 - 6) / 2
    assert_eq!(lefts(&content), [54, 87, 0, 60]);
}

/// 7.28.13 and 7.28.14
#[test]
fn cells_span_columns_and_rows() {
    let content = body(&[
        row(
            "",
            &[
                cell(r#"number-columns-spanned="2""#, "aaaaaaaaaa"),
                cell("", "b"),
            ],
        ),
        row(
            "",
            &[
                cell(r#"number-rows-spanned="2""#, "c c c c"),
                cell("", "d"),
                cell("", "e"),
            ],
        ),
        plain(&["f", "g"]),
    ]);
    let content = table("", &["9pt", "51pt", "40pt"], &content);
    // The four lines of c need 48; the last of its rows gets what the others have not.
    let found = first(&format!("{content}<fo:block>x</fo:block>"));
    let mut c: Vec<_> = (0..4).map(|n| place("c", 0, 12 + 12 * n)).collect();
    let mut expected = vec![place("aaaaaaaaaa", 0, 0), place("b", 60, 0)];
    expected.append(&mut c);
    expected.extend([
        place("d", 9, 12),
        place("e", 60, 12),
        place("f", 9, 24),
        place("g", 60, 24),
        place("x", 0, 60),
    ]);
    assert_eq!(found, expected);
}

/// 6.7.10: cells directly in a section, with `starts-row` and `ends-row`
#[test]
fn rows_can_be_implied() {
    let cells = [
        cell("", "a"),
        cell(r#"ends-row="true""#, "b"),
        cell("", "c"),
        cell(r#"starts-row="true""#, "d"),
        cell("", "e"),
    ];
    let content = table("", &["50pt", "50pt"], &body(&cells));
    assert_eq!(
        first(&content),
        [
            place("a", 0, 0),
            place("b", 50, 0),
            place("c", 0, 12),
            place("d", 0, 24),
            place("e", 50, 24),
        ]
    );
}

/// 7.28.5 and 6.7.3: half of the distance is on each side of every cell, and the other half
/// of that at the edge of the table is outside of the grid.
#[test]
fn separate_cells_have_edges_and_distances_of_their_own() {
    let attributes = r#"border="1pt solid black" padding="2pt""#;
    let cells = |ids: [&str; 2]| {
        let cell = |id: &str| cell(&format!(r#"id="{id}" {attributes}"#), id);
        row("", &ids.map(cell))
    };
    let content = body(&[cells(["a", "b"]), cells(["c", "d"])]);
    let separate = r#"border-collapse="separate" border-separation.inline-progression-direction="10pt" border-separation.block-progression-direction="6pt""#;
    let tree = document((200, 400), &table(separate, &["50pt", "60pt"], &content));
    let pages = Job::new().pages(&tree);
    // 5 + 1 + 2 = 8 from the left, 3 + 3 + 1 + 2 = 9 from above; a row is 12 + 2 * 6 high.
    let expected = [
        place("a", 8, 9),
        place("b", 58, 9),
        place("c", 8, 33),
        place("d", 58, 33),
    ];
    assert_eq!(places(&pages[0]), expected);
    let cells: Vec<_> = areas(&tree, &pages[0]);
    let cells = cells.into_iter().filter(|(id, _)| !id.is_empty());
    let area = |id: &str, edges: [i32; 4]| (id.into(), (edges.map(|e| e * 1_000), [false; 4]));
    assert_eq!(
        cells.collect::<Vec<_>>(),
        [
            area("a", [5, 6, 45, 24]),
            area("b", [55, 6, 105, 24]),
            area("c", [5, 30, 45, 48]),
            area("d", [55, 30, 105, 48]),
        ]
    );
}

/// Lines of a table on a page: colour, style, and left, top, right and bottom edge
pub(super) fn grid_lines(tree: &FoTree, page: &PageArea) -> Vec<(Color, BorderStyle, [i32; 4])> {
    let mut found = Vec::new();
    for node in &page.nodes {
        let PageNodeKind::Block(decoration) = &node.kind else {
            continue;
        };
        let source = node.node.and_then(|id| tree.get(id)).expect("test: a node");
        if source.data != fop_core::FoNodeData::Table {
            continue;
        }
        let [x, y, w, h] = node.rect;
        let rect = [x - EDGE, y - EDGE, x + w - EDGE, y + h - EDGE];
        let style = &decoration.style;
        let sides = &style.border.sides;
        let sides = [sides.before, sides.start];
        let side = sides.iter().find(|side| side.style != BorderStyle::None);
        if let Some(side) = side {
            found.push((side.color, side.style, rect));
        } else if style.background.color != Color::TRANSPARENT {
            found.push((style.background.color, BorderStyle::Solid, rect));
        }
    }
    found
}

/// CSS 2.1, 17.6.2: a line has its middle on the grid, half of it belongs to the cells on
/// each side, and what is outside of the grid is in the margin.
#[test]
fn collapsed_borders_are_lines_on_the_grid() {
    let inner = r#"border="2pt solid black""#;
    let cells = |texts: [&str; 2]| row("", &texts.map(|text| cell(inner, text)));
    let rows = body(&[cells(["a", "b"]), cells(["c", "d"])]);
    let attributes = r#"border-collapse="collapse" border="4pt solid red""#;
    let content = table(attributes, &["50pt", "50pt"], &rows);
    let content = format!("{content}<fo:block>x</fo:block>");
    let tree = document((200, 400), &content);
    let pages = Job::new().pages(&tree);
    // The first row: 2 above the grid, 2 below it, 12, and 1 of the line in the middle;
    // the second one: 1, 12 and 2; and 2 outside
    assert_eq!(
        places(&pages[0]),
        [
            place("a", 2, 4),
            place("b", 51, 4),
            place("c", 2, 18),
            place("d", 51, 18),
            place("x", 0, 34),
        ]
    );
    let line = |color, edges: [i32; 4]| (color, BorderStyle::Solid, edges.map(|e| e * 1_000));
    // The wider ones cover the ends of the narrower ones.
    assert_eq!(
        grid_lines(&tree, &pages[0]),
        [
            line(Color::BLACK, [49, 0, 51, 34]),
            line(Color::BLACK, [-2, 16, 102, 18]),
            line(Color::RED, [-2, 0, 2, 34]),
            line(Color::RED, [98, 0, 102, 34]),
            line(Color::RED, [-2, 0, 102, 4]),
            line(Color::RED, [-2, 30, 102, 34]),
        ]
    );
}

/// The colour, style and width of the line between two rows of one cell
fn between(attributes: &str, content: &str) -> Option<(Color, BorderStyle, i32)> {
    let tree = document((200, 400), &table(attributes, &["50pt"], content));
    let pages = Job::new().pages(&tree);
    let mut found = grid_lines(&tree, &pages[0]);
    assert!(found.len() < 2, "{found:?}");
    let (color, style, [_, top, _, bottom]) = found.pop()?;
    Some((color, style, bottom - top))
}

/// CSS 2.1, 17.6.2.1, and 7.28.1 for the model with precedence
#[test]
fn conflicts_of_borders_are_resolved() {
    let after = |border: &str| format!(r#"border-bottom="{border}""#);
    let before = |border: &str| format!(r#"border-top="{border}""#);
    let two = |first: &str, second: &str| {
        let rows = [row("", &[cell(first, "a")]), row("", &[cell(second, "b")])];
        body(&rows)
    };
    let line = |color, style, width: i32| Some((color, style, width * 1_000));
    let collapse = r#"border-collapse="collapse""#;
    let red_1 = after("1pt solid red");
    for (second, expected) in [
        // The wider one
        ("2pt dotted blue", line(Color::BLUE, BorderStyle::Dotted, 2)),
        // The style, if the widths are equal
        ("1pt double blue", line(Color::BLUE, BorderStyle::Double, 1)),
        ("1pt dashed blue", line(Color::RED, BorderStyle::Solid, 1)),
        // The first one, if all is equal
        ("1pt solid blue", line(Color::RED, BorderStyle::Solid, 1)),
        ("none", line(Color::RED, BorderStyle::Solid, 1)),
        // Hidden ones suppress all others.
        ("hidden", None),
    ] {
        let content = two(&red_1, &before(second));
        assert_eq!(between(collapse, &content), expected, "{second}");
    }
    assert_eq!(between(collapse, &two("", "")), None);

    // Cell, row, section
    let color = "1pt solid ";
    let part = |name: &str, side: String, content: &str| {
        format!("<fo:{name} {side}>{content}</fo:{name}>")
    };
    let cells = [cell(&after("1pt solid red"), "a"), cell("", "a")];
    for (cell_a, row_b, expected) in [
        (&cells[0], "blue", Color::RED),
        (&cells[1], "blue", Color::BLUE),
        (&cells[1], "", Color::rgb(0, 128, 0)),
    ] {
        let row_b = if row_b.is_empty() {
            String::new()
        } else {
            before(&format!("{color}{row_b}"))
        };
        let head = part(
            "table-body",
            after("1pt solid green"),
            &row("", std::slice::from_ref(cell_a)),
        );
        let content = head + &body(&[row(&row_b, &[cell("", "b")])]);
        let expected = line(expected, BorderStyle::Solid, 1);
        assert_eq!(between(collapse, &content), expected);
    }

    // The greater precedence wins over the width.
    let weak = r#"border-bottom="5pt solid red" border-after-precedence="1""#;
    let strong = r#"border-top="1pt solid blue" border-before-precedence="7""#;
    let content = two(weak, strong);
    let by_precedence = r#"border-collapse="collapse-with-precedence""#;
    let found = between(by_precedence, &content);
    assert_eq!(found, line(Color::BLUE, BorderStyle::Solid, 1));
    let found = between(collapse, &content);
    assert_eq!(found, line(Color::RED, BorderStyle::Solid, 5));
}

/// The backgrounds in the order in which they are painted, with their edges in points
fn backgrounds(content: &str) -> Vec<(Color, [i32; 4])> {
    let pages = Job::new().pages(&document((200, 400), content));
    let nodes = pages[0].nodes.iter();
    let found = nodes.filter_map(|node| match &node.kind {
        PageNodeKind::Block(decoration) => {
            let color = decoration.style.background.color;
            let [x, y, w, h] = node.rect.map(|length| length / 1_000);
            let rect = [x - 10, y - 10, x + w - 10, y + h - 10];
            (color != Color::TRANSPARENT).then_some((color, rect))
        }
        _ => None,
    });
    found.collect()
}

/// CSS 2.1, 17.5.1: table, column, section, row and cell lie on each other in this order.
#[test]
fn backgrounds_lie_on_each_other() {
    let colored = |color: &str| format!(r#"background-color="{color}""#);
    let content = |column: &str, attributes: &str| {
        let row = row(
            &colored("#000004"),
            &[cell(&colored("#000005"), "a a"), cell("", "b")],
        );
        let columns = format!(
            r#"<fo:table-column column-width="20pt" {column}/><fo:table-column column-width="30pt"/>"#
        );
        let body = format!(
            "<fo:table-body {}>{row}</fo:table-body>",
            colored("#000003")
        );
        let attributes = format!("{} {attributes}", colored("#000001"));
        table(&attributes, &[], &format!("{columns}{body}"))
    };
    let color = |n: u8| Color::rgb(0, 0, n);
    // "a a" is 18pt wide.
    let all = [0, 0, 50, 12];
    let first = [0, 0, 20, 12];
    assert_eq!(
        backgrounds(&content(&colored("#000002"), "")),
        [
            (color(1), all),
            (color(2), first),
            (color(3), all),
            (color(4), all),
            (color(5), first),
        ]
    );
    assert_eq!(
        backgrounds(&content("", "")),
        [
            (color(1), all),
            (color(3), all),
            (color(4), all),
            (color(5), first)
        ]
    );
    // Between separate cells there is only that of the table (17.6.1). It is also in the
    // half of the distance that is outside of the grid (6.7.3).
    let separate = r#"border-collapse="separate" border-separation="4pt" width="50pt""#;
    let all = [-2, 0, 52, 32];
    // "a" and "a" are in two lines now: 2 + 24 + 2
    let first = [2, 4, 18, 28];
    let second = [22, 4, 48, 28];
    assert_eq!(
        backgrounds(&content(&colored("#000002"), separate)),
        [
            (color(1), all),
            (color(2), first),
            (color(3), first),
            (color(4), first),
            (color(5), first),
            (color(3), second),
            (color(4), second),
        ]
    );
}

/// 7.14.4 and CSS 2.1, 17.5.3: heights are the least that a row has.
#[test]
fn rows_and_cells_have_heights() {
    let content = |of_row: &str, of_cell: &str| {
        let rows = body(&[
            row(of_row, &[cell(of_cell, "a"), cell("", "b b")]),
            plain(&["c", "d"]),
        ]);
        let found = first(&table("", &["50pt", "10pt"], &rows));
        // Where a and c are
        [found[0].2, found[3].2]
    };
    assert_eq!(content("", ""), [0, 24]);
    assert_eq!(content(r#"height="60pt""#, ""), [0, 60]);
    assert_eq!(content(r#"height="15pt""#, ""), [0, 24]);
    assert_eq!(
        content(r#"block-progression-dimension.minimum="40pt""#, ""),
        [0, 40]
    );
    assert_eq!(content("", r#"height="60pt""#), [0, 60]);
    // The height of a cell is that of its content.
    assert_eq!(content("", r#"height="60pt" padding="3pt""#), [3, 66]);
    assert_eq!(
        content(r#"height="60pt""#, r#"display-align="center""#),
        [24, 60]
    );
    assert_eq!(
        content(r#"height="60pt""#, r#"display-align="after""#),
        [48, 60]
    );
    let padded = r#"display-align="after" padding-after="5pt""#;
    assert_eq!(content(r#"height="60pt""#, padded), [43, 60]);

    // 7.14.5: baselines in one row
    let baseline = r#"relative-align="baseline""#;
    let high = format!(
        r#"<fo:table-cell {baseline}><fo:block line-height="20pt">b</fo:block></fo:table-cell>"#
    );
    let rows = body(&[row("", &[cell(baseline, "a"), high])]);
    // The line is 8 higher, 4 of it above the text.
    let found = first(&table("", &["50pt", "50pt"], &rows));
    assert_eq!(found, [place("a", 0, 4), place("b", 50, 0)]);
}

/// 7.28.10: `hide` leaves out borders and background, not the room.
#[test]
fn empty_cells_can_be_hidden() {
    let content = |value: &str| {
        let style = r#"background-color="red" padding="6pt""#;
        let cells = [cell(style, "a"), cell(style, "")];
        let attributes = format!(r#"border-collapse="separate" empty-cells="{value}""#);
        backgrounds(&table(
            &attributes,
            &["50pt", "50pt"],
            &body(&[row("", &cells)]),
        ))
    };
    let shown = [(Color::RED, [0, 0, 50, 24]), (Color::RED, [50, 0, 100, 24])];
    assert_eq!(content("show"), shown);
    assert_eq!(content("hide"), shown[..1]);
}

/// 7.28.10: a row is as if it had `display: none` if all of its cells hide that they are
/// empty. What is bound to it is kept.
#[test]
fn rows_of_hidden_cells_are_left_out() {
    let hide = r#"empty-cells="hide""#;
    let unseen = |text: &str| cell(&format!(r#"{hide} visibility="hidden""#), text);
    let rows = |middle: [String; 2]| {
        let high = row(r#"id="gone" height="30pt""#, &middle);
        let tall = [cell(r#"number-rows-spanned="3""#, "a"), cell("", "b")];
        let next = [cell(hide, ""), cell(hide, "")];
        let rows = [
            row("", &tall),
            row("", &[cell(hide, "")]),
            row("", &[cell("", "c")]),
        ];
        body(&[plain(&["x", "y"]), high, row("", &next)]) + &body(&rows)
    };
    let separate = r#"border-collapse="separate""#;
    let places_of = |attributes: &str, middle: [String; 2]| {
        first(&table(attributes, &["50pt", "50pt"], &rows(middle)))
    };
    // The empty row beside "a" is not left out: "a" is in it. It has no height of its own.
    let expected = |down: i32| {
        [
            place("x", 0, 0),
            place("y", 50, 0),
            place("a", 0, 12 + down),
            place("b", 50, 12 + down),
            place("c", 50, 24 + down),
        ]
    };
    let two = [cell(hide, ""), cell(hide, "")];
    assert_eq!(places_of(separate, two.clone()), expected(0));
    // Text that is hidden cannot be seen either.
    let hidden = [cell(hide, ""), unseen("word")];
    assert_eq!(places_of(separate, hidden), expected(0));
    // One cell that shows its borders is enough, and collapsed borders know no empty cells.
    let shown = [cell(hide, ""), cell("", "")];
    assert_eq!(places_of(separate, shown), expected(30));
    assert_eq!(places_of("", two.clone()), expected(30));

    let content = table(separate, &["50pt", "50pt"], &rows(two));
    let tree = document((200, 400), &content);
    let gone = tree
        .iter()
        .find(|(_, node)| node.id.as_deref() == Some("gone"));
    let gone = gone.expect("test: the row").0;
    let boxes = Job::new().boxes(&tree, 200_000);
    let mut anchors = (0..boxes.len()).filter_map(|n| boxes.get(n));
    assert!(anchors.any(|item| (item.payload.anchors.iter())
        .any(|bound| bound.anchor == Anchor::Id(gone))
        || item.payload.frame.anchors.contains(&Anchor::Id(gone))));
}

/// 7.30.17 and CSS2, 17.5.5: a row that collapses is taken away with its space. Cells that span
/// it are lower, and the columns have the same widths.
#[test]
fn rows_can_collapse() {
    let collapse = r#"visibility="collapse""#;
    let high = r#"number-rows-spanned="3""#;
    for model in ["", r#"border-collapse="separate""#] {
        let rows = body(&[
            row(
                collapse,
                &[cell(r#"width="30pt""#, "a"), cell(r#"width="40pt""#, "b")],
            ),
            row("", &[cell(high, "c"), cell("", "d")]),
            row(collapse, &[cell("", "e")]),
            row("", &[cell("", "f")]),
            row("", &[cell("", "g"), cell("", "h")]),
        ]);
        let content = table(&format!(r#"width="70pt" {model}"#), &[], &rows);
        let expected = [
            place("c", 0, 0),
            place("d", 30, 0),
            place("f", 30, 12),
            place("g", 0, 24),
            place("h", 30, 24),
        ];
        assert_eq!(first(&content), expected, "{model}");
    }
    // The line around the table is where its last row ends now.
    let line = r#"border-collapse="collapse" border-after-style="solid" border-after-width="2pt""#;
    let rows = body(&[plain(&["a"]), row(collapse, &[cell("", "b")])]);
    let tree = document((200, 400), &table(line, &["50pt"], &rows));
    let pages = Job::new().pages(&tree);
    let found: Vec<_> = grid_lines(&tree, &pages[0])
        .into_iter()
        .map(|line| line.2)
        .collect();
    assert_eq!(found, [[0, 12_000, 50_000, 14_000]]);
    // The property is inherited, so that a table can lose all rows.
    let content = table(collapse, &["50pt"], &body(&[plain(&["a"])]));
    let content = content + "<fo:block>after</fo:block>";
    assert_eq!(first(&content), [place("after", 0, 0)]);
}

/// 7.30.17 and CSS 2.1, 17.5.5: a column that collapses is taken away with its cells and its
/// space. Those that are left have the widths that they are given, and cells that span it are
/// narrower.
#[test]
fn columns_can_collapse() {
    let column = |width: &str, attributes: &str| {
        format!(r#"<fo:table-column column-width="{width}" {attributes}/>"#)
    };
    let gone = r#"visibility="collapse""#;
    let wide = r#"number-columns-spanned="2""#;
    let columns = column("20pt", "") + &column("30pt", gone) + &column("60pt", "");
    let rows = body(&[
        plain(&["a", "b", "c"]),
        row("", &[cell(wide, "d d d"), cell("", "e")]),
        row("", &[cell("", "f"), cell(wide, "g g g")]),
        // It starts in the column that is gone.
        row("", &[cell(r#"column-number="2""#, "h"), cell("", "i")]),
    ]);
    let expected = [
        place("a", 0, 0),
        place("c", 20, 0),
        // 20 is wide enough for "d d" with 18, and not for more.
        place("d d", 0, 12),
        place("d", 0, 24),
        place("e", 20, 12),
        place("f", 0, 36),
        place("g g g", 20, 36),
        place("i", 20, 48),
    ];
    for model in ["", r#"border-collapse="separate""#] {
        for width in ["", r#"width="110pt""#] {
            let content = table(
                &format!("{model} {width}"),
                &[],
                &format!("{columns}{rows}"),
            );
            assert_eq!(first(&content), expected, "{model} {width}");
        }
    }
    // What a column with a share would have had is there for the others.
    let shares = column("proportional-column-width(1)", "")
        + &column("proportional-column-width(2)", gone)
        + &column("proportional-column-width(3)", "");
    let three = body(&[plain(&["a", "b", "c"])]);
    let content = table(r#"width="200pt""#, &[], &format!("{shares}{three}"));
    assert_eq!(first(&content), [place("a", 0, 0), place("c", 50, 0)]);
    // The line between two columns is that of their cells, one that is gone has none.
    let line = r#"border-collapse="collapse""#;
    let after = r#"border-end-style="solid" border-end-width="4pt""#;
    let before = r#"border-start-style="solid" border-start-width="2pt""#;
    let cells = [cell("", "a"), cell(after, "b"), cell(before, "c")];
    let content = columns.clone() + &body(&[row("", &cells)]);
    let tree = document((200, 400), &table(line, &[], &content));
    let pages = Job::new().pages(&tree);
    let lines = grid_lines(&tree, &pages[0]);
    let lines: Vec<_> = lines.into_iter().map(|line| line.2).collect();
    assert_eq!(lines, [[19_000, 0, 21_000, 12_000]]);
    // A table can lose all columns, and by itself all rows.
    let all = column("50pt", gone) + &body(&[plain(&["a"])]);
    let content = table("", &[], &all) + "<fo:block>after</fo:block>";
    assert_eq!(first(&content), [place("after", 0, 0)]);
}

/// 7.15.6 and CSS 2.1, 17.5.3: the height of a table is the least that it has. What its rows
/// lack goes to the last one of its body.
#[test]
fn tables_have_heights() {
    let after = "<fo:block>after</fo:block>";
    let part = |name: &str, text: &str| {
        let row = plain(&[text]);
        format!("<fo:table-{name}>{row}</fo:table-{name}>")
    };
    let content = |attributes: &str| {
        let end = row("", &[cell(r#"display-align="after""#, "b")]);
        let parts = part("header", "h") + &part("footer", "f") + &body(&[plain(&["a"]), end]);
        let found = first(&(table(attributes, &["50pt"], &parts) + after));
        let of = |name: &str| found.iter().find(|line| line.0 == name).map(|line| line.2);
        ["h", "a", "b", "f", "after"].map(|name| of(name).unwrap_or(-1))
    };
    assert_eq!(content(""), [0, 12, 24, 36, 48]);
    assert_eq!(content(r#"height="100pt""#), [0, 12, 76, 88, 100]);
    let minimum = r#"block-progression-dimension.minimum="60pt""#;
    assert_eq!(content(minimum), [0, 12, 36, 48, 60]);
    // It is never less high than its rows.
    assert_eq!(content(r#"height="30pt""#), [0, 12, 24, 36, 48]);
    // The page is 400 high.
    assert_eq!(content(r#"height="50%""#), [0, 12, 176, 188, 200]);
    // The height is that of the content: the borders of the table are outside of it.
    let separate = r#"border-collapse="separate" border="5pt solid" height="100pt""#;
    assert_eq!(content(separate), [5, 17, 81, 93, 110]);
    // In a container with a height of 200, half of that
    let half = table(r#"height="50%""#, &["50pt"], &body(&[plain(&["a"])]));
    let container =
        format!(r#"<fo:block-container height="200pt">{half}{after}</fo:block-container>"#);
    assert_eq!(
        first(&container),
        [place("a", 0, 0), place("after", 0, 100)]
    );
    // The height of a block is not given, so that nobody knows how much a part of it is.
    let block = format!("<fo:block>{half}</fo:block>{after}");
    assert_eq!(first(&block), [place("a", 0, 0), place("after", 0, 12)]);
    // Cells that span rows are laid out together.
    let high = r#"number-rows-spanned="2""#;
    let rows = body(&[row("", &[cell(high, "a"), cell("", "b")]), plain(&["c"])]);
    let spanned = table(r#"height="80pt""#, &["50pt", "50pt"], &rows) + after;
    let expected = [
        place("a", 0, 0),
        place("b", 50, 0),
        place("c", 50, 12),
        place("after", 0, 80),
    ];
    assert_eq!(first(&spanned), expected);
}

/// 6.7.2 and 6.7.4
#[test]
fn tables_can_have_a_caption() {
    let content = |attributes: &str| {
        let table = table("", &["50pt"], &body(&[plain(&["a"])]));
        let caption = r#"<fo:table-caption><fo:block>caption</fo:block></fo:table-caption>"#;
        format!(r#"<fo:table-and-caption {attributes}>{caption}{table}</fo:table-and-caption>"#)
    };
    let above = [place("caption", 0, 0), place("a", 0, 12)];
    assert_eq!(first(&content("")), above);
    let below = [place("a", 0, 0), place("caption", 0, 12)];
    assert_eq!(first(&content(r#"caption-side="after""#)), below);
    // The rest beside the table is 150. The text in it is centred as well: (50 - 6) / 2.
    let centred = [place("caption", 79, 0), place("a", 97, 12)];
    assert_eq!(first(&content(r#"text-align="center""#)), centred);

    let job = Job::new();
    let pages = job.pages(&document((200, 400), &content(r#"caption-side="start""#)));
    assert_eq!(places(&pages[0]), above);
    let expected = "a caption beside its table is not laid out yet; it is before the table";
    assert_eq!(messages(&job), [expected]);
}

/// Tables in cells and in lists, and lists in cells
#[test]
fn tables_can_be_nested() {
    let inner = table(
        "",
        &["20pt", "20pt"],
        &body(&[plain(&["b", "c"]), plain(&["d", "e"])]),
    );
    let in_cell = |content: &str| {
        let cells = [
            cell("", "a"),
            format!(r#"<fo:table-cell padding="2pt">{content}</fo:table-cell>"#),
        ];
        table(
            "",
            &["50pt", "80pt"],
            &body(&[row("", &cells), plain(&["f", "g"])]),
        )
    };
    let expected = [
        place("a", 0, 0),
        place("b", 52, 2),
        place("c", 72, 2),
        place("d", 52, 14),
        place("e", 72, 14),
        place("f", 0, 28),
        place("g", 50, 28),
    ];
    assert_eq!(first(&in_cell(&inner)), expected);

    let list = |content: &str| {
        format!(
            r#"<fo:list-block><fo:list-item><fo:list-item-label end-indent="label-end()"><fo:block>1</fo:block></fo:list-item-label><fo:list-item-body start-indent="body-start()">{content}</fo:list-item-body></fo:list-item></fo:list-block>"#
        )
    };
    // The body begins at 24. The cells are reference-areas, but they inherit the indent of
    // 24, which is reset here.
    let reset = inner.replace("<fo:table-body>", r#"<fo:table-body start-indent="0pt">"#);
    let expected = [
        place("1", 0, 0),
        place("b", 24, 0),
        place("c", 44, 0),
        place("d", 24, 12),
        place("e", 44, 12),
    ];
    assert_eq!(first(&list(&reset)), expected);
    let found = first(&in_cell(&list("<fo:block>x</fo:block>")));
    let expected = [
        place("a", 0, 0),
        place("1", 52, 2),
        place("x", 76, 2),
        place("f", 0, 16),
        place("g", 50, 16),
    ];
    assert_eq!(found, expected);
}

/// A link around a table is around the lines in all of its cells, those of the header
/// included, however the widths of the columns are found.
#[test]
fn links_lead_into_tables() {
    let rows = format!(
        "<fo:table-header>{}</fo:table-header>{}",
        plain(&["h"]),
        body(&[plain(&["a", "b"])])
    );
    for table in [
        table("", &["50pt", "50pt"], &rows),
        format!("<fo:table>{rows}</fo:table>"),
    ] {
        let content = format!(
            r#"<fo:block id="t"><fo:basic-link internal-destination="t">{table}</fo:basic-link></fo:block>"#
        );
        let pages = Job::new().pages(&document((200, 400), &content));
        let links = pages[0].nodes.iter().filter(
            |node| matches!(&node.kind, PageNodeKind::Link(LinkTarget::Id(id)) if &**id == "t"),
        );
        assert_eq!(links.count(), 3);
    }
}

/// The columns go from the right to the left.
#[test]
fn tables_from_right_to_left() {
    let content = body(&[plain(&["a", "b"])]);
    let content = table("", &["50pt", "30pt"], &content);
    let document = format!(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format" writing-mode="rl-tb"><fo:layout-master-set><fo:simple-page-master master-name="m" page-width="220pt" page-height="100pt" margin="10pt"><fo:region-body/></fo:simple-page-master></fo:layout-master-set><fo:page-sequence master-reference="m"><fo:flow flow-name="xsl-region-body" font-family="Courier" font-size="10pt" line-height="12pt">{content}</fo:flow></fo:page-sequence></fo:root>"#
    );
    let tree = fop_core::FoTreeBuilder::new().parse_str(&document);
    let pages = Job::new().pages(&tree.expect("test: a valid document"));
    // 200 - 6; 200 - 50 - 6
    let expected = [place("a", 194, 0), place("b", 144, 0)];
    assert_eq!(places(&pages[0]), expected);
}

/// Errors in the grid leave no cell out.
#[test]
fn errors_in_the_grid_are_reported() {
    let report = |content: &str| {
        let job = Job::new();
        let pages = job.pages(&document((200, 400), content));
        let ids: Vec<_> = job.events.take();
        let ids = ids.into_iter().map(|event| {
            assert!(event.location.is_some(), "{}", event.message);
            (event.id.as_str().to_string(), event.message.clone())
        });
        (places(&pages[0]), ids.collect::<Vec<_>>())
    };
    let structure = |text: &str| ("layout.table-structure".to_string(), text.to_string());

    // The second cell for column 1 is moved behind the first one.
    let double = body(&[row("", &[cell("", "a"), cell(r#"column-number="1""#, "b")])]);
    let (found, messages) = report(&table("", &["50pt", "50pt"], &double));
    assert_eq!(found, [place("a", 0, 0), place("b", 50, 0)]);
    let text = "a cell for column 1 would overlap another one and is moved to column 2";
    assert_eq!(messages, [structure(text)]);

    // The third column has the mean width of the others, and all shrink from 150 to 100.
    let wide = body(&[plain(&["a", "b", "c"])]);
    let (found, messages) = report(&table(
        r#"width="100pt""#,
        &["proportional-column-width(1)"; 2],
        &wide,
    ));
    let text = "a cell reaches into column 3, but the table has 2 columns; the others get room \
                for it";
    assert_eq!(messages, [structure(text)]);
    let lefts: Vec<_> = found.iter().map(|(_, left, _)| *left).collect();
    assert_eq!(lefts, [0, 33, 66]);

    let long = body(&[
        row(
            "",
            &[cell(r#"number-rows-spanned="3""#, "a"), cell("", "b")],
        ),
        plain(&["c"]),
    ]);
    let (found, messages) = report(&table("", &["50pt", "50pt"], &long));
    assert_eq!(
        found,
        [place("a", 0, 0), place("b", 50, 0), place("c", 50, 12)]
    );
    let text = "a cell spans 3 rows, but 2 are left in its part of the table";
    assert_eq!(messages, [structure(text)]);

    let double = r#"<fo:table-column column-width="50pt"/><fo:table-column column-number="1" column-width="70pt"/>"#;
    let content = format!("{double}{}", body(&[plain(&["a", "b"])]));
    let (_, messages) = report(&table("", &[], &content));
    let text = "column 1 is declared twice; the last one counts";
    assert_eq!(messages[0], structure(text));

    // Columns that are wider than the page
    let (_, messages) = report(&table("", &["150pt", "80pt"], &body(&[plain(&["a", "b"])])));
    let text = "the columns of a table are 30pt wider than the area that it is in";
    assert_eq!(
        messages,
        [("layout.table-too-wide".to_string(), text.to_string())]
    );
}

/// Values without an effect and objects without a place are not dropped in silence.
#[test]
fn what_tables_cannot_do_is_reported() {
    let events = |content: &str| {
        let job = Job::new();
        let pages = job.pages(&document((200, 400), content));
        assert_eq!(lines(&pages[0]).len(), 1);
        let found = events(&job);
        found
            .into_iter()
            .map(|event| event.id.as_str().to_string())
            .collect::<Vec<_>>()
    };
    let one = body(&[plain(&["a"])]);
    let value = "fo.unsupported-property-value";
    // Only the last row grows, up to the height of a page.
    let height = |height: u32| table(&format!(r#"height="{height}pt""#), &["50pt"], &one);
    assert_eq!(events(&height(400)), [""; 0]);
    assert_eq!(events(&height(401)), [value]);
    // A maximum cannot make rows lower. One that is not reached is no reason for a message.
    let most = |most: &str| table(most, &["50pt"], &one);
    let part = "block-progression-dimension.maximum";
    assert_eq!(events(&most(&format!(r#"{part}="11pt""#))), [value]);
    assert_eq!(events(&most(&format!(r#"{part}="12pt""#))), [""; 0]);
    assert_eq!(events(&most(r#"height="5pt""#)), [""; 0]);
    let mode = r#"writing-mode="rl-tb""#;
    assert!(events(&table(mode, &["50pt"], &one)).contains(&value.to_string()));
}

/// A few attributes cannot ask for all memory, and the text is there nevertheless.
#[test]
fn the_number_of_columns_is_limited() {
    let columns = r#"<fo:table-column column-width="1pt" number-columns-repeated="10000" number-columns-spanned="10000"/>"#;
    let wide = r#"number-columns-spanned="10000""#;
    let rows = body(&[row(
        "",
        &[cell(wide, "a"), cell(wide, "b"), cell(wide, "c")],
    )]);
    let job = Job::new();
    let content = format!("{columns}{rows}");
    let pages = job.pages(&document(
        (200, 400),
        &table(r#"width="100%""#, &[], &content),
    ));
    let found: Vec<_> = places(&pages[0]).into_iter().map(|line| line.0).collect();
    assert_eq!(found, ["a", "b", "c"]);
    // The properties give no number above 10,000, so that the cells behind it are moved.
    let expected = [
        "100000000 columns are too many; a table can have 20000 of them",
        "a cell for column 10000 would overlap another one and is moved to column 10001",
        "a cell spans 10000 columns, but 1 are left; a table can have 20000 of them",
        "a cell for column 10000 would overlap another one and is moved to column 20001",
        "a cell reaches into column 20001, but the table has 20000 columns; the others get \
         room for it",
    ];
    let messages = messages(&job);
    assert_eq!(messages[..5], expected);
    // They are also wider than the page.
    assert_eq!(messages.len(), 6);
}
