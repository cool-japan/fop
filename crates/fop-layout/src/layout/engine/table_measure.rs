//! Content measurement for automatic table layout (`table-layout="auto"`).
//!
//! XSL-FO §7.26.17 requires the columns of an automatic-layout table to be
//! sized to their content: a column holding a single short word must end up
//! narrower than a column holding a long sentence.  Achieving that means
//! measuring, for every cell, two intrinsic widths:
//!
//! * the **minimum content width** — the widest *unbreakable* unit (the widest
//!   word, or widest atomic inline) below which the content would overflow even
//!   with unlimited line breaking; and
//! * the **maximum content width** — the width the content would occupy if laid
//!   out on a single line with no wrapping at all.
//!
//! These are folded, column by column, into [`ColumnInfo`] min/max widths and
//! handed to the already-correct CSS2.1 distributor
//! [`TableLayout::compute_auto_widths`].  Cells that span several columns
//! (`number-columns-spanned`) impose their intrinsic widths on the *set* of
//! columns they cover, per the standard distribution rule.
//!
//! All widths come from [`crate::layout::properties::measure_text_metrics`], so the
//! column widths
//! agree with the Knuth-Plass line breaker and the rendered area geometry.

use crate::area::TraitSet;
use crate::layout::properties::{measure_text_metrics, traits};
use crate::layout::view::FoView;
use crate::layout::{ColumnInfo, ColumnWidth, TableLayout};
use fop_core::{FoNodeData, NodeId};
use fop_types::{Length, Result};

use super::LayoutEngine;

/// Intrinsic (min, max) content widths measured for one spanning cell, deferred
/// until all single-column cells have established the per-column baselines.
struct SpanMeasure {
    /// First column the cell covers.
    start: usize,
    /// Number of columns the cell covers (already clamped to the grid).
    span: usize,
    /// Minimum content width of the cell.
    min: Length,
    /// Maximum content width of the cell.
    max: Length,
}

