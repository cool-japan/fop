//! `fo:table`: its grid, the widths of its columns and its borders
//!
//! A [`Table`] is what does not depend on the width. The
//! [source](super::source::FlowSource) lays out groups of [rows] of it, one after the
//! other.

mod border;
mod columns;
mod grid;
pub(in crate::flow) mod paint;
pub mod rows;

use super::source::CellEdge;
use super::viewport::{share_of_auto_margins, Limits};
use super::BlockItem;
use super::Measure;
use crate::events::TABLE_TOO_WIDE;
use crate::flow::element::List;
use crate::flow::frame::Edge;
use crate::flow::style::inline_edges;
use crate::flow::tree::{Origin, Walk};
use crate::flow::{LayoutContext, Mpt};
use border::Borders;
use columns::Width;
use fop_context::{Event, Severity};
use fop_core::style::{
    AutoLength, BorderCollapse, Conditionality, LengthPercent, TableLayout, Visibility,
};
use fop_core::{ComputedStyle, FoTree, NodeId, Result};
use fop_types::{Color, DiagnosticCode, Length};
use grid::{Grid, Object, Part};
use std::ops::Range;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

/// A table at any width
#[derive(Debug)]
pub struct Table {
    object: Object,
    grid: Grid,
    columns: Vec<Width>,
    /// Which columns of the document are shown, if some collapse
    shown: Option<Arc<[bool]>>,
    /// Its least and its best width
    natural: [Mpt; 2],
    /// How much of the room beside it goes to the start-side: 0 to 1
    align: f64,
    /// The distance between cells in the inline- and the block-progression-direction
    separation: [Mpt; 2],
    /// The half lines around each cell if the borders collapse: at its before-, after-,
    /// start- and end-edge
    insets: Option<Vec<[Mpt; 4]>>,
    /// The cells without borders and background because they are empty, in order
    hidden: Vec<usize>,
    settled: OnceLock<Settled>,
    /// Where the columns begin and the last one ends, for the last width
    offsets: Mutex<Option<(Mpt, Arc<[Mpt]>)>>,
}

/// What is known when header and footer have been laid out
#[derive(Clone, Copy, Debug, Default)]
struct Settled {
    /// Whether the header and the footer have places of their own, outside of the rows
    repeated: [bool; 2],
    /// Room for the outer half of the lines around a table whose borders collapse
    edge: [Edge; 2],
    /// The rooms at a break below the repeated header and above the repeated footer: how
    /// far the middle of the line there is from what is above it and from what is below it
    gaps: [[Mpt; 2]; 2],
    /// The part of `edge` at a break that is inside of the lines, for what the rows there
    /// have no room for
    inner: [Mpt; 2],
}

/// An absolute length, or 0 for a percentage of something that is not known
fn absolute(length: AutoLength) -> Mpt {
    let given = length.given().and_then(LengthPercent::as_length);
    given.map_or(0, |length| length.to_mpt().max(0))
}

/// Reports a value that has no effect.
fn unsupported(
    cx: &LayoutContext<'_>,
    node: NodeId,
    property: &'static str,
    message: &'static str,
) -> Result<()> {
    let id = DiagnosticCode::UnsupportedPropertyValue.event_id();
    let mut event = Event::new(id, Severity::Warning, message).with_param("property", property);
    if let Some(node) = cx.tree.get(node) {
        event = event.at(node.location);
    }
    Ok(cx.services.ctx.report(event)?)
}

impl Table {
    /// Finds the rows and columns of a table. `walk` is over its content. The widths of
    /// columns with [`Self::is_measured`] are still missing.
    pub(super) fn new(
        object: (NodeId, Arc<ComputedStyle>),
        walk: Walk<'_>,
        align: f64,
        cx: &mut LayoutContext<'_>,
    ) -> Result<Self> {
        let (node, style) = object;
        let mut grid = Grid::new(walk, cx)?;
        if style.stacking.border_collapse == BorderCollapse::Separate {
            grid.leave_out_hidden_rows(cx.tree);
        }
        let align = share_of_auto_margins(&style, false).unwrap_or(align);
        let mut table = Self {
            object: Object { node, style },
            grid,
            columns: Vec::new(),
            shown: None,
            natural: [0; 2],
            align,
            separation: [0; 2],
            insets: None,
            hidden: Vec::new(),
            settled: OnceLock::new(),
            offsets: Mutex::new(None),
        };
        table.report_unsupported(cx)?;
        table = table.with_columns();
        // Their widths in the first row count for those of the columns.
        table.grid.leave_out_collapsed_rows(cx.tree);
        table.shown = table.grid.shown_columns(&table.object.style);
        if let Some(shown) = &table.shown {
            table.grid.leave_out_columns(shown, cx.tree);
            let mut shown = shown.iter();
            table
                .columns
                .retain(|_| shown.next().copied().unwrap_or(true));
        }
        Ok(table.with_borders(cx.tree))
    }

