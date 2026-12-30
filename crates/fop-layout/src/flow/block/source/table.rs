//! Tables in a flow
//!
//! A table is laid out one group of rows after the other. Each of them is a step of its
//! own, so that a long table is never in memory as a whole. Only if the widths of its
//! columns depend on their content does every cell have to be made before the first row.
//!
//! Header and footer are flows of their own, which are made again at every other width. If
//! they retrieve markers, they are made for every page as well, when it is painted.

use super::changing::Changing;
use super::row::{CellSpace, RowLayout};
use super::{report_lines, Block, BlockSource, FlowSource, Inside, Made, Step, Surroundings};
use crate::area::LinkTarget;
use crate::events::HEADER_NOT_REPEATED;
use crate::flow::axes::Axes;
use crate::flow::block::side_by_side::{Cell, SideBySide};
use crate::flow::block::table::rows::TiedRows;
use crate::flow::block::table::{content_widths, SectionRows, Table};
use crate::flow::block::viewport::Limits;
use crate::flow::block::{BlockItem, Measure, Resume};
use crate::flow::element::List;
use crate::flow::frame::{FrameId, FrameKind, Repeat};
use crate::flow::inline::collect::Collector;
use crate::flow::table_markers::{Guess, TableRetrievers};
use crate::flow::tree::{anchors, anchors_of_all, Visit, Walk};
use crate::flow::{keeps_all, LayoutContext, Mpt};
use crate::Services;
use fop_context::{Event, Severity};
use fop_core::style::{CaptionSide, TextAlign};
use fop_core::{ComputedStyle, FoNode, FoNodeData, NodeId, Result};
use fop_types::DiagnosticCode;
use std::collections::HashMap;
use std::sync::{Arc, Weak};

/// The least height of a part. A header is not broken, so that its rows need no
/// expensive places to break them.
const UNBROKEN: Mpt = Mpt::MAX / 4;

type Object = (NodeId, Arc<ComputedStyle>);

/// The cells of a table are made to measure them, and once more for their places if there
/// are more than this and than one row has. A long table would otherwise be in memory as a
/// whole, as every row is.
const KEPT_CELLS: usize = if cfg!(test) { 3 } else { 500 };

/// The parts of a table that are still to come
#[derive(Debug)]
pub(super) enum Make {
    /// The `fo:table` in an `fo:table-and-caption`, and how much of the room beside it is
    /// on its start-side
    Table(NodeId, Arc<ComputedStyle>, f64),
    Caption(NodeId, Arc<ComputedStyle>),
    /// The sections from one on, up to another one
    Sections {
        table: Arc<Table>,
        /// The block of the table
        block: FrameId,
        next: usize,
        end: usize,
    },
    /// The rows of a section from one on, up to another one
    Rows {
        table: Arc<Table>,
        /// The block of the table
        block: FrameId,
        next: usize,
        end: usize,
        /// How much higher the last row is than it has to be
        more: Mpt,
    },
}

/// The tables that have begun and are still needed, by the numbers of their blocks
#[derive(Debug, Default)]
pub(super) struct Tables<'t> {
    known: HashMap<FrameId, Begun<'t>>,
    /// The content of an `fo:table-and-caption`
    walk: Option<Walk<'t>>,
}

/// What belongs to a table and refers to the document
#[derive(Debug)]
struct Begun<'t> {
    block: Weak<Block>,
    /// Over its content
    walk: Walk<'t>,
    /// The room for which its cells have been measured
    measure: Measure,
    /// The cells that have been made to measure them and are kept
    measured: HashMap<usize, Measured<'t>>,
    /// How high its rows are to be together, if a height is given
    asked: Mpt,
    /// How high they may be, if a maximum is given that is not the height itself. It is
    /// nothing but reported if they are higher.
    most: Mpt,
    /// How high they have been so far, with a header and a footer that are repeated. `None`
    /// if a row is higher than a page and its end has not been made.
    height: Option<Mpt>,
    /// Header and footer
    repeats: [Option<Repeated<'t>>; 2],
}

/// The source of a cell, and its start
#[derive(Debug)]
pub(super) struct Measured<'t> {
    source: FlowSource<'t>,
    start: Resume,
}

