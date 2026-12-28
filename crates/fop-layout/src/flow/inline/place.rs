//! Where the content of a finished line is on the page

use super::breaker::TOLERANCE;
use super::items::{InlineKind, Line, Paragraph};
use crate::area::page::{close, open, PageNode, PageNodeKind, TextRun};
use crate::flow::axes::{Axes, LogicalPoint, LogicalRect, LogicalSize, PhysicalRect};
use crate::flow::element::Elastic;
use crate::flow::frame::{between, Frame};
use crate::flow::Mpt;
use crate::Services;
use fop_core::style::{TextAlign, TextAlignLast};
use fop_core::{ComputedStyle, Result};
use fop_fonts::{RunKind, ShapedLine, ShapedRun};
use fop_types::Length;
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
fn points(length: Mpt) -> i32 {
    Length::from_mpt(length).millipoints()
}

/// Makes the areas of a line: that of the line itself and all in it. Ends of nodes
/// count from the first of them.
///
/// `at` is where the content of the block and the line begin. `height` is what the
/// page has given to the line, usually the best height.
///
/// Objects other than text get their room, but no area yet; page numbers as well.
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
) -> Result<Vec<PageNode>> {
    let (from, to) = (line.items.start as usize, line.items.end as usize);
    let range = paragraph.line_text(from, to);
    let end = paragraph.line_end(to);
    let text = &paragraph.text;
    let mut shaped = text.shaped.line(services.fonts, range, end)?;
    let rooms = Rooms::new(paragraph, from, to, &shaped);

    let style = &paragraph.frame.style;
    let align = alignment(style, line.last, reference.bound_at_end);
    // What the breaker has judged
    let judged = paragraph.items.extent(from, to);
    let extra = line.width - judged.opt;
    let ratio = if extra > 0 && align == TextAlign::Justify {
        ratio(extra, judged.max - judged.opt)
    } else if extra < 0 && paragraph.is_justified() {
        -ratio(extra, judged.min - judged.opt).min(1.0)
    } else {
        0.0
    };
    let objects = rooms.len(ratio);
    if align == TextAlign::Justify {
        // The text takes what is left, so that no rounding is left over. A line that
        // is too long by less than can be seen gets shorter, too.
        let rest = line.width - objects - shaped.width().to_mpt();
        if rest >= -TOLERANCE {
            shaped.justify(Length::from_mpt(rest), text.rule);
        }
    }
    let width = objects + shaped.width().to_mpt();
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

    let mut x = Mpt::from(rect(start + offset, width)[0]);
    let mut run = 0;
    while run < shaped.runs.len() {
        x += rooms.left[run].at(ratio);
        // Runs in one style that touch are one text.
        let mut last = run;
        while rooms.joins(paragraph, &shaped, last) {
            last += 1;
        }
        let part = shaped.part(run..last + 1);
        let len = part.width().to_mpt();
        if is_text(paragraph, &shaped.runs[run]) {
            add_text(&mut nodes, paragraph, part, points(x), baseline);
        }
        x += len + rooms.right[last].at(ratio);
        run = last + 1;
    }
    close(&mut nodes, line);
    Ok(nodes)
}

/// Whether a run is text. U+FFFC is, too, if it was typed; it has no appearance then.
fn is_text(paragraph: &Paragraph, run: &ShapedRun) -> bool {
    let piece = || paragraph.text.pieces.get(run.span as usize);
    run.kind == RunKind::Text || piece().is_some_and(|piece| piece.kind == InlineKind::Text)
}

