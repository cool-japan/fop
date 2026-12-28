//! Table and footnote layout methods for the layout engine.
//!
//! Handles `fo:table` with its parts, and `fo:footnote`.

use crate::area::{Area, AreaId, AreaTree, AreaType};
use crate::layout::properties::box_traits;
use crate::layout::view::{FoView, Frame};
use crate::layout::{
    BorderCollapse, ColumnWidth, PageNumberResolver, TableLayout, TableLayoutMode,
};
use fop_core::style::{self, ComputedStyle};
use fop_core::{FoNodeData, NodeId};
use fop_types::{Color, Length, Point, Rect, Result, Size};

use super::block_layout::{append, BlockContent};
use super::inline_layout::InlineContext;
use super::markers::PageMarkerView;
use super::table_measure::{column_count, place_cells, sections};
use super::LayoutEngine;

/// The height of every row; the engine does not measure rows.
const ROW_HEIGHT: Length = Length::from_millipoints(30_000);

/// The widths that the columns of a table ask for, one for each column.
///
/// `width` is that of the table, which percentages refer to (XSL-FO 1.1 section
/// 7.28.4). `count` is the number of columns the cells need.
fn column_specs(
    fo_tree: FoView<'_>,
    table_id: NodeId,
    layout: &TableLayout,
    count: usize,
) -> Vec<ColumnWidth> {
    let mut widths = vec![style::ColumnWidth::Auto; count];
    for child_id in fo_tree.children(table_id) {
        if !matches!(fo_tree.data(child_id), Some(FoNodeData::TableColumn)) {
            continue;
        }
        let column = &fo_tree.style(child_id).table;
        // An object that spans several columns has no width for one of them
        // (XSL-FO 1.1 section 7.28.4).
        if column.number_columns_spanned > 1 {
            continue;
        }
        let start = column.column_number.saturating_sub(1) as usize;
        let end = (start + column.number_columns_repeated as usize).min(MAX_COLUMNS);
        if widths.len() < end {
            widths.resize(end, style::ColumnWidth::Auto);
        }
        if let Some(widths) = widths.get_mut(start..end) {
            widths.fill(column.column_width);
        }
    }

    // `proportional-column-width()` shares what the other parts leave.
    let table_width = layout.available_width();
    let (mut fixed_total, mut share_total) = (Length::ZERO, 0.0);
    for width in &widths {
        if let style::ColumnWidth::Given { fixed, share } = width {
            fixed_total += fixed.resolve(table_width);
            share_total += f64::from(*share);
        }
    }
    let rest = layout.content_width_for_columns(widths.len()) - fixed_total;
    let rest = rest.max(Length::ZERO).to_pt();
    let spec = |width: &style::ColumnWidth| match width {
        style::ColumnWidth::Auto => ColumnWidth::Auto,
        style::ColumnWidth::Given { fixed, share } => {
            let mut width = fixed.resolve(table_width);
            if share_total > 0.0 {
                width += Length::from_pt(rest * f64::from(*share) / share_total);
            }
            ColumnWidth::Fixed(width)
        }
    };
    widths.iter().map(spec).collect()
}

/// More columns than any table has; it bounds what a document can ask for.
const MAX_COLUMNS: usize = 10_000;

fn total(widths: &[Length]) -> Length {
    widths.iter().fold(Length::ZERO, |sum, width| sum + *width)
}

