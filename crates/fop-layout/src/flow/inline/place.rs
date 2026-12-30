//! Where the content of a finished line is on the page

use super::boxes::BoxStack;
use super::breaker::{Spaces, TOLERANCE};
use super::items::{InlineKind, Line, Object, Paragraph, Piece, Slot};
use super::leader::{self, Room};
use super::metrics::Reach;
use super::order::{self, joint_edges, Edge, Logical, Part, Visual};
use super::slot::Numbers;
use crate::area::{close, open, Origin, PageNode, PageNodeKind, TextRun};
use crate::events::CONTENT_OVERFLOW;
use crate::flow::axes::{Axes, LogicalPoint, LogicalRect, LogicalSize, PhysicalRect};
use crate::flow::block::viewport::Viewport;
use crate::flow::block::Anchor;
use crate::flow::element::Elastic;
use crate::flow::few::Few;
use crate::flow::frame::{between, Between, Case, Frame, FrameId};
use crate::flow::style::base_direction;
use crate::flow::Mpt;
use crate::Services;
use fop_context::{Event, Severity};
use fop_core::style::{TextAlign, TextAlignLast};
use fop_core::{ComputedStyle, NodeId, Result};
use fop_fonts::{BaseDirection, ShapedLine};
use fop_types::Length;
use fop_types::NumberMap;
use std::ops::Range;
use std::sync::Arc;

/// The reference area that a line is in, as it is on the page
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reference {
    /// Its upper left corner on the page
    pub origin: [Mpt; 2],
    /// Its size
    pub size: LogicalSize,
    /// Its directions
    pub axes: Axes,
    /// Whether the edge at which the page is bound is the end-edge, for `inside` and
    /// `outside`
    pub bound_at_end: bool,
    /// How far its before-edge is before the place where the content begins, from which
    /// all distances in the block-progression-direction count
    pub above: Mpt,
}

impl Reference {
    /// The whole area on the page: `x`, `y`, width and height
    #[must_use]
    pub fn area(&self) -> [Mpt; 4] {
        self.area_of(0..self.size.i, -self.above..self.size.b - self.above)
    }

    /// The reference area of a cell in this one: `width` wide, and `start` from the start
    /// edge. Distances in the block-progression-direction are still those from the edge
    /// of this area.
    #[must_use]
    pub fn cell(&self, start: Mpt, width: Mpt) -> Self {
        let size = LogicalSize {
            i: width,
            ..self.size
        };
        let at = LogicalPoint { i: start, b: 0 };
        let PhysicalRect { x, y, .. } = self.axes.physical(LogicalRect { at, size }, self.size);
        Self {
            origin: [self.origin[0] + x, self.origin[1] + y],
            size,
            ..*self
        }
    }

    /// What is between places in the two directions on the page: `x`, `y`, width and height
    #[must_use]
    pub fn area_of(&self, inline: Range<Mpt>, block: Range<Mpt>) -> [Mpt; 4] {
        let rect = LogicalRect {
            at: LogicalPoint {
                i: inline.start,
                b: block.start,
            },
            size: LogicalSize {
                i: (inline.end - inline.start).max(0),
                b: (block.end - block.start).max(0),
            },
        };
        let area = self.axes.physical(rect, self.size);
        let [x, y] = self.origin;
        [area.x + x, area.y + y, area.width, area.height]
    }

    /// A rectangle of the area on the page: `x`, `y`, width and height
    #[must_use]
    pub fn rect(&self, rect: LogicalRect) -> [i32; 4] {
        let PhysicalRect {
            x,
            y,
            width,
            height,
        } = self.axes.physical(rect, self.size);
        [x + self.origin[0], y + self.origin[1], width, height].map(points)
    }
}

/// Places on a page are far smaller than `i32`; others stop at its ends.
pub(in crate::flow) fn points(length: Mpt) -> i32 {
    Length::from_mpt(length).millipoints()
}

/// A line on a page
#[derive(Clone, Debug, Default)]
pub struct Placed {
    /// Its areas, unless something is missing
    pub nodes: Vec<PageNode>,
    /// The rectangle of the line itself
    pub area: [i32; 4],
    /// The ids and markers of the inline objects that begin or end in it, with the
    /// area of the object in the line, as high as this. If a number is missing, its reserved text
    /// decides how far to the left they are.
    pub bound: Vec<(Anchor, [i32; 4])>,
    /// The markers of the inline objects that go on in it from the line before
    pub continued: Vec<Anchor>,
    /// The containers in it with their content-rectangles, also if a number is missing. The
    /// caller has to add them.
    pub containers: Vec<(Arc<Viewport>, [Mpt; 4])>,
    /// The citations whose pages are not known
    pub missing: Vec<(Slot, Arc<ComputedStyle>)>,
}