/// A header or footer at the width at which it has been made last
#[derive(Debug)]
struct Repeated<'t> {
    source: Box<FlowSource<'t>>,
    start: Resume,
    measure: Measure,
    width: Mpt,
    /// See [`Made::shift`].
    shift: Mpt,
    made: Arc<Repeat>,
}

impl Tables<'_> {
    /// Forgets the tables whose boxes are final.
    pub(super) fn forget(&mut self) {
        if !keeps_all() {
            self.known.retain(|_, table| table.block.strong_count() > 0);
        }
    }

    /// How many there are
    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.known.len()
    }
}

impl<'t> FlowSource<'t> {
    /// Lays out an `fo:table` or `fo:table-and-caption` whose [`Visit::Enter`] has been
    /// taken. The walk is behind it afterwards.
    pub(super) fn table(
        &mut self,
        id: NodeId,
        node: &'t FoNode,
        len: Mpt,
        cx: &mut LayoutContext<'_>,
    ) -> Result<()> {
        let style = Arc::clone(self.walk.style(id, node));
        let walk = self.walk.within(id);
        self.skip();
        if node.data == FoNodeData::Table {
            return self.begin_table((id, style), walk, 0.0, len, cx);
        }
        self.table_and_caption((id, style), walk, cx)
    }

    fn table_and_caption(
        &mut self,
        object: Object,
        walk: Walk<'t>,
        cx: &mut LayoutContext<'_>,
    ) -> Result<()> {
        let style = Arc::clone(&object.1);
        // Nothing but the table itself is aligned by this.
        let align = match style.text.align {
            TextAlign::Center => 0.5,
            TextAlign::End | TextAlign::Outside => 1.0,
            _ => 0.0,
        };
        let block = self.block(object, FrameKind::Block, None, cx);
        self.begin(block, [None, None]);
        let mut parts = Vec::new();
        let mut caption = None;
        let mut children = walk.again();
        while let Some(step) = children.next() {
            let Visit::Enter(id, node) = step else {
                continue;
            };
            let style = Arc::clone(children.style(id, node));
            match &node.data {
                FoNodeData::Table => parts.push(Make::Table(id, style, align)),
                FoNodeData::TableCaption if caption.is_none() => {
                    caption = Some(Make::Caption(id, style));
                }
                FoNodeData::Wrapper
                | FoNodeData::MultiSwitch
                | FoNodeData::MultiCase { .. }
                | FoNodeData::MultiProperties => {
                    self.leave_ids(anchors(children.tree(), id));
                    continue;
                }
                FoNodeData::Marker { .. } | FoNodeData::MultiPropertySet => {}
                FoNodeData::Text(text) if text.trim_ascii().is_empty() => {}
                data => {
                    let name = data.element_name();
                    let event_id = DiagnosticCode::UnsupportedElement.event_id();
                    let message = format!(
                        "fo:{name} is left out: it is not allowed here in an \
                         fo:table-and-caption"
                    );
                    let event = Event::new(event_id, Severity::Warning, message);
                    let event = event.with_param("element", name).at(node.location);
                    cx.services.ctx.report(event)?;
                    self.leave_ids(anchors_of_all(children.tree(), id));
                }
            }
            children.skip_content();
            children.next();
        }
        if let Some(caption) = caption {
            let side = style.stacking.caption_side;
            let is_after = matches!(
                side,
                CaptionSide::After | CaptionSide::Bottom | CaptionSide::End | CaptionSide::Right
            );
            if !matches!(
                side,
                CaptionSide::Before | CaptionSide::Top | CaptionSide::After | CaptionSide::Bottom
            ) {
                let place = if is_after { "after" } else { "before" };
                let message = format!(
                    "a caption beside its table is not laid out yet; it is {place} the table"
                );
                let id = DiagnosticCode::UnsupportedPropertyValue.event_id();
                let event = Event::new(id, Severity::Warning, message);
                let mut event = event.with_param("property", "caption-side");
                if let Make::Caption(node, _) = &caption {
                    if let Some(node) = cx.tree.get(*node) {
                        event = event.at(node.location);
                    }
                }
                cx.services.ctx.report(event)?;
            }
            let at = if is_after { parts.len() } else { 0 };
            parts.insert(at, caption);
        }
        self.tables.walk = Some(walk);
        self.again.push_front(Step::End);
        for part in parts.into_iter().rev() {
            self.again.push_front(Step::Make(part));
        }
        Ok(())
    }