impl LayoutEngine<'_> {
    /// Lay out an `fo:table` at `y_offset`: compute the column widths, create the
    /// table area, and place every section. Returns the table area.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn layout_table_node(
        &self,
        fo_tree: FoView<'_>,
        node_id: NodeId,
        area_tree: &mut AreaTree,
        parent_area: AreaId,
        y_offset: Length,
        frame: Frame,
        resolver: &mut PageNumberResolver,
        markers: Option<&PageMarkerView>,
    ) -> Result<AreaId> {
        let style: &ComputedStyle = fo_tree.style(node_id);
        let table_frame = frame.indented(style);
        let layout_mode = match style.table.layout {
            style::TableLayout::Auto => TableLayoutMode::Auto,
            style::TableLayout::Fixed => TableLayoutMode::Fixed,
        };
        let border_collapse = match style.stacking.border_collapse {
            style::BorderCollapse::Collapse => BorderCollapse::Collapse,
            // The engine has no precedence of borders.
            style::BorderCollapse::CollapseWithPrecedence | style::BorderCollapse::Separate => {
                BorderCollapse::Separate
            }
        };
        let layout = TableLayout::new(table_frame.width())
            .with_border_spacing(style.stacking.border_separation_inline)
            .with_layout_mode(layout_mode)
            .with_border_collapse(border_collapse);

        let sections = sections(fo_tree, node_id);
        let specs = column_specs(fo_tree, node_id, &layout, column_count(fo_tree, &sections));
        let column_widths = match layout_mode {
            TableLayoutMode::Fixed => layout.compute_fixed_widths(&specs),
            TableLayoutMode::Auto => {
                self.measure_auto_column_widths(fo_tree, &sections, &specs, &layout)?
            }
        };

        let rect = Rect::new(
            frame.offset_of(table_frame),
            y_offset,
            table_frame.width(),
            Length::ZERO,
        );
        let area = Area::new(AreaType::Block, rect).with_traits(box_traits(style));
        let table_id = append(area_tree, parent_area, area)?;
        let mut height = Length::ZERO;
        for section in sections {
            height = self.layout_table_section(
                fo_tree,
                section,
                area_tree,
                table_id,
                height,
                &column_widths,
                resolver,
                markers,
            )?;
        }
        if let Some(table) = area_tree.get_mut(table_id) {
            table.area.geometry.height = height;
        }
        if let Some(id) = fo_tree.get(node_id).and_then(|node| node.id.clone()) {
            resolver.register_element(id, table_id);
        }
        Ok(table_id)
    }

    /// Lay out the header, footer or a body of a table at `y_offset`. Returns the
    /// position of its bottom edge.
    #[allow(clippy::too_many_arguments)]
    fn layout_table_section(
        &self,
        fo_tree: FoView<'_>,
        section_id: NodeId,
        area_tree: &mut AreaTree,
        table_id: AreaId,
        y_offset: Length,
        column_widths: &[Length],
        resolver: &mut PageNumberResolver,
        markers: Option<&PageMarkerView>,
    ) -> Result<Length> {
        let mut y = y_offset;
        let row_width = total(column_widths);
        for row in place_cells(fo_tree, section_id) {
            let row_rect = Rect::new(Length::ZERO, y, row_width, ROW_HEIGHT);
            let row_area = append(area_tree, table_id, Area::new(AreaType::Block, row_rect))?;
            y += ROW_HEIGHT;

            for cell in row {
                let start = cell.column.min(column_widths.len());
                let end = (start + cell.columns).min(column_widths.len());
                let cell_width = total(&column_widths[start..end]);
                let rect = Rect::new(
                    total(&column_widths[..start]),
                    Length::ZERO,
                    cell_width,
                    ROW_HEIGHT * cell.rows,
                );
                let area = Area::new(AreaType::Block, rect)
                    .with_traits(box_traits(fo_tree.style(cell.id)));
                let cell_area = append(area_tree, row_area, area)?;
                for child_id in fo_tree.children(cell.id) {
                    self.layout_block(
                        fo_tree,
                        child_id,
                        area_tree,
                        cell_area,
                        Length::ZERO,
                        Frame::reference_area(cell_width),
                        resolver,
                        markers,
                    )?;
                }
            }
        }
        Ok(y)
    }

    /// Place collected footnotes at the bottom of the page body region.
    ///
    /// After all flow content has been laid out, this method retrieves all footnote
    /// bodies registered for the page, adds a separator line, and positions each
    /// footnote at the bottom of the body rect.
    pub(super) fn place_footnotes_for_page(
        &self,
        area_tree: &mut AreaTree,
        page_id: AreaId,
        body_rect: Rect,
    ) -> Result<()> {
        use crate::area::BorderStyle;

        // Collect footnote IDs (clone to avoid borrow issues)
        let footnotes: Vec<AreaId> = match area_tree.get_footnotes(page_id) {
            Some(f) if !f.is_empty() => f.clone(),
            _ => return Ok(()), // No footnotes on this page
        };

        // Compute total footnote height (all footnotes + separator)
        let footnote_total_height = area_tree.footnote_height(page_id);

        // Separator Y: bottom of body rect minus total footnote block height
        let separator_y = body_rect.y + body_rect.height - footnote_total_height;

        // Create a thin horizontal footnote separator line (1pt thick, 1/3 page width)
        let separator_width = body_rect.width / 3;
        let separator_rect = Rect::from_point_size(
            Point::new(body_rect.x, separator_y),
            Size::new(separator_width, Length::from_pt(1.0)),
        );
        let mut separator_area = Area::new(AreaType::FootnoteSeparator, separator_rect);
        separator_area.traits = crate::area::TraitSet {
            border_width: Some([
                Length::from_pt(1.0),
                Length::ZERO,
                Length::ZERO,
                Length::ZERO,
            ]),
            border_color: Some([Color::BLACK, Color::BLACK, Color::BLACK, Color::BLACK]),
            border_style: Some([
                BorderStyle::Solid,
                BorderStyle::None,
                BorderStyle::None,
                BorderStyle::None,
            ]),
            ..Default::default()
        };
        let separator_id = area_tree.add_area(separator_area);
        area_tree
            .append_child(page_id, separator_id)
            .map_err(fop_types::FopError::Generic)?;

        // Place each footnote below the separator
        // separator_y + 1pt line + 6pt gap = separator_y + 7pt
        let mut current_y = separator_y + Length::from_pt(7.0);

        for footnote_id in footnotes {
            let footnote_height = if let Some(fn_node) = area_tree.get(footnote_id) {
                fn_node.area.height()
            } else {
                continue;
            };

            // Reposition the footnote to its final location
            if let Some(fn_node) = area_tree.get_mut(footnote_id) {
                fn_node.area.geometry.x = body_rect.x;
                fn_node.area.geometry.y = current_y;
                fn_node.area.geometry.width = body_rect.width;
            }

            // Attach footnote to the page as a top-level sibling of regions
            area_tree
                .append_child(page_id, footnote_id)
                .map_err(fop_types::FopError::Generic)?;

            current_y += footnote_height;
        }

        Ok(())
    }

    /// Lay out an `fo:footnote`: its `fo:inline` on the current line of the
    /// block, and the `fo:footnote-body` as an area for the bottom of the page.
    pub(super) fn layout_footnote(
        &self,
        fo_tree: FoView<'_>,
        node_id: NodeId,
        area_tree: &mut AreaTree,
        block: &BlockContent<'_>,
        resolver: &mut PageNumberResolver,
    ) -> Result<()> {
        for child_id in fo_tree.children(node_id) {
            match fo_tree.data(child_id) {
                Some(FoNodeData::Inline) => {
                    let context = InlineContext::of_block(block);
                    self.layout_inline(fo_tree, child_id, area_tree, block, &context)?;
                }
                Some(FoNodeData::FootnoteBody) => {
                    self.layout_footnote_body(fo_tree, child_id, area_tree, block, resolver)?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn layout_footnote_body(
        &self,
        fo_tree: FoView<'_>,
        node_id: NodeId,
        area_tree: &mut AreaTree,
        block: &BlockContent<'_>,
        resolver: &mut PageNumberResolver,
    ) -> Result<()> {
        // `place_footnotes_for_page` moves it to where it belongs.
        let width = block.frame.width();
        let rect = Rect::new(Length::ZERO, Length::ZERO, width, EMPTY_FOOTNOTE_HEIGHT);
        let footnote_id = area_tree.add_area(Area::new(AreaType::Footnote, rect));
        // The body is in a region of its own.
        let frame = Frame::reference_area(width);
        let mut y = Length::ZERO;
        self.stack_blocks(
            fo_tree,
            node_id,
            area_tree,
            footnote_id,
            &mut y,
            frame,
            resolver,
            None,
        )?;
        if y > Length::ZERO {
            if let Some(footnote) = area_tree.get_mut(footnote_id) {
                footnote.area.geometry.height = y;
            }
        }
        let page = area_tree
            .find_page_ancestor(block.parent_area)
            .or_else(|| area_tree.find_page_ancestor(block.area));
        if let Some(page) = page {
            area_tree.add_footnote(page, footnote_id);
        }
        Ok(())
    }
}

const EMPTY_FOOTNOTE_HEIGHT: Length = Length::from_millipoints(10_000);