    /// The table on one page: header and footer are what `walk`, which is over the content of
    /// the table, finds with the markers of the page. Of the other rows there are only those
    /// around `rows`, whose number is the second result.
    pub(super) fn on_page(
        &self,
        walk: Walk<'_>,
        rows: Range<usize>,
        cx: &mut LayoutContext<'_>,
    ) -> Result<(Self, Range<usize>)> {
        let rows = self.grid.tied_around(rows);
        let declared = self.shown.as_ref().map(|shown| shown.len());
        let mut ends = Grid::ends(walk, declared.unwrap_or(self.columns.len()), cx)?;
        let style = &self.object.style;
        if style.stacking.border_collapse == BorderCollapse::Separate {
            ends.leave_out_hidden_rows(cx.tree);
        }
        ends.leave_out_collapsed_rows(cx.tree);
        if let Some(shown) = &self.shown {
            ends.leave_out_columns(shown, cx.tree);
        }
        let table = Self {
            object: self.object.clone(),
            grid: self.grid.on_page(&ends, rows.clone()),
            columns: self.columns.clone(),
            shown: self.shown.clone(),
            natural: self.natural,
            align: self.align,
            separation: self.separation,
            insets: None,
            hidden: Vec::new(),
            settled: self.settled.clone(),
            offsets: Mutex::new(None),
        };
        Ok((table.with_borders(cx.tree), rows))
    }

    /// The number of a row, in this table with the rows `rows` of `other` between header and
    /// footer, that has the number `row` there
    fn number_on_page(&self, other: &Self, rows: &Range<usize>, row: usize) -> usize {
        let first = |table: &Self, part: Part| table.grid.section(part).map(|s| s.rows.start);
        let header = self.grid.section(Part::Header).map_or(0, |s| s.rows.end);
        if other.is_in(Part::Footer, row) {
            let there = first(other, Part::Footer).unwrap_or(row);
            return first(self, Part::Footer).map_or(row, |here| here + row - there);
        }
        if other.is_in(Part::Header, row) {
            row
        } else {
            header + row.saturating_sub(rows.start)
        }
    }

    /// The outermost row of the table beside its header (0) or footer (1)
    pub(super) fn beside(&self, side: usize) -> Range<usize> {
        let rows = self.ordinary_rows([true; 2]);
        if side == 0 {
            rows.start..(rows.start + 1).min(rows.end)
        } else {
            rows.end.saturating_sub(1).max(rows.start)..rows.end
        }
    }

    /// The rows of the header (0) or footer (1)
    pub(super) fn end_section(&self, side: usize) -> Option<SectionRows> {
        let section = self.grid.section([Part::Header, Part::Footer][side])?;
        (!section.rows.is_empty()).then(|| SectionRows::of(section))
    }

    /// The marker that a cell comes from, if it is retrieved
    pub(super) fn origin(&self, cell: usize) -> Option<&Origin> {
        self.grid.cells[cell].origin.as_ref()
    }

    fn report_unsupported(&self, cx: &LayoutContext<'_>) -> Result<()> {
        let (node, style) = (self.object.node, &self.object.style);
        let around = cx.tree.get(node).and_then(|node| node.parent());
        let around = around.and_then(|around| cx.tree.get(around));
        let mode = style.language.writing_mode;
        if around.is_some_and(|around| around.style.language.writing_mode != mode) {
            let message = "a writing-mode of an fo:table that is not that around it has no \
                           effect yet";
            unsupported(cx, node, "writing-mode", message)?;
        }
        Ok(())
    }