/// Makes the areas of a line: that of the line itself and all in it. Ends of nodes
/// count from the first of them.
///
/// `at` is where the content of the block and the line begin. `height` is what the
/// page has given to the line, usually the best height.
///
/// `numbers` are the page numbers that are known. If a citation in the line is not, there
/// are no areas yet.
///
/// # Errors
///
/// If the text cannot be shaped
pub fn place_line(
    services: Services<'_>,
    paragraph: &Paragraph,
    line: &Line,
    at: LogicalPoint,
    height: Mpt,
    reference: &Reference,
    numbers: Numbers<'_>,
) -> Result<Placed> {
    let (from, to) = (line.items.start as usize, line.items.end as usize);
    let mut spot = Spot {
        baseline: 0,
        reach: paragraph.edges(from, to),
        reference,
        numbers,
    };
    let flipped = if reference.bound_at_end {
        line.flipped
    } else {
        0
    };
    let start = at.i + line.start + flipped;
    let rect = |i, len| {
        reference.rect(LogicalRect {
            at: LogicalPoint { i, b: at.b },
            size: LogicalSize { i: len, b: height },
        })
    };
    // Indents can leave less than nothing.
    let area = rect(start, line.width.max(0));
    let pieces = paragraph.pieces_of(from, to);
    if let Some(missing) = numbers.all_missing(paragraph, pieces) {
        // The same is done again when they are known. A list of page numbers
        // without leaders has many such lines.
        return Ok(Placed {
            area,
            missing,
            ..Placed::default()
        });
    }
    let mut content = LineContent::new(services, paragraph, from..to, &spot)?;
    let style = &paragraph.frame.style;
    let align = alignment(style, line.last, reference.bound_at_end);
    let judged = paragraph.items.extent(from, to);
    content.fit(line.width, judged, align == TextAlign::Justify);
    let missing = numbers.missing(paragraph, content.pieces.clone());
    if missing.is_empty() {
        content.report_numbers(services, line.width, judged, numbers)?;
    }
    let width = content.width();
    let rest = (line.width - width).max(0);
    let offset = match align {
        TextAlign::Center => rest / 2,
        TextAlign::End => rest,
        _ => 0,
    };

    // Half of what a line loses is above its text.
    let baseline = line.baseline + (height - line.height.opt) / 2;
    let baseline = area[1].saturating_add(points(baseline));
    let x = Mpt::from(rect(start + offset, width)[0]);
    let mut placed = Placed {
        nodes: Vec::new(),
        area,
        bound: content.places(x, [area[1], area[3]]),
        continued: std::mem::take(&mut content.continued),
        containers: content.containers(x, baseline, spot.reach),
        missing,
    };
    if !placed.missing.is_empty() {
        return Ok(placed);
    }
    let nodes = &mut placed.nodes;
    let block = Some(paragraph.frame.node);
    let line = PageNode::new(block, area, PageNodeKind::Line { baseline });
    let line = open(nodes, line);

    spot.baseline = baseline;
    // A link around the block has every line of it.
    let target = paragraph.text.link.clone().filter(|_| width > 0);
    let link = target.map(|target| {
        let node = PageNode::new(block, [0; 4], PageNodeKind::Link(target));
        open(nodes, node)
    });
    content.paint(nodes, services, x, &spot)?;
    if let Some(link) = link {
        close(nodes, link);
        let height = height_of(&nodes[link + 1..]);
        if let Some(node) = nodes.get_mut(link) {
            let (top, height) = height.unwrap_or((area[1], area[3]));
            node.rect = [points(x), top, points(width), height];
        }
    }
    close(nodes, line);
    Ok(placed)
}

/// The top of some areas and the height of all of them together
pub(super) fn height_of(nodes: &[PageNode]) -> Option<(i32, i32)> {
    let ends = nodes.iter().map(|node| {
        let [_, y, _, height] = node.rect;
        (y, y.saturating_add(height))
    });
    let (top, bottom) = ends.reduce(|(top, bottom), (from, to)| (top.min(from), bottom.max(to)))?;
    Some((top, bottom.saturating_sub(top)))
}

