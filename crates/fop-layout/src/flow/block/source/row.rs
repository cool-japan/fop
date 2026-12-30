//! Rows in a flow: cells side by side, each with a source of its own
//!
//! A row is one step of the source around it. It keeps the sources of its cells, so
//! that a break inside of the row can be followed by the rest of every cell at another
//! width.

use super::{block_edges, Block, BlockSource, Done, FlowSource, Inside, Step, Surroundings};
use crate::area::LinkTarget;
use crate::flow::block::side_by_side::{Cell, Row as GroupRow, SideBySide};
use crate::flow::block::table::rows::TableRows;
use crate::flow::block::viewport::Within;
use crate::flow::block::{BlockItem, BoxContent, Measure, Progress, Resume};
use crate::flow::element::List;
use crate::flow::frame::{too_few_lines, Edge, Frame, FrameKind};
use crate::flow::inline::collect::Collector;
use crate::flow::style::inline_edges;
use crate::flow::tree::Walk;
use crate::flow::{LayoutContext, Mpt};
use fop_core::style::LengthPercent;
use fop_core::{ComputedStyle, FoNode, FopError, NodeId, Result};
use fop_types::Length;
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
    /// The border and padding of a cell with a box of its own, whose content fills the
    /// reference-area
    pub edge: Option<CellEdge>,
    /// How far floats push what is in it, if it is only a part of a table that they push
    pub shift: Mpt,
}

/// Border and padding of a cell
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellEdge {
    /// At the before- and the after-edge
    pub block: [Edge; 2],
    /// How far it reaches beyond the reference-area at the start- and the end-edge
    pub inline: [Mpt; 2],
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

    /// The rows that the cells are in, and what they are in a table. The widths are those
    /// of [`Self::space`].
    fn rows(&self, _measure: Measure, _containing: Mpt) -> (Vec<GroupRow>, Option<TableRows>) {
        (vec![GroupRow::default()], None)
    }

    /// How much higher the last row is made than it has to be
    fn more(&self) -> Mpt {
        0
    }
}

/// One cell as wide as the content of the object around it: a caption
#[derive(Debug)]
pub(super) struct Whole {
    pub start: LengthPercent,
    pub style: Arc<ComputedStyle>,
}

impl RowLayout for Whole {
    fn space(&self, _: usize, measure: Measure, containing: Mpt) -> CellSpace {
        let base = Length::from_mpt(containing);
        let inline = inline_edges(&self.style, base).map(Edge::len);
        let width = (containing - inline[0] - inline[1]).max(0);
        let start = self.start.resolve(Length::from_mpt(measure.column));
        CellSpace {
            start: start.to_mpt() + inline[0],
            measure: Measure {
                column: width,
                span: width,
            },
            containing: width,
            edge: Some(CellEdge {
                block: block_edges(&self.style, base),
                inline,
            }),
            shift: 0,
        }
    }