    fn with_columns(mut self) -> Self {
        let grid = &self.grid;
        let style = &self.object.style;
        // The fixed layout is for tables with a width (6.7.3).
        let width = style.dimensions.inline_progression.optimum.given();
        let is_auto = style.table.layout == TableLayout::Auto || width.is_none();
        let columns = grid.columns.iter().enumerate();
        let widths = columns.map(|(number, column)| {
            let cell = grid.cell_at(0, number).map(|cell| &grid.cells[cell]);
            let cell = cell.filter(|cell| cell.columns.len() == 1);
            let first = cell.and_then(|cell| {
                let style = &cell.object.style;
                let given = style.dimensions.inline_progression.optimum.given()?;
                let [start, end] = inline_edges(style, Length::ZERO);
                Some(LengthPercent {
                    length: given.length + Length::from_mpt(start.len() + end.len()),
                    ..given
                })
            });
            Width::of(column, is_auto, first)
        });
        self.columns = widths.collect();
        self
    }

    fn with_borders(mut self, tree: &FoTree) -> Self {
        let stacking = &self.object.style.stacking;
        if stacking.border_collapse == BorderCollapse::Separate {
            let of = |separation: Length| separation.to_mpt().max(0);
            self.separation = [
                of(stacking.border_separation_inline),
                of(stacking.border_separation_block),
            ];
            let cells = self.grid.cells.iter().enumerate();
            let hidden = cells.filter(|(_, cell)| cell.is_hidden(tree));
            self.hidden = hidden.map(|(number, _)| number).collect();
        } else {
            self.insets = Some(self.borders().insets());
        }
        self
    }