/// How often `room` goes into `extra`; both have the same sign.
fn ratio(extra: Mpt, room: Mpt) -> f64 {
    if room == 0 {
        0.0
    } else {
        extra as f64 / room as f64
    }
}

/// `text-align`, or `text-align-last` for a last line, as start, center, end or
/// justify (7.16.9, 7.16.10)
fn alignment(style: &ComputedStyle, last: bool, bound_at_end: bool) -> TextAlign {
    let align = style.text.align;
    let align = match style.text.align_last {
        _ if !last => align,
        TextAlignLast::Relative if align == TextAlign::Justify => TextAlign::Start,
        TextAlignLast::Relative => align,
        TextAlignLast::Start => TextAlign::Start,
        TextAlignLast::Center => TextAlign::Center,
        TextAlignLast::End => TextAlign::End,
        TextAlignLast::Justify => TextAlign::Justify,
        TextAlignLast::Inside => TextAlign::Inside,
        TextAlignLast::Outside => TextAlign::Outside,
    };
    match (align, bound_at_end) {
        (TextAlign::Inside, false) | (TextAlign::Outside, true) => TextAlign::Start,
        (TextAlign::Inside, true) | (TextAlign::Outside, false) => TextAlign::End,
        _ => align,
    }
}

/// Where a line stands
#[derive(Clone, Copy, Debug)]
pub(super) struct Spot<'s> {
    /// `y` of the baseline on the page
    pub baseline: i32,
    /// How far the line reaches without what is aligned with its edges
    pub reach: Reach,
    /// The column that the line is in
    pub reference: &'s Reference,
    /// The page numbers
    pub numbers: Numbers<'s>,
}

/// Something in a line that has a place, in the order of the page
#[derive(Debug)]
enum Item {
    /// Some runs of the line in one piece
    Runs(Range<usize>),
    /// A piece without a run: an empty inline, or one whose white space has vanished
    Empty(usize),
    /// An edge of an inline with the space around it, by its number
    Edge(usize),
}

/// The content of one line, or of a leader
#[derive(Debug)]
pub(super) struct LineContent<'p> {
    paragraph: &'p Paragraph,
    shaped: ShapedLine,
    /// The pieces that the line has something of
    pieces: Range<usize>,
    /// The piece before these and the one after them. It is one of them if the line
    /// begins or ends in the middle of it.
    around: [Option<usize>; 2],
    items: Vec<Item>,
    /// The joints that have edges, in the order of the text
    joints: Vec<(usize, Case)>,
    /// The ids and markers of the objects that begin and end here, with the object and the
    /// piece beside them
    bound: Vec<(Anchor, FrameId, usize)>,
    /// The markers of the objects that go on from the line before
    continued: Vec<Anchor>,
    /// Their edges as long as the ratio makes them
    edges: Vec<Edge>,
    /// The numbers that take the place of reserved text, by the first of the runs of
    /// that. The room of the reserved text has to be taken away.
    slots: NumberMap<usize, Option<ShapedLine>>,
    /// How much shorter the numbers are than what was reserved
    saved: Mpt,
    /// The first number that is longer
    long: Option<Arc<str>>,
    /// How far the elastic parts are stretched or shrunk
    ratio: f64,
}

impl<'p> LineContent<'p> {
    /// The content between two joints with its best width
    pub fn new(
        services: Services<'_>,
        paragraph: &'p Paragraph,
        joints: Range<usize>,
        spot: &Spot<'_>,
    ) -> Result<Self> {
        let Range {
            start: from,
            end: to,
        } = joints;
        let text = &paragraph.text;
        let range = paragraph.line_text(from, to);
        let shaped = text
            .shaped
            .line(services.fonts, range, paragraph.line_end(to))?;
        let mut content = Self {
            paragraph,
            shaped,
            pieces: paragraph.pieces_of(from, to),
            around: [
                from.checked_sub(1)
                    .and_then(|before| paragraph.pieces_of(before, from).last()),
                paragraph.pieces_of(to, to + 1).next(),
            ],
            items: Vec::new(),
            joints: Vec::new(),
            bound: Vec::new(),
            continued: Vec::new(),
            edges: Vec::new(),
            slots: NumberMap::default(),
            saved: 0,
            long: None,
            ratio: 0.0,
        };
        content.arrange();
        for item in &content.items {
            let Item::Runs(runs) = item else {
                continue;
            };
            let Some(piece) = content.piece(runs.start) else {
                continue;
            };
            if let InlineKind::Slot(slot) = piece.kind {
                let style = &piece.frame.style;
                let text = spot.numbers.text(slot, style);
                let number = text
                    .as_ref()
                    .map(|text| Numbers::shape(services, text, style));
                let number = number.transpose()?;
                if let Some(number) = &number {
                    let reserved = content.shaped.part(runs.clone()).width().to_mpt();
                    let saved = reserved - number.width().to_mpt();
                    content.saved += saved;
                    if saved < 0 && content.long.is_none() {
                        content.long = text;
                    }
                }
                content.slots.insert(runs.start, number);
            }
        }
        Ok(content)
    }

