//! `space-before` and `space-after` of tables, in a flow, in a block, in a cell and in columns.

use fop_core::FoTreeBuilder;
use fop_layout::{AreaType, LayoutEngine};
use std::io::Cursor;

/// Top edges in points of the block areas that are between `least` and `most` points wide.
fn tops(columns: usize, body: &str, [least, most]: [f64; 2]) -> Vec<f64> {
    let fo = format!(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
<fo:layout-master-set><fo:simple-page-master master-name="p" page-width="400pt" page-height="400pt">
<fo:region-body/></fo:simple-page-master></fo:layout-master-set>
<fo:page-sequence master-reference="p"><fo:flow flow-name="xsl-region-body" column-count="{columns}" column-gap="0pt">{body}</fo:flow></fo:page-sequence></fo:root>"#
    );
    let arena = FoTreeBuilder::new()
        .parse(Cursor::new(fo))
        .expect("test: parse");
    LayoutEngine::new()
        .layout(&arena)
        .expect("test: layout")
        .iter()
        .filter(|(_, n)| matches!(n.area.area_type, AreaType::Block))
        .map(|(_, n)| &n.area.geometry)
        .filter(|g| (least..=most).contains(&g.width.to_pt()))
        .map(|g| g.y.to_pt())
        .collect()
}

const LINE: &str = r#"<fo:block font-size="10pt" line-height="10pt">a</fo:block>"#;

fn table(content: &str) -> String {
    format!(
        r#"<fo:table space-before="20pt" space-after="5pt"><fo:table-column column-width="100pt"/><fo:table-body><fo:table-row><fo:table-cell>{content}</fo:table-cell></fo:table-row></fo:table-body></fo:table>"#
    )
}

#[test]
fn a_table_keeps_its_distance_in_the_flow() {
    let body = format!("{LINE}{}{LINE}", table(LINE));
    // The first line, the table 20 pt below it, the last line 5 pt below the table's one row.
    let found = tops(1, &body, [399.0, 401.0]);
    assert!(found.contains(&30.0) && found.contains(&45.0), "{found:?}");
    assert!(!found.contains(&10.0), "{found:?}");
}

#[test]
fn a_table_keeps_its_distance_in_a_block() {
    let body = format!("<fo:block>{LINE}{}</fo:block>", table(LINE));
    let found = tops(1, &body, [399.0, 401.0]);
    assert!(found.contains(&30.0), "{found:?}");
}

#[test]
fn a_table_keeps_its_distance_in_a_cell() {
    let body = table(&format!("{LINE}{}", table(LINE)));
    let found = tops(1, &body, [99.0, 101.0]);
    assert!(found.contains(&30.0), "{found:?}");
}

#[test]
fn a_table_keeps_its_distance_in_columns() {
    // A second page, because the columns of the last one are balanced.
    let last = r#"<fo:block break-before="page">b</fo:block>"#;
    let body = format!("{LINE}{}{last}", table(LINE));
    let found = tops(2, &body, [150.0, 200.0]);
    assert!(found.contains(&30.0) && !found.contains(&10.0), "{found:?}");
}
