//! Blocks of a source at any width, and their frames at one width

use super::super::table::paint::borderless;
use super::super::table::Table;
use super::super::viewport::{clips, content, is_from_right, Within};
use super::super::{Anchor, Measure};
use super::CellSpace;
use crate::flow::axes::Axes;
use crate::flow::frame::{Edge, Frame, FrameId, FrameKind, Repeat};
use crate::flow::style::{inline_edges, space_spec};
use crate::flow::tree::anchors;
use crate::flow::Mpt;
use fop_core::style::{Conditionality, Keep, LengthConditional, WritingMode};
use fop_core::{ComputedStyle, FoTree, NodeId};
use fop_types::Length;
use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// A block, or another object with the frame of one, at any width
#[derive(Debug)]
pub(super) struct Block {
    pub(super) id: FrameId,
    pub(super) node: NodeId,
    pub(super) kind: FrameKind,
    pub(super) style: Arc<ComputedStyle>,
    /// The innermost inline object around it, if there is one inside of the block
    /// around it
    pub(super) inline: Option<Arc<Frame>>,
    pub(super) around: Option<Arc<Block>>,
    /// The innermost container around it
    pub(super) container: Option<Arc<Block>>,
    /// Whether it is a container whose lines run against those around it
    pub(super) is_flipped: bool,
    /// Whether it only stands for the place of a container with an absolute position
    pub(super) is_place: bool,
    /// The table that this is or is a part of
    pub(super) table: Option<Arc<Table>>,
    /// Whether it is in a section with `span="all"`, or that section
    pub(super) spans: bool,
    pub(super) inside: Inside,
}

/// What has been in a block so far, on whatever page. It is asked for when the block ends.
#[derive(Debug, Default)]
pub(super) struct Inside {
    pub(super) has_box: AtomicBool,
    /// Whether an empty block has been in it
    pub(super) has_empty: AtomicBool,
}

/// The frame of a block at one width
#[derive(Clone, Debug)]
pub(super) struct Made {
    pub(super) frame: Arc<Frame>,
    /// The width of its content
    pub(super) width: Mpt,
    /// Where its content is in the reference-area around it
    pub(super) content: Range<Mpt>,
    /// The widths of the reference-area that its content counts from
    pub(super) measure: Measure,
    /// That area; `None` is the outermost one
    pub(super) within: Option<Within>,
    /// The directions there
    pub(super) mode: WritingMode,
    /// The whole width of that area; `measure` is only what floats leave of it if they push
    /// the block as a whole.
    pub(super) full: Mpt,
    /// How far they push it at its start edge
    pub(super) shift: Mpt,
    /// Whether they push it or a block around it
    pub(super) is_pushed: bool,
}

/// A block that has begun
#[derive(Debug)]
pub(super) struct Open {
    pub(super) block: Arc<Block>,
    pub(super) made: Made,
    /// Whether nothing is in it, so that its text begins with `text-indent` (7.16.11)
    pub(super) at_start: bool,
    /// The number of empty blocks before it since the last box
    pub(super) empty_before: usize,
}

/// Frees the blocks around it one after the other, as [`Frame`] does.
impl Drop for Block {
    fn drop(&mut self) {
        // The next block outwards is not free before nothing else refers to it.
        self.container = None;
        let mut next = self.around.take();
        while let Some(mut block) = next.and_then(Arc::into_inner) {
            next = block.around.take();
        }
    }
}

impl Block {
    /// Whether it is a container in this source, not the outermost block
    pub(super) fn is_container(&self) -> bool {
        matches!(self.kind, FrameKind::Reference(_)) && self.around.is_some()
    }

    pub(super) fn has_box(&self) -> bool {
        self.inside.has_box.load(Ordering::Relaxed)
    }

    pub(super) fn note_box(&self) {
        self.inside.has_box.store(true, Ordering::Relaxed);
    }

    pub(super) fn has_empty(&self) -> bool {
        self.inside.has_empty.load(Ordering::Relaxed)
    }

    pub(super) fn note_empty(&self) {
        self.inside.has_empty.store(true, Ordering::Relaxed);
    }

