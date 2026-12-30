//! Rows of a table as cells side by side

use super::{absolute, Table};
use crate::flow::axes::LogicalPoint;
use crate::flow::block::side_by_side::{Cell, Row};
use crate::flow::block::source::{CellSpace, RowLayout};
use crate::flow::block::Measure;
use crate::flow::frame::{Frame, FrameKind};
use crate::flow::tree::anchors;
use crate::flow::{LayoutContext, Mpt};
use fop_core::style::{DisplayAlign, RelativeAlign};
use fop_core::{ComputedStyle, NodeId};
use std::ops::Range;
use std::sync::Arc;

/// What a group of rows is in its table
#[derive(Clone, Debug)]
pub struct TableRows {
    pub(super) table: Arc<Table>,
    /// The number of the first row
    pub(super) first: usize,
    /// The number of the first cell
    pub(super) first_cell: usize,
    /// Where the table begins in the reference-area
    pub(in crate::flow::block) start: Mpt,
    /// Where the columns begin and the last one ends in the table
    pub(super) offsets: Arc<[Mpt]>,
}

/// Rows that are laid out together because cells span them
#[derive(Debug)]
pub(in crate::flow::block) struct TiedRows {
    table: Arc<Table>,
    rows: Range<usize>,
    cells: Range<usize>,
    /// The frame of each row that is an object
    frames: Vec<Option<Arc<Frame>>>,
    /// How much higher the last row is than it has to be
    pub(in crate::flow::block) more: Mpt,
}

impl TiedRows {
    /// The rows from `row` on that belong together
    pub fn new(table: &Arc<Table>, row: usize, cx: &mut LayoutContext<'_>) -> Self {
        let grid = &table.grid;
        let rows = grid.tied_rows(row);
        let frames = grid.rows[rows.clone()].iter().map(|row| {
            let object = row.object.as_ref()?;
            let style = Arc::clone(&object.style);
            let (id, kind) = (cx.ids.assign(), FrameKind::RowGroup);
            let mut frame = Frame::new(id, object.node, style, kind, None);
            let breaks = &object.style.breaks;
            frame.keep_next = breaks.keep_with_next;
            frame.keep_previous = breaks.keep_with_previous;
            frame.break_before = breaks.before.into();
            frame.break_after = breaks.after.into();
            frame.anchors = anchors(cx.tree, object.node);
            Some(frame.seal(object.style.stacking.keep_together))
        });
        let frames = frames.collect();
        Self {
            table: Arc::clone(table),
            cells: grid.cells_of(&rows),
            rows,
            frames,
            more: 0,
        }
    }

    /// The number of the row after them
    pub const fn end(&self) -> usize {
        self.rows.end
    }

    /// The cells that begin in them, by number, and their objects
    pub fn cells(&self) -> impl Iterator<Item = (usize, NodeId, &Arc<ComputedStyle>)> {
        self.cells.clone().map(|number| {
            let object = &self.table.grid.cells[number].object;
            (number, object.node, &object.style)
        })
    }
}

impl Table {
    /// Where the content of a cell is in a table of the width `containing`
    pub(in crate::flow::block) fn space(
        &self,
        cell: usize,
        measure: Measure,
        containing: Mpt,
    ) -> CellSpace {
        let range = self.range(measure, containing);
        let offsets = self.offsets(containing);
        let columns = &self.grid.cells[cell].columns;
        let edge = self.edge(cell, containing);
        // Half of the separation is on each side.
        let before = self.separation[0] / 2;
        let after = self.separation[0] - before;
        let start = range.start + offsets[columns.start] + before + edge.inline[0];
        let end = range.start + offsets[columns.end] - after - edge.inline[1];
        let width = (end - start).max(0);
        CellSpace {
            shift: 0,
            start,
            measure: Measure {
                column: width,
                span: width,
            },
            containing: width,
            edge: Some(edge),
        }
    }

    /// The space of a cell while the widths of the columns are not known: all that the table
    /// can have
    pub(in crate::flow::block) fn widest_space(&self, cell: usize, measure: Measure) -> CellSpace {
        let edge = self.edge(cell, 0);
        let edges = edge.inline.iter().sum::<Mpt>() + self.separation[0];
        let width = (self.available(measure) - edges).max(0);
        CellSpace {
            shift: 0,
            start: 0,
            measure: Measure {
                column: width,
                span: width,
            },
            containing: width,
            edge: Some(edge),
        }
    }

