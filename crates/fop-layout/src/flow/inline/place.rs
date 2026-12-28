//! Where the content of a finished line is on the page

use super::boxes::{BoxStack, EdgeMark};
use super::breaker::TOLERANCE;
use super::items::{InlineKind, Line, Object, Paragraph, Piece};
use super::leader::{self, Room};
use super::slot::Numbers;
use crate::area::page::{close, open, PageNode, PageNodeKind, TextRun};
use crate::flow::axes::{Axes, LogicalPoint, LogicalRect, LogicalSize, PhysicalRect};
use crate::flow::element::Elastic;
use crate::flow::frame::{between, Between, Case, FrameId};
use crate::flow::style::base_direction;
use crate::flow::Mpt;
use crate::Services;
use fop_core::style::{TextAlign, TextAlignLast};
use fop_core::{ComputedStyle, NodeId, Result};
use fop_fonts::{BaseDirection, ShapedLine};
use fop_types::Length;
use std::collections::{HashMap, HashSet};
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
}

impl Reference {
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
pub(super) fn points(length: Mpt) -> i32 {
    Length::from_mpt(length).millipoints()
}

/// Makes the areas of a line: that of the line itself and all in it. Ends of nodes
/// count from the first of them.
///
/// `at` is where the content of the block and the line begin. `height` is what the
/// page has given to the line, usually the best height.
///
/// `numbers` are the page numbers that are known. Citations get their room, but no area
/// yet.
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
) -> Result<Vec<PageNode>> {
    let (from, to) = (line.items.start as usize, line.items.end as usize);
    let mut spot = Spot {
        baseline: 0,
        reference,
        numbers,
    };
    let mut content = LineContent::new(services, paragraph, from..to, &spot)?;
    let style = &paragraph.frame.style;
    let align = alignment(style, line.last, reference.bound_at_end);
    let judged = paragraph.items.extent(from, to);
    content.fit(line.width, judged, align == TextAlign::Justify);
    let width = content.width();
    let rest = (line.width - width).max(0);
    let offset = match align {
        TextAlign::Center => rest / 2,
        TextAlign::End => rest,
        _ => 0,
    };

    let start = at.i + line.start;
    let rect = |i, len| {
        reference.rect(LogicalRect {
            at: LogicalPoint { i, b: at.b },
            size: LogicalSize { i: len, b: height },
        })
    };
    // Indents can leave less than nothing.
    let area = rect(start, line.width.max(0));
    // Half of what a line loses is above its text.
    let baseline = line.baseline + (height - line.height.opt) / 2;
    let baseline = area[1].saturating_add(points(baseline));
    let mut nodes = Vec::new();
    let block = Some(paragraph.frame.node);
    let line = PageNode::new(block, area, PageNodeKind::Line { baseline });
    let line = open(&mut nodes, line);

    let x = Mpt::from(rect(start + offset, width)[0]);
    spot.baseline = baseline;
    content.paint(&mut nodes, services, x, &spot)?;
    close(&mut nodes, line);
    Ok(nodes)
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
    /// The edges and spaces of inlines between two pieces. `at` is the number of the
    /// piece after it. `backwards` tells that they follow each other from right to left.
    Joint {
        at: usize,
        case: Case,
        backwards: bool,
    },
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
    /// The numbers that take the place of reserved text, by the first of the runs of
    /// that. The room of the reserved text has to be taken away.
    slots: HashMap<usize, Option<ShapedLine>>,
    /// How much shorter the numbers are than what was reserved
    saved: Mpt,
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
            slots: HashMap::new(),
            saved: 0,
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
                let number = spot.numbers.shape(services, slot, &piece.frame.style)?;
                if let Some(number) = &number {
                    let reserved = content.shaped.part(runs.clone()).width().to_mpt();
                    content.saved += reserved - number.width().to_mpt();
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
    ///
    /// The joints belong to places between two pieces in the order of the text. On the
    /// page such a place is on the start side of the piece after it, which is the right
    /// one for text from right to left.
    fn arrange(&mut self) {
        let runs = &self.shaped.runs;
        let mut order: Vec<usize> = (0..runs.len()).collect();
        order.sort_by_key(|&run| runs[run].range.start);
        let mut order = order.into_iter().peekable();
        let pieces = &self.paragraph.text.pieces;
        let backwards = |run: usize| runs[run].level % 2 == 1;

        // What is to the left and to the right of each run
        let mut sides: [Vec<Vec<Item>>; 2] = [(); 2].map(|()| {
            let mut side = Vec::new();
            side.resize_with(runs.len(), Vec::new);
            side
        });
        let mut waiting = vec![Item::Joint {
            at: self.pieces.start,
            case: Case::After,
            backwards: false,
        }];
        let mut last = None;
        let mut add = |run: usize, start: bool, mut items: Vec<Item>| {
            let backwards = backwards(run);
            if backwards {
                turn(&mut items);
            }
            sides[usize::from(start == backwards)][run] = items;
        };
        for number in self.pieces.clone() {
            super::collect::work(1);
            if number > self.pieces.start
                && !Arc::ptr_eq(&pieces[number - 1].frame, &pieces[number].frame)
            {
                waiting.push(Item::Joint {
                    at: number,
                    case: Case::None,
                    backwards: false,
                });
            }
            let mut has_run = false;
            while let Some(run) = order.next_if(|&run| runs[run].span as usize <= number) {
                add(run, true, std::mem::take(&mut waiting));
                has_run = true;
                last = Some(run);
            }
            if !has_run {
                waiting.push(Item::Empty(number));
            }
        }
        waiting.push(Item::Joint {
            at: self.pieces.end,
            case: Case::Before,
            backwards: false,
        });
        match last {
            Some(run) => add(run, false, waiting),
            None => {
                if base_direction(&self.paragraph.frame.style) == BaseDirection::RightToLeft {
                    turn(&mut waiting);
                }
                self.items = waiting;
            }
        }

        let [left, right] = sides;
        for (run, (left, right)) in left.into_iter().zip(right).enumerate() {
            self.items.extend(left);
            // Runs in one style that touch are one text, as are those of a number.
            let before = match self.items.last() {
                Some(Item::Runs(before)) if self.joins(before.start, run) => Some(before.start),
                _ => None,
            };
            if before.is_some() {
                self.items.pop();
            }
            self.items.push(Item::Runs(before.unwrap_or(run)..run + 1));
            self.items.extend(right);
        }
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

    /// The length of a joint
    fn joint(&self, at: usize, case: Case) -> Mpt {
        let set = |space: Elastic| space.at(self.ratio);
        self.between(at, case).place(case, true, set, |_| {})
    }

    /// The length of a joint that begins at `x`, and the places of its edges
    fn edges(
        &self,
        (at, case, backwards): (usize, Case, bool),
        x: Mpt,
        marks: &mut Vec<EdgeMark>,
    ) -> Mpt {
        let around = self.between(at, case);
        let mut found = Vec::new();
        let set = |space: Elastic| space.at(self.ratio);
        let len = around.place(case, true, set, |mark| found.push(mark));
        if found.is_empty() || self.paragraph.text.boxes.is_empty() {
            return len;
        }
        let broken: HashSet<FrameId> = match case {
            Case::None => HashSet::new(),
            _ => around.broken_frames().map(|frame| frame.id).collect(),
        };
        marks.extend(found.into_iter().map(|mark| {
            let edge = &mark.frame.edge[mark.side];
            EdgeMark {
                frame: mark.frame.id,
                x: if backwards {
                    x + len - mark.at
                } else {
                    x + mark.at
                },
                border: edge.border != 0
                    && (edge.retain_border || !broken.contains(&mark.frame.id)),
            }
        }));
        len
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
            &Item::Joint { at, case, .. } => self.joint(at, case),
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
            self.ratio = ratio(extra, judged.max - judged.opt);
        } else if extra < 0 && self.paragraph.is_justified() {
            self.ratio = -ratio(extra, judged.min - judged.opt).min(1.0);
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
        let widths = |shaped: &ShapedLine, slots: &HashMap<usize, Option<ShapedLine>>| {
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

    /// Adds the areas of the content. `x` is where it begins on the page.
    pub fn paint(
        &self,
        nodes: &mut Vec<PageNode>,
        services: Services<'_>,
        mut x: Mpt,
        spot: &Spot<'_>,
    ) -> Result<()> {
        let mut boxes = BoxStack::new(&self.paragraph.text, spot.baseline, x);
        for item in &self.items {
            match item {
                &Item::Joint {
                    at,
                    case,
                    backwards,
                } => {
                    x += self.edges((at, case, backwards), x, &mut boxes.marks);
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
            baseline: spot.baseline.saturating_sub(points(piece.shift)),
            ..*spot
        };
        let node = piece.frame.node;
        let part = match self.slots.get(&runs.start) {
            Some(Some(number)) => number.clone(),
            _ => self.shaped.part(runs.clone()),
        };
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
            InlineKind::Blank | InlineKind::Nothing => {}
        }
        Ok(x + width)
    }
}

/// Turns what was laid out from left to right around.
fn turn(items: &mut [Item]) {
    items.reverse();
    for item in items {
        if let Item::Joint { backwards, .. } = item {
            *backwards = true;
        }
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