    /// Whether it is this block or inside of it
    pub(super) fn is_in(&self, block: &Block) -> bool {
        let mut around = std::iter::successors(Some(self), |b| b.around.as_deref());
        around.any(|around| around.id == block.id)
    }

    /// The innermost container around its content
    pub(super) fn container_in(self: &Arc<Self>) -> Option<&Arc<Self>> {
        if self.is_container() {
            Some(self)
        } else {
            self.container.as_ref()
        }
    }

    /// Where its content begins and ends. Indents are measured from the reference-area
    /// to the content (4.4.1). `measure` is that of the area around it, and `around` the
    /// width of the block around it.
    pub(super) fn content(&self, measure: Measure, around: Mpt) -> Range<Mpt> {
        if self.kind == FrameKind::Flow {
            return 0..measure.column;
        }
        if self.is_container() {
            return content(&self.style, measure, around, self.is_flipped);
        }
        let column = Length::from_mpt(measure.column);
        let stacking = &self.style.stacking;
        let start = stacking.start_indent.resolve(column).to_mpt();
        start..measure.column - stacking.end_indent.resolve(column).to_mpt()
    }

    /// The width of its content. `measure` is that of the source.
    pub(super) fn width(&self, measure: Measure) -> Mpt {
        self.width_in(self.around(measure))
    }

    /// The widths of the reference-area that its content counts from
    pub(super) fn measure(&self, measure: Measure) -> Measure {
        let around = self.around(measure);
        if !self.is_container() {
            return around;
        }
        let column = self.width_in(around);
        Measure {
            column,
            span: column,
        }
    }

    /// The widths of the reference-area around it. `measure` is that of the source.
    pub(super) fn around(&self, measure: Measure) -> Measure {
        let mut containers = Vec::new();
        let mut next = self.container.as_ref();
        while let Some(container) = next {
            containers.push(container);
            next = container.container.as_ref();
        }
        let inside = |measure: Measure, container: &Arc<Block>| {
            let column = container.width_in(measure);
            Measure {
                column,
                span: column,
            }
        };
        let own = self.own(measure);
        containers.into_iter().rev().fold(own, inside)
    }

    /// The widths of the reference-area of its section
    fn own(&self, measure: Measure) -> Measure {
        if self.spans {
            Measure {
                column: measure.span,
                ..measure
            }
        } else {
            measure
        }
    }

    /// The width of its content if the reference-area around it has these widths
    pub(super) fn width_in(&self, measure: Measure) -> Mpt {
        let around = || match self.around.as_ref() {
            Some(around) if around.is_container() => measure.column,
            Some(around) => around.width_in(measure),
            None => 0,
        };
        let content = match &self.table {
            Some(table) => self.content_of_table(table, measure, around()),
            None if self.is_container() => self.content(measure, around()),
            None => self.content(measure, 0),
        };
        content.end - content.start
    }

    /// Where the content of a table or a part of it begins and ends. `around` is the width
    /// of what it is in.
    pub(super) fn content_of_table(
        &self,
        table: &Table,
        measure: Measure,
        around: Mpt,
    ) -> Range<Mpt> {
        let is_table = self.kind == FrameKind::Table;
        let width = if is_table {
            table.width(measure, around)
        } else {
            around
        };
        table.range(measure, width)
    }

