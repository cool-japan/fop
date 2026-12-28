//! Table and footnote layout methods for the layout engine.
//!
//! Handles `fo:table`, `fo:table-header`, `fo:table-body`, `fo:table-footer`,
//! `fo:table-row`, `fo:table-cell`, and `fo:footnote` elements.

use crate::area::{Area, AreaTree, AreaType, BorderStyle, ChildFlow, DisplayAlign, TraitSet};
use crate::layout::{
    extract_keep_constraint, extract_space_before, extract_traits, BorderCollapse, ColumnWidth,
    Keep, PageNumberResolver, TableLayout, TableLayoutMode,
};
use fop_core::{FoArena, FoNodeData, NodeId, PropertyId, PropertyList};
use fop_types::{Color, Length, Point, Rect, Result, Size};

use super::table_measure::cell_spans;
use super::LayoutEngine;

/// Background and borders of a table or cell.
fn box_traits(properties: &PropertyList) -> TraitSet {
    let traits = extract_traits(properties);
    TraitSet {
        background_color: traits.background_color,
        border_width: traits.border_width,
        border_color: traits.border_color,
        border_style: traits.border_style,
        ..TraitSet::default()
    }
}

/// Height of a row whose cells are all empty and that declares none.
const EMPTY_ROW_HEIGHT: Length = Length::from_millipoints(30_000);

/// A cell that has been laid out but whose rows do not have their height yet.
struct PlacedCell {
    area: crate::area::AreaId,
    /// First row, and the number of rows covered
    row: usize,
    rows: usize,
    /// Bottom edge of the content without the space below it
    content_bottom: Length,
    /// Space between the content and the bottom edge of the cell
    space_below: Length,
    align: DisplayAlign,
}

/// Widths of the borders that are drawn: without a style, a border has none.
fn border_widths(traits: &TraitSet) -> [Length; 4] {
    let widths = traits.border_width.unwrap_or([Length::ZERO; 4]);
    let styles = traits.border_style.unwrap_or([BorderStyle::None; 4]);
    std::array::from_fn(|side| match styles[side] {
        BorderStyle::None | BorderStyle::Hidden => Length::ZERO,
        _ => widths[side],
    })
}

/// The `height` declared on a row or cell.
fn declared_height(properties: Option<&PropertyList>) -> Length {
    properties
        .and_then(|p| p.get(PropertyId::Height).ok())
        .and_then(|v| v.as_length())
        .unwrap_or(Length::ZERO)
}