    fn arrange(&self, _: &mut [Cell]) {}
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
        let fits = places.len() == self.cells.len() && cut <= self.group.last_cut() as usize;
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
        (shift, len, limit): (Mpt, Mpt, Mpt),
        cx: &mut LayoutContext<'_>,
    ) -> Result<(Vec<Cell>, Vec<bool>, u32)> {
        let from = self.from.take();
        let (cut, places) = from.unwrap_or_else(|| (0, self.group.places(0)));
        let mut cells = self.group.rest(cut);
        let mut are_complete = vec![true; cells.len()];
        let sources = self.cells.iter_mut().zip(&places);
        for (index, (cell, (source, place))) in cells.iter_mut().zip(sources).enumerate() {
            let space = self.layout.space(index, measure, containing);
            cell.at.i = space.start + shift;
            cell.width = space.measure.column;
            if cell.list.is_closed() {
                // All of it is on the pages before, but not its box.
                if let Some(edge) = space.edge {
                    let mut frame = Frame::clone(&cell.frame);
                    frame.inline = -edge.inline[0]..space.measure.column + edge.inline[1];
                    cell.frame = Arc::new(frame);
                }
                continue;
            }
            source.place = Some(space);
            source.limit(limit);
            source.resume(place, space.measure)?;
            are_complete[index] = source.make_all(len, &mut cell.list, cx)?;
            if let Some(root) = source.open.first() {
                cell.frame = Arc::clone(&root.made.frame);
            }
            source.rest();
        }
        self.from = Some((cut, places));
        Ok((cells, are_complete, cut))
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
        let (containing, measure) = self.inside();
        let len = self.room(len);
        let (mut sources, mut cells) = (Vec::new(), Vec::new());
        while let Some(object) = next(self, cx)? {
            let space = self.push_space(layout.space(cells.len(), measure, containing));
            let (node, object) = object;
            let style = Arc::clone(self.walk.style(node, object));
            let tree = self.walk.tree();
            let walk = std::mem::replace(&mut self.walk, Walk::nothing(tree));
            let made = self.cell(walk, (node, style), kind, space, len, cx)?;
            let (mut source, cell) = made;
            self.walk = std::mem::replace(&mut source.walk, Walk::nothing(tree));
            sources.push(*source);
            cells.push(cell);
        }
        if !cells.is_empty() {
            self.add_row(layout, sources, cells, len, out);
        }
        Ok(())
    }

    /// Adds a row from cells that are made. `len` is what [`Self::room`] gives.
    pub(super) fn add_row(
        &mut self,
        layout: Arc<dyn RowLayout>,
        sources: Vec<FlowSource<'t>>,
        mut cells: Vec<Cell>,
        len: Mpt,
        out: &mut List<BlockItem>,
    ) {
        let (containing, measure) = self.inside();
        layout.arrange(&mut cells);
        let (rows, table) = layout.rows(measure, containing);
        let mut group = match layout.more() {
            0 => SideBySide::with_rows(cells, rows, (0, false), len),
            more => SideBySide::with_rows(cells.clone(), rows.clone(), (0, false), len)
                .with_last_row(cells, rows, more, len),
        };
        group.table = table;
        self.push_table(&mut group);
        let end = group.last_cut();
        let row = Row {
            layout,
            cells: sources,
            group: Arc::new(group),
            from: None,
        };
        self.push_row(row, end, out);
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
        let (containing, measure) = self.inside();
        let len = self.room(len);
        let limits = (self.shift(), len, self.limit);
        let made = row.cells_again(measure, containing, limits, cx)?;
        let (mut cells, are_complete, cut) = made;
        if cut == 0 && cells.iter().all(|cell| cell.first == 0) {
            row.layout.arrange(&mut cells);
        }
        let rows = row.group.rows_after(cut);
        let mut group = SideBySide::with_rows(cells, rows, row.group.row_at(cut), len);
        group.table = row.layout.rows(measure, containing).1;
        self.push_table(&mut group);
        // What follows the limit is made for another width again.
        let end = group.last_cut_within(&are_complete);
        let end = end.min(group.first_cut_from(self.limit));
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

    /// The width of the content of the innermost block, and the widths of the reference-area
    /// that it counts from
    pub(super) fn inside(&self) -> (Mpt, Measure) {
        let made = self.open.last().map(|open| &open.made);
        made.map_or((0, self.measure), |made| (made.width, made.measure))
    }

    /// How far floats push the innermost block
    pub(super) fn shift(&self) -> Mpt {
        self.open.last().map_or(0, |open| open.made.shift)
    }

    /// The place of a cell in the innermost block, with what floats push that
    pub(super) fn push_space(&self, space: CellSpace) -> CellSpace {
        CellSpace {
            start: space.start + self.shift(),
            ..space
        }
    }

    fn push_table(&self, group: &mut SideBySide) {
        if let Some(rows) = &mut group.table {
            rows.start += self.shift();
        }
    }

    /// What is left of the height of a part for the content of a row, in the worst case:
    /// with all borders and padding of the blocks around it, and with the headers and footers
    /// that are repeated
    pub(super) fn room(&self, len: Mpt) -> Mpt {
        let frames = self.open.iter().map(|open| &open.made.frame);
        let around = frames.map(|frame| {
            let repeats = frame.repeat.iter().flatten().filter(|r| r.at_breaks);
            let edges = frame.edge.map(Edge::len);
            edges.iter().sum::<Mpt>() + repeats.map(|repeat| repeat.len_at_break()).sum::<Mpt>()
        });
        len - around.sum::<Mpt>()
    }

    /// Adds the boxes of a row up to the cut `end`.
    fn push_row(&mut self, row: Row<'t>, end: u32, out: &mut List<BlockItem>) {
        let (start, before) = (out.len(), self.before());
        let Some(open) = self.open.last_mut() else {
            return;
        };
        open.block.note_box();
        open.at_start = false;
        let frame = Arc::clone(&open.made.frame);
        self.separate_breaks(out, Some(&frame));
        // `append_up_to` sets the content.
        let mut first = BlockItem {
            empty: std::mem::take(&mut self.empty),
            placed: self.take_placed(&self.anchors.clone()),
            anchors: std::mem::take(&mut self.anchors),
            notes: std::mem::take(&mut self.cited),
            ..BlockItem::new(frame, BoxContent::Empty)
        };
        self.empty_blocks.clear();
        let settled = self.settle_beside(&mut first);
        let first_box = out.len();
        Arc::clone(&row.group).append_up_to(end, out, first);
        if let Some(settled) = settled {
            self.hold(out, first_box, settled);
        }
        self.is_fresh = false;
        self.log(Step::Row(row), start..out.len(), Some(before));
    }

    /// Lays out the content of a cell. `walk` is over it and what follows it, and is behind
    /// the cell afterwards.
    pub(super) fn cell(
        &mut self,
        walk: Walk<'t>,
        (node, style): (NodeId, Arc<ComputedStyle>),
        kind: FrameKind,
        space: CellSpace,
        len: Mpt,
        cx: &mut LayoutContext<'_>,
    ) -> Result<(Box<FlowSource<'t>>, Cell)> {
        let surroundings = Surroundings {
            height: None,
            // A part of a list is no reference-area.
            area: (kind == FrameKind::ListPart).then(|| {
                let area = self
                    .surroundings
                    .area
                    .filter(|_| self.open_within().is_none());
                area.unwrap_or(self.inside().1.column)
            }),
            ..self.surroundings
        };
        self.cell_in(walk, (node, style), kind, (space, surroundings), len, cx)
    }

    fn open_within(&self) -> Option<Within> {
        self.open.last().and_then(|open| open.made.within)
    }

    /// The same with what is known of the areas around the content
    pub(super) fn cell_in(
        &mut self,
        walk: Walk<'t>,
        object: (NodeId, Arc<ComputedStyle>),
        kind: FrameKind,
        around: (CellSpace, Surroundings),
        len: Mpt,
        cx: &mut LayoutContext<'_>,
    ) -> Result<(Box<FlowSource<'t>>, Cell)> {
        let collector = self.collectors.last();
        let link = collector.and_then(|collector| collector.link(walk.tree()));
        Self::apart(walk, object, kind, around, (link, len), cx)
    }

    /// The same without a source around it. `link` is where the link around it leads.
    ///
    /// Content can be nested as deep as the parser allows, so that little is on the stack
    /// while that in the source is laid out.
    pub(super) fn apart(
        walk: Walk<'t>,
        object: (NodeId, Arc<ComputedStyle>),
        kind: FrameKind,
        around: (CellSpace, Surroundings),
        (link, len): (Option<LinkTarget>, Mpt),
        cx: &mut LayoutContext<'_>,
    ) -> Result<(Box<FlowSource<'t>>, Cell)> {
        let space = around.0;
        let (mut source, frame) = Self::begin_apart(walk, object, kind, around, link, cx);
        let mut list = List::new();
        source.make_all(len, &mut list, cx)?;
        source.rest();
        let cell = Cell::new(frame, space.start, space.measure.column, list);
        Ok((source, cell))
    }

    #[inline(never)]
    fn begin_apart(
        walk: Walk<'t>,
        (node, style): (NodeId, Arc<ComputedStyle>),
        kind: FrameKind,
        (space, surroundings): (CellSpace, Surroundings),
        link: Option<LinkTarget>,
        cx: &mut LayoutContext<'_>,
    ) -> (Box<FlowSource<'t>>, Arc<Frame>) {
        let root = Arc::new(Block {
            id: cx.ids.assign(),
            node,
            kind,
            style,
            inline: None,
            around: None,
            container: None,
            is_flipped: false,
            is_place: false,
            table: None,
            spans: false,
            inside: Inside::default(),
        });
        let (mut source, frame) = Self::begin_at(walk, root, space.measure, Some(space));
        let collectors = std::mem::take(&mut source.collectors).into_iter();
        let with_link = |collector: Collector| collector.with_link(link.clone());
        source.collectors = collectors.map(with_link).collect();
        source.surroundings = surroundings;
        (Box::new(source), frame)
    }

    /// Lays out a cell again that has been made for another width, from its start.
    pub(super) fn cell_at(
        &mut self,
        start: &Resume,
        space: CellSpace,
        len: Mpt,
        cx: &mut LayoutContext<'_>,
    ) -> Result<Cell> {
        self.place = Some(space);
        self.limit(Mpt::MAX);
        self.resume(start, space.measure)?;
        let mut list = List::new();
        self.make_all(len, &mut list, cx)?;
        let root = self.open.first().map(|root| Arc::clone(&root.made.frame));
        self.rest();
        let frame = root.or_else(|| list.get(0).map(|item| Arc::clone(&item.payload.frame)));
        let frame = frame.ok_or_else(|| {
            FopError::Layout("a table cell was lost when it was made again".into())
        })?;
        Ok(Cell::new(frame, space.start, space.measure.column, list))
    }

    /// Makes all boxes that are left, or those up to the limit. Returns `false` if there
    /// are others. The list is closed in any case.
    pub(super) fn make_all(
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
    pub(super) fn rest(&mut self) {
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
                let measure = block.measure(measure);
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