    /// Makes the next part of a table.
    pub(super) fn make(
        &mut self,
        make: Make,
        len: Mpt,
        out: &mut List<BlockItem>,
        cx: &mut LayoutContext<'_>,
    ) -> Result<()> {
        let walk = |source: &Self, node| {
            let walk = source.tables.walk.as_ref().unwrap_or(&source.walk);
            walk.within(node)
        };
        match make {
            Make::Table(node, style, align) => {
                let walk = walk(self, node);
                self.begin_table((node, style), walk, align, len, cx)
            }
            Make::Caption(node, style) => {
                let walk = walk(self, node);
                self.caption((node, style), walk, len, out, cx)
            }
            Make::Sections {
                table,
                block,
                next,
                end,
            } => {
                self.section(table, block, next, end, cx);
                Ok(())
            }
            Make::Rows {
                table,
                block,
                next,
                end,
                more,
            } => self.rows((table, block), (next, end, more), len, out, cx),
        }
    }

    /// A caption is a reference-area as wide as the content of the block around it.
    fn caption(
        &mut self,
        object: Object,
        walk: Walk<'t>,
        len: Mpt,
        out: &mut List<BlockItem>,
        cx: &mut LayoutContext<'_>,
    ) -> Result<()> {
        let layout = Arc::new(super::row::Whole {
            start: object.1.stacking.start_indent,
            style: Arc::clone(&object.1),
        });
        let (containing, measure) = self.inside();
        let space = RowLayout::space(&*layout, 0, measure, containing);
        let space = self.push_space(space);
        let len = self.room(len);
        let kind = FrameKind::Reference(Axes::default());
        let (source, cell) = self.cell(walk, object, kind, space, len, cx)?;
        self.add_row(layout, vec![*source], vec![cell], len, out);
        Ok(())
    }

    /// Begins a table. `walk` is over its content.
    fn begin_table(
        &mut self,
        object: Object,
        walk: Walk<'t>,
        align: f64,
        len: Mpt,
        cx: &mut LayoutContext<'_>,
    ) -> Result<()> {
        let retrievers = match walk.origin() {
            // Content that is retrieved retrieves nothing itself.
            Some(_) => None,
            None => TableRetrievers::find(&walk, cx.services)?,
        };
        if let Some(retrievers) = &retrievers {
            let markers = retrievers.guess(Guess::Highest, cx.markers);
            let around = Arc::new(cx.markers.clone());
            let mut cx = cx.with_markers(&markers);
            let (copy, walk) = (object.clone(), walk.again());
            let retrievers = Some((retrievers, around));
            if self.begin_with(copy, walk, align, len, retrievers, &mut cx)? {
                return Ok(());
            }
            let message = "fo:retrieve-table-marker retrieves nothing in a header or footer that \
                           is not repeated";
            let mut event = Event::new(HEADER_NOT_REPEATED, Severity::Warning, message);
            if let Some(node) = cx.tree.get(object.0) {
                event = event.at(node.location);
            }
            cx.services.ctx.report(event)?;
        }
        self.begin_with(object, walk, align, len, None, cx)?;
        Ok(())
    }