    /// How high a cell is at least, with the separation around it
    fn least_height(&self, cell: usize) -> Mpt {
        let height = &self.grid.cells[cell].object.style.dimensions;
        let height = &height.block_progression;
        let content = absolute(height.minimum).max(absolute(height.optimum));
        if content == 0 {
            return 0;
        }
        let edges = self.edge(cell, 0).block;
        content + edges.iter().map(|edge| edge.len()).sum::<Mpt>() + 2 * (self.separation[1] / 2)
    }

    /// Whether a cell shows neither borders nor a background because it is empty
    pub(super) fn is_hidden(&self, cell: usize) -> bool {
        self.hidden.binary_search(&cell).is_ok()
    }
}

impl RowLayout for TiedRows {
    fn space(&self, cell: usize, measure: Measure, containing: Mpt) -> CellSpace {
        self.table
            .space(self.cells.start + cell, measure, containing)
    }

    fn arrange(&self, cells: &mut [Cell]) {
        let grid = &self.table.grid;
        for (cell, number) in cells.iter_mut().zip(self.cells.clone()) {
            let rows = &grid.cells[number].rows;
            let stacking = &grid.cells[number].object.style.stacking;
            // Rows are numbered with `u32` in a group.
            let row = |row: usize| u32::try_from(row - self.rows.start).unwrap_or(u32::MAX);
            cell.rows = row(rows.start)..row(rows.end);
            cell.gap = self.table.separation[1] / 2;
            cell.align = match stacking.display_align {
                DisplayAlign::Auto | DisplayAlign::Before => 0.0,
                DisplayAlign::Center => 0.5,
                DisplayAlign::After => 1.0,
            };
            cell.least = if rows.len() > 1 {
                self.table.least_height(number)
            } else {
                0
            };
        }
        self.align_baselines(cells);
    }

    fn more(&self) -> Mpt {
        self.more
    }

    fn rows(&self, measure: Measure, containing: Mpt) -> (Vec<Row>, Option<TableRows>) {
        let grid = &self.table.grid;
        let rows = self.rows.clone().zip(&self.frames).map(|(row, frame)| {
            let mut least = 0;
            if let Some(object) = &grid.rows[row].object {
                let height = &object.style.dimensions.block_progression;
                least = absolute(height.minimum).max(absolute(height.optimum));
            }
            for &cell in &grid.rows[row].cells {
                if grid.cells[cell].rows.len() == 1 {
                    least = least.max(self.table.least_height(cell));
                }
            }
            Row {
                frame: frame.clone(),
                least,
            }
        });
        let table = TableRows {
            table: Arc::clone(&self.table),
            first: self.rows.start,
            first_cell: self.cells.start,
            start: self.table.range(measure, containing).start,
            offsets: self.table.offsets(containing),
        };
        (rows.collect(), Some(table))
    }
}

impl TiedRows {
    /// Moves cells of a row down so that their first baselines are at the same height.
    fn align_baselines(&self, cells: &mut [Cell]) {
        let grid = &self.table.grid;
        let baseline = |(cell, number): (&Cell, usize)| {
            let stacking = &grid.cells[number].object.style.stacking;
            let is_aligned = stacking.display_align == DisplayAlign::Auto
                && stacking.relative_align == RelativeAlign::Baseline;
            is_aligned.then(|| cell.list.first_baseline()).flatten()
        };
        let baselines = cells.iter().zip(self.cells.clone()).map(baseline);
        let baselines: Vec<Option<Mpt>> = baselines.collect();
        let mut lowest = vec![0; self.rows.len()];
        for (cell, baseline) in cells.iter().zip(&baselines) {
            let lowest = &mut lowest[cell.rows.start as usize];
            *lowest = baseline.unwrap_or(0).max(*lowest);
        }
        for (cell, baseline) in cells.iter_mut().zip(baselines) {
            let lowest = lowest[cell.rows.start as usize];
            cell.at = LogicalPoint {
                b: baseline.map_or(0, |baseline| lowest - baseline),
                ..cell.at
            };
        }
    }
}