impl LayoutEngine<'_> {
    /// Compute final column widths for an automatic-layout table by measuring
    /// the real content of every cell.
    ///
    /// `column_specs` has the width that each column asks for.
    ///
    /// The returned vector always has one entry per grid column and, whenever the
    /// content fits, sums to exactly the table's content width so the table fills
    /// its inline-progression-dimension (leftover space is distributed across the
    /// auto columns in proportion to their maximum content width).
    pub(super) fn measure_auto_column_widths(
        &self,
        fo_tree: FoView<'_>,
        sections: &[NodeId],
        column_specs: &[ColumnWidth],
        table_layout: &TableLayout,
    ) -> Result<Vec<Length>> {
        let n_cols = column_specs.len();

        // Per-column intrinsic widths gathered from non-spanning cells.
        let mut col_min = vec![Length::ZERO; n_cols];
        let mut col_max = vec![Length::ZERO; n_cols];
        let mut spanning: Vec<SpanMeasure> = Vec::new();

        let rows = sections.iter().flat_map(|id| place_cells(fo_tree, *id));
        for cell in rows.flatten() {
            let (min, max) = self.measure_block_context(fo_tree, cell.id)?;
            match (cell.columns, cell.column) {
                (1, column) if column < n_cols => {
                    col_min[column] = col_min[column].max(min);
                    col_max[column] = col_max[column].max(max);
                }
                (span, start) => spanning.push(SpanMeasure {
                    start,
                    span,
                    min,
                    max,
                }),
            }
        }

        // Spanning cells raise the *sum* of the columns they cover to at least
        // their own intrinsic width (the standard distribution rule).
        for span in &spanning {
            distribute_span(&mut col_min, span.start, span.span, span.min);
            distribute_span(&mut col_max, span.start, span.span, span.max);
        }
        for i in 0..n_cols {
            if col_max[i] < col_min[i] {
                col_max[i] = col_min[i];
            }
        }

        let column_info: Vec<ColumnInfo> = column_specs
            .iter()
            .zip(col_min.iter().zip(&col_max))
            .map(|(spec, (min, max))| ColumnInfo::with_widths(spec.clone(), *min, *max))
            .collect();

        let mut widths = table_layout.compute_auto_widths(&column_info);
        self.fill_auto_leftover(&mut widths, &column_info, table_layout);
        Ok(widths)
    }

    /// Grow auto columns so the column boxes exactly span the table's content
    /// width when the content fits (CSS2.1 only assigns max widths in that case,
    /// leaving the table narrower than its IPD).  Leftover space is shared among
    /// the auto columns in proportion to their maximum content width, so wider
    /// content keeps getting the wider column.  Never shrinks a column, so the
    /// min-content guarantee established by `compute_auto_widths` is preserved.
    fn fill_auto_leftover(
        &self,
        widths: &mut [Length],
        column_info: &[ColumnInfo],
        table_layout: &TableLayout,
    ) {
        let n = widths.len();
        if n == 0 {
            return;
        }
        let target = table_layout.content_width_for_columns(n);
        let used = widths.iter().fold(Length::ZERO, |acc, w| acc + *w);
        let leftover = target - used;
        // Only ever distribute genuine slack; a tiny epsilon avoids fighting f64
        // rounding when the columns already fill the table.
        if leftover <= Length::from_pt(0.01) {
            return;
        }

        let auto_idx: Vec<usize> = (0..n)
            .filter(|&i| matches!(column_info[i].width_spec, ColumnWidth::Auto))
            .collect();
        if auto_idx.is_empty() {
            return;
        }

        let total_max: f64 = auto_idx
            .iter()
            .map(|&i| column_info[i].max_width.to_pt())
            .sum();

        // Distribute the leftover; the last auto column absorbs the running
        // remainder so the totals add up to `target` exactly (no rounding drift).
        let mut distributed = Length::ZERO;
        let last = auto_idx.len() - 1;
        for (k, &i) in auto_idx.iter().enumerate() {
            let add = if k == last {
                leftover - distributed
            } else if total_max > 0.0 {
                Length::from_pt(leftover.to_pt() * column_info[i].max_width.to_pt() / total_max)
            } else {
                Length::from_pt(leftover.to_pt() / auto_idx.len() as f64)
            };
            widths[i] += add;
            distributed += add;
        }
    }

    /// Measure the intrinsic `(min, max)` content widths of the block formatting
    /// context rooted at `node_id`, such as a table cell.
    ///
    /// Inline siblings accumulate into a running line; block-level siblings flush
    /// that line and recurse, because each block starts on a fresh line. `min` is
    /// the widest unbreakable unit; `max` is the widest completed line.
    fn measure_block_context(
        &self,
        fo_tree: FoView<'_>,
        node_id: NodeId,
    ) -> Result<(Length, Length)> {
        let mut min = Length::ZERO;
        let mut block_max = Length::ZERO;
        let mut run = Length::ZERO;

        for child_id in fo_tree.children(node_id) {
            let Some(data) = fo_tree.data(child_id) else {
                continue;
            };
            let child_min;
            if is_inline_level(data) {
                let child_run;
                (child_min, child_run) = self.measure_inline_run(fo_tree, child_id)?;
                run += child_run;
            } else {
                // Block-level (or unknown container): flush the current line.
                block_max = block_max.max(run);
                run = Length::ZERO;
                let child_max;
                (child_min, child_max) = self.measure_block_context(fo_tree, child_id)?;
                block_max = block_max.max(child_max);
            }
            min = min.max(child_min);
        }

        Ok((min, block_max.max(run)))
    }

    /// Measure the text of an inline-level node, flattening the whole subtree
    /// onto one notional line. Returns `(min, total)` where `min` is the widest
    /// unbreakable word and `total` is the un-wrapped line width.
    fn measure_inline_run(&self, fo_tree: FoView<'_>, node_id: NodeId) -> Result<(Length, Length)> {
        match fo_tree.data(node_id) {
            Some(FoNodeData::Text(text)) => {
                self.measure_text_run(text, &traits(fo_tree.style(node_id)))
            }
            // It is the atomic content itself.
            Some(FoNodeData::Character { character }) => {
                let traits = traits(fo_tree.style(node_id));
                let glyph = character.to_string();
                let width = measure_text_metrics(&glyph, &traits, self.services())?;
                Ok((width, width))
            }
            // Leaders are elastic: they contribute no intrinsic width.
            Some(FoNodeData::Leader) => Ok((Length::ZERO, Length::ZERO)),
            _ => {
                let children = fo_tree.children(node_id);
                let mut widths = (Length::ZERO, Length::ZERO);
                for child_id in children {
                    let (min, total) = self.measure_inline_run(fo_tree, child_id)?;
                    widths = (widths.0.max(min), widths.1 + total);
                }
                Ok(widths)
            }
        }
    }

    /// Measure a single text run with the real font metrics.
    ///
    /// Returns `(min_word, full)`:
    /// * `min_word` — the widest single whitespace-delimited word (the smallest
    ///   width at which the run never overflows); and
    /// * `full` — the advance width of the entire run on one line (its max width).
    fn measure_text_run(&self, text: &str, traits: &TraitSet) -> Result<(Length, Length)> {
        // Measured as it is laid out: with its white space collapsed.
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if text.is_empty() {
            return Ok((Length::ZERO, Length::ZERO));
        }
        let full = measure_text_metrics(&text, traits, self.services())?;
        let mut min_word = Length::ZERO;
        for word in text.split_whitespace() {
            let w = measure_text_metrics(word, traits, self.services())?;
            min_word = min_word.max(w);
        }
        Ok((min_word, full))
    }
}