    /// Begins a table that retrieves markers, or none. Returns `false`, and has done nothing,
    /// if it is to retrieve some, but its header and footer cannot be repeated.
    fn begin_with(
        &mut self,
        object: Object,
        walk: Walk<'t>,
        align: f64,
        len: Mpt,
        retrievers: Option<(&TableRetrievers, Arc<HashMap<NodeId, NodeId>>)>,
        cx: &mut LayoutContext<'_>,
    ) -> Result<bool> {
        self.tables.forget();
        let (_, measure) = self.inside();
        let mut table = Table::new(object.clone(), walk.again(), align, cx)?;
        let mut measured = HashMap::new();
        if table.is_measured() {
            cx.ids.note_measured_table();
            let mut widths = Vec::new();
            let kept = KEPT_CELLS.max(table.columns());
            for number in table.measured_cells() {
                let (node, style) = table.cell_object(number);
                cx.services.ctx.checkpoint()?;
                let space = table.widest_space(number, measure);
                let tables = cx.ids.measured_tables();
                let walk = walk.within_origin(node, table.origin(number));
                let (source, list) = self.table_cell(walk, (node, style), space, UNBROKEN, cx)?;
                widths.push((number, content_widths(&list)));
                // If tables in each other were measured again and again, their cells would be
                // made twice as often in each of them as in the one around it.
                let has_measured = cx.ids.measured_tables() > tables;
                let is_kept = measured.len() < kept || has_measured || keeps_all();
                if let Some(start) = list.resume(0).filter(|_| is_kept) {
                    measured.insert(number, Measured { source, start });
                }
            }
            table.measure(&widths);
        }
        table.settle_widths(measure.column);
        let measured_for = measure;
        let table = Arc::new(table);
        let block = self.block(object, FrameKind::Table, Some(Arc::clone(&table)), cx);
        let made = self.open.last().map(|open| &open.made);
        let (around, measure, back) = super::table_room(&block, made);
        let shift = self.shift() + back[0];
        let width = table.width(measure, around);
        table.report_width(measure, width, cx)?;

        let mut begun = Begun {
            block: Arc::downgrade(&block),
            walk,
            measure: measured_for,
            measured,
            asked: 0,
            most: Mpt::MAX,
            height: Some(0),
            repeats: [None, None],
        };
        let mut repeats = [None, None];
        for (side, repeat) in repeats.iter_mut().enumerate() {
            if let Some(section) = table.repeatable(side) {
                *repeat = Some(self.repeated(
                    &table,
                    side,
                    &section,
                    &mut begun,
                    (measure, width, shift),
                    cx,
                )?);
            }
        }
        // Where not even they alone fit, they are rows like others.
        if let Some((retrievers, around)) = &retrievers {
            let around = (Arc::clone(around), self.link(), self.surroundings);
            for (side, repeat) in repeats.iter_mut().enumerate() {
                let Some(repeat) = repeat else { continue };
                let changing = Changing::new(retrievers, &table, side, begun.measure, &around);
                let at = (measure, width, shift);
                Arc::make_mut(&mut repeat.made).change(changing, at, cx)?;
            }
        }
        let height = repeats.iter().flatten().map(|repeat| &repeat.made);
        let height = height.map(|made| made.room(false).max(made.room(true)));
        if height.sum::<Mpt>() >= self.room(len) && repeats.iter().any(Option::is_some) {
            if retrievers.is_some() {
                return Ok(false);
            }
            repeats = [None, None];
            let message = "the header and footer of a table are as high as a page or higher \
                           and are not repeated";
            let mut event = Event::new(HEADER_NOT_REPEATED, Severity::Warning, message);
            if let Some(node) = cx.tree.get(block.node) {
                event = event.at(node.location);
            }
            cx.services.ctx.report(event)?;
        }
        table.settle_repeats([0, 1].map(|side| repeats[side].is_some()));
        for (side, repeat) in repeats.iter_mut().enumerate() {
            if let Some(repeat) = repeat {
                Arc::make_mut(&mut repeat.made).gap = table.gap(side);
            }
        }
        for repeat in repeats.iter().flatten() {
            // They are the same on every page, and what is wrong in them is reported once.
            let content = &repeat.made.content;
            report_lines(content, 0..content.len(), cx.tree, cx.services)?;
        }
        let range = &block.style.dimensions.block_progression;
        let height = Limits::new(range, self.height());
        begun.asked = height.clamp(height.given.unwrap_or(0));
        // `height` sets both, and is a minimum for tables.
        if range.maximum != range.optimum {
            begun.most = height.max;
        }
        if begun.asked > 0 && table.last_row().is_none() {
            let message = "an fo:table without rows has no height";
            table.report_height(message, cx)?;
        }
        let height = repeats.iter().flatten().map(|repeat| repeat.made.len);
        begun.height = Some(height.sum());
        begun.repeats = repeats;
        self.tables.known.insert(block.id, begun);

        let repeat = self.repeats(&block, cx)?;
        self.begin(Arc::clone(&block), repeat);
        let anchors = table.anchors();
        if !anchors.is_empty() {
            self.leave_ids(anchors);
        }
        self.again.push_front(Step::End);
        let sections = table.sections();
        self.again.push_front(Step::Make(Make::Sections {
            block: block.id,
            next: sections.start,
            end: sections.end,
            table,
        }));
        Ok(true)
    }

