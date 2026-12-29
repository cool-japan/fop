//! Pages with several columns and `span="all"`: where everything is on finished pages
//!
//! Courier 10pt is 6pt wide in every character, and lines are 12pt high. The page is 10pt
//! larger than its body on all sides. A body of 132pt has two columns of 60pt with 12pt
//! between them, so ten characters have room in a line, and the second column begins at
//! 10 + 60 + 12 = 82pt.

use super::blocks::assert_linear;
use super::containers::{at, boxes, starts};
use super::references::{
    before, document, event, events, quiet, sequence, with_last, with_masters, Pages,
};
use crate::area::page::{LinkTarget, PageNodeKind};
use fop_core::FoTree;

/// A body with two columns
const TWO: &str = r#"<fo:region-body column-count="2" column-gap="12pt"/>"#;

fn columns(height: u32, content: &str) -> FoTree {
    document((132, height), TWO, &sequence("", "", content))
}

fn block(content: &str) -> String {
    with("", content)
}

fn with(attributes: &str, content: &str) -> String {
    format!("<fo:block {attributes}>{content}</fo:block>")
}

/// Blocks of one line with these numbers
fn blocks(numbers: std::ops::RangeInclusive<u32>) -> String {
    numbers.map(|number| block(&number.to_string())).collect()
}

fn note(mark: &str, line: &str) -> String {
    format!("<fo:footnote><fo:inline>{mark}</fo:inline><fo:footnote-body><fo:block>{line}</fo:block></fo:footnote-body></fo:footnote>")
}

/// The lines of a column: their texts, its left end, and the top of the first one
fn column(texts: &[&str], left: f64, top: f64) -> Vec<(String, f64, f64)> {
    let lines = texts.iter().enumerate();
    lines
        .map(|(number, text)| at(text, left, top + 12.0 * number as f64))
        .collect()
}

fn every_page(pages: &Pages) -> Vec<Vec<(String, f64, f64)>> {
    (0..pages.pages.len())
        .map(|page| starts(pages, page))
        .collect()
}

/// A column goes on in the next one, and the last one of a page on the next page. Nothing
/// follows the last lines, so their columns are filled one after the other.
#[test]
fn columns_are_filled_one_after_the_other() {
    let pages = quiet(&columns(36, &blocks(1..=8)));
    let first = [
        column(&["1", "2", "3"], 10.0, 10.0),
        column(&["4", "5", "6"], 82.0, 10.0),
    ];
    let second = column(&["7", "8"], 10.0, 10.0);
    assert_eq!(every_page(&pages), [first.concat(), second]);
}

/// The paragraph has the width of a column: "aaaa bbbb" are nine characters. Orphans and widows
/// count at the end of a column: of its four lines two are in either column.
#[test]
fn a_paragraph_goes_on_in_the_next_column() {
    let text = "aaaa bbbb ".repeat(4);
    let pages = quiet(&columns(48, &format!("{}{}", blocks(1..=1), block(&text))));
    let line = "aaaa bbbb";
    let expected = [
        column(&["1", line, line], 10.0, 10.0),
        column(&[line, line], 82.0, 10.0),
    ];
    assert_eq!(every_page(&pages), [expected.concat()]);
}

/// The heading is over both columns in the middle of the page, and cites a note, which is over
/// both below all of them. What is before the heading is in columns of equal height, what
/// follows it fills the first one: 132 - 36 - 12 are seven lines.
#[test]
fn a_heading_over_all_columns_with_a_note() {
    let heading = with(
        r#"span="all""#,
        &format!("a heading of 20 wide{}", note("*", "a footnote of 21 wide")),
    );
    let content = [blocks(1..=4), heading, blocks(5..=12)].concat();
    let pages = quiet(&columns(132, &content));
    let expected = [
        column(&["1", "2"], 10.0, 10.0),
        column(&["3", "4"], 82.0, 10.0),
        column(&["a heading of 20 wide*"], 10.0, 34.0),
        column(&["5", "6", "7", "8", "9", "10", "11"], 10.0, 46.0),
        column(&["12"], 82.0, 46.0),
        column(&["a footnote of 21 wide"], 10.0, 130.0),
    ];
    assert_eq!(every_page(&pages), [expected.concat()]);
}

