//! From the boxes of a finished part to the areas of its page
//!
//! Every block that is not empty gets one area on each page that it is on: its border
//! rectangle, with the areas of its content as descendants. The places come from the
//! [resolver](Between::place) that has given the breaker its lengths, so that they fit
//! the breaks that were chosen.

use super::axes::{LogicalPoint, LogicalRect, LogicalSize};
use super::block::side_by_side::RowPart;
use super::block::table::paint::{close_row, Meets, OnPage, Rows};
use super::block::{BlockItem, Bound, BoxContent};
use super::element::{Elastic, List};
use super::frame::{Between, Case, Frame, FrameId, FrameKind, Mark, MarkKind, SpaceSpec};
use super::inline::place::{place_line, Reference};
use super::page::breaker::Chosen;
use super::reference::{LateLine, References};
use super::Mpt;
use crate::area::page::{append, close, open, Decoration, PageNode, PageNodeKind};
use crate::Services;
use fop_core::style::Sides;
use fop_core::Result;
use fop_types::Length;
use std::collections::HashSet;
use std::iter::successors;
use std::ops::Range;
use std::sync::Arc;

/// Adds the areas of a part to a page. `reference` is the column that it fills. Ids and
/// markers go to `references`, which also have the page numbers that lines can show.
///
/// # Errors
///
/// If a line cannot be shaped or the job has to stop
pub fn build_part(
    nodes: &mut Vec<PageNode>,
    list: &List<BlockItem>,
    chosen: &Chosen,
    reference: &Reference,
    references: &mut References<'_>,
    services: Services<'_>,
) -> Result<()> {
    references.begin_areas(nodes.len());
    let mut builder = AreaBuilder {
        nodes,
        list,
        reference,
        references,
        ratio: f64::from(chosen.ratio),
        repeat: chosen.repeat,
        is_cell: false,
        rows: OnPage::default(),
        meets: [Meets::Same; 2],
        below: 0,
        open: Vec::new(),
        at: 0,
    };
    builder.part(chosen.from, chosen.to, services)
}

/// How high the content of a part is, with the spaces and edges at its ends. This is where
/// [`build_part`] ends.
#[must_use]
pub fn height(list: &List<BlockItem>, chosen: &Chosen) -> Mpt {
    let mut extent = list.extent(chosen.from, chosen.to);
    if !chosen.repeat && chosen.from < chosen.to {
        let ends = [(chosen.from, 1), (chosen.to, 0)];
        for (joint, side) in ends {
            if let Some(joint) = list.joint(joint) {
                extent = extent - joint.repeated[side];
            }
        }
    }
    extent.at(chosen.ratio.into())
}

/// A frame that has begun on this page or goes on from the one before
struct Open<'l> {
    frame: &'l Frame,
    /// The number of its area; the frames of flows and of the parts of lists have none.
    area: Option<usize>,
    /// Where its border rectangle begins
    top: Mpt,
    /// Whether it began on an earlier page
    goes_on: bool,
    /// The rows of a table that are on this page
    rows: OnPage,
}

struct AreaBuilder<'a, 'd, 'l> {
    nodes: &'a mut Vec<PageNode>,
    list: &'l List<BlockItem>,
    reference: &'a Reference,
    /// Where ids and markers are noted
    references: &'a mut References<'d>,
    /// How far the spaces are stretched or shrunk
    ratio: f64,
    /// Whether headers and footers of tables are repeated here
    repeat: bool,
    /// Whether the outermost frame is that of a table cell, whose box is there already
    is_cell: bool,
    /// The rows of a header or footer that is painted by itself
    rows: OnPage,
    /// What is above and below such rows
    meets: [Meets; 2],
    /// How much further the last rows reach below the place where the builder is
    below: Mpt,
    /// The frames around the place where the builder is
    open: Vec<Open<'l>>,
    /// This place, from the top of the part
    at: Mpt,
}

impl<'l> AreaBuilder<'_, '_, 'l> {
    /// Adds the areas of the boxes from one joint to another one, with breaks at both.
    fn part(&mut self, from: usize, to: usize, services: Services<'_>) -> Result<()> {
        self.go_on(from);
        self.joint(from, Case::After, services)?;
        let mut next = from;
        while next < to {
            services.ctx.checkpoint()?;
            next = if let Some(row) = self.list.row(next, to) {
                let ends = [next == from, row.end == to];
                let end = row.end;
                self.row(row, ends, services)?;
                end
            } else {
                self.content(next, services)?;
                next + 1
            };
            let case = if next == to { Case::Before } else { Case::None };
            self.joint(next, case, services)?;
            // The work stops with the limit, not only the page.
            self.references
                .count_areas(self.nodes.len(), services.ctx)?;
        }
        Ok(())
    }