/// Is this node laid out inline (contributing to the current line) rather than
/// starting a new block-level line?
fn is_inline_level(data: &FoNodeData) -> bool {
    matches!(
        data,
        FoNodeData::Text(_)
            | FoNodeData::Inline
            | FoNodeData::InlineContainer
            | FoNodeData::BasicLink { .. }
            | FoNodeData::Character { .. }
            | FoNodeData::PageNumber
            | FoNodeData::PageNumberCitation { .. }
            | FoNodeData::PageNumberCitationLast { .. }
            | FoNodeData::Leader
            | FoNodeData::BidiOverride
    )
}

/// The sections of a table in the order of their areas: the header, the bodies,
/// and the footer
pub(super) fn sections(fo_tree: FoView<'_>, table_id: NodeId) -> Vec<NodeId> {
    let order = |id: &NodeId| match fo_tree.data(*id) {
        Some(FoNodeData::TableHeader) => Some(0),
        Some(FoNodeData::TableBody) => Some(1),
        Some(FoNodeData::TableFooter) => Some(2),
        _ => None,
    };
    let mut sections = fo_tree.children(table_id);
    sections.retain(|id| order(id).is_some());
    sections.sort_by_key(order);
    sections
}

/// A cell in the grid of a table section
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct PlacedCell {
    pub(super) id: NodeId,
    /// The first column, counted from zero
    pub(super) column: usize,
    /// How many columns it spans
    pub(super) columns: usize,
    /// How many rows it spans, all of which exist
    pub(super) rows: i32,
}

/// The cells of a table section by the row in which they start
pub(super) fn place_cells(fo_tree: FoView<'_>, section_id: NodeId) -> Vec<Vec<PlacedCell>> {
    let mut rows = fo_tree.children(section_id);
    rows.retain(|id| matches!(fo_tree.data(*id), Some(FoNodeData::TableRow)));
    let row_count = rows.len();
    let place_row = |(index, row_id): (usize, NodeId)| {
        let cells = fo_tree.children(row_id).into_iter();
        let cells = cells.filter(|id| matches!(fo_tree.data(*id), Some(FoNodeData::TableCell)));
        let place = |id| {
            let cell = &fo_tree.style(id).table;
            let rows = (cell.number_rows_spanned as usize).min(row_count - index);
            PlacedCell {
                id,
                // Cells of rows above are taken into account.
                column: cell.column_number.saturating_sub(1) as usize,
                columns: cell.number_columns_spanned.max(1) as usize,
                rows: i32::try_from(rows).unwrap_or(i32::MAX),
            }
        };
        cells.map(place).collect()
    };
    rows.into_iter().enumerate().map(place_row).collect()
}