    /// Where the link around the innermost block leads
    fn link(&self) -> Option<LinkTarget> {
        let around = self.collectors.last()?;
        around.link(self.walk.tree())
    }

    /// Makes the steps of a section of a table, and leaves the others for the next step.
    fn section(
        &mut self,
        table: Arc<Table>,
        block: FrameId,
        next: usize,
        end: usize,
        cx: &mut LayoutContext<'_>,
    ) {
        let Some(section) = table.section(next).filter(|_| next < end) else {
            return;
        };
        self.again.push_front(Step::Make(Make::Sections {
            table: Arc::clone(&table),
            block,
            next: next + 1,
            end,
        }));
        let part = section
            .object
            .map(|object| self.block(object, FrameKind::RowGroup, Some(Arc::clone(&table)), cx));
        if part.is_some() {
            self.again.push_front(Step::End);
        }
        self.again.push_front(Step::Make(Make::Rows {
            table,
            block,
            next: section.rows.start,
            end: section.rows.end,
            more: 0,
        }));
        if let Some(part) = part {
            self.again.push_front(Step::Begin(part));
        }
    }

    /// Lays out the content of a cell for the first time. `walk` is over it.
    fn table_cell(
        &mut self,
        walk: Walk<'t>,
        object: Object,
        space: CellSpace,
        len: Mpt,
        cx: &mut LayoutContext<'_>,
    ) -> Result<(FlowSource<'t>, List<BlockItem>)> {
        let kind = FrameKind::Reference(Axes::default());
        let (source, cell) = self.cell(walk, object, kind, space, len, cx)?;
        Ok((*source, cell.list))
    }

    /// Lays out the rows of a section from `next` on that belong together, and leaves the
    /// others for the next step.
    fn rows(
        &mut self,
        (table, block): (Arc<Table>, FrameId),
        (next, end, more): (usize, usize, Mpt),
        len: Mpt,
        out: &mut List<BlockItem>,
        cx: &mut LayoutContext<'_>,
    ) -> Result<()> {
        if next >= end {
            return Ok(());
        }
        let mut layout = TiedRows::new(&table, next, cx);
        if layout.end() >= end {
            layout.more = more;
        }
        let (containing, measure) = self.inside();
        let room = self.room(len);
        let (mut sources, mut cells) = (Vec::new(), Vec::new());
        let objects: Vec<_> = layout.cells().collect();
        for (number, node, style) in objects {
            let space = self.push_space(table.space(number, measure, containing));
            let begun = self.tables.known.get_mut(&block);
            let measured = begun.and_then(|begun| begun.measured.remove(&number));
            let object = (node, Arc::clone(style));
            let measured = match measured {
                None if table.is_measured_cell(number) => {
                    self.measured_again((&table, block), number, object.clone(), cx)?
                }
                measured => measured,
            };
            if let Some(Measured { mut source, start }) = measured {
                cells.push(source.cell_at(&start, space, room, cx)?);
                sources.push(source);
                continue;
            }
            let walk = self.tables.known.get(&block).map(|begun| &begun.walk);
            let walk = walk.unwrap_or(&self.walk);
            let walk = walk.within_origin(node, table.origin(number));
            let kind = FrameKind::Reference(Axes::default());
            let (source, cell) = self.cell(walk, object, kind, space, room, cx)?;
            sources.push(*source);
            cells.push(cell);
        }
        let rest = layout.end();
        layout.more += self.missing_height((&table, block), &layout, &cells, room, cx)?;
        self.add_row(Arc::new(layout), sources, cells, room, out);
        if rest < end {
            self.again.push_front(Step::Make(Make::Rows {
                table,
                block,
                next: rest,
                end,
                more,
            }));
        }
        Ok(())
    }