    /// Adds the areas of cells side by side. Each of them goes on from one end of the
    /// part to the other, whatever cuts there are between. The spaces in them have their
    /// best length, which is the one that the breaker knows.
    /// `ends` tells whether the part begins and ends with them.
    fn row(&mut self, row: RowPart<'l>, ends: [bool; 2], services: Services<'_>) -> Result<()> {
        if row.group.table.is_some() {
            return self.table_rows(row, ends, services);
        }
        for share in row.group.shares(row.from, row.to) {
            let reference = self.reference.cell(share.cell.at.i, share.cell.width);
            let mut cell = AreaBuilder {
                nodes: &mut *self.nodes,
                list: &share.cell.list,
                reference: &reference,
                references: &mut *self.references,
                ratio: 0.0,
                repeat: true,
                is_cell: false,
                rows: OnPage::default(),
                meets: [Meets::Same; 2],
                below: 0,
                open: Vec::new(),
                at: self.at + share.gap,
            };
            cell.part(share.from, share.to, services)?;
        }
        self.at += row.group.extent(row.from, row.to).opt;
        Ok(())
    }

    /// Adds the areas of table rows. Every cell has a box as high as its rows, also where
    /// its content has ended on an earlier page.
    fn table_rows(
        &mut self,
        row: RowPart<'l>,
        ends: [bool; 2],
        services: Services<'_>,
    ) -> Result<()> {
        let (from, to) = (row.from, row.to);
        let rows = Rows::new(row.group, (from, to), self.reference, self.at);
        let Some(rows) = rows else {
            return Ok(());
        };
        let rows = rows.beside(self.meets(row.end, ends));
        let more = rows.more();
        self.below = more[1];
        // The sections that begin with the rows are as high as these.
        let at = self.at;
        for open in &mut self.open {
            if open.frame.kind == FrameKind::RowGroup && open.top == at {
                open.top -= more[0];
            }
        }
        let is_table = |open: &&mut Open<'_>| open.frame.kind == FrameKind::Table;
        let on_page = self.open.iter_mut().rev().find(is_table);
        let on_page = on_page.map_or(&mut self.rows, |open| &mut open.rows);
        let around = rows.backgrounds(self.nodes, on_page);
        // Rows and cells have an area on every page that they reach, whether something of
        // their content is there or not.
        for (frame, rect, broken) in rows.frames() {
            self.references.object(&frame.anchors, rect, broken);
        }
        for placed in rows.cells(from, to) {
            services.ctx.checkpoint()?;
            let area = rows.open_cell(self.nodes, &placed);
            let rect = self.nodes.get(area).map_or([0; 4], |node| node.rect);
            let anchors = &placed.cell.frame.anchors;
            self.references.object(anchors, rect, placed.broken);
            let [from, to] = placed.joints;
            if from < to {
                let cell = placed.cell;
                let reference = self.reference.cell(cell.at.i, cell.width);
                let mut cell = AreaBuilder {
                    nodes: &mut *self.nodes,
                    list: &cell.list,
                    reference: &reference,
                    references: &mut *self.references,
                    ratio: 0.0,
                    repeat: true,
                    is_cell: true,
                    rows: OnPage::default(),
                    meets: [Meets::Same; 2],
                    below: 0,
                    open: Vec::new(),
                    at: self.at + placed.edges[0] + placed.shift,
                };
                cell.part(from, to, services)?;
            }
            close(self.nodes, area);
        }
        close_row(self.nodes, around);
        self.at += row.group.extent(from, to).opt;
        Ok(())
    }