    fn borders(&self) -> Borders<'_> {
        let model = self.object.style.stacking.border_collapse;
        Borders {
            grid: &self.grid,
            table: &self.object,
            by_precedence: model == BorderCollapse::CollapseWithPrecedence,
        }
    }

    /// What is bound to the parts of the table that have no area
    pub(super) fn anchors(&self) -> Vec<super::Anchor> {
        self.grid.anchors.clone()
    }

    /// How many columns there are
    pub(super) const fn columns(&self) -> usize {
        self.columns.len()
    }

    /// Whether the widths of some columns come from their content
    pub(super) fn is_measured(&self) -> bool {
        let mut columns = self.columns.iter();
        columns.any(|column| matches!(column, Width::Content(_)))
    }

    /// The cells whose content has a say in the widths of the columns
    pub(super) fn measured_cells(&self) -> Vec<usize> {
        let cells = 0..self.grid.cells.len();
        cells.filter(|&cell| self.is_measured_cell(cell)).collect()
    }

    /// Whether the content of a cell has a say in the widths of the columns
    pub(super) fn is_measured_cell(&self, cell: usize) -> bool {
        let columns = self.grid.cells[cell].columns.clone();
        let mut columns = self.columns[columns].iter();
        columns.any(|column| matches!(column, Width::Content(_)))
    }

    /// The `fo:table`
    pub(super) fn object(&self) -> (NodeId, Arc<ComputedStyle>) {
        (self.object.node, Arc::clone(&self.object.style))
    }

    /// The object of a cell
    pub(super) fn cell_object(&self, cell: usize) -> (NodeId, Arc<ComputedStyle>) {
        let object = &self.grid.cells[cell].object;
        (object.node, Arc::clone(&object.style))
    }

    /// The numbers of the cells that begin in one of these rows
    pub(super) fn cells_in(&self, rows: &Range<usize>) -> Range<usize> {
        self.grid.cells_of(rows)
    }

    /// Sets the widths of the columns from those of their cells: without breaks inside of
    /// words, and without any breaks, between the edges of their content.
    pub(super) fn measure(&mut self, cells: &[(usize, [Mpt; 2])]) {
        let needed = cells.iter().map(|&(number, mut widths)| {
            let cell = &self.grid.cells[number];
            let given = absolute(cell.object.style.dimensions.inline_progression.optimum);
            widths = widths.map(|width| width.max(given));
            let edges = self.edge(number, 0).inline.iter().sum::<Mpt>() + self.separation[0];
            (cell.columns.clone(), widths.map(|width| width + edges))
        });
        let mut needed: Vec<_> = needed.collect();
        // Cells in fewer columns first
        needed.sort_by_key(|(columns, _)| columns.len());
        for (columns, widths) in needed {
            columns::widen(&mut self.columns[columns], widths);
        }
    }

    /// Finishes the widths of the columns. `all` is the width that the table can have.
    pub(super) fn settle_widths(&mut self, all: Mpt) {
        // Percentages say nothing yet: they refer to what the width is wanted for.
        let limits = Limits::new(&self.object.style.dimensions.inline_progression, None);
        self.natural = match limits.given {
            Some(width) => columns::natural_of(&self.columns, limits.clamp(width)),
            None => columns::natural(&self.columns, all.max(0)).map(|width| limits.clamp(width)),
        };
    }

    /// Whether its columns have room in a table of this width
    pub(super) fn fits(&self, measure: Measure, width: Mpt) -> bool {
        self.excess(measure, width) <= 1
    }

    fn excess(&self, measure: Measure, width: Mpt) -> Mpt {
        let offsets = self.offsets(width);
        offsets.last().map_or(0, |&end| end) - self.available(measure).max(0)
    }

    /// Reports columns that need more room than there is.
    pub(super) fn report_width(
        &self,
        measure: Measure,
        width: Mpt,
        cx: &LayoutContext<'_>,
    ) -> Result<()> {
        let over = self.excess(measure, width);
        // Rounding can add something.
        let message = if over > 1 {
            format!(
                "the columns of a table are {} wider than the area that it is in",
                Length::from_mpt(over)
            )
        } else if let Some((column, less)) = columns::narrowed(&self.columns, width) {
            format!(
                "the columns of a table leave no room for those without a width of their own, so \
                 all are narrower; column {} has {} less than it should",
                column + 1,
                Length::from_mpt(less)
            )
        } else {
            return Ok(());
        };
        let mut event = Event::new(TABLE_TOO_WIDE, Severity::Warning, message);
        if let Some(node) = cx.tree.get(self.object.node) {
            event = event.at(node.location);
        }
        Ok(cx.services.ctx.report(event)?)
    }

    /// Decides which of header and footer are outside of the rows.
    pub(super) fn settle_repeats(&self, repeated: [bool; 2]) {
        let mut settled = Settled {
            repeated,
            ..Settled::default()
        };
        if let Some(insets) = &self.insets {
            let borders = self.borders();
            let retained = borders.has_retained();
            let rows = self.ordinary_rows(repeated);
            for (side, is_repeated) in repeated.into_iter().enumerate() {
                let at_breaks = is_repeated && self.is_repeated_at_breaks(side);
                let outermost = if side == 0 {
                    0
                } else {
                    self.grid.rows.len().saturating_sub(1)
                };
                if at_breaks {
                    let part = [Part::Header, Part::Footer][side];
                    let beside = self.grid.section(part).map(|section| section.rows.clone());
                    let beside = beside.map(|beside| [beside.end - 1, beside.start][side]);
                    settled.gaps[side] = beside.map_or([0; 2], |beside| {
                        borders.gaps(side, beside, rows.clone(), insets)
                    });
                }
                let rows = if at_breaks {
                    outermost..outermost + 1
                } else {
                    rows.clone()
                };
                let (end, [outer, inner]) = borders.room(side, rows, retained, insets);
                let at_break = outer + inner;
                settled.inner[side] = inner;
                // The room at a break is `border`, which is retained, and what more there is
                // at the end of the table is the other part.
                settled.edge[side] = Edge {
                    border: at_break,
                    padding: end - at_break,
                    retain_border: true,
                    retain_padding: false,
                };
            }
        }
        // It is settled once, when the table begins.
        let _ = self.settled.set(settled);
    }

    fn settled(&self) -> Settled {
        self.settled.get().copied().unwrap_or_default()
    }

    /// The room at a break between the header (0) or footer (1) and the rows
    pub(super) fn gap(&self, side: usize) -> Mpt {
        self.settled().gaps[side].iter().sum()
    }

    /// The half of the distance between cells that is outside of the grid (6.7.3), in the
    /// inline- and the block-progression-direction. It has the background of the table.
    pub(super) fn outer_separation(&self) -> [Mpt; 2] {
        self.separation.map(|separation| separation / 2)
    }

    /// The border and padding of the table if its borders collapse
    pub(super) fn collapsed_edge(&self) -> Option<[Edge; 2]> {
        self.insets.as_ref().map(|_| self.settled().edge)
    }

    /// Whether the header (0) or the footer (1) is there where a page ends in the table
    pub(super) fn is_repeated_at_breaks(&self, side: usize) -> bool {
        let table = &self.object.style.table;
        ![table.omit_header_at_break, table.omit_footer_at_break][side]
    }

    /// Whether a row is in the header or the footer
    fn is_in(&self, part: Part, row: usize) -> bool {
        let section = self.grid.section(part);
        section.is_some_and(|section| section.rows.contains(&row))
    }

    /// The rows that are not repeated
    fn ordinary_rows(&self, repeated: [bool; 2]) -> Range<usize> {
        let rows = |part| self.grid.section(part).map(|section| section.rows.clone());
        let header = rows(Part::Header).filter(|_| repeated[0]);
        let footer = rows(Part::Footer).filter(|_| repeated[1]);
        let start = header.map_or(0, |rows| rows.end);
        start..footer.map_or(self.grid.rows.len(), |rows| rows.start)
    }

    /// The number of the last row that is not repeated
    pub(super) fn last_row(&self) -> Option<usize> {
        self.ordinary_rows(self.settled().repeated).last()
    }

    /// Reports that the table is less high than it is to be.
    pub(super) fn report_height(
        &self,
        message: &'static str,
        cx: &LayoutContext<'_>,
    ) -> Result<()> {
        unsupported(cx, self.object.node, "height", message)
    }

    /// The object and the rows of the header (0) or footer (1), if the table has one that
    /// can be repeated: there have to be other rows.
    pub(super) fn repeatable(&self, side: usize) -> Option<SectionRows> {
        let part = [Part::Header, Part::Footer][side];
        let has_body = self
            .grid
            .sections
            .iter()
            .any(|section| section.part == Part::Body && !section.rows.is_empty());
        let section = self.grid.section(part).filter(|_| has_body)?;
        (!section.rows.is_empty()).then(|| SectionRows::of(section))
    }

    /// The numbers of the parts of the table that are not repeated
    pub(super) fn sections(&self) -> Range<usize> {
        let rows = self.ordinary_rows(self.settled().repeated);
        // They are in the order of their rows.
        let sections = &self.grid.sections;
        let first = sections.partition_point(|section| section.rows.start < rows.start);
        let end = sections.partition_point(|section| section.rows.end <= rows.end);
        first..end.max(first)
    }

    /// The part of the table with a number
    pub(super) fn section(&self, number: usize) -> Option<SectionRows> {
        self.grid.sections.get(number).map(SectionRows::of)
    }

    /// The width between the indents of the table
    fn available(&self, measure: Measure) -> Mpt {
        let column = Length::from_mpt(measure.column);
        let stacking = &self.object.style.stacking;
        let indents = stacking.start_indent.resolve(column) + stacking.end_indent.resolve(column);
        measure.column - indents.to_mpt()
    }

    /// The width of the table. `containing` is what percentages refer to.
    pub(super) fn width(&self, measure: Measure, containing: Mpt) -> Mpt {
        let available = self.available(measure).max(0);
        let is_absolute = self.columns.iter().all(Width::is_absolute);
        let given = |length: AutoLength| {
            let length = length.given()?;
            Some(length.resolve(Length::from_mpt(containing)).to_mpt())
        };
        let range = &self.object.style.dimensions.inline_progression;
        let width = match given(range.optimum) {
            Some(width) => width,
            None if is_absolute => self.natural[1].min(available),
            None => available,
        };
        let width = given(range.maximum).map_or(width, |most| width.min(most));
        let width = given(range.minimum).map_or(width, |least| width.max(least));
        let width = width.max(0);
        if is_absolute {
            // It is no narrower than its columns.
            let columns = self.offsets(width);
            width.max(columns.last().copied().unwrap_or(0))
        } else {
            width
        }
    }

    /// Where the content of the table begins and ends in the reference-area if it is `width`
    /// wide
    pub(super) fn range(&self, measure: Measure, width: Mpt) -> Range<Mpt> {
        let stacking = &self.object.style.stacking;
        let column = Length::from_mpt(measure.column);
        let room = (self.available(measure) - width).max(0);
        // Half of a length or nothing or all of it
        let start = stacking.start_indent.resolve(column).to_mpt();
        let start = start + (room as f64 * self.align) as Mpt;
        start..start + width
    }

    /// Where every column begins and the last one ends in a table of this width, from its
    /// start-edge
    fn offsets(&self, width: Mpt) -> Arc<[Mpt]> {
        let mut known = self.offsets.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, offsets)) = known.as_ref().filter(|(of, _)| *of == width) {
            return Arc::clone(offsets);
        }
        let widths = columns::widths(&self.columns, width);
        let mut sum = 0;
        let ends = widths.into_iter().map(|width| {
            sum += width;
            sum
        });
        let offsets: Arc<[Mpt]> = std::iter::once(0).chain(ends).collect();
        *known = Some((width, Arc::clone(&offsets)));
        offsets
    }

    /// The borders and padding of a cell in a table of this width
    fn edge(&self, cell: usize, width: Mpt) -> CellEdge {
        let object = &self.grid.cells[cell].object;
        let base = Length::from_mpt(width);
        let mut block = super::source::block_edges(&object.style, base);
        let mut inline = inline_edges(&object.style, base);
        if let Some(insets) = self.insets.as_ref().map(|insets| insets[cell]) {
            let edges = block.iter_mut().chain(&mut inline);
            edges
                .zip(insets)
                .for_each(|(edge, inset)| edge.border = inset);
            let sides = &object.style.border.sides;
            for (edge, side) in block.iter_mut().zip([sides.before, sides.after]) {
                edge.retain_border = side.width.conditionality == Conditionality::Retain;
            }
        }
        CellEdge {
            block,
            inline: inline.map(|edge| edge.len()),
        }
    }

    /// Whether every part of the table paints its own background. Otherwise those of the
    /// sections are painted with the rows: behind them are the backgrounds of the columns,
    /// and between separate cells there is only that of the table.
    pub(super) fn has_whole_sections(&self) -> bool {
        self.separation == [0; 2] && self.painted_columns().next().is_none()
    }

    fn painted_columns(&self) -> impl Iterator<Item = (usize, &Object)> {
        let columns = self.grid.columns.iter().enumerate();
        columns.filter_map(|(number, column)| {
            let object = column.object.as_ref()?;
            has_background(&object.style).then_some((number, object))
        })
    }
}