    /// Makes its frame. `around` is that of the block around it. If there is none, `place`
    /// is that of the cell or part of a list that it is. `repeat` are the header and the
    /// footer of a table. `pushed` is how far floats push its edges, beyond those of the
    /// block around it, or back if that is negative.
    pub(super) fn make(
        &self,
        tree: &FoTree,
        around: Option<&Made>,
        measure: Measure,
        place: Option<&CellSpace>,
        repeat: [Option<Arc<Repeat>>; 2],
        pushed: [Mpt; 2],
    ) -> Made {
        let measure = around.map_or(self.own(measure), |around| around.measure);
        let measure = Measure {
            column: measure.column - pushed[0] - pushed[1],
            span: measure.span - pushed[0] - pushed[1],
        };
        let shift = match around {
            Some(around) => around.shift + pushed[0],
            None => place.map_or(0, |place| place.shift),
        };
        let content = match &self.table {
            Some(table) => {
                let around = around.map(|around| around.width - pushed[0] - pushed[1]);
                let around = around.or(place.map(|place| place.containing));
                self.content_of_table(table, measure, around.unwrap_or(measure.column))
            }
            None => self.content(measure, around.map_or(0, |around| around.width)),
        };
        let content = content.start + shift..content.end + shift;
        let width = content.end - content.start;
        let mut style = Arc::clone(&self.style);
        let is_section = self.kind == FrameKind::RowGroup;
        let table = self.table.as_ref();
        if let Some(table) = table {
            if is_section {
                style = borderless(&style, table.has_whole_sections());
            } else if table.collapsed_edge().is_some() {
                // Its borders are lines on the grid.
                style = borderless(&style, true);
            }
        }
        let Some(around) = around else {
            let mut frame = Frame::new(self.id, self.node, style, self.kind, None);
            frame.spans = self.spans;
            frame.inline = content.clone();
            if let Some(edge) = place.and_then(|place| place.edge) {
                frame.inline = -edge.inline[0]..measure.column + edge.inline[1];
                frame.edge = edge.block;
            }
            frame.anchors = anchors(tree, self.node);
            let keep = place.filter(|_| table.is_none());
            let keep = keep.map(|_| self.style.stacking.keep_together);
            let frame = frame.seal(keep.unwrap_or_default());
            let width = match self.kind {
                // It makes no area (6.8.4), so that percentages in it refer to the list item by
                // the letter of 7.15.7. But stylesheets write `width="100%"` for what is
                // between its indents, as `width_in` has it.
                FrameKind::ListPart => width.max(0),
                _ => place.map_or(width, |place| place.containing),
            };
            let mode = match self.kind {
                FrameKind::Reference(axes) if axes != Axes::default() => axes.mode,
                _ => self.style.language.writing_mode,
            };
            return Made {
                frame,
                width,
                content,
                measure,
                full: measure.column,
                shift,
                is_pushed: false,
                within: None,
                mode: if mode.is_horizontal() {
                    mode
                } else {
                    WritingMode::default()
                },
            };
        };
        let inline = self.inline.as_ref();
        let parent = inline.map(|inline| rehang(inline, &around.frame));
        let parent = parent.as_ref().unwrap_or(&around.frame);
        let mut frame = Frame::new(self.id, self.node, style, self.kind, Some(parent));
        frame.within = around.within;
        let made = |frame, content| Made {
            frame,
            width,
            content,
            measure,
            shift,
            is_pushed: around.is_pushed || pushed != [0; 2],
            ..around.clone()
        };
        if is_section && table.is_some() {
            // The parts of a table have no spaces and keeps, nor borders of their own.
            frame.inline = content.clone();
            frame.anchors = anchors(tree, self.node);
            return made(frame.seal(Keep::default()), content);
        }
        let style = &self.style;
        let containing = Length::from_mpt(around.width);
        let mut edges = inline_edges(style, containing).map(Edge::len);
        if self.is_flipped {
            edges.reverse();
        }
        frame.inline = content.start - edges[0]..content.end + edges[1];
        let margin = &style.margin;
        frame.space =
            [margin.space_before, margin.space_after].map(|space| space_spec(&space, containing));
        frame.edge = block_edges(style, containing);
        if let Some([inline, block]) = table.map(|table| table.outer_separation()) {
            frame.inline = frame.inline.start - inline..frame.inline.end + inline;
            frame.edge.iter_mut().for_each(|edge| edge.padding += block);
        }
        if let Some(edge) = table.and_then(|table| table.collapsed_edge()) {
            // The outer halves of the lines at the sides stick out.
            frame.inline = content.clone();
            frame.edge = edge;
        }
        frame.repeat = repeat;
        frame.keep_next = style.breaks.keep_with_next;
        frame.keep_previous = style.breaks.keep_with_previous;
        frame.break_before = style.breaks.before.into();
        frame.break_after = style.breaks.after.into();
        frame.anchors = if self.is_place {
            vec![Anchor::Placed(self.node)]
        } else {
            anchors(tree, self.node)
        };
        let is_container = self.is_container();
        if is_container {
            frame.inner = edges;
            frame.is_clipped = clips(style);
            // Without a margin, border and padding are outside of the area as those of a block
            // are (5.3.2).
            frame.over = match content.end - around.measure.column {
                ..=1 => 0,
                _ => frame.inline.end - around.measure.column,
            };
        }
        let mut made = made(frame.seal(style.stacking.keep_together), content);
        if let (true, FrameKind::Reference(axes)) = (is_container, self.kind) {
            made.enter(axes.mode);
        }
        made
    }
}