    /// What table rows meet above and below, with the joint after them. `ends` tells whether
    /// the part begins and ends with them.
    fn meets(&self, next: usize, ends: [bool; 2]) -> [Meets; 2] {
        let mut tables = self.open.iter().rev();
        let table = tables.find(|open| open.frame.kind == FrameKind::Table);
        let Some(table) = table else {
            // A header or footer has only its own rows here.
            let of = |side: usize| {
                if ends[side] {
                    self.meets[side]
                } else {
                    Meets::Same
                }
            };
            return [of(0), of(1)];
        };
        let goes_on = || {
            let after = self.list.between(next);
            after.is_some_and(|around| {
                let id = table.frame.id;
                let mut broken = around.broken_frames();
                broken.any(|frame| frame.id == id)
            })
        };
        let is_broken = [ends[0] && table.goes_on, ends[1] && goes_on()];
        [0, 1].map(|side| {
            if !is_broken[side] {
                Meets::Same
            } else if self.is_repeated(table.frame, side) {
                Meets::Repeated
            } else {
                Meets::Break
            }
        })
    }

    /// Adds the header (0) or footer (1) of a table, whose frame is the innermost one.
    /// `is_break` tells whether the table is broken there.
    fn repeated(
        &mut self,
        frame: &'l Frame,
        side: usize,
        (at, is_break): (Mpt, bool),
        services: Services<'_>,
    ) -> Result<()> {
        let Some(repeat) = &frame.repeat[side] else {
            return Ok(());
        };
        let meets = match (is_break, side) {
            (false, _) => [Meets::Same; 2],
            (true, 0) => [Meets::Break, Meets::Repeated],
            (true, _) => [Meets::Repeated, Meets::Break],
        };
        let is_known = self.references.begin_rows((frame.id, side));
        let mut inner = AreaBuilder {
            nodes: &mut *self.nodes,
            list: &repeat.content,
            reference: self.reference,
            references: &mut *self.references,
            ratio: 0.0,
            repeat: true,
            is_cell: false,
            rows: OnPage::default(),
            meets,
            below: 0,
            open: Vec::new(),
            at,
        };
        inner.part(0, repeat.content.len(), services)?;
        let rows = inner.rows;
        self.references.end_rows(is_known);
        if let Some(open) = self.open.last_mut() {
            open.rows.extend(rows);
        }
        Ok(())
    }

    /// Adds the areas inside of a box.
    fn content(&mut self, number: usize, services: Services<'_>) -> Result<()> {
        let Some(item) = self.list.get(number) else {
            return Ok(());
        };
        let height = item.len.at(self.ratio);
        if let BoxContent::Line { paragraph, line } = &item.payload.content {
            let number = *line;
            if let Some(line) = paragraph.lines.get(number as usize) {
                let start = item.payload.frame.style.stacking.start_indent;
                let width = Length::from_mpt(self.reference.size.i);
                let at = LogicalPoint {
                    i: start.resolve(width).to_mpt(),
                    b: self.at,
                };
                let placed = place_line(
                    services,
                    paragraph,
                    line,
                    at,
                    height,
                    self.reference,
                    self.references.numbers(),
                )?;
                if placed.missing.is_empty() {
                    append(self.nodes, placed.nodes);
                } else {
                    let line = LateLine {
                        paragraph: Arc::clone(paragraph),
                        line: number,
                        at,
                        height,
                        reference: *self.reference,
                    };
                    let place = self.references.wait(line, &placed.missing);
                    let (node, kind) = (Some(paragraph.frame.node), PageNodeKind::Late(place));
                    append(self.nodes, [PageNode::new(node, placed.area, kind)]);
                }
                // The line can cite what is in it, so it has to wait first.
                for marker in placed.continued {
                    self.references.goes_on(marker);
                }
                for (anchor, at) in placed.bound {
                    self.references.anchor(anchor, at);
                }
            }
        }
        self.at += height;
        Ok(())
    }

    /// Notes the markers of inline objects around the first box that have begun on an earlier
    /// page. Blocks are noted when they [go on](Self::enter), and lines know what is in
    /// them.
    fn go_on(&mut self, number: usize) {
        let frame = self.list.get(number).map(|item| &item.payload.frame);
        for frame in successors(frame, |frame| frame.parent.as_ref()) {
            work(1);
            if frame.kind == FrameKind::Inline {
                for &anchor in &frame.anchors {
                    self.references.goes_on(anchor);
                }
            }
        }
    }