fn has_background(style: &ComputedStyle) -> bool {
    use fop_core::style::BackgroundImage;
    let background = &style.background;
    background.color != Color::TRANSPARENT || background.image != BackgroundImage::None
}

/// A part of a table for the source
#[derive(Clone, Debug)]
pub(super) struct SectionRows {
    pub object: Option<(NodeId, Arc<ComputedStyle>)>,
    pub rows: Range<usize>,
}

impl SectionRows {
    fn of(section: &grid::Section) -> Self {
        let object = section.object.as_ref();
        Self {
            object: object.map(|object| (object.node, Arc::clone(&object.style))),
            rows: section.rows.clone(),
        }
    }
}

/// The least and the best width for the boxes of a cell
pub(super) fn content_widths(list: &List<BlockItem>) -> [Mpt; 2] {
    columns::content(list)
}

/// Whether nothing in an object can be seen, for `empty-cells` (7.28.10)
fn is_empty(tree: &FoTree, node: NodeId) -> bool {
    use fop_core::FoNodeData;
    let mut open = vec![node];
    while let Some(node) = open.pop() {
        for child in tree.children(node) {
            let Some(child_node) = tree.get(child) else {
                continue;
            };
            match &child_node.data {
                FoNodeData::Text(text) if text.trim_ascii().is_empty() => {}
                FoNodeData::Text(_)
                    if child_node.style.stacking.visibility != Visibility::Visible => {}
                FoNodeData::Block
                | FoNodeData::Wrapper
                | FoNodeData::Inline
                | FoNodeData::MultiPropertySet => open.push(child),
                FoNodeData::Marker { .. } => {}
                _ => return false,
            }
        }
    }
    true
}