impl LayoutEngine {
    /// Lay out an `fo:table` node: resolve the table-layout/border model, compute
    /// the column widths, create the outer table area, and place every section.
    ///
    /// This is the single entry point shared by both dispatch routes:
    /// * `layout_node` (tables under fo:root / fo:block-container), and
    /// * `layout_block` (tables that are direct children of an fo:flow),
    ///
    /// so a table renders identically wherever it appears.  `available_width` is
    /// the table's inline-progression-dimension and `y_offset` is its block-start
    /// position within `parent_area` (the flow stacks tables like blocks; the
    /// layout_node route passes `0`).  Returns the outer table area id.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn layout_table_node(
        &self,
        fo_tree: &FoArena,
        node_id: NodeId,
        properties: &PropertyList,
        area_tree: &mut AreaTree,
        parent_area: Option<crate::area::AreaId>,
        available_width: Length,
        y_offset: Length,
        resolver: &mut PageNumberResolver,
    ) -> Result<Option<crate::area::AreaId>> {
        // Resolve table-layout (EN_AUTO = 9, EN_FIXED = 51); default fixed.
        let layout_mode = if let Ok(prop) = properties.get(PropertyId::TableLayout) {
            if let Some(enum_val) = prop.as_enum() {
                if enum_val == 9 {
                    TableLayoutMode::Auto
                } else {
                    TableLayoutMode::Fixed
                }
            } else if prop.is_auto() {
                TableLayoutMode::Auto
            } else {
                TableLayoutMode::Fixed
            }
        } else {
            TableLayoutMode::Fixed
        };

        // Resolve border-collapse (EN_COLLAPSE = 28); default separate.
        let border_collapse = if let Ok(prop) = properties.get(PropertyId::BorderCollapse) {
            if let Some(enum_val) = prop.as_enum() {
                if enum_val == 28 {
                    BorderCollapse::Collapse
                } else {
                    BorderCollapse::Separate
                }
            } else if let Some(string_val) = prop.as_string() {
                if string_val == "collapse" {
                    BorderCollapse::Collapse
                } else {
                    BorderCollapse::Separate
                }
            } else {
                BorderCollapse::Separate
            }
        } else {
            BorderCollapse::Separate
        };

        // border-spacing only affects the separate model; default 0pt per spec.
        let border_spacing = if let Ok(prop) = properties.get(PropertyId::BorderSpacing) {
            prop.as_length().unwrap_or(Length::from_pt(0.0))
        } else {
            Length::from_pt(0.0)
        };

        let table_layout = TableLayout::new(available_width)
            .with_border_spacing(border_spacing)
            .with_layout_mode(layout_mode)
            .with_border_collapse(border_collapse);

        // Gather the declared column specs (in document order) and the sections.
        let mut column_specs = Vec::new();
        let mut header_id = None;
        let mut footer_id = None;
        let mut body_ids = Vec::new();

        for child_id in fo_tree.children(node_id) {
            if let Some(child) = fo_tree.get(child_id) {
                match &child.data {
                    FoNodeData::TableColumn { .. } => {
                        if let Some(props) = child.data.properties() {
                            if let Ok(width) = props.get(PropertyId::ColumnWidth) {
                                if let Some(len) = width.as_length() {
                                    column_specs.push(ColumnWidth::Fixed(len));
                                } else if width.is_auto() {
                                    column_specs.push(ColumnWidth::Auto);
                                }
                            } else {
                                column_specs.push(ColumnWidth::Auto);
                            }
                        }
                    }
                    FoNodeData::TableHeader { .. } => header_id = Some(child_id),
                    FoNodeData::TableFooter { .. } => footer_id = Some(child_id),
                    FoNodeData::TableBody { .. } => body_ids.push(child_id),
                    _ => {}
                }
            }
        }

        // Compute the final column widths per the resolved layout mode.
        let computed_widths = match layout_mode {
            TableLayoutMode::Fixed => {
                // Fixed layout is unchanged: undeclared tables collapse to a single
                // proportional column that fills the available width.
                let specs = if column_specs.is_empty() {
                    vec![ColumnWidth::Proportional(1.0)]
                } else {
                    column_specs.clone()
                };
                table_layout.compute_fixed_widths(&specs)
            }
            TableLayoutMode::Auto => {
                // Auto layout measures real cell content (GAP 1).  Undeclared
                // columns are treated as auto and sized from the cells themselves.
                self.measure_auto_column_widths(fo_tree, node_id, &column_specs, &table_layout)
            }
        };

        // Create the outer table area (zero-height placeholder; the real height is
        // computed by layout_table and written back below).
        let table_y = y_offset + extract_space_before(properties);
        let table_rect = Rect::new(Length::ZERO, table_y, available_width, Length::ZERO);

        let traits = box_traits(properties);
        let area = Area::new(AreaType::Block, table_rect).with_traits(traits);
        let table_id = area_tree.add_area(area);

        if let Some(parent) = parent_area {
            area_tree
                .append_child(parent, table_id)
                .map_err(fop_types::FopError::Generic)?;
        }

        // layout_table returns the real total height (sum of all section/row
        // heights); write it back so stacking / float-clear / pagination see the
        // correct bounding box.
        let real_table_height = self.layout_table(
            fo_tree,
            area_tree,
            table_id,
            header_id,
            footer_id,
            &body_ids,
            &computed_widths,
            resolver,
        )?;

        if let Some(table_area_node) = area_tree.get_mut(table_id) {
            table_area_node.area.geometry.height = real_table_height;
            // Rows stay whole; a page break falls between them.
            table_area_node.area.child_flow = ChildFlow::Stacked;
        }

        Ok(Some(table_id))
    }

    /// Layout a complete table with header, body, and footer sections.
    ///
    /// Returns the total height of the table (sum of all section heights), which
    /// the caller must use to update the outer table area's `geometry.height`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn layout_table(
        &self,
        fo_tree: &FoArena,
        area_tree: &mut AreaTree,
        table_id: crate::area::AreaId,
        header_id: Option<NodeId>,
        footer_id: Option<NodeId>,
        body_ids: &[NodeId],
        column_widths: &[Length],
        resolver: &mut PageNumberResolver,
    ) -> Result<Length> {
        let mut current_y = Length::ZERO;

        if let Some(header_id) = header_id {
            current_y = self.layout_table_section(
                fo_tree,
                header_id,
                area_tree,
                table_id,
                current_y,
                column_widths,
                resolver,
            )?;
            // The rows so far are repeated wherever the table continues.
            let header_rows = area_tree.children(table_id).len();
            if let Some(table) = area_tree.get_mut(table_id) {
                table.area.repeated_children = header_rows;
            }
        }

        // Layout all body sections; each call advances current_y to the end of that section.
        for body_id in body_ids {
            current_y = self.layout_table_section(
                fo_tree,
                *body_id,
                area_tree,
                table_id,
                current_y,
                column_widths,
                resolver,
            )?;
        }

        // Layout footer and include its rows in the total height.
        if let Some(fid) = footer_id {
            current_y = self.layout_table_section(
                fo_tree,
                fid,
                area_tree,
                table_id,
                current_y,
                column_widths,
                resolver,
            )?;
        }

        // current_y is now the absolute y-coordinate of the bottom edge of the last
        // row in the table (measured from the table's own origin at y = 0), which is
        // exactly the real height of the table.
        Ok(current_y)
    }

    /// Layout a table section (header, body, or footer)
    #[allow(clippy::too_many_arguments)]
    pub(super) fn layout_table_section(
        &self,
        fo_tree: &FoArena,
        section_id: NodeId,
        area_tree: &mut AreaTree,
        table_id: crate::area::AreaId,
        y_offset: Length,
        column_widths: &[Length],
        resolver: &mut PageNumberResolver,
    ) -> Result<Length> {
        self.layout_table_body(
            fo_tree,
            section_id,
            area_tree,
            table_id,
            y_offset,
            column_widths,
            resolver,
        )
    }

    /// Layout a table body
    #[allow(clippy::too_many_arguments)]
    pub(super) fn layout_table_body(
        &self,
        fo_tree: &FoArena,
        tbody_id: NodeId,
        area_tree: &mut AreaTree,
        table_id: crate::area::AreaId,
        y_offset: Length,
        column_widths: &[Length],
        resolver: &mut PageNumberResolver,
    ) -> Result<Length> {
        let mut current_y = y_offset;

        // Build a grid to track cell spanning
        let rows = fo_tree.children(tbody_id);
        let row_count = rows.len();
        let col_count = column_widths.len();

        // Grid to track which cells are occupied (None = free, Some(original_cell_id) = occupied)
        let mut grid: Vec<Vec<Option<NodeId>>> = vec![vec![None; col_count]; row_count];

        // First pass: Build the grid with span information
        for (row_idx, row_id) in rows.iter().enumerate() {
            if let Some(row_node) = fo_tree.get(*row_id) {
                if matches!(row_node.data, FoNodeData::TableRow { .. }) {
                    let cells = fo_tree.children(*row_id);
                    let mut col_idx = 0;

                    for cell_id in cells {
                        // Find the next free column
                        while col_idx < col_count && grid[row_idx][col_idx].is_some() {
                            col_idx += 1;
                        }

                        if col_idx >= col_count {
                            break;
                        }

                        if let Some(cell_node) = fo_tree.get(cell_id) {
                            if matches!(cell_node.data, FoNodeData::TableCell { .. }) {
                                // Extract colspan and rowspan from properties
                                let (colspan, rowspan) = cell_spans(fo_tree, cell_id);

                                // Mark the grid cells as occupied
                                #[allow(clippy::needless_range_loop)]
                                for r in row_idx..(row_idx + rowspan).min(row_count) {
                                    for c in col_idx..(col_idx + colspan).min(col_count) {
                                        grid[r][c] = Some(cell_id);
                                    }
                                }

                                col_idx += colspan;
                            }
                        }
                    }
                }
            }
        }

        // Second pass: Layout the cells using the grid. The row heights follow from
        // the content, so they are set once all cells are known.
        let mut row_areas: Vec<Option<crate::area::AreaId>> = vec![None; row_count];
        let mut placed: Vec<PlacedCell> = Vec::new();
        for (row_idx, row_id) in rows.iter().enumerate() {
            if let Some(row_node) = fo_tree.get(*row_id) {
                if matches!(row_node.data, FoNodeData::TableRow { .. }) {
                    // Create row area
                    let row_width: Length =
                        column_widths.iter().fold(Length::ZERO, |acc, w| acc + *w);
                    let row_rect = Rect::new(Length::ZERO, Length::ZERO, row_width, Length::ZERO);
                    let mut row_area = Area::new(AreaType::Block, row_rect);
                    if let Some(props) = row_node.data.properties() {
                        row_area.traits = box_traits(props);
                        let keep = extract_keep_constraint(props);
                        if keep.has_constraint() {
                            row_area = row_area.with_keep_constraint(keep);
                        }
                    }
                    let row_area_id = area_tree.add_area(row_area);

                    row_areas[row_idx] = Some(row_area_id);
                    area_tree
                        .append_child(table_id, row_area_id)
                        .map_err(fop_types::FopError::Generic)?;

                    // Layout cells for this row
                    let cells = fo_tree.children(*row_id);

                    for cell_id in cells {
                        if let Some(cell_node) = fo_tree.get(cell_id) {
                            if matches!(cell_node.data, FoNodeData::TableCell { .. }) {
                                // Find this cell's position in the grid
                                let mut cell_col_idx = 0;
                                let mut found = false;
                                for c in 0..col_count {
                                    if grid[row_idx][c] == Some(cell_id) {
                                        // Check if this is the origin cell (not a spanned cell)
                                        let is_origin = if row_idx > 0 {
                                            grid[row_idx - 1][c] != Some(cell_id)
                                        } else {
                                            true
                                        } && if c > 0 {
                                            grid[row_idx][c - 1] != Some(cell_id)
                                        } else {
                                            true
                                        };

                                        if is_origin {
                                            cell_col_idx = c;
                                            found = true;
                                            break;
                                        }
                                    }
                                }

                                if !found {
                                    continue; // This cell was already laid out in a previous row (rowspan)
                                }

                                // Extract colspan and rowspan
                                let (colspan, rowspan) = cell_spans(fo_tree, cell_id);

                                // Calculate cell position and dimensions
                                let cell_x: Length = column_widths[..cell_col_idx]
                                    .iter()
                                    .fold(Length::ZERO, |acc, w| acc + *w);

                                let cell_width: Length = column_widths
                                    [cell_col_idx..(cell_col_idx + colspan).min(col_count)]
                                    .iter()
                                    .fold(Length::ZERO, |acc, w| acc + *w);

                                // Create cell area
                                let cell_rect =
                                    Rect::new(cell_x, Length::ZERO, cell_width, Length::ZERO);
                                let props = cell_node.data.properties();
                                let all = props.map(extract_traits).unwrap_or_default();
                                let traits = props.map(box_traits).unwrap_or_default();
                                let border = border_widths(&traits);
                                let padding = all.padding.unwrap_or([Length::ZERO; 4]);
                                let inset = |side: usize| border[side] + padding[side];

                                let cell_area =
                                    Area::new(AreaType::Block, cell_rect).with_traits(traits);
                                let cell_area_id = area_tree.add_area(cell_area);

                                area_tree
                                    .append_child(row_area_id, cell_area_id)
                                    .map_err(fop_types::FopError::Generic)?;

                                // Layout cell content (blocks), one below the other
                                let content_width =
                                    (cell_width - inset(1) - inset(3)).max(Length::ZERO);
                                let mut bottom = inset(0);
                                for child_id in fo_tree.children(cell_id) {
                                    if let Some(new_bottom) = self.layout_nested_block(
                                        fo_tree,
                                        child_id,
                                        area_tree,
                                        cell_area_id,
                                        bottom,
                                        content_width,
                                        resolver,
                                    )? {
                                        bottom = new_bottom;
                                    }
                                }
                                for id in area_tree.children(cell_area_id) {
                                    if let Some(child) = area_tree.get_mut(id) {
                                        child.area.geometry.x += inset(3);
                                    }
                                }
                                // `height` is that of the content; the cell adds its insets.
                                let declared = declared_height(props);
                                let filler = (inset(0) + declared - bottom).max(Length::ZERO);
                                placed.push(PlacedCell {
                                    area: cell_area_id,
                                    row: row_idx,
                                    rows: rowspan.min(row_count - row_idx).max(1),
                                    content_bottom: bottom,
                                    space_below: inset(2) + filler,
                                    align: all.display_align.unwrap_or(DisplayAlign::Before),
                                });
                            }
                        }
                    }
                }
            }
        }

        // Rows are as high as their highest cell; a cell over several rows makes the
        // last of them higher if they do not have enough room for it.
        let mut heights: Vec<Length> = rows
            .iter()
            .map(|id| declared_height(fo_tree.get(*id).and_then(|n| n.data.properties())))
            .collect();
        placed.sort_by_key(|cell| cell.row + cell.rows);
        for cell in &placed {
            let last = cell.row + cell.rows - 1;
            let above = heights[cell.row..last]
                .iter()
                .fold(Length::ZERO, |sum, h| sum + *h);
            heights[last] = heights[last].max(cell.content_bottom + cell.space_below - above);
        }
        for (row, area_id) in row_areas.iter().enumerate() {
            let Some(area_id) = *area_id else { continue };
            if heights[row] <= Length::ZERO {
                heights[row] = EMPTY_ROW_HEIGHT;
            }
            // A page break must not cut through a cell that began further up.
            let covered = placed.iter().any(|c| c.row < row && row < c.row + c.rows);
            if let Some(node) = area_tree.get_mut(area_id) {
                node.area.geometry.y = current_y;
                node.area.geometry.height = heights[row];
                if covered {
                    let mut keep = node.area.keep_constraint.unwrap_or_default();
                    keep.keep_with_previous = Keep::Always;
                    node.area.keep_constraint = Some(keep);
                }
            }
            current_y += heights[row];
        }
        for cell in &placed {
            let height = heights[cell.row..cell.row + cell.rows]
                .iter()
                .fold(Length::ZERO, |sum, h| sum + *h);
            if let Some(node) = area_tree.get_mut(cell.area) {
                node.area.geometry.height = height;
            }
            let free = (height - cell.content_bottom - cell.space_below).max(Length::ZERO);
            let shift = match cell.align {
                DisplayAlign::Center => free / 2,
                DisplayAlign::After => free,
                _ => continue,
            };
            for id in area_tree.children(cell.area) {
                if let Some(child) = area_tree.get_mut(id) {
                    child.area.geometry.y += shift;
                }
            }
        }

        Ok(current_y)
    }

    /// Place collected footnotes at the bottom of the page body region.
    ///
    /// After all flow content has been laid out, this method retrieves all footnote
    /// bodies registered for the page, adds a separator line, and positions each
    /// footnote at the bottom of the body rect.
    pub(super) fn place_footnotes_for_page(
        &self,
        area_tree: &mut AreaTree,
        page_id: crate::area::AreaId,
        body_rect: Rect,
    ) -> Result<()> {
        use crate::area::AreaId;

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

    /// Layout a fo:footnote element.
    ///
    /// Renders the fo:inline reference mark inline within the current block, and
    /// collects the fo:footnote-body content as a Footnote area at the page bottom.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn layout_footnote(
        &self,
        fo_tree: &FoArena,
        footnote_node_id: NodeId,
        area_tree: &mut AreaTree,
        block_area_id: crate::area::AreaId,
        block_parent_area_id: crate::area::AreaId,
        available_width: Length,
        line_height: Length,
        parent_traits: &TraitSet,
        first_line_indent: Length,
        y_offset: Length,
        resolver: &mut PageNumberResolver,
    ) -> Result<()> {
        let children = fo_tree.children(footnote_node_id);

        let mut inline_child: Option<NodeId> = None;
        let mut body_child: Option<NodeId> = None;

        // Separate the fo:inline reference mark from the fo:footnote-body
        for child_id in children {
            if let Some(child_node) = fo_tree.get(child_id) {
                match &child_node.data {
                    FoNodeData::Inline { .. } => {
                        inline_child = Some(child_id);
                    }
                    FoNodeData::FootnoteBody { .. } => {
                        body_child = Some(child_id);
                    }
                    _ => {}
                }
            }
        }

        // 1. Render the reference mark (fo:inline) inline within the current block
        if let Some(inline_id) = inline_child {
            self.layout_inline(
                fo_tree,
                inline_id,
                area_tree,
                block_area_id,
                available_width,
                line_height,
                &parent_traits.for_text(),
                first_line_indent,
                y_offset,
            )?;
        }

        // 2. Layout the footnote body as a Footnote area and register it with the page
        if let Some(body_id) = body_child {
            let footnote_width = available_width;
            let footnote_line_height = Length::from_pt(10.0); // Default 10pt for footnote text

            // Create a container area for the footnote body
            let footnote_rect = Rect::from_point_size(
                Point::ZERO, // Position will be set by place_footnotes later
                Size::new(footnote_width, footnote_line_height),
            );
            let footnote_area = Area::new(AreaType::Footnote, footnote_rect);
            let footnote_area_id = area_tree.add_area(footnote_area);

            // Layout children of fo:footnote-body (usually fo:block elements)
            let body_children = fo_tree.children(body_id);
            let mut current_y = Length::ZERO;

            for body_child_id in body_children {
                if let Some(child_area_id) = self.layout_block(
                    fo_tree,
                    body_child_id,
                    area_tree,
                    footnote_area_id,
                    current_y,
                    footnote_width,
                    resolver,
                )? {
                    if let Some(child_area) = area_tree.get(child_area_id) {
                        current_y = child_area.area.geometry.y + child_area.area.height();
                    }
                }
            }

            // Update footnote area height to match content
            if current_y > Length::ZERO {
                if let Some(fn_node) = area_tree.get_mut(footnote_area_id) {
                    fn_node.area.geometry.height = current_y;
                }
            }

            // Find the page ancestor and register the footnote
            // Walk up: block_area_id -> parent (region) -> page
            let page_id = area_tree
                .find_page_ancestor(block_parent_area_id)
                .or_else(|| area_tree.find_page_ancestor(block_area_id));

            if let Some(pid) = page_id {
                area_tree.add_footnote(pid, footnote_area_id);
            }
        }

        Ok(())
    }
}
