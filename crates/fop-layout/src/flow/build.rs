//! From the boxes of a finished part to the areas of its page
//!
//! Every block that is not empty gets one area on each page that it is on: its border
//! rectangle, with the areas of its content as descendants. The places come from the
//! [resolver](Between::place) that has given the breaker its lengths, so that they fit
//! the breaks that were chosen.

use super::axes::LogicalPoint;
use super::block::side_by_side::RowPart;
use super::block::source::{report_lines, table_end_height, Changing, OnePage};
use super::block::table::paint::{close_row, Meets, OnPage, Rows};
use super::block::viewport::{clip, Placed, CLIP};
use super::block::{Anchor, BlockItem, Bound, BoxContent};
use super::element::{Elastic, List};
use super::frame::{Between, Case, Frame, FrameId, FrameKind, Mark, MarkKind, Repeat, SpaceSpec};
use super::inline::place::{place_line, Reference};
use super::page::breaker::Chosen;
use super::page::inserts::Inserts;
use super::reference::{LateLine, References};
use super::{LayoutContext, Mpt};
use crate::area::{append, close, open, Decoration, PageNode, PageNodeKind};
use crate::events::CONTENT_OVERFLOW;
use crate::Services;
use fop_context::{Event, Severity};
use fop_core::style::Sides;
use fop_core::{NodeId, Result};
use fop_types::Length;
use std::collections::{HashMap, HashSet};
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
        ratio: f64::from(chosen.ratio),
        repeat: chosen.repeat,
        ..AreaBuilder::new(nodes, list, reference, references)
    };
    builder.whole_part(chosen.from, chosen.to, reference.area(), services)
}

/// The same for the content of a window. Its outermost frame is that of the object with the
/// window, which has an area already.
///
/// # Errors
///
/// Those of [`build_part`]
pub(super) fn build_inside(
    nodes: &mut Vec<PageNode>,
    list: &List<BlockItem>,
    chosen: &Chosen,
    reference: &Reference,
    references: &mut References<'_>,
    services: Services<'_>,
) -> Result<()> {
    let mut builder = AreaBuilder {
        ratio: f64::from(chosen.ratio),
        is_cell: true,
        ..AreaBuilder::new(nodes, list, reference, references)
    };
    builder.whole_part(chosen.from, chosen.to, reference.area(), services)
}

/// Adds the containers that have their place on the page itself, not in a region.
///
/// # Errors
///
/// Those of [`build_part`]
pub(super) fn paint_fixed(
    nodes: &mut Vec<PageNode>,
    references: &mut References<'_>,
    bound_at_end: bool,
    services: Services<'_>,
) -> Result<()> {
    let [width, height] = references.sheet();
    let before = references.turn(None);
    // There can be others in them.
    loop {
        let mut fixed = references.take_fixed();
        if fixed.is_empty() {
            references.turn(before);
            return Ok(());
        }
        fixed.sort_by_key(|(placed, _)| placed.level());
        for (placed, at) in fixed {
            let area = [0, 0, width, height];
            placed.paint(nodes, area, at, bound_at_end, references, services)?;
        }
    }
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
    /// The window of a container that hides what is outside of it
    window: Option<usize>,
    /// The lowest end of the floats that it has to hold here
    lowest: Mpt,
    /// If the header or footer of a table retrieves markers, what is known of them
    changing: Option<Box<ChangingEnds>>,
}

/// The header and footer of a table that are made for the part when its rows are there
#[derive(Default)]
struct ChangingEnds {
    /// The number of the area before which the header is to be, where it begins, and whether
    /// the table is broken there
    header: Option<(usize, Mpt, bool)>,
    /// What is retrieved in this part, and the table with it if whole rows are retrieved
    page: Option<(HashMap<NodeId, NodeId>, Option<OnePage>)>,
    /// The rows of header and footer
    rows: [OnPage; 2],
}

/// A container that is placed on the area around it when the size of that is known
struct Pending {
    placed: Arc<Placed>,
    /// The container around it in the list, if there is one
    container: Option<FrameId>,
    /// The upper left corner that it has without a position
    at: [Mpt; 2],
}