    /// How much higher the last of these rows has to be, so that the table has the height that
    /// it is to have. CSS 2.1, 17.5.3, does not say which rows get what is missing: it is the
    /// last one that is not in the header or footer, because all others are made before it.
    fn missing_height(
        &mut self,
        (table, block): (&Table, FrameId),
        layout: &TiedRows,
        cells: &[Cell],
        room: Mpt,
        cx: &LayoutContext<'_>,
    ) -> Result<Mpt> {
        let (containing, measure) = self.inside();
        let begun = self.tables.known.get_mut(&block);
        let Some(begun) = begun.filter(|begun| begun.asked > 0 || begun.most < Mpt::MAX) else {
            return Ok(0);
        };
        let is_complete = cells.iter().all(|cell| cell.list.is_closed());
        let mut cells = cells.to_vec();
        layout.arrange(&mut cells);
        let rows = layout.rows(measure, containing).0;
        let height = SideBySide::with_rows(cells, rows, (0, false), room).height();
        begun.height = begun.height.filter(|_| is_complete);
        let before = begun.height;
        begun.height = before.map(|before| before + height);
        if table.last_row() != Some(layout.end() - 1) {
            return Ok(0);
        }
        if before.is_none_or(|before| before + height > begun.most) {
            let message = "an fo:table is higher than it may be: its rows need more";
            table.report_height(message, cx)?;
        }
        let Some(before) = before.filter(|_| begun.asked > 0) else {
            if begun.asked == 0 {
                return Ok(0);
            }
            let message = "the height of an fo:table has no effect if one of its rows is higher \
                           than a page";
            table.report_height(message, cx)?;
            return Ok(0);
        };
        let missing = (begun.asked - before - height).max(0);
        // A row without content cannot be broken.
        let possible = missing.min((room - height).max(0));
        if possible < missing {
            let message = "an fo:table is less high than it is to be: only its last row grows, \
                           and that not beyond a page";
            table.report_height(message, cx)?;
        }
        Ok(possible)
    }