impl Made {
    /// Its content is a reference-area for what is in it.
    pub(super) fn enter(&mut self, mode: WritingMode) {
        let range = &self.content;
        let start = match self.within {
            None => range.start,
            // Places count from the start edge of the outermost area.
            Some(around) if around.is_flipped => around.start + around.width - range.end,
            Some(around) => around.start + range.start,
        };
        let was_flipped = self.within.is_some_and(|around| around.is_flipped);
        self.within = Some(Within {
            start,
            width: self.width,
            mode,
            is_flipped: was_flipped != (is_from_right(mode) != is_from_right(self.mode)),
        });
        self.mode = mode;
        self.measure = Measure {
            column: self.width,
            span: self.width,
        };
        self.full = self.width;
        self.shift = 0;
        self.content = 0..self.width;
    }
}

/// Inline objects around a block, in the frame that the block around them has now
pub(super) fn rehang(inline: &Arc<Frame>, block: &Arc<Frame>) -> Arc<Frame> {
    let mut inner = vec![inline];
    let mut around = inline.parent.as_ref();
    while let Some(frame) = around.filter(|frame| frame.kind == FrameKind::Inline) {
        inner.push(frame);
        around = frame.parent.as_ref();
    }
    if around.is_some_and(|frame| Arc::ptr_eq(frame, block)) {
        return Arc::clone(inline);
    }
    inner
        .into_iter()
        .rev()
        .fold(Arc::clone(block), |parent, frame| {
            let mut frame = Frame::clone(frame);
            frame.spans = block.spans;
            frame.parent = Some(parent);
            Arc::new(frame)
        })
}

impl Open {
    pub(super) fn new(block: Arc<Block>, made: Made) -> Self {
        Self {
            block,
            made,
            at_start: true,
            empty_before: 0,
        }
    }

    pub(super) fn has_edge(&self) -> bool {
        self.made.frame.edge.iter().any(|edge| !edge.is_empty())
    }
}

/// The room for a table in the block `around`: the width of that, the widths of the
/// reference-area, and how far it is pushed there.
///
/// A table is never beside floats. If it is too wide for a block that they push, it stands
/// where it would without them.
pub(super) fn table_room(block: &Block, around: Option<&Made>) -> (Mpt, Measure, [Mpt; 2]) {
    let Some(around) = around else {
        return (0, Measure::default(), [0; 2]);
    };
    let table = block.table.as_ref();
    let table = table.filter(|_| block.kind == FrameKind::Table);
    let is_narrow = around.full != around.measure.column;
    let is_too_wide = |table: &Arc<Table>| {
        is_narrow && !table.fits(around.measure, table.width(around.measure, around.width))
    };
    if !table.is_some_and(is_too_wide) {
        return (around.width, around.measure, [0; 2]);
    }
    let less = around.full - around.measure.column;
    let measure = Measure {
        column: around.full,
        span: around.measure.span + less,
    };
    let back = [-around.shift, around.shift - less];
    (around.width + less, measure, back)
}

/// Border and padding at the before and the after edge of a block, with percentages
/// of the width `base`
pub(in crate::flow::block) fn block_edges(style: &ComputedStyle, base: Length) -> [Edge; 2] {
    let (sides, padding) = (&style.border.sides, &style.border.padding);
    let length = |given: LengthConditional| {
        let retain = given.conditionality == Conditionality::Retain;
        (given.length.resolve(base).to_mpt(), retain)
    };
    let edges = [(sides.before, padding.before), (sides.after, padding.after)];
    edges.map(|(side, padding)| {
        let (border, retain_border) = length(side.width);
        let (padding, retain_padding) = length(padding);
        Edge {
            border,
            padding,
            retain_border,
            retain_padding,
        }
    })
}
