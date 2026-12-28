//! Rows in a flow: cells side by side, each with a source of its own
//!
//! A row is one step of the source around it. It keeps the sources of its cells, so
//! that a break inside of the row can be followed by the rest of every cell at another
//! width.

use super::{Block, BlockSource, Done, FlowSource, Step};
use crate::flow::axes::LogicalPoint;
use crate::flow::block::side_by_side::{Cell, SideBySide};
use crate::flow::block::{BlockItem, BoxContent, Measure, Progress, Resume};
use crate::flow::element::List;
use crate::flow::frame::{too_few_lines, Edge, FrameKind};
use crate::flow::inline::collect::Collector;
use crate::flow::tree::Walk;
use crate::flow::{LayoutContext, Mpt};
use fop_core::{FoNode, NodeId, Result};
use std::fmt::Debug;
use std::sync::Arc;

/// The place of a cell in its row
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellSpace {
    /// Where its reference-area begins, from the start edge of the one around the row
    pub start: Mpt,
    /// The widths of its reference-area
    pub measure: Measure,
    /// What percentages of its outermost blocks refer to
    pub containing: Mpt,
}

/// How the cells of a row are arranged. It is asked again at every other width.
pub trait RowLayout: Debug {
    /// The place of a cell. `measure` has the widths of the reference-area around the
    /// row, and `containing` is the width of the content of the object that it is in.
    fn space(&self, cell: usize, measure: Measure, containing: Mpt) -> CellSpace;

    /// Sets how far down each cell begins, `at.b`, when the content of all of them is
    /// known. The rest of a row after a page break is not arranged again.
    /// Cells that are higher than the [limit](BlockSource::limit) can lack their end then.
    fn arrange(&self, cells: &mut [Cell]);
}

/// Cells side by side, at any width
#[derive(Debug)]
pub(super) struct Row<'t> {
    layout: Arc<dyn RowLayout>,
    /// The sources of the cells. What is left of their steps, if they are not complete, is
    /// to be done again only, so that they need the document no more.
    cells: Vec<FlowSource<'t>>,
    /// What has been made of them last
    group: Arc<SideBySide>,
    /// The cut in this group after which the row goes on, and the places in the cells
    /// there; `None` for the start. It stays until the boxes are made.
    from: Option<(u32, Vec<Resume>)>,
}

impl Row<'_> {
    /// Lets the row go on after a cut the next time that it is made. Returns `false` if
    /// the places in the cells do not fit.
    pub(super) fn go_on_at(&mut self, cut: usize, places: &[Resume]) -> bool {
        if self.from.is_some() {
            // It has made no boxes since, so that this is the same place.
            return true;
        }
        let fits = places.len() == self.cells.len() && cut < self.group.cuts.len();
        if fits {
            self.from = Some((cut as u32, places.to_vec()));
        }
        fits
    }

    /// Makes the cells again, and tells which of them are complete. The others are higher
    /// than `limit`.
    fn cells_again(
        &mut self,
        measure: Measure,
        containing: Mpt,
        (len, limit): (Mpt, Mpt),
        cx: &mut LayoutContext<'_>,
    ) -> Result<(Vec<Cell>, Vec<bool>)> {
        let from = self.from.take();
        let (cut, places) = from.unwrap_or_else(|| (0, self.group.places(0)));
        let mut cells = self.group.rest(cut);
        let mut are_complete = vec![true; cells.len()];
        let sources = self.cells.iter_mut().zip(&places);
        for (index, (cell, (source, place))) in cells.iter_mut().zip(sources).enumerate() {
            let space = self.layout.space(index, measure, containing);
            cell.at.i = space.start;
            cell.width = space.measure.column;
            if cell.list.is_closed() {
                // All of it is on the pages before.
                continue;
            }
            source.containing = Some(space.containing);
            source.limit(limit);
            source.resume(place, space.measure)?;
            are_complete[index] = source.make_all(len, &mut cell.list, cx)?;
            if let Some(root) = source.open.first() {
                cell.frame = Arc::clone(&root.made.frame);
            }
            source.rest();
        }
        self.from = Some((cut, places));
        Ok((cells, are_complete))
    }
}