/// The number of columns that the cells of a table take
pub(super) fn column_count(fo_tree: FoView<'_>, sections: &[NodeId]) -> usize {
    let rows = sections.iter().flat_map(|id| place_cells(fo_tree, *id));
    let ends = rows.flatten().map(|cell| cell.column + cell.columns);
    ends.max().unwrap_or(0).max(1)
}

/// Raise the sum of `arr[start..start+span]` to at least `required`, distributing
/// any deficit across the covered columns (proportionally to their current
/// widths, or equally when they are all zero).  The last covered column absorbs
/// the running remainder so the post-condition `sum >= required` holds exactly.
fn distribute_span(arr: &mut [Length], start: usize, span: usize, required: Length) {
    let end = (start + span).min(arr.len());
    if start >= end {
        return;
    }
    let current = arr[start..end].iter().fold(Length::ZERO, |acc, w| acc + *w);
    if required <= current {
        return;
    }
    let deficit = required - current;
    let sum_pt = current.to_pt();
    let count = end - start;

    let mut distributed = Length::ZERO;
    for (k, i) in (start..end).enumerate() {
        let add = if k + 1 == count {
            deficit - distributed
        } else if sum_pt > 0.0 {
            Length::from_pt(deficit.to_pt() * arr[i].to_pt() / sum_pt)
        } else {
            Length::from_pt(deficit.to_pt() / count as f64)
        };
        arr[i] += add;
        distributed += add;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::test_support::{flow, node};
    use fop_core::FoTree;

    /// A table with the id `t` that has the given rows
    fn table(columns: &str, rows: &str) -> FoTree {
        flow(&format!(
            r#"<fo:table id="t" table-layout="auto" width="100%">{columns}<fo:table-body>{rows}</fo:table-body></fo:table>"#
        ))
    }

    fn cell(id: &str, text: &str) -> String {
        format!(r#"<fo:table-cell id="{id}"><fo:block>{text}</fo:block></fo:table-cell>"#)
    }

    /// The narrowest and the greatest width of the content of an object
    fn content_widths(tree: &FoTree, id: &str) -> (Length, Length) {
        let widths = LayoutEngine::new().measure_block_context(FoView::new(tree), node(tree, id));
        widths.expect("test: widths")
    }

    /// The widths of the columns of the table in 451pt
    fn auto_widths(tree: &FoTree) -> Vec<Length> {
        let layout = TableLayout::new(Length::from_pt(451.0))
            .with_border_spacing(Length::ZERO)
            .with_layout_mode(crate::layout::TableLayoutMode::Auto);
        let view = FoView::new(tree);
        let sections = sections(view, node(tree, "t"));
        let specs = vec![ColumnWidth::Auto; column_count(view, &sections)];
        let widths =
            LayoutEngine::new().measure_auto_column_widths(view, &sections, &specs, &layout);
        widths.expect("test: widths")
    }

    #[test]
    fn test_measure_text_run_min_is_widest_word() {
        let engine = LayoutEngine::new();
        let traits = TraitSet::default();
        let measure = |text| {
            engine
                .measure_text_run(text, &traits)
                .expect("test: widths")
        };
        let (min, max) = measure("hi there everyone");
        // The full single-line width must exceed the widest individual word.
        assert!(max > min, "max {:?} should exceed min {:?}", max, min);
        // The widest word ("everyone") is wider than the narrowest ("hi").
        let (hi_min, _) = measure("hi");
        assert!(min > hi_min, "widest word should beat a 2-char word");
    }

    #[test]
    fn test_cell_min_le_max_and_positive() {
        let row = format!(
            "<fo:table-row>{}</fo:table-row>",
            cell("c", "longer phrase here")
        );
        let (min, max) = content_widths(&table("", &row), "c");
        assert!(min > Length::ZERO, "min should be positive");
        assert!(max > min, "max {max:?} > min {min:?}");
    }

    #[test]
    fn test_auto_widths_short_lt_long_and_fill_table() {
        let row = format!(
            "<fo:table-row>{}{}</fo:table-row>",
            cell("a", "Hi"),
            cell("b", "a much longer cell value that needs more width")
        );
        let tree = table("<fo:table-column/><fo:table-column/>", &row);
        let widths = auto_widths(&tree);
        assert_eq!(widths.len(), 2);
        // Columns have the size of their content, so the first is narrower.
        assert!(widths[0] < widths[1], "{widths:?}");
        for (width, id) in widths.iter().zip(["a", "b"]) {
            assert!(*width >= content_widths(&tree, id).0, "column of {id}");
        }
        // The columns fill the whole content width.
        assert_eq!(widths[0] + widths[1], Length::from_pt(451.0));
    }

    #[test]
    fn test_undeclared_columns_default_to_auto() {
        let row = format!(
            "<fo:table-row>{}{}</fo:table-row>",
            cell("a", "x"),
            cell("b", "a long stretch of words here")
        );
        let widths = auto_widths(&table("", &row));
        assert_eq!(widths.len(), 2, "column count derived from cells");
        assert!(widths[0] < widths[1]);
    }

    #[test]
    fn test_colspan_raises_covered_columns() {
        // A cell spanning two columns lifts the *sum* of the covered columns to at
        // least the content width of the cell.
        let rows = format!(
            r#"<fo:table-row><fo:table-cell id="s" number-columns-spanned="2"><fo:block>a wide spanning header that covers both columns</fo:block></fo:table-cell></fo:table-row><fo:table-row>{}{}</fo:table-row>"#,
            cell("a", "a"),
            cell("b", "b")
        );
        let tree = table("", &rows);
        let widths = auto_widths(&tree);
        assert_eq!(widths.len(), 2);
        let (_, span_max) = content_widths(&tree, "s");
        assert!(widths[0] + widths[1] >= span_max, "{widths:?} {span_max:?}");
    }

    #[test]
    fn test_distribute_span_helper_meets_requirement() {
        let mut arr = vec![Length::from_pt(10.0), Length::from_pt(30.0)];
        distribute_span(&mut arr, 0, 2, Length::from_pt(100.0));
        let sum = arr[0] + arr[1];
        assert!((sum.to_pt() - 100.0).abs() < 0.01, "sum {:?}", sum);
        // Proportional to the originals (10:30) → col0 < col1.
        assert!(arr[0] < arr[1]);
    }

    /// The font size of a cell reaches the text in its blocks.
    #[test]
    fn test_font_size_widens_measurement() {
        let row = format!(
            r#"<fo:table-row><fo:table-cell id="big" font-size="24pt"><fo:block>Word</fo:block></fo:table-cell>{}</fo:table-row>"#,
            cell("small", "Word")
        );
        let tree = table("", &row);
        let (_, big) = content_widths(&tree, "big");
        let (_, small) = content_widths(&tree, "small");
        assert!(small > Length::ZERO);
        assert!((big.to_pt() - 2.0 * small.to_pt()).abs() < 0.01);
    }

    #[test]
    fn cells_are_placed_below_cells_that_span_rows() {
        let rows = r#"<fo:table-row><fo:table-cell number-rows-spanned="9"><fo:block/></fo:table-cell><fo:table-cell><fo:block/></fo:table-cell></fo:table-row><fo:table-row><fo:table-cell number-columns-spanned="2"><fo:block/></fo:table-cell></fo:table-row>"#;
        let tree = table("", rows);
        let view = FoView::new(&tree);
        let sections = sections(view, node(&tree, "t"));
        let rows = place_cells(view, sections[0]);
        let places: Vec<Vec<_>> = rows
            .iter()
            .map(|row| {
                row.iter()
                    .map(|cell| (cell.column, cell.columns, cell.rows))
                    .collect()
            })
            .collect();
        // The first cell ends with the last row.
        assert_eq!(places, [vec![(0, 1, 2), (1, 1, 1)], vec![(1, 2, 1)]]);
        assert_eq!(column_count(view, &sections), 3);
    }
}