/// A side float, which is added when the area around it ends
struct Floating {
    /// The container around it in the list, if there is one
    container: Option<FrameId>,
    nodes: Vec<PageNode>,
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
    pending: Vec<Pending>,
    /// The blocks after the one where a float is anchored can be beside it as well. It is over
    /// their backgrounds, so that it comes after all of them.
    floating: Vec<Floating>,
}

impl<'a, 'd, 'l> AreaBuilder<'a, 'd, 'l> {
    /// At the top of a part of `list`
    fn new(
        nodes: &'a mut Vec<PageNode>,
        list: &'l List<BlockItem>,
        reference: &'a Reference,
        references: &'a mut References<'d>,
    ) -> Self {
        Self {
            nodes,
            list,
            reference,
            references,
            ratio: 0.0,
            repeat: true,
            is_cell: false,
            rows: OnPage::default(),
            meets: [Meets::Same; 2],
            below: 0,
            open: Vec::new(),
            at: 0,
            pending: Vec::new(),
            floating: Vec::new(),
        }
    }
}

impl<'l> AreaBuilder<'_, '_, 'l> {
    /// Adds the areas of the boxes from one joint to another one, with breaks at both.
    fn part(&mut self, from: usize, to: usize, services: Services<'_>) -> Result<()> {
        self.go_on(from);
        self.joint(from, Case::After, services)?;
        let mut next = from;
        while next < to {
            services.ctx.checkpoint()?;
            self.side_floats(next, services)?;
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

    /// Adds the side floats that stand at a box, which begins where the builder is.
    fn side_floats(&mut self, number: usize, services: Services<'_>) -> Result<()> {
        let beside = self.list.get(number);
        let beside = beside.and_then(|item| item.payload.beside.as_deref());
        for float in beside.iter().flat_map(|beside| &beside.floats) {
            services.ctx.checkpoint()?;
            let within = float.within;
            let reference = within.map_or(*self.reference, |w| w.reference(self.reference));
            let start = float.start[usize::from(reference.bound_at_end)];
            let [width, height] = float.viewport.size;
            let top = self.at + float.down;
            let area = reference.area_of(start..start + width, top..top + height);
            let rect = area.map(|at| Length::from_mpt(at).millipoints());
            self.references.object(&float.anchors, rect, [false; 2]);
            let mut open = self.open.iter_mut();
            if let Some(open) = open.find(|open| Some(open.frame.id) == float.container) {
                open.lowest = open.lowest.max(top + height);
            }
            let bound_at_end = reference.bound_at_end;
            // Its ids and markers belong to this place.
            let (references, mut nodes) = (&mut *self.references, Vec::new());
            let viewport = &float.viewport;
            viewport.paint(&mut nodes, area, bound_at_end, references, services)?;
            self.floating.push(Floating {
                container: float.container,
                nodes,
            });
        }
        Ok(())
    }

    /// Adds the areas of the side floats in a container that ends here, or of those that are
    /// in none.
    fn float(&mut self, container: Option<FrameId>) {
        let is_here = |float: &mut Floating| float.container == container;
        for float in self.floating.extract_if(.., is_here) {
            append(self.nodes, float.nodes);
        }
    }

    /// Adds a part and what is placed on the reference-area around it, which is `area`.
    fn whole_part(
        &mut self,
        from: usize,
        to: usize,
        area: [Mpt; 4],
        services: Services<'_>,
    ) -> Result<()> {
        self.part(from, to, services)?;
        self.float(None);
        let pending = std::mem::take(&mut self.pending);
        self.place(pending, area, services)
    }

    /// Adds the areas of containers with an absolute position on `area`, one over the
    /// other.
    fn place(
        &mut self,
        mut pending: Vec<Pending>,
        area: [Mpt; 4],
        services: Services<'_>,
    ) -> Result<()> {
        pending.sort_by_key(|pending| pending.placed.level());
        let bound_at_end = self.reference.bound_at_end;
        for Pending { placed, at, .. } in pending {
            services.ctx.checkpoint()?;
            if placed.is_fixed() {
                self.references.fix(placed, at);
                continue;
            }
            placed.paint(
                self.nodes,
                area,
                at,
                bound_at_end,
                self.references,
                services,
            )?;
        }
        Ok(())
    }

    /// The area that places in a frame count from
    fn reference_of(&self, frame: &Frame) -> Reference {
        let within = frame.within;
        within.map_or(*self.reference, |within| within.reference(self.reference))
    }

    /// Adds the areas of cells side by side. Each of them goes on from one end of the
    /// part to the other, whatever cuts there are between. The spaces in them have their
    /// best length, which is the one that the breaker knows.
    /// `ends` tells whether the part begins and ends with them.
    fn row(&mut self, row: RowPart<'l>, ends: [bool; 2], services: Services<'_>) -> Result<()> {
        if row.group.table.is_some() {
            return self.table_rows(row, ends, services);
        }
        let around = self.reference_around(row.end);
        let container = self.container();
        for share in row.group.shares(row.from, row.to) {
            let reference = around.cell(share.cell.at.i, share.cell.width);
            let top = self.at + share.gap;
            let mut cell = AreaBuilder {
                at: top,
                ..AreaBuilder::new(
                    &mut *self.nodes,
                    &share.cell.list,
                    &reference,
                    &mut *self.references,
                )
            };
            if share.cell.frame.is_reference() {
                let (i, b) = (0..share.cell.width, top..top + share.height());
                let area = reference.area_of(i, b);
                cell.whole_part(share.from, share.to, area, services)?;
                continue;
            }
            // A part of a list is no reference-area: the one around it counts.
            cell.part(share.from, share.to, services)?;
            let floating = std::mem::take(&mut cell.floating).into_iter();
            let pending = std::mem::take(&mut cell.pending).into_iter();
            self.floating
                .extend(floating.map(|float| Floating { container, ..float }));
            self.pending.extend(pending.map(|pending| Pending {
                container,
                ..pending
            }));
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
        let around = self.reference_around(row.end);
        let rows = Rows::new(row.group, (from, to), &around, self.at);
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
        let background = rows.backgrounds(self.nodes, on_page);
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
                let reference = around.cell(cell.at.i, cell.width);
                let edges = placed.edges.map(|edge| self.at + edge);
                let area = reference.area_of(0..cell.width, edges[0]..edges[1]);
                let mut cell = AreaBuilder {
                    is_cell: true,
                    at: edges[0] + placed.shift,
                    ..AreaBuilder::new(
                        &mut *self.nodes,
                        &cell.list,
                        &reference,
                        &mut *self.references,
                    )
                };
                cell.whole_part(from, to, area, services)?;
            }
            close(self.nodes, area);
        }
        close_row(self.nodes, background);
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
        if let Some(changing) = &repeat.changes {
            if side == 0 {
                // What it retrieves depends on the rows below it.
                let header = Some((self.nodes.len(), at, is_break));
                let open = self.open.last_mut();
                if let Some(ends) = open.and_then(|open| open.changing.as_mut()) {
                    ends.header = header;
                }
                return Ok(());
            }
            return self.changed(repeat, changing, side, (at, is_break), services);
        }
        self.end_rows(frame, side, &repeat.content, (at, is_break), services)
            .map(|rows| {
                if let Some(open) = self.open.last_mut() {
                    open.rows.extend(rows);
                }
            })
    }

    /// Adds the header (0) or footer (1) of the innermost table when it has been laid out for
    /// what the table has in this part.
    fn changed(
        &mut self,
        repeat: &Repeat,
        changing: &Changing,
        side: usize,
        (at, is_break): (Mpt, bool),
        services: Services<'_>,
    ) -> Result<()> {
        let Some(open) = self.open.last_mut() else {
            return Ok(());
        };
        let frame = open.frame;
        let Some(ends) = &mut open.changing else {
            return Ok(());
        };
        let tree = self.references.tree();
        let mut frames = self.references.take_frames();
        let mut cx = LayoutContext {
            tree,
            services,
            inserts: &mut Inserts::default(),
            ids: &mut frames,
            markers: &HashMap::new(),
            numbers: self.references.numbers(),
        };
        let page = match ends.page.take() {
            Some(page) => page,
            None => {
                let markers = self.references.retrieved_in_table(changing.retrievers());
                let page = changing.one_page(open.rows.range(), &markers, &mut cx)?;
                (markers, page)
            }
        };
        let room = repeat.room(is_break);
        let list = changing.content(page.1.as_ref(), Some(room), &page.0, &mut cx)?;
        ends.page = Some(page);
        self.references.give_frames(frames);
        let over = table_end_height(&list) - room;
        if over > 0 {
            let message = format!(
                "the {} of a table is {} higher with the markers that it retrieves here than the \
                 room for it",
                ["header", "footer"][side],
                Length::from_mpt(over)
            );
            let event = Event::new(CONTENT_OVERFLOW, Severity::Warning, message);
            let node = tree.get(frame.node);
            services.ctx.report(match node {
                Some(node) => event.at(node.location),
                None => event,
            })?;
        }
        report_lines(&list, 0..list.len(), tree, services)?;
        if list.is_empty() {
            return Ok(());
        }
        let was_changed = self.references.begin_changed();
        let rows = self.end_rows(frame, side, &list, (at, is_break), services)?;
        self.references.end_changed(was_changed);
        let ends = self.open.last_mut().and_then(|open| open.changing.as_mut());
        if let Some(ends) = ends {
            ends.rows[side] = rows;
        }
        Ok(())
    }

    /// Adds the header of the innermost table, whose rows are all there, if it depends on
    /// them, and brings all rows of the table in this part together.
    fn finish_table(&mut self, services: Services<'_>) -> Result<()> {
        let Some(open) = self.open.last_mut() else {
            return Ok(());
        };
        let frame = open.frame;
        let Some(ends) = &mut open.changing else {
            return Ok(());
        };
        let repeat = frame.repeat[0].as_ref();
        let changing = repeat.and_then(|repeat| Some((repeat, repeat.changes.as_ref()?)));
        if let (Some((node, at, is_break)), Some((repeat, changing))) =
            (ends.header.take(), changing)
        {
            let below = self.nodes.split_off(node);
            self.changed(repeat, changing, 0, (at, is_break), services)?;
            let before = u32::try_from(node).unwrap_or(u32::MAX);
            let below = below.into_iter().map(|node| PageNode {
                end: node.end.saturating_sub(before),
                ..node
            });
            append(self.nodes, below);
        }
        let Some(open) = self.open.last_mut() else {
            return Ok(());
        };
        if let Some(ends) = open.changing.take() {
            let [header, footer] = ends.rows;
            let mut rows = std::mem::take(&mut open.rows);
            if let Some((_, Some(page))) = &ends.page {
                rows = rows.in_table(&page.table, &page.rows);
            }
            open.rows = header;
            open.rows.extend(rows);
            open.rows.extend(footer);
        }
        Ok(())
    }

    /// Adds the rows of a header (0) or footer (1) of the innermost table. The result is
    /// where they are.
    fn end_rows(
        &mut self,
        frame: &Frame,
        side: usize,
        content: &List<BlockItem>,
        (at, is_break): (Mpt, bool),
        services: Services<'_>,
    ) -> Result<OnPage> {
        let meets = match (is_break, side) {
            (false, _) => [Meets::Same; 2],
            (true, 0) => [Meets::Break, Meets::Repeated],
            (true, _) => [Meets::Repeated, Meets::Break],
        };
        let is_known = self.references.begin_rows((frame.id, side));
        let reference = self.reference_of(frame);
        let mut inner = AreaBuilder {
            meets,
            at,
            ..AreaBuilder::new(&mut *self.nodes, content, &reference, &mut *self.references)
        };
        inner.part(0, content.len(), services)?;
        inner.float(None);
        let rows = inner.rows;
        self.references.end_rows(is_known);
        Ok(rows)
    }

    /// Adds the areas inside of a box.
    fn content(&mut self, number: usize, services: Services<'_>) -> Result<()> {
        let Some(item) = self.list.get(number) else {
            return Ok(());
        };
        let height = item.len.at(self.ratio);
        let frame = &item.payload.frame;
        let reference = self.reference_of(frame);
        if let BoxContent::Viewport(viewport) = &item.payload.content {
            let inline = viewport_inline(frame, viewport.size[0]);
            let rect = reference.area_of(inline, self.at..self.at + height);
            let bound_at_end = reference.bound_at_end;
            viewport.paint(self.nodes, rect, bound_at_end, self.references, services)?;
        }
        if let BoxContent::Line { paragraph, line } = &item.payload.content {
            let number = *line;
            if let Some(line) = paragraph.lines.get(number as usize) {
                let start = item.payload.frame.style.stacking.start_indent;
                let width = Length::from_mpt(reference.size.i);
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
                    &reference,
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
                        reference,
                    };
                    let place = self.references.wait(line, &placed.missing);
                    let (node, kind) = (Some(paragraph.frame.node), PageNodeKind::Late(place));
                    append(self.nodes, [PageNode::new(node, placed.area, kind)]);
                }
                for (viewport, rect) in placed.containers {
                    let bound_at_end = reference.bound_at_end;
                    let (references, nodes) = (&mut *self.references, &mut *self.nodes);
                    viewport.paint_window(nodes, rect, bound_at_end, references, services)?;
                }
                // The line can cite what is in it, so it has to wait first.
                for marker in placed.continued {
                    self.references.goes_on(marker);
                }
                for (anchor, area) in placed.bound {
                    self.references.anchor(anchor, area);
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
        let is_here = |bound: &Bound| is_on_side(bound, around, case);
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
            let outermost = around.opening().iter().find(|f| f.kind != FrameKind::Flow);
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
            // The box is not yet there. In turned content its end is what is seen first.
            let end = if is_end || case == Case::Before {
                at
            } else {
                at.max(self.at) + item.len.at(self.ratio)
            };
            let area = self.rect(frame, at..end);
            for bound in anchors {
                if let Anchor::Placed(node) = bound.anchor {
                    let placed = payload.placed.iter().find(|placed| placed.node() == node);
                    self.stand(placed, at);
                }
                self.references.anchor(bound.anchor, area);
            }
        }
    }

    /// The border rectangle of a frame between two places
    fn rect(&self, frame: &Frame, block: Range<Mpt>) -> [i32; 4] {
        // Indents can leave less than nothing, as negative spaces can.
        let area = self
            .reference_of(frame)
            .area_of(frame.inline.clone(), block);
        area.map(|at| Length::from_mpt(at).millipoints())
    }

    /// The innermost container that is open
    fn container(&self) -> Option<FrameId> {
        let mut open = self.open.iter().rev().map(|open| open.frame);
        let container = open.find(|frame| frame.is_reference() && frame.parent.is_some());
        container.map(|frame| frame.id)
    }

    /// The area that the content of the block around a row counts from, whose last box is
    /// before `end`
    fn reference_around(&self, end: usize) -> Reference {
        let item = end.checked_sub(1).and_then(|last| self.list.get(last));
        item.map_or(*self.reference, |item| {
            self.reference_of(&item.payload.frame)
        })
    }

    /// Finds the containers with an absolute position that are bound to a joint. The area
    /// that they belong to can end there.
    fn expect(&mut self, number: usize, around: &Between<'_>, case: Case) {
        let list = self.list;
        let before = number.checked_sub(1).and_then(|number| list.get(number));
        let next = list.get(number);
        let last = before.filter(|_| next.is_none() && case != Case::After);
        for item in last.into_iter().chain(next) {
            let item = &item.payload;
            for placed in &item.placed {
                let anchor = Anchor::Placed(placed.node());
                let bound = item.anchors.iter().find(|bound| bound.anchor == anchor);
                let is_here = bound.is_some_and(|bound| {
                    let is_end = bound.at == Bound::AT_END;
                    is_end == next.is_none() && (is_end || is_on_side(bound, around, case))
                });
                if is_here {
                    self.pending.push(Pending {
                        placed: Arc::clone(placed),
                        container: placed.container(),
                        at: [0; 2],
                    });
                    self.stand(Some(placed), self.at);
                }
            }
        }
    }

    /// Notes where a container with an absolute position would stand without one.
    fn stand(&mut self, placed: Option<&Arc<Placed>>, at: Mpt) {
        let Some(placed) = placed else {
            return;
        };
        let mut pending = self.pending.iter_mut().rev();
        let pending = pending.find(|pending| Arc::ptr_eq(&pending.placed, placed));
        let Some(pending) = pending else {
            // The area around it has ended here.
            return;
        };
        let within = placed.within();
        let reference = within.map_or(*self.reference, |w| w.reference(self.reference));
        let [x, y, ..] = reference.area_of(placed.inline(), at..at);
        pending.at = [x, y];
    }

    /// Opens and closes the frames that begin and end at a joint, and goes on to the
    /// box after it or to the end of the part.
    fn joint(&mut self, number: usize, case: Case, services: Services<'_>) -> Result<()> {
        let Some(around) = self.list.between(number) else {
            return Ok(());
        };
        work(1 + around.closing().len() + around.opening().len());
        // Lines beside floats are where they have been broken for.
        let next = self.list.get(number).filter(|_| case != Case::Before);
        let beside = next.and_then(|item| item.payload.beside.as_deref());
        let extra = beside.map_or(0, |beside| beside.extra);
        let is_rigid = beside.is_some() && case == Case::None;
        let ratio = if is_rigid { 0.0 } else { self.ratio };
        let [leading, before_line] = self.leading(number, &around, (case, ratio));
        self.expect(number, &around, case);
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

        let pushed = beside.map_or(&[][..], |beside| &beside.pushed);
        let mut push = 0;
        let mut marks: Vec<Mark<'l>> = Vec::new();
        let set = |space: Elastic| space.at(ratio);
        let len = around.place(case, self.repeat, set, |mark| marks.push(mark));
        for mark in &marks {
            if let Some((_, more)) = pushed.iter().find(|(id, _)| *id == mark.frame.id) {
                push = *more;
            }
            let at = start + mark.at + if mark.side == 0 { push } else { 0 };
            // Frames that are broken are opened above and closed below, because they
            // have marks only if they retain some of their edge.
            let is_broken = known.contains(&mark.frame.id);
            match (mark.kind, mark.side, case) {
                (_, 0, Case::After) | (_, 1, Case::Before) if is_broken => {}
                (MarkKind::Repeat, side, _) => {
                    self.repeated(mark.frame, side, (at, false), services)?
                }
                (MarkKind::Edge, 0, _) => self.enter(mark.frame, at, false),
                (MarkKind::Edge, ..) => self.leave(at, false, services)?,
            }
        }
        self.at = start + len + extra + before_line;

        if case == Case::Before {
            // The edges at the end follow each other from the innermost outwards. A container
            // reaches down to the floats that are in it.
            let edges = self.open.iter();
            let edges: Mpt = edges.map(|open| self.broken_edge(open.frame, 1)).sum();
            let mut bottom = start + len - edges;
            while let Some(open) = self.open.last() {
                bottom = bottom.max(open.lowest) + self.broken_edge(open.frame, 1);
                if let Some(frame) = self.open.last().map(|open| open.frame) {
                    if self.is_repeated(frame, 1) {
                        let gap = frame.repeat[1].as_ref().map_or(0, |repeat| repeat.gap);
                        let at = bottom - self.broken_edge(frame, 1) + gap;
                        self.repeated(frame, 1, (at, true), services)?;
                    }
                }
                self.leave(bottom, true, services)?;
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
    fn leading(&self, number: usize, around: &Between<'_>, (case, ratio): (Case, f64)) -> [Mpt; 2] {
        let of = |number: usize| self.list.get(number)?.payload.content.leading();
        let before = number.checked_sub(1).and_then(of).map(|spaces| spaces[1]);
        let after = of(number).map(|spaces| spaces[0]);
        let has_len = |space: &SpaceSpec| space.len != Elastic::ZERO;
        if !before.iter().chain(&after).any(has_len) {
            return [0; 2];
        }
        let spaces = around.leading(case, before, after);
        spaces.map(|space| space.at(ratio))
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
                goes_on: false,
            };
            let kind = PageNodeKind::Block(decoration);
            open(self.nodes, PageNode::new(Some(frame.node), [0; 4], kind))
        });
        let window = (frame.is_clipped)
            .then(|| open(self.nodes, PageNode::new(Some(frame.node), [0; 4], CLIP)));
        let changes = |repeat: &Arc<Repeat>| repeat.changes.is_some();
        let is_changing = frame.repeat.iter().flatten().any(changes);
        if is_changing {
            self.references.begin_scope(frame.id, goes_on);
        }
        self.open.push(Open {
            changing: is_changing.then(Box::default),
            frame,
            area,
            top,
            goes_on,
            rows: OnPage::default(),
            window,
            lowest: top,
        });
    }

    /// Ends the area of the innermost frame, which goes on in another part or not.
    fn leave(&mut self, bottom: Mpt, goes_on: bool, services: Services<'_>) -> Result<()> {
        if self.open.last().is_some_and(|open| open.changing.is_some()) {
            self.finish_table(services)?;
            self.references.end_scope(goes_on);
        }
        let Some(open) = self.open.pop() else {
            return Ok(());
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
        self.end_container(&open, (bottom, goes_on), services)?;
        let rect = self.rect(frame, open.top..bottom);
        if !self.is_box_of_cell() {
            let broken = [open.goes_on, goes_on];
            self.references.object(&frame.anchors, rect, broken);
        }
        let Some(area) = open.area else {
            return Ok(());
        };
        let ends = [open.goes_on, goes_on];
        let reference = self.reference_of(frame);
        open.rows.lines(self.nodes, &reference, ends);
        close(self.nodes, area);
        let Some(node) = self.nodes.get_mut(area) else {
            return Ok(());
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
            decoration.goes_on = goes_on;
        }
        Ok(())
    }

    /// Adds what is placed on a container that ends here, and closes its window.
    fn end_container(
        &mut self,
        open: &Open<'l>,
        (bottom, goes_on): (Mpt, bool),
        services: Services<'_>,
    ) -> Result<()> {
        let frame = open.frame;
        if frame.is_reference() {
            self.float(Some(frame.id));
        }
        let is_of = |pending: &mut Pending| pending.container == Some(frame.id);
        let pending: Vec<Pending> = if self.pending.is_empty() {
            Vec::new()
        } else {
            self.pending.extract_if(.., is_of).collect()
        };
        if pending.is_empty() && open.window.is_none() {
            return Ok(());
        }
        let edge = |side: usize, is_broken: bool| {
            let edge = frame.edge[side];
            if is_broken {
                edge.retained()
            } else {
                edge.len()
            }
        };
        let block = open.top + edge(0, open.goes_on)..bottom - edge(1, goes_on);
        let base = self.reference_of(frame);
        // The frame knows only how far its border rectangle reaches.
        let inline = &frame.inline;
        let [start, end] = frame.inner;
        let area = base.area_of(inline.start + start..inline.end - end, block);
        self.place(pending, area, services)?;
        if let Some(window) = open.window {
            close(self.nodes, window);
            if let Some(node) = self.nodes.get_mut(window) {
                let rect = clip(&frame.style, area);
                node.rect = rect.map(|at| Length::from_mpt(at).millipoints());
            }
        }
        Ok(())
    }
}

/// Whether something is bound to this side of a break
const fn is_on_side(bound: &Bound, around: &Between<'_>, case: Case) -> bool {
    match case {
        Case::None => true,
        Case::Before => !bound.is_after(around.empty_before()),
        Case::After => bound.is_after(around.empty_before()),
    }
}

/// Where the content of a container begins and ends
fn viewport_inline(frame: &Frame, width: Mpt) -> Range<Mpt> {
    let start = frame.inline.start + frame.inner[0];
    start..start + width
}

#[cfg(not(test))]
pub(super) const fn work(_: usize) {}

/// Counts the work of a test, which has to grow no faster than the document.
#[cfg(test)]
pub(super) fn work(steps: usize) {
    super::inline::collect::WORK.with(|work| work.set(work.get() + steps as u64));
}