    /// Notes what is bound to places between the boxes at a joint, as far as it is on this
    /// side of a break. `start` is where the box before ends.
    fn bound(&mut self, number: usize, around: &Between<'_>, case: Case, start: Mpt) {
        let is_here = |bound: &Bound| match case {
            Case::None => true,
            Case::Before => !bound.is_after(around.empty_before()),
            Case::After => bound.is_after(around.empty_before()),
        };
        let before = number.checked_sub(1).filter(|_| case != Case::After);
        let ended = (before.and_then(|number| self.list.get(number)))
            .filter(|_| self.list.get(number).is_none());
        let next = self.list.get(number);
        let ended = ended.map(|item| (item, start, true));
        for (item, at, is_end) in ended
            .into_iter()
            .chain(next.map(|item| (item, start, false)))
        {
            let payload = &item.payload;
            let anchors = (payload.anchors.iter()).filter(|b| (b.at == Bound::AT_END) == is_end);
            let mut anchors = anchors.filter(|b| is_end || is_here(b)).peekable();
            if anchors.peek().is_none() {
                continue;
            }
            // A reference should lead to what follows: the first block that begins here, or
            // the line.
            let outermost = around.opening.iter().find(|f| f.kind != FrameKind::Flow);
            let open = outermost
                .filter(|_| case != Case::Before)
                .and_then(|outermost| {
                    let mut open = self.open.iter();
                    open.find(|open| open.frame.id == outermost.id)
                });
            let (frame, at) = match (open, case) {
                (Some(open), _) => (open.frame, open.top),
                (None, Case::Before) => (&*payload.frame, at),
                (None, _) => (&*payload.frame, self.at),
            };
            let [x, y, ..] = self.rect(frame.inline.clone(), at..at);
            for bound in anchors {
                self.references.anchor(bound.anchor, [x, y]);
            }
        }
    }

    /// A rectangle between places in the two directions
    fn rect(&self, inline: Range<Mpt>, block: Range<Mpt>) -> [i32; 4] {
        // Indents can leave less than nothing, as negative spaces can.
        self.reference.rect(LogicalRect {
            at: LogicalPoint {
                i: inline.start,
                b: block.start,
            },
            size: LogicalSize {
                i: (inline.end - inline.start).max(0),
                b: (block.end - block.start).max(0),
            },
        })
    }

    /// Opens and closes the frames that begin and end at a joint, and goes on to the
    /// box after it or to the end of the part.
    fn joint(&mut self, number: usize, case: Case, services: Services<'_>) -> Result<()> {
        let Some(around) = self.list.between(number) else {
            return Ok(());
        };
        work(1 + around.closing.len() + around.opening.len());
        let [leading, before_line] = self.leading(number, &around, case);
        let (end_of_box, start) = (self.at, self.at + leading);
        let broken: Vec<&'l Frame> = if case == Case::None {
            Vec::new()
        } else {
            around.broken_frames().collect()
        };
        let known: HashSet<FrameId> = broken.iter().map(|frame| frame.id).collect();
        if case == Case::After {
            let mut top = start;
            for frame in broken.iter().rev() {
                self.enter(frame, top, true);
                if self.is_repeated(frame, 0) {
                    let at = top + frame.edge[0].retained();
                    self.repeated(frame, 0, (at, true), services)?;
                }
                top += self.broken_edge(frame, 0);
            }
        }

        let ratio = self.ratio;
        let mut marks: Vec<Mark<'l>> = Vec::new();
        let set = |space: Elastic| space.at(ratio);
        let len = around.place(case, self.repeat, set, |mark| marks.push(mark));
        for mark in &marks {
            let at = start + mark.at;
            // Frames that are broken are opened above and closed below, because they
            // have marks only if they retain some of their edge.
            let is_broken = known.contains(&mark.frame.id);
            match (mark.kind, mark.side, case) {
                (_, 0, Case::After) | (_, 1, Case::Before) if is_broken => {}
                (MarkKind::Repeat, side, _) => {
                    self.repeated(mark.frame, side, (at, false), services)?
                }
                (MarkKind::Edge, 0, _) => self.enter(mark.frame, at, false),
                (MarkKind::Edge, ..) => self.leave(at, false),
            }
        }
        self.at = start + len + before_line;