    /// Makes a cell that has been measured and is not kept as it was then. It goes on from
    /// there like those that are kept, because percentages and what fits a page can depend on
    /// the width at which it is made first.
    fn measured_again(
        &mut self,
        (table, block): (&Table, FrameId),
        number: usize,
        object: Object,
        cx: &mut LayoutContext<'_>,
    ) -> Result<Option<Measured<'t>>> {
        let Some(begun) = self.tables.known.get(&block) else {
            return Ok(None);
        };
        let walk = begun.walk.within_origin(object.0, table.origin(number));
        let measure = begun.measure;
        let space = table.widest_space(number, measure);
        // What is wrong in it has been reported.
        let quiet = cx.services.ctx.without_events();
        let mut cx = LayoutContext {
            services: Services {
                ctx: &quiet,
                ..cx.services
            },
            inserts: &mut *cx.inserts,
            ids: &mut *cx.ids,
            ..*cx
        };
        let (source, list) = self.table_cell(walk, object, space, UNBROKEN, &mut cx)?;
        let start = list.resume(0);
        Ok(start.map(|start| Measured { source, start }))
    }

    /// Makes the header (0) or footer (1) of a table for the first time.
    fn repeated(
        &mut self,
        table: &Arc<Table>,
        side: usize,
        section: &SectionRows,
        begun: &mut Begun<'t>,
        (measure, width, shift): (Measure, Mpt, Mpt),
        cx: &mut LayoutContext<'_>,
    ) -> Result<Repeated<'t>> {
        let cells = table.cells_in(&section.rows);
        let measured = cells.filter_map(|cell| Some((cell, begun.measured.remove(&cell)?)));
        let made_before = (begun.measure, measured.collect());
        let around = (self.link(), self.surroundings);
        let at = (measure, width, shift);
        let made = Self::section_rows(
            (table, section),
            begun.walk.again(),
            made_before,
            at,
            around,
            0,
            cx,
        )?;
        let (source, start, list) = made;
        Ok(Repeated {
            source,
            start,
            measure,
            width,
            shift,
            // It is known when both of them are made.
            made: repeat(list, table.is_repeated_at_breaks(side), 0),
        })
    }

    /// Lays out the rows of a header or footer. `walk` is over the content of the table. The
    /// cells that have been made to measure them come with the width at which that was. The
    /// last row is higher by `more` than it has to be.
    pub(super) fn section_rows(
        (table, section): (&Arc<Table>, &SectionRows),
        walk: Walk<'t>,
        (measured_at, measured): (Measure, HashMap<usize, Measured<'t>>),
        (measure, width, shift): (Measure, Mpt, Mpt),
        (link, surroundings): (Option<LinkTarget>, Surroundings),
        more: Mpt,
        cx: &mut LayoutContext<'_>,
    ) -> Result<(Box<Self>, Resume, List<BlockItem>)> {
        let tree = walk.tree();
        let (node, style) = section.object.clone().unwrap_or_else(|| table.object());
        let root = Arc::new(Block {
            id: cx.ids.assign(),
            node,
            kind: FrameKind::RowGroup,
            style,
            inline: None,
            around: None,
            container: None,
            is_flipped: false,
            is_place: false,
            table: Some(Arc::clone(table)),
            spans: false,
            inside: Inside::default(),
        });
        let place = place(measure, width, shift);
        let block = Arc::downgrade(&root);
        let id = root.id;
        let begun_at = Self::begin_at(Walk::nothing(tree), root, measure, Some(place));
        let mut source = begun_at.0;
        let collectors = std::mem::take(&mut source.collectors).into_iter();
        let with_link = |collector: Collector| collector.with_link(link.clone());
        source.collectors = collectors.map(with_link).collect();
        source.surroundings = Surroundings {
            height: None,
            ..surroundings
        };
        let rows = Begun {
            block,
            walk,
            measure: measured_at,
            measured,
            asked: 0,
            most: Mpt::MAX,
            height: Some(0),
            repeats: [None, None],
        };
        source.tables.known.insert(id, rows);
        source.again.push_back(Step::Make(Make::Rows {
            table: Arc::clone(table),
            block: id,
            next: section.rows.start,
            end: section.rows.end,
            more,
        }));
        let mut list = List::new();
        source.make_all(UNBROKEN, &mut list, cx)?;
        let start = list.resume(0).unwrap_or(Resume {
            joint: 0,
            node,
            offset: 0,
            cells: Vec::new(),
            lines_before: 0,
        });
        source.rest();
        Ok((Box::new(source), start, list))
    }

    /// The header and the footer of a block in the innermost one, if it is a table, at the
    /// present width
    pub(super) fn repeats(
        &mut self,
        block: &Block,
        cx: &mut LayoutContext<'_>,
    ) -> Result<[Option<Arc<Repeat>>; 2]> {
        let around = self.open.last().map(|open| open.made.clone());
        self.repeats_in(block, around.as_ref(), cx)
    }

    /// The same in the block `around`
    pub(super) fn repeats_in(
        &mut self,
        block: &Block,
        around: Option<&Made>,
        cx: &mut LayoutContext<'_>,
    ) -> Result<[Option<Arc<Repeat>>; 2]> {
        let mut made = [None, None];
        let Some(table) = block.table.as_ref() else {
            return Ok(made);
        };
        let Some(begun) = self.tables.known.get_mut(&block.id) else {
            return Ok(made);
        };
        let (shift, (around, measure, back)) = match around {
            Some(made) => (made.shift, super::table_room(block, around)),
            None => (0, (0, self.measure, [0; 2])),
        };
        let shift = shift + back[0];
        let width = table.width(measure, around);
        for (made, repeated) in made.iter_mut().zip(&mut begun.repeats) {
            let Some(repeated) = repeated else {
                continue;
            };
            let known = (repeated.measure, repeated.width, repeated.shift);
            if known != (measure, width, shift) {
                repeated.source.place = Some(place(measure, width, shift));
                repeated.source.resume(&repeated.start, measure)?;
                let mut list = List::new();
                repeated.source.make_all(UNBROKEN, &mut list, cx)?;
                repeated.source.rest();
                (repeated.measure, repeated.width, repeated.shift) = (measure, width, shift);
                let Repeat { at_breaks, gap, .. } = *repeated.made;
                let changes = repeated.made.changes.clone();
                repeated.made = repeat(list, at_breaks, gap);
                if let Some(changing) = changes {
                    let changing = Changing::clone(&changing);
                    let at = (measure, width, shift);
                    Arc::make_mut(&mut repeated.made).change(changing, at, cx)?;
                }
            }
            *made = Some(Arc::clone(&repeated.made));
        }
        Ok(made)
    }
}

/// The place of a header or footer in a table of this width
const fn place(measure: Measure, width: Mpt, shift: Mpt) -> CellSpace {
    CellSpace {
        start: 0,
        measure,
        containing: width,
        edge: None,
        shift,
    }
}

fn repeat(content: List<BlockItem>, at_breaks: bool, gap: Mpt) -> Arc<Repeat> {
    Arc::new(Repeat {
        len: content.extent(0, content.len()).opt,
        content,
        at_breaks,
        changes: None,
        gap,
    })
}