/// Adds glyphs of one piece.
fn add_text(
    nodes: &mut Vec<PageNode>,
    paragraph: &Paragraph,
    line: ShapedLine,
    x: i32,
    baseline: i32,
) {
    let span = line.runs.first().map(|run| run.span as usize);
    let Some(piece) = span.and_then(|span| paragraph.text.pieces.get(span)) else {
        return;
    };
    // The text of a page number is only reserved room.
    if matches!(piece.kind, InlineKind::Slot(_)) {
        return;
    }
    let baseline = baseline.saturating_sub(points(piece.shift));
    let metrics = line.metrics();
    let (ascent, descent) = (metrics.ascent.millipoints(), metrics.descent.millipoints());
    let rect = [
        x,
        baseline.saturating_sub(ascent),
        line.width().millipoints(),
        ascent.saturating_add(descent),
    ];
    let run = TextRun {
        line: Arc::new(line),
        baseline,
        style: Arc::clone(&piece.frame.style),
    };
    let node = Some(piece.frame.node);
    open(nodes, PageNode::new(node, rect, PageNodeKind::Text(run)));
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

/// The room in a line that the glyphs do not have: borders, paddings and spaces of
/// inlines, and objects
struct Rooms {
    /// To the left and to the right of every run; an object has its width on the left
    left: Vec<Elastic>,
    right: Vec<Elastic>,
    /// What a line without any run has, such as one with an empty box
    alone: Elastic,
}

impl Rooms {
    /// All of it, at a ratio of [`Elastic::at`]
    fn len(&self, ratio: f64) -> Mpt {
        let sides = self.left.iter().chain(&self.right);
        self.alone.at(ratio) + sides.map(|room| room.at(ratio)).sum::<Mpt>()
    }

    /// The rooms belong to places between two pieces in the order of the text. On the
    /// page such a place is on the start side of the piece after it, which is the
    /// right one for text from right to left.
    fn new(paragraph: &Paragraph, from: usize, to: usize, shaped: &ShapedLine) -> Self {
        let runs = &shaped.runs;
        let mut rooms = Self {
            left: vec![Elastic::ZERO; runs.len()],
            right: vec![Elastic::ZERO; runs.len()],
            alone: Elastic::ZERO,
        };
        let mut order: Vec<usize> = (0..runs.len()).collect();
        order.sort_by_key(|&run| runs[run].range.start);
        let mut order = order.into_iter().peekable();

        let pieces = paragraph.pieces_of(from, to);
        let frame = |number: usize| paragraph.text.pieces.get(number).map(|p| &p.frame);
        let around = |joint: usize| {
            let before = joint.checked_sub(1).map(|b| paragraph.pieces_of(b, joint));
            let after = paragraph.pieces_of(joint, joint + 1);
            let before = before.and_then(|pieces| pieces.last()).and_then(frame);
            (before, after.into_iter().next().and_then(frame))
        };
        let joint = |(before, after): (Option<&Arc<Frame>>, Option<&Arc<Frame>>)| {
            between(before.map(|f| &**f), &[], after.map(|f| &**f)).joint(false)
        };

        let mut waiting = joint(around(from)).after;
        let mut last = None;
        for number in pieces.clone() {
            super::collect::work(1);
            if number > pieces.start {
                let (before, after) = (frame(number - 1), frame(number));
                let same = before.zip(after).is_some_and(|(b, a)| Arc::ptr_eq(b, a));
                if !same {
                    waiting += joint((before, after)).none;
                }
            }
            while let Some(run) = order.next_if(|&run| runs[run].span as usize <= number) {
                rooms.add(shaped, run, true, std::mem::take(&mut waiting));
                if runs[run].kind == RunKind::Object {
                    let len = paragraph.text.pieces.get(number).map(|piece| piece.len);
                    let len = len.unwrap_or_default();
                    rooms.left[run] += len;
                }
                last = Some(run);
            }
        }
        waiting += joint(around(to)).before;
        match last {
            Some(run) => rooms.add(shaped, run, false, waiting),
            None => rooms.alone = waiting,
        }
        rooms
    }

    /// Adds room at the start or the end of a run in the order of the text.
    fn add(&mut self, shaped: &ShapedLine, run: usize, start: bool, room: Elastic) {
        let backwards = shaped.runs[run].level % 2 == 1;
        let side = if start == backwards {
            &mut self.right
        } else {
            &mut self.left
        };
        side[run] += room;
    }

    /// Whether the run after this one belongs to the same text without any room
    /// between them
    fn joins(&self, paragraph: &Paragraph, shaped: &ShapedLine, run: usize) -> bool {
        let runs = &shaped.runs;
        runs.get(run + 1).is_some_and(|next| {
            let text = is_text(paragraph, &runs[run]) && is_text(paragraph, next);
            text && next.span == runs[run].span
                && self.right[run] == Elastic::ZERO
                && self.left[run + 1] == Elastic::ZERO
        })
    }
}
