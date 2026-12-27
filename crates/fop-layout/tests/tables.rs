//! Tables from XSL-FO to areas: row heights, cell insets, page breaks.

use fop_core::FoTreeBuilder;
use fop_layout::{AreaId, AreaTree, AreaType, LayoutEngine};
use fop_types::Length;
use std::io::Cursor;

/// Lays out a table on pages with a body of 100pt by 100pt.
fn layout(table: &str) -> AreaTree {
    let fo = format!(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format" font-size="10pt" line-height="10pt">
<fo:layout-master-set><fo:simple-page-master master-name="p" page-width="100pt" page-height="100pt">
<fo:region-body/></fo:simple-page-master></fo:layout-master-set>
<fo:page-sequence master-reference="p"><fo:flow flow-name="xsl-region-body">
<fo:table table-layout="fixed" width="100pt"><fo:table-column column-width="50pt"/><fo:table-column column-width="50pt"/>
{table}</fo:table></fo:flow></fo:page-sequence></fo:root>"#
    );
    let arena = FoTreeBuilder::new()
        .parse(Cursor::new(fo))
        .expect("test: parse");
    LayoutEngine::new().layout(&arena).expect("test: layout")
}

fn row(cells: &str) -> String {
    format!("<fo:table-row>{cells}</fo:table-row>")
}

fn cell(attributes: &str, blocks: &[&str]) -> String {
    let blocks: String = blocks
        .iter()
        .map(|b| format!("<fo:block>{b}</fo:block>"))
        .collect();
    format!("<fo:table-cell {attributes}>{blocks}</fo:table-cell>")
}

/// Every text with its page (from 0) and the top edge of its line, in points.
fn texts(tree: &AreaTree) -> Vec<(String, usize, i32)> {
    let pages: Vec<AreaId> = tree
        .iter()
        .filter(|(_, n)| n.area.area_type == AreaType::Page)
        .map(|(id, _)| id)
        .collect();
    let mut found = Vec::new();
    for (id, node) in tree.iter() {
        let Some(text) = node.area.text_content() else {
            continue;
        };
        let mut y = Length::ZERO;
        let mut at = Some(id);
        let mut page = None;
        while let Some(node) = at.and_then(|id| tree.get(id)) {
            page = at.and_then(|id| pages.iter().position(|p| *p == id));
            y += node.area.geometry.y;
            at = node.parent;
        }
        if let Some(page) = page {
            found.push((text.to_owned(), page, y.to_pt().round() as i32));
        }
    }
    found.sort_by_key(|(_, page, y)| (*page, *y));
    found
}

fn at(found: &[(String, usize, i32)], text: &str) -> Vec<(usize, i32)> {
    let same = found.iter().filter(|(t, ..)| t == text);
    same.map(|(_, page, y)| (*page, *y)).collect()
}

#[test]
fn rows_are_as_high_as_their_content() {
    let rows = [
        row(&(cell("", &["a", "b", "c"]) + &cell("", &["d"]))),
        row(&(cell("padding=\"2pt\"", &["e"]) + &cell("", &["f"]))),
        row(&cell("", &["g"])),
    ];
    let found = texts(&layout(&format!(
        "<fo:table-body>{}</fo:table-body>",
        rows.concat()
    )));
    for (text, y) in [
        ("a", 0),
        ("b", 10),
        ("c", 20),
        ("d", 0),
        ("e", 32),
        ("f", 30),
        ("g", 44),
    ] {
        assert_eq!(at(&found, text), [(0, y)], "{text}");
    }
}

#[test]
fn cells_are_aligned_in_their_row() {
    let rows = row(&(cell("", &["a", "b", "c"]) + &cell("display-align=\"center\"", &["m"])))
        + &row(&(cell("height=\"40pt\"", &["n"]) + &cell("display-align=\"after\"", &["z"])));
    let found = texts(&layout(&format!("<fo:table-body>{rows}</fo:table-body>")));
    assert_eq!(at(&found, "m"), [(0, 10)]);
    assert_eq!(at(&found, "n"), [(0, 30)]);
    assert_eq!(at(&found, "z"), [(0, 60)]);
}

#[test]
fn a_long_table_continues_below_its_repeated_header() {
    let body: String = (0..20)
        .map(|i| row(&cell("", &[&format!("r{i}")])))
        .collect();
    let found = texts(&layout(&format!(
        "<fo:table-header>{}</fo:table-header><fo:table-body>{body}</fo:table-body>",
        row(&cell("", &["head"]))
    )));
    // Nine rows below the header on each page of 100pt.
    assert_eq!(at(&found, "head"), [(0, 0), (1, 0), (2, 0)]);
    assert_eq!(at(&found, "r0"), [(0, 10)]);
    assert_eq!(at(&found, "r8"), [(0, 90)]);
    assert_eq!(at(&found, "r9"), [(1, 10)]);
    assert_eq!(at(&found, "r19"), [(2, 20)]);
}

#[test]
fn a_page_break_spares_cells_over_several_rows() {
    let mut body: String = (0..9)
        .map(|i| row(&cell("", &[&format!("r{i}")])))
        .collect();
    body += &row(&(cell("number-rows-spanned=\"2\"", &["tall"]) + &cell("", &["x"])));
    body += &row(&cell("", &["y"]));
    let found = texts(&layout(&format!("<fo:table-body>{body}</fo:table-body>")));
    assert_eq!(at(&found, "r8"), [(0, 80)]);
    assert_eq!(at(&found, "tall"), [(1, 0)]);
    assert_eq!(at(&found, "y"), [(1, 10)]);
}

#[test]
fn a_row_higher_than_a_page_does_not_swallow_the_rest() {
    let lines = ["l"; 12];
    let body = row(&cell("", &lines)) + &row(&cell("", &["next"]));
    let found = texts(&layout(&format!(
        "<fo:table-header>{}</fo:table-header><fo:table-body>{body}</fo:table-body>",
        row(&cell("", &["head"]))
    )));
    assert_eq!(at(&found, "next"), [(1, 10)]);
}

#[test]
fn text_properties_are_inherited() {
    let table = format!(
        "<fo:table-body font-size=\"200%\" color=\"#ff0000\">{}</fo:table-body>",
        row(&cell("font-size=\"0.5em\"", &["half"])) + &row(&cell("", &["double"]))
    );
    let tree = layout(&table);
    let size = |text: &str| {
        let node = tree
            .iter()
            .map(|(_, n)| n)
            .find(|n| n.area.text_content() == Some(text));
        node.and_then(|n| n.area.traits.font_size)
            .map(Length::to_pt)
    };
    assert_eq!(size("half"), Some(10.0));
    assert_eq!(size("double"), Some(20.0));
}