        if case == Case::Before {
            // The edges at the end follow each other from the innermost outwards.
            let mut bottom = start + len;
            let mut bottoms = Vec::with_capacity(self.open.len());
            for open in &self.open {
                bottoms.push(bottom);
                bottom -= self.broken_edge(open.frame, 1);
            }
            for bottom in bottoms.into_iter().rev() {
                if let Some(frame) = self.open.last().map(|open| open.frame) {
                    if self.is_repeated(frame, 1) {
                        let gap = frame.repeat[1].as_ref().map_or(0, |repeat| repeat.gap);
                        let at = bottom - self.broken_edge(frame, 1) + gap;
                        self.repeated(frame, 1, (at, true), services)?;
                    }
                }
                self.leave(bottom, true);
            }
        }
        self.bound(number, &around, case, end_of_box);
        Ok(())
    }

    /// Whether a frame that is broken has its header (0) or footer (1) again here
    fn is_repeated(&self, frame: &Frame, side: usize) -> bool {
        let repeat = frame.repeat[side].as_ref();
        repeat.is_some_and(|repeat| self.repeat && repeat.at_breaks)
    }

    /// What a frame that is broken has at the start (0) or the end (1) of the part
    fn broken_edge(&self, frame: &Frame, side: usize) -> Mpt {
        let again = frame.repeat[side].as_ref();
        let again = again.filter(|repeat| self.repeat && repeat.at_breaks);
        frame.edge[side].retained() + again.map_or(0, |repeat| repeat.len_at_break())
    }

    /// The half-leading that is no part of the lines around a joint: right after the
    /// line before, and right before the line after
    fn leading(&self, number: usize, around: &Between<'_>, case: Case) -> [Mpt; 2] {
        let of = |number: usize| self.list.get(number)?.payload.content.leading();
        let before = number.checked_sub(1).and_then(of).map(|spaces| spaces[1]);
        let after = of(number).map(|spaces| spaces[0]);
        let has_len = |space: &SpaceSpec| space.len != Elastic::ZERO;
        if !before.iter().chain(&after).any(has_len) {
            return [0; 2];
        }
        let spaces = around.leading(case, before, after);
        spaces.map(|space| space.at(self.ratio))
    }

    /// Whether the next frame around those that are open is a table cell. Its box is there
    /// already, and what is bound to it has been noted with that.
    fn is_box_of_cell(&self) -> bool {
        self.is_cell && self.open.is_empty()
    }

    /// Begins the area of a frame. Its size is set when it ends.
    fn enter(&mut self, frame: &'l Frame, top: Mpt, goes_on: bool) {
        let has_area =
            !self.is_box_of_cell() && !matches!(frame.kind, FrameKind::Flow | FrameKind::ListPart);
        let area = has_area.then(|| {
            let decoration = Decoration {
                style: Arc::clone(&frame.style),
                open: [false; 4],
            };
            let kind = PageNodeKind::Block(decoration);
            open(self.nodes, PageNode::new(Some(frame.node), [0; 4], kind))
        });
        self.open.push(Open {
            frame,
            area,
            top,
            goes_on,
            rows: OnPage::default(),
        });
    }

    /// Ends the area of the innermost frame, which goes on in another part or not.
    fn leave(&mut self, bottom: Mpt, goes_on: bool) {
        let Some(open) = self.open.pop() else {
            return;
        };
        let frame = open.frame;
        let bottom = if frame.kind == FrameKind::RowGroup {
            bottom + self.below
        } else {
            bottom
        };
        if frame.kind == FrameKind::Table && !goes_on {
            self.references.end_table(frame.id);
        }
        let rect = self.rect(frame.inline.clone(), open.top..bottom);
        if !self.is_box_of_cell() {
            let broken = [open.goes_on, goes_on];
            self.references.object(&frame.anchors, rect, broken);
        }
        let Some(area) = open.area else {
            return;
        };
        let ends = [open.goes_on, goes_on];
        open.rows.lines(self.nodes, self.reference, ends);
        close(self.nodes, area);
        let Some(node) = self.nodes.get_mut(area) else {
            return;
        };
        node.rect = rect;
        if let PageNodeKind::Block(decoration) = &mut node.kind {
            // The writing mode that has told which border is at the top
            let mode = frame.style.language.writing_mode;
            let sides = Sides {
                before: open.goes_on && !frame.edge[0].retain_border,
                after: goes_on && !frame.edge[1].retain_border,
                start: false,
                end: false,
            };
            decoration.open = sides.physical(mode);
        }
    }
}

#[cfg(not(test))]
pub(super) const fn work(_: usize) {}

/// Counts the work of a test, which has to grow no faster than the document.
#[cfg(test)]
pub(super) fn work(steps: usize) {
    super::inline::collect::WORK.with(|work| work.set(work.get() + steps as u64));
}