    fn piece(&self, run: usize) -> Option<&'p Piece> {
        let run = self.shaped.runs.get(run)?;
        self.paragraph.text.pieces.get(run.span as usize)
    }

    /// Puts everything into the order of the page.
    fn arrange(&mut self) {
        let runs = &self.shaped.runs;
        let mut order: Few<usize, 8> = Few::default();
        order.extend(0..runs.len());
        order.sort_by_key(|&run| runs[run].range.start);
        let mut order = order.iter().copied().peekable();
        let pieces = &self.paragraph.text.pieces;

        let mut text = Vec::with_capacity(2 * self.pieces.len() + 2);
        self.add_joint(self.pieces.start, Case::After, &mut text);
        for number in self.pieces.clone() {
            super::collect::work(1);
            if number > self.pieces.start
                && !Arc::ptr_eq(&pieces[number - 1].frame, &pieces[number].frame)
            {
                self.add_joint(number, Case::None, &mut text);
            }
            let runs = &self.shaped.runs;
            let mut has_run = false;
            while let Some(run) = order.next_if(|&run| runs[run].span as usize <= number) {
                text.push(Logical::Part(Part::Run(run)));
                has_run = true;
            }
            if !has_run {
                text.push(Logical::Part(Part::Empty(number)));
            }
        }
        self.add_joint(self.pieces.end, Case::Before, &mut text);

        let mut levels: Few<u8, 8> = Few::default();
        levels.extend(self.shaped.runs.iter().map(|run| run.level));
        let base = match base_direction(&self.paragraph.frame.style) {
            BaseDirection::RightToLeft => 1,
            _ => 0,
        };
        self.items.reserve(text.len());
        for item in order::visual(&text, &self.edges, &levels, base) {
            let run = match item {
                Visual::Edge(edge) => {
                    self.items.push(Item::Edge(edge));
                    continue;
                }
                Visual::Part(Part::Empty(number)) => {
                    self.items.push(Item::Empty(number));
                    continue;
                }
                Visual::Part(Part::Run(run)) => run,
            };
            // Runs in one style that touch are one text, as are those of a number.
            let before = match self.items.last() {
                Some(Item::Runs(before)) if self.joins(before.start, run) => Some(before.start),
                _ => None,
            };
            if before.is_some() {
                self.items.pop();
            }
            self.items.push(Item::Runs(before.unwrap_or(run)..run + 1));
        }
    }

    /// Adds the edges at a joint to those of the line, and their numbers to the text.
    fn add_joint(&mut self, at: usize, case: Case, text: &mut Vec<Logical>) {
        let from = self.edges.len();
        let between = self.between(at, case);
        joint_edges(&between, case, self.ratio, &mut self.edges);
        let mut bind = |frame: &Frame, starts: bool, piece: usize| {
            let ended = &self.paragraph.text.ended;
            let is_here = |a: &&Anchor| a.is_start() == starts && !ended.contains(*a);
            let anchors = frame.anchors.iter().filter(is_here);
            self.bound
                .extend(anchors.map(|anchor| (*anchor, frame.id, piece)));
        };
        // What ends at the start of the line belongs to the one before.
        if case != Case::After {
            let before = at.saturating_sub(1);
            between
                .closing()
                .iter()
                .for_each(|frame| bind(frame, false, before));
        }
        if case != Case::Before {
            between
                .opening()
                .iter()
                .for_each(|frame| bind(frame, true, at));
        }
        if case == Case::After {
            let anchors = between.broken_frames().flat_map(|frame| &frame.anchors);
            self.continued
                .extend(anchors.filter(|anchor| anchor.marker().is_some()));
        }
        if self.edges.len() > from {
            self.joints.push((at, case));
            text.extend((from..self.edges.len()).map(Logical::Edge));
        }
    }

    /// Stretches or shrinks everything that is elastic, except for the spaces of the text.
    fn set_ratio(&mut self, ratio: f64) {
        self.ratio = ratio;
        let mut edges = Vec::with_capacity(self.edges.len());
        for &(at, case) in &self.joints {
            joint_edges(&self.between(at, case), case, ratio, &mut edges);
        }
        self.edges = edges;
    }

    /// Whether two runs that touch are in one piece of text or of a number
    fn joins(&self, run: usize, next: usize) -> bool {
        let runs = &self.shaped.runs;
        runs[run].span == runs[next].span
            && self
                .piece(run)
                .is_some_and(|piece| matches!(piece.kind, InlineKind::Text | InlineKind::Slot(_)))
    }

    /// The frames that end and begin at a joint. A piece that goes on in another line is
    /// on both sides of the break.
    fn between(&self, at: usize, case: Case) -> Between<'p> {
        let frame = |number: usize| {
            let piece = self.paragraph.text.pieces.get(number);
            piece.map(|piece| &*piece.frame)
        };
        let before = at.checked_sub(1);
        let [before, after] = match case {
            Case::None => [before, Some(at)],
            Case::After => [self.around[0], Some(at)],
            Case::Before => [before, self.around[1]],
        };
        between(before.and_then(frame), &[], after.and_then(frame))
    }

    /// The width of a piece that is no text
    fn object(&self, piece: &Piece) -> Mpt {
        // What is above the maximum is for the spaces of the text.
        piece.len.at(self.ratio.min(1.0))
    }

    /// The width of everything but the text
    fn rooms(&self) -> Mpt {
        let widths = self.items.iter().map(|item| match item {
            Item::Runs(runs) => self.piece(runs.start).map_or(0, |piece| self.object(piece)),
            Item::Empty(_) => 0,
            &Item::Edge(edge) => self.edges[edge].width(),
        });
        widths.sum::<Mpt>() - self.saved
    }

    pub fn width(&self) -> Mpt {
        self.rooms() + self.shaped.width().to_mpt()
    }

    /// Fits the content into a line of this width as far as its elastic parts allow.
    /// `judged` is the length that the breaker knows.
    fn fit(&mut self, width: Mpt, judged: Elastic, justify: bool) {
        let extra = width - (judged.opt - self.saved);
        if extra > 0 && justify {
            self.set_ratio(ratio(extra, judged.max - judged.opt));
        } else if extra < 0 && self.paragraph.spaces() != Spaces::Rigid {
            self.set_ratio(-ratio(extra, judged.min - judged.opt).min(1.0));
        }
        if !justify {
            return;
        }
        // The text takes what is left, so that no rounding is left over. A line that
        // is too long by less than can be seen gets shorter, too.
        let rest = width - self.width();
        if rest < -TOLERANCE {
            return;
        }
        let rule = self.paragraph.text.rule;
        let widths = |shaped: &ShapedLine, slots: &NumberMap<usize, Option<ShapedLine>>| {
            let runs = self.items.iter().filter_map(|item| match item {
                Item::Runs(runs) if slots.contains_key(&runs.start) => Some(runs.clone()),
                _ => None,
            });
            let width = |runs: Range<usize>| (runs.start, shaped.part(runs).width().to_mpt());
            runs.map(width).collect::<Vec<_>>()
        };
        let before = widths(&self.shaped, &self.slots);
        self.shaped.justify(Length::from_mpt(rest), rule);
        // A number has the spaces of the text that it replaces.
        let after = widths(&self.shaped, &self.slots);
        for ((run, before), (_, after)) in before.into_iter().zip(after) {
            if let Some(Some(number)) = self.slots.get_mut(&run) {
                number.justify(Length::from_mpt(after - before), rule);
            }
        }
    }

    /// Reports a number that makes the line longer than its area. `judged` is the length
    /// with the reserved text. A line that is too long with that has an event already.
    fn report_numbers(
        &self,
        services: Services<'_>,
        width: Mpt,
        judged: Elastic,
        numbers: Numbers<'_>,
    ) -> Result<()> {
        let Some(number) = &self.long else {
            return Ok(());
        };
        let reserved = if self.paragraph.spaces() == Spaces::Rigid {
            judged.opt
        } else {
            judged.min
        };
        let over = reserved - self.saved - width;
        if over <= TOLERANCE || reserved - width > TOLERANCE {
            return Ok(());
        }
        let message = format!(
            "with the page number \"{number}\" a line is {} wider than its area",
            Length::from_mpt(over)
        );
        let event = Event::new(CONTENT_OVERFLOW, Severity::Warning, message);
        let mut event = event.with_param("line", &**number);
        let block = self.paragraph.frame.node;
        if let Some(node) = numbers.references.and_then(|all| all.tree().get(block)) {
            event = event.at(node.location);
        }
        Ok(services.ctx.report(event)?)
    }

    /// Where the ids and markers are of the objects that begin and end here. `x` is where
    /// the content begins on the page.
    fn places(&self, mut x: Mpt, [top, height]: [i32; 2]) -> Vec<(Anchor, [i32; 4])> {
        if self.bound.is_empty() {
            return Vec::new();
        }
        let start = x;
        // Where they begin, and where the last part of them ends
        let (mut pieces, mut edges) = (NumberMap::default(), NumberMap::default());
        for item in &self.items {
            match item {
                &Item::Edge(edge) => {
                    let edge = &self.edges[edge];
                    let mark = edge.mark(x);
                    x += edge.width();
                    edges.entry(mark.frame).or_insert([mark.x, x])[1] = x;
                }
                &Item::Empty(number) => {
                    pieces.entry(number).or_insert([x; 2])[1] = x;
                }
                Item::Runs(runs) => {
                    let Some(piece) = self.piece(runs.start) else {
                        continue;
                    };
                    let number = self.shaped.runs[runs.start].span as usize;
                    let begins = x;
                    x += self.part(runs).width().to_mpt() + self.object(piece);
                    pieces.entry(number).or_insert([begins, x])[1] = x;
                }
            }
        }
        let bound = self.bound.iter().map(|(anchor, frame, piece)| {
            let left = edges.get(frame).or_else(|| pieces.get(piece));
            let left = left.map_or(start, |ends| ends[0]);
            // An object that does not end in the line goes on to the end of it.
            let end =
                |(anchor, of, _): &&(Anchor, FrameId, usize)| of == frame && !anchor.is_start();
            let right = self.bound.iter().find(end).map_or(x, |(_, _, last)| {
                let ends = [edges.get(frame), pieces.get(last)];
                ends.into_iter()
                    .flatten()
                    .map(|ends| ends[1])
                    .max()
                    .unwrap_or(x)
            });
            let width = points(right.max(left)) - points(left);
            (*anchor, [points(left), top, width, height])
        });
        bound.collect()
    }

    /// Where the containers are. `x` is where the content begins on the page.
    fn containers(
        &self,
        mut x: Mpt,
        baseline: i32,
        reach: Reach,
    ) -> Vec<(Arc<Viewport>, [Mpt; 4])> {
        let mut found = Vec::new();
        let pieces = self.paragraph.text.pieces.get(self.pieces.clone());
        let mut pieces = pieces.unwrap_or_default().iter();
        if !pieces.any(|piece| piece.kind == InlineKind::Container) {
            return found;
        }
        for item in &self.items {
            match item {
                &Item::Edge(edge) => x += self.edges[edge].width(),
                Item::Empty(_) => {}
                Item::Runs(runs) => {
                    let Some(piece) = self.piece(runs.start) else {
                        continue;
                    };
                    if let Some(Object::Container(container)) = piece.object.as_deref() {
                        let top = Mpt::from(baseline)
                            - reach.edge(piece.edge)
                            - piece.shift
                            - container.reach[0];
                        let [width, height] = container.viewport.size;
                        let rect = [x, top + container.edge, width, height];
                        found.push((Arc::clone(&container.viewport), rect));
                    }
                    x += self.part(runs).width().to_mpt() + self.object(piece);
                }
            }
        }
        found
    }

    /// The glyphs of some runs, with a number in the place of the text reserved for it
    fn part(&self, runs: &Range<usize>) -> ShapedLine {
        match self.slots.get(&runs.start) {
            Some(Some(number)) => number.clone(),
            _ => self.shaped.part(runs.clone()),
        }
    }

    /// Which part of the paragraph some runs show
    fn origin(&self, runs: &Range<usize>) -> Origin {
        let ranges = self.shaped.runs.get(runs.clone()).unwrap_or_default();
        let ranges = ranges.iter().map(|run| run.range.clone());
        let range = ranges.reduce(|a, b| a.start.min(b.start)..a.end.max(b.end));
        Origin {
            paragraph: Arc::clone(&self.paragraph.text.origins),
            range: range.unwrap_or_default(),
        }
    }

    /// Adds the areas of the content. `x` is where it begins on the page.
    pub fn paint(
        &self,
        nodes: &mut Vec<PageNode>,
        services: Services<'_>,
        mut x: Mpt,
        spot: &Spot<'_>,
    ) -> Result<()> {
        let mut boxes = BoxStack::new(&self.paragraph.text, (spot.baseline, spot.reach), x);
        for item in &self.items {
            match item {
                &Item::Edge(edge) => {
                    let edge = &self.edges[edge];
                    boxes.marks.push(edge.mark(x));
                    x += edge.width();
                }
                &Item::Empty(number) => {
                    if let Some(piece) = self.paragraph.text.pieces.get(number) {
                        boxes.enter(nodes, &piece.frame, x);
                    }
                    boxes.end = x;
                }
                Item::Runs(runs) => {
                    let Some(piece) = self.piece(runs.start) else {
                        continue;
                    };
                    boxes.enter(nodes, &piece.frame, x);
                    x = self.paint_runs(nodes, services, runs, piece, x, spot)?;
                    boxes.end = x;
                }
            }
        }
        boxes.finish(nodes);
        Ok(())
    }

    /// Adds the content of some runs, and returns where it ends.
    fn paint_runs(
        &self,
        nodes: &mut Vec<PageNode>,
        services: Services<'_>,
        runs: &Range<usize>,
        piece: &Piece,
        x: Mpt,
        spot: &Spot<'_>,
    ) -> Result<Mpt> {
        let spot = Spot {
            baseline: spot
                .baseline
                .saturating_sub(points(spot.reach.edge(piece.edge) + piece.shift)),
            ..*spot
        };
        let node = piece.frame.node;
        let part = self.part(runs);
        let width = part.width().to_mpt() + self.object(piece);
        match piece.kind {
            // U+FFFC is text, too, if it was typed; it has no appearance then.
            InlineKind::Text => {
                let style = Arc::clone(&piece.frame.style);
                let (line, baseline) = (Arc::new(part), spot.baseline);
                let run = TextRun {
                    line,
                    baseline,
                    style,
                    origin: self.origin(runs),
                };
                add_glyphs(nodes, node, run, points(x));
            }
            InlineKind::Slot(_) => {
                // The text of a number that is not known is only reserved room.
                if self.slots.get(&runs.start).is_some_and(Option::is_some) {
                    let style = Arc::clone(&piece.frame.style);
                    let run = TextRun {
                        line: Arc::new(part),
                        baseline: spot.baseline,
                        style,
                        origin: self.origin(runs),
                    };
                    add_glyphs(nodes, node, run, points(x));
                }
            }
            InlineKind::Leader(_) => {
                let level = self.shaped.runs.get(runs.start).map_or(0, |run| run.level);
                let room = Room {
                    x,
                    width,
                    backwards: level % 2 == 1,
                };
                leader::paint(nodes, services, piece, room, &spot)?;
            }
            InlineKind::Image(_) => {
                if let Some(Object::Graphic(graphic)) = piece.object.as_deref() {
                    graphic.paint(nodes, node, x, spot.baseline.into(), points);
                }
            }
            // Containers are added after the line.
            InlineKind::Container | InlineKind::Blank | InlineKind::Nothing => {}
        }
        Ok(x + width)
    }
}

/// Adds glyphs in one style.
pub(super) fn add_glyphs(nodes: &mut Vec<PageNode>, node: NodeId, run: TextRun, x: i32) {
    let metrics = run.line.metrics();
    let (ascent, descent) = (metrics.ascent.millipoints(), metrics.descent.millipoints());
    let rect = [
        x,
        run.baseline.saturating_sub(ascent),
        run.line.width().millipoints(),
        ascent.saturating_add(descent),
    ];
    open(
        nodes,
        PageNode::new(Some(node), rect, PageNodeKind::Text(run)),
    );
}