/// The columns before a section are as low as they can be, and the first ones are the fuller
/// ones. 5 lines are 3 and 2 of two columns, and 2, 2 and 1 of three.
#[test]
fn columns_before_another_section_have_equal_heights() {
    let content = [blocks(1..=5), with(r#"span="all""#, "-")].concat();
    let pages = quiet(&columns(120, &content));
    let expected = [
        column(&["1", "2", "3"], 10.0, 10.0),
        column(&["4", "5"], 82.0, 10.0),
        column(&["-"], 10.0, 46.0),
    ];
    assert_eq!(every_page(&pages), [expected.concat()]);

    // 3 * 60 + 2 * 12
    let three = TWO.replace(r#"count="2""#, r#"count="3""#);
    let pages = quiet(&document((204, 120), &three, &sequence("", "", &content)));
    let expected = [
        column(&["1", "2"], 10.0, 10.0),
        column(&["3", "4"], 82.0, 10.0),
        column(&["5"], 154.0, 10.0),
        column(&["-"], 10.0, 34.0),
    ];
    assert_eq!(every_page(&pages), [expected.concat()]);

    // An empty block over all columns is enough at the end of the flow.
    let content = [blocks(1..=4), with(r#"span="all""#, "")].concat();
    let pages = quiet(&columns(120, &content));
    let expected = [
        column(&["1", "2"], 10.0, 10.0),
        column(&["3", "4"], 82.0, 10.0),
    ];
    assert_eq!(every_page(&pages), [expected.concat()]);
}

/// A section stands in reference-areas of its own, so the spaces at both of its ends are
/// discarded (4.3.1), as at the ends of every column, unless they are to be retained.
#[test]
fn spaces_at_the_ends_of_columns_and_sections() {
    let content = |retain: &str| {
        let attributes = |side: &str, space: u32| {
            let retain = retain.replace("SIDE", side);
            format!(r#"space-{side}="{space}pt" {retain}"#)
        };
        let content = [
            with(&attributes("after", 6), "1"),
            with(&attributes("after", 6), "2"),
            with(&format!(r#"span="all" {}"#, attributes("before", 4)), "-"),
            with(&attributes("before", 6), "3"),
        ];
        every_page(&quiet(&columns(120, &content.concat())))
    };
    let expected = |heading: f64, last: f64| {
        let lines = [("1", 10.0, 10.0), ("2", 82.0, 10.0), ("-", 10.0, heading)];
        let lines = lines.into_iter().chain([("3", 10.0, last)]);
        [lines.map(|(text, x, y)| at(text, x, y)).collect::<Vec<_>>()]
    };
    assert_eq!(content(""), expected(22.0, 34.0));
    // 10 + 12 + 6 + 4, and 12 + 6 below that
    let retain = r#"space-SIDE.conditionality="retain""#;
    assert_eq!(content(retain), expected(32.0, 50.0));
}

/// Line 6 is in the second column. Its note is below both, so that they have three lines and
/// not four.
#[test]
fn a_note_cited_in_the_second_column() {
    let line = block(&format!("6{}", note("*", "a footnote of 21 wide")));
    let content = [blocks(1..=5), line, blocks(7..=8)].concat();
    let pages = quiet(&columns(48, &content));
    let first = [
        column(&["1", "2", "3"], 10.0, 10.0),
        column(&["4", "5", "6*"], 82.0, 10.0),
        column(&["a footnote of 21 wide"], 10.0, 46.0),
    ];
    let second = column(&["7", "8"], 10.0, 10.0);
    assert_eq!(every_page(&pages), [first.concat(), second]);
}

/// The float of line 5 in the second column is above both, and leaves four lines.
#[test]
fn a_float_above_the_columns() {
    let float = r#"<fo:float float="before"><fo:block>a float that is wide</fo:block></fo:float>"#;
    let line = block(&format!("5{float}"));
    let content = [blocks(1..=4), line, blocks(6..=9)].concat();
    let pages = quiet(&columns(60, &content));
    let mut first = [
        column(&["a float that is wide"], 10.0, 10.0),
        column(&["1", "2", "3", "4"], 10.0, 22.0),
        column(&["5", "6", "7", "8"], 82.0, 22.0),
    ]
    .concat();
    let mut found = every_page(&pages);
    first.sort_by(|a, b| a.0.cmp(&b.0));
    found[0].sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(found, [first, column(&["9"], 10.0, 10.0)]);
}

/// A break to a column goes to the next page from the last one. One to a page leaves the second
/// column empty. "6" is first in its column without another page, because "5" is over all
/// columns and new ones begin below it.
#[test]
fn breaks_to_columns_and_pages() {
    let content = [
        blocks(1..=1),
        with(r#"break-before="column" break-after="column""#, "2"),
        blocks(3..=3),
        with(r#"break-before="page""#, "4"),
        with(r#"span="all" break-after="column""#, "5"),
        blocks(6..=6),
    ];
    let pages = quiet(&columns(60, &content.concat()));
    let expected = [
        vec![at("1", 10.0, 10.0), at("2", 82.0, 10.0)],
        vec![at("3", 10.0, 10.0)],
        column(&["4", "5", "6"], 10.0, 10.0),
    ];
    assert_eq!(every_page(&pages), expected);
}

/// What is kept in a column goes to the next one as a whole. What is only kept on a page can go
/// on there.
#[test]
fn keeps_in_columns_and_on_pages() {
    let two = |keep: &str| {
        let attributes = format!(r#"orphans="1" widows="1" keep-together.{keep}="always""#);
        [
            blocks(1..=2),
            with(&attributes, "aaaaaa bbbbbb"),
            blocks(3..=3),
        ]
        .concat()
    };
    let pages = quiet(&columns(36, &two("within-column")));
    let expected = [
        column(&["1", "2"], 10.0, 10.0),
        column(&["aaaaaa", "bbbbbb", "3"], 82.0, 10.0),
    ];
    assert_eq!(every_page(&pages), [expected.concat()]);
    let pages = quiet(&columns(36, &two("within-page")));
    let expected = [
        column(&["1", "2", "aaaaaa"], 10.0, 10.0),
        column(&["bbbbbb", "3"], 82.0, 10.0),
    ];
    assert_eq!(every_page(&pages), [expected.concat()]);

    // A heading goes with the first line below it.
    let heading = with(r#"keep-with-next.within-column="always""#, "head");
    let content = [blocks(1..=2), heading, blocks(3..=4)].concat();
    let pages = quiet(&columns(36, &content));
    let expected = [
        column(&["1", "2"], 10.0, 10.0),
        column(&["head", "3", "4"], 82.0, 10.0),
    ];
    assert_eq!(every_page(&pages), [expected.concat()]);
}

/// A heading that goes with the text below it does so over the change of the columns. Then no
/// other section is on the first page, whose columns are filled one after the other.
#[test]
fn a_heading_over_all_columns_is_kept_with_the_next_section() {
    let heading = with(r#"span="all" keep-with-next="always""#, "head");
    let content = [blocks(1..=4), heading, blocks(5..=6)].concat();
    let pages = quiet(&columns(36, &content));
    let first = [
        column(&["1", "2", "3"], 10.0, 10.0),
        column(&["4"], 82.0, 10.0),
    ];
    let second = column(&["head", "5", "6"], 10.0, 10.0);
    assert_eq!(every_page(&pages), [first.concat(), second]);
}

/// 100% are 60pt in a column and 132pt over all of them.
#[test]
fn percentages_refer_to_the_column() {
    let table = |id: &str, width: &str| {
        format!(
            r#"<fo:table id="{id}" table-layout="fixed" width="{width}"><fo:table-body><fo:table-row><fo:table-cell><fo:block>x</fo:block></fo:table-cell></fo:table-row></fo:table-body></fo:table>"#
        )
    };
    let content = [
        table("a", "100%"),
        r#"<fo:block-container id="b" width="50%"><fo:block>y</fo:block></fo:block-container>"#
            .to_owned(),
        with(r#"span="all""#, &table("c", "100%")),
        r#"<fo:block-container id="d" span="all" width="50%"><fo:block>z</fo:block></fo:block-container>"#
            .to_owned(),
    ];
    let tree = columns(60, &content.concat());
    let pages = quiet(&tree);
    assert_eq!(pages.pages.len(), 1);
    let place = |id| boxes(&tree, &pages, 0, id);
    assert_eq!(place("a"), [[10.0, 10.0, 60.0, 12.0]]);
    assert_eq!(place("b"), [[82.0, 10.0, 30.0, 12.0]]);
    assert_eq!(place("c"), [[10.0, 22.0, 132.0, 12.0]]);
    assert_eq!(place("d"), [[10.0, 34.0, 66.0, 12.0]]);
}

/// The header is there again in the second column. A list goes on with the indents of its
/// column.
#[test]
fn tables_and_lists_go_on_in_the_next_column() {
    let row = |text: &str| {
        format!("<fo:table-row><fo:table-cell><fo:block>{text}</fo:block></fo:table-cell></fo:table-row>")
    };
    let rows: String = (1..=5).map(|number| row(&number.to_string())).collect();
    let table = format!(
        r#"<fo:table table-layout="fixed" width="100%"><fo:table-header>{}</fo:table-header><fo:table-body>{rows}</fo:table-body></fo:table>"#,
        row("h")
    );
    let pages = quiet(&columns(36, &table));
    let first = [
        column(&["h", "1", "2"], 10.0, 10.0),
        column(&["h", "3", "4"], 82.0, 10.0),
    ];
    let second = column(&["h", "5"], 10.0, 10.0);
    assert_eq!(every_page(&pages), [first.concat(), second]);

    let item = |number: u32| {
        format!(
            r#"<fo:list-item><fo:list-item-label end-indent="label-end()"><fo:block>-</fo:block></fo:list-item-label><fo:list-item-body start-indent="body-start()"><fo:block>{number}</fo:block></fo:list-item-body></fo:list-item>"#
        )
    };
    let items: String = (1..=3).map(item).collect();
    let list = format!(
        r#"<fo:list-block provisional-distance-between-starts="24pt">{items}</fo:list-block>"#
    );
    let pages = quiet(&columns(24, &list));
    let expected = [
        at("-", 10.0, 10.0),
        at("1", 34.0, 10.0),
        at("-", 10.0, 22.0),
        at("2", 34.0, 22.0),
        at("-", 82.0, 10.0),
        at("3", 106.0, 10.0),
    ];
    assert_eq!(every_page(&pages), [expected]);
}

/// The float is 24pt wide, so six characters are beside it, and as high as the column. The rest
/// is in the second one, where nothing is beside it, and has its whole width: "gg hh ii" are
/// eight characters.
#[test]
fn a_side_float_narrows_the_lines_of_its_column_only() {
    let float = r#"<fo:float float="start"><fo:block-container width="24pt" height="36pt"><fo:block>f</fo:block></fo:block-container></fo:float>"#;
    let text = with(
        r#"orphans="1" widows="1""#,
        &format!("{float}aa bb cc dd ee ff gg hh ii jj"),
    );
    let pages = quiet(&columns(36, &text));
    let mut found = every_page(&pages);
    found[0].sort_by(|a, b| a.0.cmp(&b.0));
    let mut expected = [
        column(&["f"], 10.0, 10.0),
        column(&["aa bb", "cc dd", "ee ff"], 34.0, 10.0),
        column(&["gg hh ii", "jj"], 82.0, 10.0),
    ]
    .concat();
    expected.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(found, [expected]);

    // One that is higher than what is left goes on to the next column with its line.
    let content = [blocks(1..=2), text].concat();
    let pages = quiet(&columns(36, &content));
    let mut found = every_page(&pages);
    found[0].sort_by(|a, b| a.0.cmp(&b.0));
    let mut first = [
        column(&["1", "2"], 10.0, 10.0),
        column(&["f"], 82.0, 10.0),
        column(&["aa bb", "cc dd", "ee ff"], 106.0, 10.0),
    ]
    .concat();
    first.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(found, [first, column(&["gg hh ii", "jj"], 10.0, 10.0)]);
}

/// A column is as high as the float in it, also when the text beside the float goes on in the next
/// column. The float has 17pt: each of the two lines is in a column of its own, since both in one
/// would need 24pt, and what follows begins 17pt below them. `display-align` counts the 17pt as
/// well: 60 - 17 - 12 = 31pt are left.
#[test]
fn a_column_is_as_high_as_its_float() {
    let float = |height: u32| {
        format!(
            r#"<fo:float float="start"><fo:block-container width="24pt" height="{height}pt"><fo:block>f</fo:block></fo:block-container></fo:float>"#
        )
    };
    let regions = |align: &str| TWO.replace("/>", &format!(r#" display-align="{align}"/>"#));
    let found = |height: u32, align: &str, content: &str| {
        let tree = document((132, height), &regions(align), &sequence("", "", content));
        let mut found = every_page(&quiet(&tree));
        found[0].sort_by(|a, b| a.0.cmp(&b.0));
        found
    };
    let few = r#"orphans="1" widows="1""#;
    let text = with(few, &format!("{}aa bbb aa ccc", float(17)));
    let content = [text, with(r#"span="all""#, "head"), blocks(1..=1)].concat();
    for (align, top) in [("before", 10.0), ("after", 10.0 + 60.0 - 41.0)] {
        let expected = [
            at("1", 10.0, top + 29.0),
            at("aa bbb", 34.0, top),
            at("aa ccc", 82.0, top),
            at("f", 10.0, top),
            at("head", 10.0, top + 17.0),
        ];
        assert_eq!(found(60, align, &content), [expected], "{align}");
    }

    // Nothing follows. The first column with two lines beside the float of 30pt is the highest.
    let text = with(few, &format!("{}aa bbb cc ddd ee fff", float(30)));
    for (align, top) in [("before", 10.0), ("after", 14.0)] {
        let expected = [
            at("aa bbb", 34.0, top),
            at("cc ddd", 34.0, top + 12.0),
            at("ee fff", 82.0, top),
            at("f", 10.0, top),
        ];
        assert_eq!(found(34, align, &text), [expected], "{align}");
    }
}

/// The cell has a float of 48pt and three lines beside it with spaces of 9pt, 54pt in all. The
/// row can break after the first line. The part above is as high as the float then, and the one
/// below 33pt, without the space. So the first box of the row has 21pt, and the float reaches
/// 27pt below it, not 36pt as below the line. The columns are as low as they can be: 54pt.
#[test]
fn a_row_with_a_float_in_a_balanced_column() {
    let float =
        r#"<fo:float float="start"><fo:block line-height="48pt">FFFF</fo:block></fo:float>"#;
    let row = format!(
        r#"<fo:table table-layout="fixed" width="100%"><fo:table-body><fo:table-row><fo:table-cell><fo:block>{float}a</fo:block>{}{}</fo:table-cell></fo:table-row></fo:table-body></fo:table>"#,
        with(r#"space-before="9pt""#, "b"),
        with(r#"space-before="9pt""#, "c")
    );
    let content = [
        &with(r#"line-height="54pt""#, "h"),
        &row,
        &with(r#"span="all""#, "end"),
    ];
    let pages = quiet(&columns(78, &content.map(String::as_str).concat()));
    assert_eq!(pages.pages.len(), 1);
    let mut lines = starts(&pages, 0);
    lines.retain(|line| line.0 != "FFFF");
    assert_eq!(
        lines,
        [
            at("h", 10.0, 10.0),
            at("a", 106.0, 10.0),
            at("b", 106.0, 31.0),
            at("c", 106.0, 52.0),
            at("end", 10.0, 64.0),
        ]
    );
}

/// The place of a container is counted from the column that it is in.
#[test]
fn containers_with_a_place_of_their_own() {
    let container = r#"<fo:block-container absolute-position="absolute" left="6pt" top="24pt" width="24pt" height="12pt"><fo:block>c</fo:block></fo:block-container>"#;
    let content = [
        blocks(1..=1),
        with(r#"break-before="column""#, &format!("2{container}")),
    ];
    let pages = quiet(&columns(60, &content.concat()));
    let mut found = every_page(&pages);
    found[0].sort_by(|a, b| a.0.cmp(&b.0));
    let expected = [
        at("1", 10.0, 10.0),
        at("2", 82.0, 10.0),
        at("c", 88.0, 34.0),
    ];
    assert_eq!(found, [expected]);
}

/// The first column is where a line begins: on the right in `rl-tb`.
#[test]
fn columns_from_right_to_left() {
    let mode = r#"writing-mode="rl-tb""#;
    let regions = TWO.replace("<fo:region-body", &format!("<fo:region-body {mode}"));
    let content = blocks(1..=3);
    let tree = document((132, 24), &regions, &sequence(mode, "", &content));
    let pages = quiet(&tree);
    // The right end of the columns less a character
    let expected = [column(&["1", "2"], 136.0, 10.0), column(&["3"], 64.0, 10.0)];
    assert_eq!(every_page(&pages), [expected.concat()]);
}

/// "wwwww wwwww" are 11 characters, one more than a column has room for. Over the whole width
/// there are three of them in a line.
#[test]
fn pages_with_other_columns() {
    let text = with(r#"orphans="1" widows="1""#, &"wwwww ".repeat(12));
    let word = "wwwww";
    let line = "wwwww wwwww wwwww";
    let first = [
        column(&[word; 3], 10.0, 10.0),
        column(&[word; 3], 82.0, 10.0),
    ];
    let second = column(&[line; 2], 10.0, 10.0);
    let expected = [first.concat(), second];
    // Either the even pages or the last one have one column.
    assert_eq!(
        every_page(&quiet(&parsed(&["odd", "even"], "even", &text))),
        expected
    );
    assert_eq!(
        every_page(&quiet(&parsed(&["last", "odd", "even"], "last", &text))),
        expected
    );
}

/// The columns are 60pt wide on every page, but the body of the last one has only one of them.
/// Blocks and footnotes over all columns have 132pt on the other pages and 60pt there, which is
/// two words in a line. Ten lines have room on the last page: not all eleven, but what eight
/// lines on another page leave.
#[test]
fn a_last_page_with_fewer_columns_of_the_same_width() {
    let masters = [
        ("last", (60, 120), "<fo:region-body/>".to_owned()),
        ("odd", (132, 48), TWO.to_owned()),
        ("even", (132, 48), TWO.to_owned()),
    ];
    let words = "aaaa bbbb cccc dddd";
    let first = [
        column(&["1", "2", "3", "4"], 10.0, 10.0),
        column(&["5", "6", "7", "8"], 82.0, 10.0),
    ]
    .concat();
    let laid = |content: &str| {
        let tree = with_masters(&masters, &sequence("", "", content));
        every_page(&quiet(&tree))
    };
    let heading = [blocks(1..=9), with(r#"span="all""#, words)].concat();
    let last = column(&["9", "aaaa bbbb", "cccc dddd"], 10.0, 10.0);
    assert_eq!(laid(&heading), [first.clone(), last]);
    let line = block(&format!("10{}", note("*", words)));
    let last = [
        column(&["9", "10*"], 10.0, 10.0),
        column(&["aaaa bbbb", "cccc dddd"], 10.0, 106.0),
    ];
    assert_eq!(
        laid(&[blocks(1..=9), line].concat()),
        [first, last.concat()]
    );
}

/// Pages for 132 by 36pt, of which only those that the master `one` is for have one column
fn parsed(names: &[&str], one: &str, content: &str) -> FoTree {
    let masters = names.iter().map(|&name| {
        let count = if name == one { "1" } else { "2" };
        (
            name,
            (132, 36),
            TWO.replace(r#"count="2""#, &format!(r#"count="{count}""#)),
        )
    });
    with_masters(&masters.collect::<Vec<_>>(), &sequence("", "", content))
}

/// `span` counts for the children of the flow, also in a wrapper. In a block it is told and
/// ignored, and without columns it says nothing.
#[test]
fn span_of_nested_blocks() {
    let inner = with(r#"span="all""#, "a");
    let content = [blocks(1..=2), block(&inner)].concat();
    let (pages, found) = events(&columns(60, &content));
    assert_eq!(found, [event("layout.span-ignored", "block")]);
    assert_eq!(every_page(&pages), [column(&["1", "2", "a"], 10.0, 10.0)]);
    let content = [
        blocks(1..=2),
        format!("<fo:wrapper>{inner}</fo:wrapper>"),
        blocks(3..=3),
    ];
    let pages = quiet(&columns(60, &content.concat()));
    let expected = [
        at("1", 10.0, 10.0),
        at("2", 82.0, 10.0),
        at("a", 10.0, 22.0),
        at("3", 10.0, 34.0),
    ];
    assert_eq!(every_page(&pages), [expected]);
    let one = document(
        (132, 60),
        "<fo:region-body/>",
        &sequence("", "", &block(&inner)),
    );
    assert_eq!(every_page(&quiet(&one)), [column(&["a"], 10.0, 10.0)]);
}

/// Ids, citations and links are at their place in the second column, and markers follow the
/// lines over the columns.
#[test]
fn ids_and_markers_in_columns() {
    let line = |number: u32| {
        format!(
            r#"<fo:block id="b{number}"><fo:marker marker-class-name="m">m{number}</fo:marker>{number}</fo:block>"#
        )
    };
    let head = ["first-starting-within-page", "last-starting-within-page"].map(|position| {
        format!(r#"<fo:retrieve-marker retrieve-class-name="m" retrieve-position="{position}"/>"#)
    });
    let head = before(&block(&head.concat()));
    let link = r#"<fo:basic-link internal-destination="b4">to <fo:page-number-citation ref-id="b7"/></fo:basic-link>"#;
    let content: String = (1..=7).map(line).collect();
    let regions = [
        &TWO.replace("/>", r#" margin-top="12pt"/>"#),
        r#"<fo:region-before extent="12pt"/>"#,
    ];
    let content = sequence("", &head, &(content + &block(link)));
    let pages = quiet(&document((132, 48), &regions.concat(), &content));
    assert_eq!(pages.id("b3"), (1, 10.0, 46.0));
    assert_eq!(pages.id("b4"), (1, 82.0, 22.0));
    assert_eq!(pages.id("b7"), (2, 10.0, 22.0));
    assert_eq!(
        [pages.texts(0)[0].as_str(), &pages.texts(1)[0]],
        ["m1m6", "m7m7"]
    );
    let links = pages.pages[1]
        .nodes
        .iter()
        .chain(pages.late.values().flatten());
    let is_link = |kind: &PageNodeKind| matches!(kind, PageNodeKind::Link(LinkTarget::Id(id)) if &**id == "b4");
    let links: Vec<[i32; 4]> = links
        .filter(|node| is_link(&node.kind))
        .map(|node| node.rect)
        .collect();
    assert_eq!(links.len(), 1);
    assert_eq!([links[0][0], links[0][2]], [10_000, 24_000]);
}

/// A line that is higher than the page overflows its column, and the next one is in the next.
#[test]
fn a_line_that_is_higher_than_the_page() {
    let high = with(r#"line-height="40pt""#, "x");
    let (pages, found) = events(&columns(36, &[high, blocks(1..=1)].concat()));
    let ids: Vec<&str> = found.iter().map(|event| event.0.as_str()).collect();
    assert_eq!(ids, ["layout.content-overflow"]);
    assert_eq!(pages.pages.len(), 1);
    // The line is centred in its height.
    assert_eq!(starts(&pages, 0)[1], at("1", 82.0, 10.0));
}

/// Without columns between them the sections are only a waste, so pages of one column do not
/// change with `span`.
#[test]
fn one_column_is_as_before() {
    let content = [
        blocks(1..=3),
        with(r#"span="all" space-before="5pt""#, "a"),
        blocks(4..=9),
    ]
    .concat();
    let one = |attributes: &str| {
        let regions = format!("<fo:region-body {attributes}/>");
        quiet(&document((132, 50), &regions, &sequence("", "", &content)))
    };
    let expected = every_page(&one(""));
    assert_eq!(every_page(&one(r#"column-count="1""#)), expected);
    let without = content.replace(r#"span="all""#, "");
    let regions = "<fo:region-body/>";
    let pages = quiet(&document((132, 50), regions, &sequence("", "", &without)));
    assert_eq!(every_page(&pages), expected);
}

/// Columns, sections, notes and floats in a long flow. The balanced columns of a long section
/// are looked for once for each page.
#[test]
fn columns_and_sections_take_linear_work() {
    assert_linear("columns", |count| {
        document(
            (132, 480),
            TWO,
            &sequence("", "", &blocks(1..=count as u32)),
        )
    });
    assert_linear("sections", |count| {
        let part = [blocks(1..=7), with(r#"span="all""#, "-")].concat();
        let content = part.repeat(count / 8);
        document((132, 480), TWO, &sequence("", "", &content))
    });
    assert_linear("notes in columns", |count| {
        let line = block(&format!("1{}", note("*", "n")));
        let part = [blocks(1..=6), line].concat();
        let content = part.repeat(count / 8);
        document((132, 480), TWO, &sequence("", "", &content))
    });
    assert_linear("other columns", |count| {
        alternating_columns(&"word ".repeat(2 * count))
    });
}

/// The columns of a page of 600pt and this many columns of 12pt without a gap, which are as
/// wide as a number of two digits
fn many_columns(count: u32, content: &str) -> FoTree {
    let regions = format!(r#"<fo:region-body column-count="{count}" column-gap="0pt"/>"#);
    document((12 * count, 600), &regions, &sequence("", "", content))
}

/// In 60 columns of 50 lines, 2700 lines could be in 60 * 50 * 2700 = 8,100,000 different
/// columns, which is too much. The columns are filled as always, and the event is there once
/// for the page. A heading over all columns would fit below them if they had 45 lines each,
/// but this may be missed. No line is lost then.
#[test]
fn only_some_ways_to_divide_text_among_many_columns_are_compared() {
    let line = block("1");
    let (pages, found) = events(&many_columns(60, &line.repeat(2_700)));
    assert_eq!(found, [event("layout.many-columns", "")]);
    let columns = (0..54).map(|number| column(&["1"; 50], 10.0 + 12.0 * f64::from(number), 10.0));
    assert_eq!(every_page(&pages), [columns.flatten().collect::<Vec<_>>()]);

    let heading = with(r#"span="all""#, "-");
    let (pages, found) = events(&many_columns(
        60,
        &[line.repeat(2_700), heading.clone()].concat(),
    ));
    assert!(found
        .iter()
        .all(|found| *found == event("layout.many-columns", "")));
    let texts = every_page(&pages).concat().into_iter().map(|line| line.0);
    let expected = "1".repeat(2_700) + "-";
    assert_eq!(texts.collect::<String>(), expected);

    // 30 columns with 25 lines each have 30 * 50 * 750 = 1,125,000 ways. The heading is right
    // below them.
    let pages = quiet(&many_columns(30, &[line.repeat(750), heading].concat()));
    assert_eq!(
        starts(&pages, 0).last(),
        Some(&at("-", 10.0, 10.0 + 25.0 * 12.0))
    );
}

/// If every line is to stay with the next one, each column and each page breaks one keep. 4200
/// lines need 84 columns of 50 lines, however they are divided, so that the first page is
/// full. Pages with a single column would break as many keeps.
#[test]
fn pages_with_many_columns_and_keeps_are_full() {
    let line = with(r#"keep-with-next.within-column="always""#, "1");
    let (pages, found) = events(&many_columns(60, &line.repeat(4_200)));
    let many = event("layout.many-columns", "");
    assert_eq!(found.iter().filter(|found| **found == many).count(), 1);
    let columns = |count: u32| {
        let columns = 0..count;
        let columns =
            columns.map(|number| column(&["1"; 50], 10.0 + 12.0 * f64::from(number), 10.0));
        columns.flatten().collect::<Vec<_>>()
    };
    assert_eq!(every_page(&pages), [columns(60), columns(24)]);

    // A block of 45 lines that is to stay on one page begins the next one, although more than
    // half of the last column stays empty.
    let whole = with(
        r#"keep-together.within-page="always""#,
        &"<fo:block>2</fo:block>".repeat(45),
    );
    let content = [block("1").repeat(2_960), whole].concat();
    let (pages, found) = events(&many_columns(60, &content));
    assert_eq!(found, [many]);
    let mut first = columns(60);
    first.truncate(2_960);
    assert_eq!(every_page(&pages), [first, column(&["2"; 45], 10.0, 10.0)]);
}

/// A footnote takes a line or two from each of the 60 columns, so that 4200 lines with a keep
/// need two pages, and three if the first one is not divided best. No line is lost.
#[test]
fn pages_with_many_columns_and_a_note_are_not_almost_empty() {
    let keep = r#"keep-with-next.within-column="always""#;
    let note = "<fo:footnote><fo:inline>2</fo:inline><fo:footnote-body><fo:block>3</fo:block></fo:footnote-body></fo:footnote>";
    let content = [with(keep, note), with(keep, "1").repeat(4_200)].concat();
    let (pages, _) = events(&many_columns(60, &content));
    let pages = every_page(&pages);
    assert!((2..=3).contains(&pages.len()), "{}", pages.len());
    let texts = pages.concat().into_iter().map(|line| line.0);
    let texts = texts.collect::<String>();
    let count = |digit: char| texts.chars().filter(|&char| char == digit).count();
    assert_eq!(['1', '2', '3'].map(count), [4_200, 1, 1]);
}

/// If not all ways are tried out, the footnotes still find room below the text. A page of 600pt
/// with x lines in 100 columns has 12x / 100 of text and, with a note for every 20 of them,
/// 12x / 20 of notes: at most 833 lines. So 1700 lines need three pages. The event is there once
/// for each of the first two; the few lines of the last one are divided in all ways.
#[test]
fn many_columns_leave_room_for_footnotes() {
    let lines = [block(&note("2", "3")), block("1").repeat(19)].concat();
    let (pages, found) = events(&many_columns(100, &lines.repeat(85)));
    let many = event("layout.many-columns", "");
    assert_eq!(found, vec![many; 2]);
    let pages = every_page(&pages);
    assert_eq!(pages.len(), 3);
    let digits = |page: &[(String, f64, f64)]| {
        let texts = page.iter().map(|line| line.0.as_str());
        texts.collect::<String>()
    };
    for page in &pages {
        let count = |digit: char| digits(page).chars().filter(|&char| char == digit).count();
        assert_eq!(
            count('2'),
            count('3'),
            "each note is on the page that cites it"
        );
    }
    let all: String = pages.iter().map(|page| digits(page)).collect();
    let text: String = all.chars().filter(|&char| char != '3').collect();
    assert_eq!(text, format!("2{}", "1".repeat(19)).repeat(85));
}

/// A header of 24pt and a row are higher than a last page of 30pt, but not than the 100pt of the
/// pages before it, on which a column has the header and six rows. What is known of a column on
/// one of them does not count for the other one.
#[test]
fn a_header_is_repeated_where_it_fits_the_height_of_the_page() {
    let row = |text: &str| {
        format!(
            "<fo:table-row><fo:table-cell>{}</fo:table-cell></fo:table-row>",
            block(text)
        )
    };
    let table = |rows: std::ops::RangeInclusive<u32>| {
        let rows: String = rows.map(|number| row(&number.to_string())).collect();
        let header = [row("h"), row("h")].concat();
        format!(
            r#"<fo:table table-layout="fixed" width="100%"><fo:table-header>{header}</fo:table-header><fo:table-body>{rows}</fo:table-body></fo:table>"#
        )
    };
    let sizes = [(132, 100); 2];
    let tree = |last: u32, rows| {
        let table = sequence("", "", &table(rows));
        with_last(sizes, Some((132, last)), TWO, &table)
    };
    let full = [
        column(&["h", "h", "1", "2", "3", "4", "5", "6"], 10.0, 10.0),
        column(&["h", "h", "7", "8", "9", "10", "11", "12"], 82.0, 10.0),
    ]
    .concat();
    let (pages, found) = events(&tree(30, 1..=13));
    assert_eq!(found, [event("layout.header-not-repeated", "")]);
    assert_eq!(
        every_page(&pages),
        [full.clone(), column(&["13"], 10.0, 10.0)]
    );
    // One of 36pt has room for both.
    let pages = quiet(&tree(36, 1..=13));
    let last = column(&["h", "h", "13"], 10.0, 10.0);
    assert_eq!(every_page(&pages), [full.clone(), last]);

    // The second page has 30pt and takes two rows for each column. The last one has 36pt, also
    // for the boxes that have been tried out on a page of 30pt before.
    let table = sequence("", "", &table(1..=18));
    let tree = with_last([(132, 100), (132, 30)], Some((132, 36)), TWO, &table);
    let (pages, found) = events(&tree);
    let not_repeated = event("layout.header-not-repeated", "");
    assert!(!found.is_empty() && found.iter().all(|found| *found == not_repeated));
    let second = [
        column(&["13", "14"], 10.0, 10.0),
        column(&["15", "16"], 82.0, 10.0),
    ];
    let last = [
        column(&["h", "h", "17"], 10.0, 10.0),
        column(&["h", "h", "18"], 82.0, 10.0),
    ];
    assert_eq!(every_page(&pages), [full, second.concat(), last.concat()]);
}

/// Every line is to stay with the next one, so that no break is better than another one, and
/// every page has 5000 lines in 100 columns.
#[test]
fn many_columns_take_linear_work() {
    let lines = |attributes: &'static str| {
        // Two pages against eight. One page alone is less work, since nothing is before it.
        move |count: usize| many_columns(100, &with(attributes, "1").repeat(4 * count))
    };
    assert_linear("many columns", lines(""));
    assert_linear(
        "many columns with keeps",
        lines(r#"keep-with-next.within-column="always""#),
    );
}

/// A paragraph on pages with two and with one column
fn alternating_columns(text: &str) -> FoTree {
    parsed(&["odd", "even"], "even", &block(text))
}

/// Text from left to right is read column by column, so a page tells where its columns are: as
/// high as what is in them, in every part of the page that a heading over all of them divides.
#[test]
fn pages_tell_where_their_columns_are() {
    let content = [blocks(1..=3), with(r#"span="all""#, "-"), blocks(4..=4)].concat();
    let pages = quiet(&columns(120, &content));
    let nodes = pages.pages[0].nodes.iter();
    let areas = nodes.filter(|node| matches!(node.kind, PageNodeKind::Column));
    let areas: Vec<[i32; 4]> = areas.map(|node| node.rect).collect();
    // Two lines and one of 12pt, a heading, and one line
    let expected = [
        [10_000, 10_000, 60_000, 24_000],
        [82_000, 10_000, 60_000, 12_000],
        [10_000, 46_000, 60_000, 12_000],
    ];
    assert_eq!(areas, expected);
    // Without columns there is nothing to tell.
    let pages = quiet(&document(
        (132, 120),
        "<fo:region-body/>",
        &sequence("", "", &blocks(1..=2)),
    ));
    let mut nodes = pages.pages[0].nodes.iter();
    assert!(!nodes.any(|node| matches!(node.kind, PageNodeKind::Column)));
}