impl<'t> FlowSource<'t> {
    /// Adds a row to the innermost block, whose cells are the objects that `next` finds.
    ///
    /// `next` takes the [`Visit::Enter`](crate::flow::tree::Visit::Enter) of the next cell
    /// from the walk, and gives `None` after the last one. The walk is behind the cell when
    /// it is called again. `kind` is that of the frames of the cells: a reference-area or
    /// a part of a list. If there is no cell, nothing is added.
    pub(in crate::flow) fn row(
        &mut self,
        layout: Arc<dyn RowLayout>,
        kind: FrameKind,
        mut next: impl FnMut(&mut Self, &mut LayoutContext<'_>) -> Result<Option<(NodeId, &'t FoNode)>>,
        len: Mpt,
        out: &mut List<BlockItem>,
        cx: &mut LayoutContext<'_>,
    ) -> Result<()> {
        let containing = self.open.last().map_or(0, |open| open.made.width);
        let len = self.room(len);
        let (mut sources, mut cells) = (Vec::new(), Vec::new());
        while let Some(object) = next(self, cx)? {
            let space = layout.space(cells.len(), self.measure, containing);
            let (source, cell) = self.cell(object, kind, space, len, cx)?;
            sources.push(source);
            cells.push(cell);
        }
        if cells.is_empty() {
            return Ok(());
        }
        layout.arrange(&mut cells);
        let group = SideBySide::new(cells, len);
        let end = group.last_cut();
        let row = Row {
            layout,
            cells: sources,
            group: Arc::new(group),
            from: None,
        };
        self.push_row(row, end, out);
        Ok(())
    }

    /// Does the step of a row again. If it is higher than the limit of the source, only
    /// the first boxes are made, or none if there is no place to break it before that.
    pub(super) fn row_again(
        &mut self,
        mut row: Row<'t>,
        len: Mpt,
        out: &mut List<BlockItem>,
        cx: &mut LayoutContext<'_>,
    ) -> Result<()> {
        let containing = self.open.last().map_or(0, |open| open.made.width);
        let len = self.room(len);
        let limits = (len, self.limit);
        let (mut cells, are_complete) = row.cells_again(self.measure, containing, limits, cx)?;
        if cells.iter().all(|cell| cell.first == 0) {
            row.layout.arrange(&mut cells);
        }
        let group = SideBySide::new(cells, len);
        let end = group.last_cut_within(&are_complete);
        self.is_cut_off = end < group.last_cut();
        if end == 0 && self.is_cut_off {
            // The step is to be done once more, as if it had made a box.
            let (start, before) = (out.len(), self.before());
            self.log(Step::Row(row), start..start + 1, Some(before));
            return Ok(());
        }
        row.group = Arc::new(group);
        row.from = None;
        self.push_row(row, end, out);
        Ok(())
    }

    /// What is left of the height of a part for the content of a row, in the worst case:
    /// with all borders and padding of the blocks around it
    fn room(&self, len: Mpt) -> Mpt {
        let frames = self.open.iter().map(|open| &open.made.frame);
        let edges = frames.flat_map(|frame| frame.edge.map(Edge::len));
        len - edges.sum::<Mpt>()
    }

    /// Adds the boxes of a row up to the cut `end`.
    fn push_row(&mut self, row: Row<'t>, end: u32, out: &mut List<BlockItem>) {
        let (start, before) = (out.len(), self.before());
        let Some(open) = self.open.last_mut() else {
            return;
        };
        open.has_box = true;
        open.at_start = false;
        let frame = Arc::clone(&open.made.frame);
        self.separate_breaks(out, Some(&frame));
        // `append_up_to` sets the content.
        let first = BlockItem {
            empty: std::mem::take(&mut self.empty),
            anchors: std::mem::take(&mut self.anchors),
            ..BlockItem::new(frame, BoxContent::Empty)
        };
        self.empty_blocks.clear();
        Arc::clone(&row.group).append_up_to(end, out, first);
        self.log(Step::Row(row), start..out.len(), Some(before));
    }

    /// Lays out the content of a cell with the walk of this source.
    fn cell(
        &mut self,
        (node, object): (NodeId, &'t FoNode),
        kind: FrameKind,
        space: CellSpace,
        len: Mpt,
        cx: &mut LayoutContext<'_>,
    ) -> Result<(FlowSource<'t>, Cell)> {
        let tree = self.walk.tree();
        let around = self.collectors.last();
        let link = around.and_then(|around| around.link(tree));
        let root = Arc::new(Block {
            id: cx.ids.assign(),
            node,
            kind,
            style: Arc::clone(self.walk.style(node, object)),
            inline: None,
            around: None,
        });
        let walk = std::mem::replace(&mut self.walk, Walk::nothing(tree));
        let (mut source, frame) = Self::begin_at(walk, root, space.measure, Some(space.containing));
        let collectors = std::mem::take(&mut source.collectors).into_iter();
        let with_link = |collector: Collector| collector.with_link(link.clone());
        source.collectors = collectors.map(with_link).collect();
        let mut list = List::new();
        let made = source.make_all(len, &mut list, cx).map(|_| ());
        self.walk = std::mem::replace(&mut source.walk, Walk::nothing(tree));
        made?;
        source.rest();
        let cell = Cell {
            frame,
            width: space.measure.column,
            at: LogicalPoint {
                i: space.start,
                b: 0,
            },
            list,
            first: 0,
            align: 0.0,
        };
        Ok((source, cell))
    }

    /// Makes all boxes that are left, or those up to the limit. Returns `false` if there
    /// are others. The list is closed in any case.
    fn make_all(
        &mut self,
        len: Mpt,
        out: &mut List<BlockItem>,
        cx: &mut LayoutContext<'_>,
    ) -> Result<bool> {
        let start = out.len();
        // `more` adds nothing if a row in it cannot be broken before the limit.
        while self.more(len, out, cx)? != Progress::Finished {
            if self.is_cut_off || out.inner(start, out.len()).opt > self.limit {
                out.finish(Vec::new());
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Frees what is not needed until the content is made again.
    fn rest(&mut self) {
        self.collectors = Vec::new();
        self.open = Vec::new();
    }

    /// Whether a break at a place leaves too few lines, in the text there or in one of
    /// the cells of a row, if the content goes on at the width of `measure`
    pub(super) fn few_lines(
        &self,
        at: &Resume,
        measure: Measure,
        cx: &LayoutContext<'_>,
    ) -> Result<bool> {
        let mut done = self.done.iter().rev();
        let done = done.find(|done| done.boxes.contains(&at.joint));
        let Some(Done {
            step,
            before: Some(before),
            ..
        }) = done
        else {
            return Ok(false);
        };
        let Some(block) = before.innermost.as_ref() else {
            return Ok(false);
        };
        match step {
            Step::Text(_) if at.lines_before > 0 => {
                let stacking = &block.style.stacking;
                let (orphans, widows) = (stacking.orphans, stacking.widows.max(1));
                let after = self.lines_after(at, measure, widows, cx)?;
                Ok(too_few_lines(at.lines_before, after, orphans, widows))
            }
            Step::Row(row) => {
                let containing = block.width(measure);
                let cells = row.cells.iter().zip(&row.group.cells).zip(&at.cells);
                for (index, ((source, cell), at)) in cells.enumerate() {
                    if at.joint == 0 || at.joint >= cell.list.len() {
                        continue;
                    }
                    let space = row.layout.space(index, measure, containing);
                    if source.few_lines(at, space.measure, cx)? {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            _ => Ok(false),
        }
    }
}
