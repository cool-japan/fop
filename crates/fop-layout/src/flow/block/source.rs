//! Boxes from formatting objects, on demand
//!
//! What the source does is a sequence of steps. Each of them depends only on
//! itself, the width and what is open, so that those of the last boxes can be done
//! again when the content goes on at another width. The text is neither collected nor
//! shaped a second time then, and nothing is reported twice.

mod beside;
mod row;
mod table;
pub(in crate::flow) mod window;

use super::table::paint::borderless;
use super::table::Table;
use super::viewport::{clips, content, is_from_right, Within};
use super::{list, viewport};
use super::{Anchor, BlockItem, BlockSource, Bound, BoxContent, Measure, Progress, Resume};
use crate::flow::axes::Axes;
use crate::flow::build::work;
use crate::flow::element::{Elastic, List};
use crate::flow::frame::{between, too_few_lines, Edge, Frame, FrameId, FrameKind, Repeat};
use crate::flow::inline::breaker::{Inset, LineFormat};
use crate::flow::inline::collect::{Collected, Collector};
use crate::flow::inline::items::{Paragraph, ParagraphText};
use crate::flow::inline::metrics::BlockLines;
use crate::flow::style::{inline_edges, space_spec};
use crate::flow::tree::{anchors, anchors_of_all, Visit, Walk};
use crate::flow::{keeps_all, LayoutContext, Mpt};
use crate::Services;
use beside::{Floats, SideFloat, Waiting};
use fop_context::{Event, Severity};
use fop_core::style::{Conditionality, Keep, LengthConditional, WritingMode};
use fop_core::{ComputedStyle, FoNode, FoNodeData, FoTree, FopError, NodeId, Result};
use fop_types::{DiagnosticCode, Length};
use row::Row;
pub use row::{CellEdge, CellSpace, RowLayout};
use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use table::{Make, Tables};
pub use window::Surroundings;
use window::{Floating, Window};

/// How many lines after those that are needed are made at least
const SPARE_LINES: u32 = 10;
/// How many lines are made at most to find out whether there are enough for `widows`.
/// Otherwise a large number would have the whole rest of a paragraph made again at every
/// change of width.
const COUNTED_LINES: u32 = 100;

/// The content of an `fo:flow` as boxes: lines of text in blocks of any depth
///
/// The blocks that have begun are on a stack of its own, so that the depth of the
/// document does not matter. Other block-level objects have a function in a file of
/// their own, which gets the source with the walk inside of the object.
#[derive(Debug)]
pub struct FlowSource<'t> {
    pub(in crate::flow) walk: Walk<'t>,
    /// One for the flow and for each block that has begun in the walk
    collectors: Vec<Collector>,
    measure: Measure,
    /// The place of the cell or part of a list that this is the content of
    place: Option<CellSpace>,
    /// The flow itself, and the blocks in it that have begun
    open: Vec<Open>,
    /// The empty blocks since the last box
    empty: Vec<Arc<Frame>>,
    /// The same blocks at any width
    empty_blocks: Vec<Arc<Block>>,
    /// What is bound to them and to paragraphs without text
    anchors: Vec<Bound>,
    /// The empty blocks that have got a box in the present step
    alone: Vec<Alone>,
    /// The steps from which the last boxes come
    done: VecDeque<Done<'t>>,
    /// Steps that come before those of the walk
    again: VecDeque<Step<'t>>,
    /// How high a row is made that goes on after a page break
    limit: Mpt,
    /// Whether the last row is higher than that and not complete
    is_cut_off: bool,
    /// What is open at the place where the source goes on. Its frames are made with the
    /// next box.
    to_restore: Option<Before<'t>>,
    /// The tables that have begun
    tables: Tables<'t>,
    /// The containers with an absolute position since the last box
    floating: Vec<Rc<Floating<'t>>>,
    surroundings: Surroundings,
    /// The side floats at the end of the list, while there are any
    floats: Option<Box<Floats<'t>>>,
    /// Whether a part begins with the next box
    is_fresh: bool,
}

/// A block, or another object with the frame of one, at any width
#[derive(Debug)]
struct Block {
    id: FrameId,
    node: NodeId,
    kind: FrameKind,
    style: Arc<ComputedStyle>,
    /// The innermost inline object around it, if there is one inside of the block
    /// around it
    inline: Option<Arc<Frame>>,
    around: Option<Arc<Block>>,
    /// The innermost container around it
    container: Option<Arc<Block>>,
    /// Whether it is a container whose lines run against those around it
    is_flipped: bool,
    /// Whether it only stands for the place of a container with an absolute position
    is_place: bool,
    /// The table that this is or is a part of
    table: Option<Arc<Table>>,
    inside: Inside,
}

/// What has been in a block so far, on whatever page. It is asked for when the block ends.
#[derive(Debug, Default)]
struct Inside {
    has_box: AtomicBool,
    /// Whether an empty block has been in it
    has_empty: AtomicBool,
}

/// The frame of a block at one width
#[derive(Clone, Debug)]
struct Made {
    frame: Arc<Frame>,
    /// The width of its content
    width: Mpt,
    /// Where its content is in the reference-area around it
    content: Range<Mpt>,
    /// The widths of the reference-area that its content counts from
    measure: Measure,
    /// That area; `None` is the outermost one
    within: Option<Within>,
    /// The directions there
    mode: WritingMode,
    /// The whole width of that area; `measure` is only what floats leave of it if they push
    /// the block as a whole.
    full: Mpt,
    /// How far they push it at its start edge
    shift: Mpt,
    /// Whether they push it or a block around it
    is_pushed: bool,
}

/// A block that has begun
#[derive(Debug)]
struct Open {
    block: Arc<Block>,
    made: Made,
    /// Whether nothing is in it, so that its text begins with `text-indent` (7.16.11)
    at_start: bool,
    /// The number of empty blocks before it since the last box
    empty_before: usize,
}

/// Text of the innermost block
#[derive(Clone, Debug)]
struct Text<'t> {
    collected: Collected,
    /// Whether it begins with `text-indent`
    is_indented: bool,
    /// The byte where the next line begins and the number of lines before it, if some
    /// lines are done
    from: Option<(u32, u32)>,
    /// The side floats in it
    floats: Rc<[Rc<SideFloat<'t>>]>,
    /// How many of them have a place
    done: usize,
    /// If it has no characters, how many of them had a place when this step got a box
    boxed: Option<usize>,
}

/// An empty block or floats that have got a box, so that a break can be before what follows
#[derive(Clone, Copy, Debug)]
struct Alone {
    /// How many of the empty blocks that were there before the step are in it or in a box
    /// before it
    empty: usize,
    /// How many of the floats that were there before the step are still left
    floats: usize,
}

/// Something that the source does
#[derive(Debug)]
enum Step<'t> {
    Begin(Arc<Block>),
    /// Ends the innermost block.
    End,
    Text(Text<'t>),
    /// Cells side by side in the innermost block
    Row(Row<'t>),
    /// An object that is left out leaves its ids.
    LeaveOut(Vec<Anchor>),
    /// The next part of a table, which consists of other steps
    Make(Make),
    /// A container that is one box
    Window(Window<'t>, viewport::Limits),
    /// A container with an absolute position
    Place(Rc<Floating<'t>>),
    /// Lets a container reach to the end of the floats in it.
    Fill,
    /// Closes the list.
    Finish,
}

/// A step that has been done
#[derive(Debug)]
struct Done<'t> {
    step: Step<'t>,
    /// The boxes that come from it
    boxes: Range<usize>,
    /// What was there before, if there are any
    before: Option<Before<'t>>,
    /// What the first of the boxes are for
    alone: Vec<Alone>,
}

/// The state of the source without what depends on the width
#[derive(Debug)]
struct Before<'t> {
    innermost: Option<Arc<Block>>,
    empty: Vec<Arc<Block>>,
    anchors: Vec<Bound>,
    floating: Vec<Rc<Floating<'t>>>,
    /// The side floats without a box
    floats: Vec<Waiting<'t>>,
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
    fn is_container(&self) -> bool {
        matches!(self.kind, FrameKind::Reference(_)) && self.around.is_some()
    }

    fn has_box(&self) -> bool {
        self.inside.has_box.load(Ordering::Relaxed)
    }

    fn note_box(&self) {
        self.inside.has_box.store(true, Ordering::Relaxed);
    }

    fn has_empty(&self) -> bool {
        self.inside.has_empty.load(Ordering::Relaxed)
    }

    fn note_empty(&self) {
        self.inside.has_empty.store(true, Ordering::Relaxed);
    }

    /// Whether it is this block or inside of it
    fn is_in(&self, block: &Block) -> bool {
        let mut around = std::iter::successors(Some(self), |b| b.around.as_deref());
        around.any(|around| around.id == block.id)
    }

    /// The innermost container around its content
    fn container_in(self: &Arc<Self>) -> Option<&Arc<Self>> {
        if self.is_container() {
            Some(self)
        } else {
            self.container.as_ref()
        }
    }

    /// Where its content begins and ends. Indents are measured from the reference-area
    /// to the content (4.4.1). `measure` is that of the area around it, and `around` the
    /// width of the block around it.
    fn content(&self, measure: Measure, around: Mpt) -> Range<Mpt> {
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
    fn width(&self, measure: Measure) -> Mpt {
        self.width_in(self.around(measure))
    }

    /// The widths of the reference-area that its content counts from
    fn measure(&self, measure: Measure) -> Measure {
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
    fn around(&self, measure: Measure) -> Measure {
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
        containers.into_iter().rev().fold(measure, inside)
    }

    /// The width of its content if the reference-area around it has these widths
    fn width_in(&self, measure: Measure) -> Mpt {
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
    fn content_of_table(&self, table: &Table, measure: Measure, around: Mpt) -> Range<Mpt> {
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
    fn make(
        &self,
        tree: &FoTree,
        around: Option<&Made>,
        measure: Measure,
        place: Option<&CellSpace>,
        repeat: [Option<Arc<Repeat>>; 2],
        pushed: [Mpt; 2],
    ) -> Made {
        let measure = around.map_or(measure, |around| around.measure);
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
            frame.inline = content.clone();
            if let Some(edge) = place.and_then(|place| place.edge) {
                frame.inline = -edge.inline[0]..measure.column + edge.inline[1];
                frame.edge = edge.block;
            }
            frame.anchors = anchors(tree, self.node);
            let keep = place.filter(|_| table.is_none());
            let keep = keep.map(|_| self.style.stacking.keep_together);
            let frame = frame.seal(keep.unwrap_or_default());
            let width = place.map_or(width, |place| place.containing);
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
    fn enter(&mut self, mode: WritingMode) {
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
fn rehang(inline: &Arc<Frame>, block: &Arc<Frame>) -> Arc<Frame> {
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
            frame.parent = Some(parent);
            Arc::new(frame)
        })
}

impl Open {
    fn new(block: Arc<Block>, made: Made) -> Self {
        Self {
            block,
            made,
            at_start: true,
            empty_before: 0,
        }
    }

    fn has_edge(&self) -> bool {
        self.made.frame.edge.iter().any(|edge| !edge.is_empty())
    }
}

impl<'t> FlowSource<'t> {
    /// The source for the flow `flow`
    #[must_use]
    pub fn new(
        tree: &'t FoTree,
        flow: NodeId,
        measure: Measure,
        cx: &mut LayoutContext<'_>,
    ) -> Self {
        let style = tree.get(flow).map(|node| Arc::clone(&node.style));
        let style = style.unwrap_or_default();
        let block = Arc::new(Block {
            id: cx.ids.assign(),
            node: flow,
            kind: FrameKind::Flow,
            style: Arc::clone(&style),
            inline: None,
            around: None,
            container: None,
            is_flipped: false,
            is_place: false,
            table: None,
            inside: Inside::default(),
        });
        Self::begin_at(Walk::inside(tree, flow), block, measure, None).0
    }

    /// A source for the content of `root`, where the walk is, and the frame of `root`
    fn begin_at(
        walk: Walk<'t>,
        root: Arc<Block>,
        measure: Measure,
        place: Option<CellSpace>,
    ) -> (Self, Arc<Frame>) {
        let tree = walk.tree();
        let made = root.make(tree, None, measure, place.as_ref(), [None, None], [0; 2]);
        let base = Length::from_mpt(made.width);
        let node = (root.node, Arc::clone(&root.style));
        let frame = Arc::clone(&made.frame);
        let source = Self {
            walk,
            collectors: vec![Collector::new(node, Some(&made.frame), base)],
            measure,
            place,
            open: vec![Open::new(root, made)],
            empty: Vec::new(),
            empty_blocks: Vec::new(),
            anchors: Vec::new(),
            alone: Vec::new(),
            done: VecDeque::new(),
            again: VecDeque::new(),
            limit: Mpt::MAX,
            is_cut_off: false,
            to_restore: None,
            tables: Tables::default(),
            floating: Vec::new(),
            surroundings: Surroundings::default(),
            floats: None,
            is_fresh: true,
        };
        (source, frame)
    }

    /// Lays out a block-level object whose [`Visit::Enter`] has been taken.
    fn object(
        &mut self,
        id: NodeId,
        node: &'t FoNode,
        len: Mpt,
        out: &mut List<BlockItem>,
        cx: &mut LayoutContext<'_>,
    ) -> Result<()> {
        match &node.data {
            FoNodeData::Block => {
                self.enter(id, node, FrameKind::Block, cx);
                Ok(())
            }
            FoNodeData::ListBlock => {
                self.enter(id, node, FrameKind::List, cx);
                Ok(())
            }
            FoNodeData::ListItem => list::list_item(self, id, node, len, out, cx),
            // One that is not in a list item. The parser has reported it.
            FoNodeData::ListItemLabel | FoNodeData::ListItemBody => {
                self.enter(id, node, FrameKind::Block, cx);
                Ok(())
            }
            FoNodeData::Table | FoNodeData::TableAndCaption => self.table(id, node, len, cx),
            FoNodeData::BlockContainer => viewport::block_container(self, id, node, out, cx),
            _ => self.leave_out(id, node, "this formatting object is not laid out yet", cx),
        }
    }

    /// Reports an object and goes on behind it. A link to it leads to what follows it.
    #[inline(never)]
    pub(super) fn leave_out(
        &mut self,
        id: NodeId,
        node: &FoNode,
        reason: &str,
        cx: &LayoutContext<'_>,
    ) -> Result<()> {
        let name = node.data.element_name();
        let event_id = DiagnosticCode::UnsupportedElement.event_id();
        let event = Event::new(
            event_id,
            Severity::Warning,
            format!("fo:{name} is left out: {reason}"),
        );
        let event = event.with_param("element", name).at(node.location);
        cx.services.ctx.report(event)?;
        let tree = self.walk.tree();
        self.leave_ids(anchors_of_all(tree, id));
        self.skip();
        Ok(())
    }

    /// Goes on behind the object whose [`Visit::Enter`] has been taken last.
    pub(super) fn skip(&mut self) {
        self.walk.skip_content();
        self.walk.next();
    }

    /// Begins a block or another object with the spaces, borders, indents, breaks and
    /// keeps of a block. Its content is laid out inside of it until [`Self::leave`].
    #[inline(never)]
    pub(in crate::flow) fn enter(
        &mut self,
        id: NodeId,
        node: &'t FoNode,
        kind: FrameKind,
        cx: &mut LayoutContext<'_>,
    ) {
        let style = Arc::clone(self.walk.style(id, node));
        let around = self.collectors.last();
        let link = around.and_then(|around| around.link(self.walk.tree()));
        let block = self.block((id, Arc::clone(&style)), kind, None, cx);
        self.begin(block, [None, None]);
        let made = self.open.last().map(|open| &open.made);
        let base = Length::from_mpt(made.map_or(0, |made| made.width));
        let frame = made.map(|made| &made.frame);
        let collector = Collector::new((id, style), frame, base);
        self.collectors.push(collector.with_link(link));
    }

    /// A block that is to begin in the innermost one
    fn block(
        &self,
        (node, style): (NodeId, Arc<ComputedStyle>),
        kind: FrameKind,
        table: Option<Arc<Table>>,
        cx: &mut LayoutContext<'_>,
    ) -> Arc<Block> {
        let inline = self.collectors.last().and_then(Collector::frame);
        let inline = inline.filter(|frame| frame.kind == FrameKind::Inline);
        // The parts of a table are in the table.
        let inline = inline.filter(|_| kind != FrameKind::RowGroup || table.is_none());
        let around = self.open.last().map(|open| &open.block);
        let container = around.and_then(|around| around.container_in());
        let is_flipped = match kind {
            FrameKind::Reference(axes) => is_from_right(axes.mode) != is_from_right(self.mode()),
            _ => false,
        };
        Arc::new(Block {
            id: cx.ids.assign(),
            node,
            kind,
            style,
            inline: inline.cloned(),
            around: around.cloned(),
            container: container.cloned(),
            is_flipped,
            is_place: false,
            table,
            inside: Inside::default(),
        })
    }

    /// Ends the innermost block. One without any content has a box only if it has a
    /// border or padding.
    #[inline(never)]
    pub(super) fn leave(&mut self, out: &mut List<BlockItem>) {
        self.collectors.pop();
        self.end(out);
    }

    /// Does a step that has been made before.
    #[inline(never)]
    fn repeat(
        &mut self,
        step: Step<'t>,
        len: Mpt,
        out: &mut List<BlockItem>,
        cx: &mut LayoutContext<'_>,
    ) -> Result<Progress> {
        match step {
            Step::Begin(block) => {
                let repeat = self.repeats(&block, cx)?;
                self.begin(block, repeat);
            }
            Step::End => self.end(out),
            Step::Text(text) => self.text(text, len, out, cx)?,
            Step::Row(row) => self.row_again(row, len, out, cx)?,
            Step::LeaveOut(anchors) => self.leave_ids(anchors),
            Step::Make(make) => self.make(make, len, out, cx)?,
            Step::Window(window, limits) => self.window_again(window, limits, out, cx)?,
            Step::Place(floating) => self.floating_again(floating, cx)?,
            Step::Fill => self.fill(out),
            Step::Finish => {
                self.finish(out);
                return Ok(Progress::Finished);
            }
        }
        Ok(Progress::More)
    }

    /// Does the next step of the walk.
    fn walk_on(
        &mut self,
        len: Mpt,
        out: &mut List<BlockItem>,
        cx: &mut LayoutContext<'_>,
    ) -> Result<Progress> {
        if let Some(text) = self.next_text(cx)? {
            self.text(*text, len, out, cx)?;
            if !self.again.is_empty() {
                // The rest of the text comes before what follows it.
                return Ok(Progress::More);
            }
        }
        match self.walk.next() {
            Some(Visit::Enter(id, node)) => self.object(id, node, len, out, cx)?,
            // The end of a cell or a part of a list; a flow is not part of the walk.
            Some(Visit::Leave(..)) if self.collectors.len() > 1 => self.leave(out),
            _ => {
                self.finish(out);
                return Ok(Progress::Finished);
            }
        }
        Ok(Progress::More)
    }

    /// The text that is next in the walk, if there is some before the next block or the end
    /// of the innermost one
    #[inline(never)]
    fn next_text(&mut self, cx: &mut LayoutContext<'_>) -> Result<Option<Box<Text<'t>>>> {
        let (Some(collector), Some(open)) = (self.collectors.last_mut(), self.open.last()) else {
            return Ok(None);
        };
        // The width can have changed since the collector was made.
        let base = Length::from_mpt(open.made.width);
        collector.resize(&open.made.frame, base, self.surroundings);
        let is_indented = open.at_start;
        let Some(collected) = collector.paragraph(&mut self.walk, &mut cx.sources())? else {
            return Ok(None);
        };
        let floats = self.side_floats(&collected.floats, cx)?;
        Ok(Some(Box::new(Text {
            collected,
            is_indented,
            from: None,
            floats,
            done: 0,
            boxed: None,
        })))
    }

    #[inline(never)]
    fn begin(&mut self, block: Arc<Block>, repeat: [Option<Arc<Repeat>>; 2]) {
        // Text after a block is never the first line of the block around it.
        if let Some(around) = self.open.last_mut() {
            around.at_start = false;
        }
        let made = self.make_beside(&block, repeat);
        self.open.push(Open {
            empty_before: self.empty.len(),
            ..Open::new(Arc::clone(&block), made)
        });
        self.log(Step::Begin(block), 0..0, None);
    }

    /// Makes the frame of a block that begins in the innermost one, where the floats leave
    /// room for it.
    fn make_beside(&mut self, block: &Arc<Block>, repeat: [Option<Arc<Repeat>>; 2]) -> Made {
        let again = self.floats.as_ref().map(|_| repeat.clone());
        let around = self.open.last().map(|open| &open.made);
        let back = table_room(block, around).2;
        let mut made = self.make_in(block, repeat, back);
        if let Some(repeat) = again {
            let frame = Arc::clone(&made.frame);
            let content = if block.is_container() {
                frame.inline.start + frame.inner[0]..frame.inline.end - frame.inner[1]
            } else {
                made.content.clone()
            };
            let pushed = self.stand_beside(block, (&frame, content));
            if pushed != [0; 2] {
                made = self.make_in(block, repeat, pushed);
            }
        }
        if block.is_container() {
            self.enter_area();
        }
        made
    }

    /// See [`Block::make`].
    fn make_in(&self, block: &Block, repeat: [Option<Arc<Repeat>>; 2], pushed: [Mpt; 2]) -> Made {
        let around = self.open.last().map(|open| &open.made);
        let (tree, place) = (self.walk.tree(), self.place.as_ref());
        block.make(tree, around, self.measure, place, repeat, pushed)
    }

    #[inline(never)]
    fn end(&mut self, out: &mut List<BlockItem>) {
        if self.has_floats_inside() {
            self.fill(out);
        }
        let start = out.len();
        // A container without content still has the area that something is placed on.
        let is_needed = self.open.last().is_some_and(|open| {
            let mut floating = self.floating.iter();
            let id = Some(open.block.id);
            open.has_edge() || floating.any(|floating| floating.made().container() == id)
        });
        let has_box = self
            .open
            .last()
            .is_some_and(|open| !open.block.has_box() && is_needed);
        let before = has_box.then(|| self.before());
        let Some(block) = self.open.pop() else {
            return;
        };
        if block.block.is_container() {
            self.leave_area();
        }
        let has_edge = is_needed;
        let frame = block.made.frame;
        let has_own_box = block.block.has_box();
        if !has_own_box && has_edge {
            self.push(out, Elastic::ZERO, frame, BoxContent::Empty, false);
        } else {
            if has_own_box || block.block.has_empty() {
                // What is bound to a place at its end stays with it.
                let end = 2 * self.empty.len() as u32;
                let at_end = self.anchors.iter_mut().rev();
                for bound in at_end.take_while(|bound| bound.at > end) {
                    bound.at = end;
                }
            } else {
                self.empty.push(Arc::clone(&frame));
                self.empty_blocks.push(block.block);
            }
            if !has_own_box {
                // No box is inside of it, so nothing else leads to these.
                let first = 2 * block.empty_before as u32 + 1;
                let last = 2 * self.empty.len() as u32;
                self.anchors
                    .extend(frame.anchors.iter().map(|&anchor| Bound {
                        anchor,
                        at: if anchor.is_start() { first } else { last },
                    }));
            }
        }
        if let Some(around) = self.open.last_mut() {
            if has_own_box || has_edge {
                around.block.note_box();
            }
            around.block.note_empty();
        }
        self.log(Step::End, start..out.len(), before);
    }

    pub(super) fn leave_ids(&mut self, anchors: Vec<Anchor>) {
        self.bind(&anchors);
        if let Some(open) = self.open.last_mut() {
            open.at_start = false;
        }
        self.log(Step::LeaveOut(anchors), 0..0, None);
    }

    /// Notes what is bound to this place. An object that begins here belongs to what
    /// follows, one that has begun before and ends here to what was before it.
    fn bind(&mut self, anchors: &[Anchor]) {
        let after = 2 * self.empty.len() as u32 + 1;
        let starts: HashSet<Anchor> = anchors.iter().copied().filter(Anchor::is_start).collect();
        self.anchors.extend(anchors.iter().map(|&anchor| {
            let start = match anchor {
                Anchor::IdEnd(node) => Anchor::Id(node),
                Anchor::MarkerEnd(node) => Anchor::Marker(node),
                other => other,
            };
            let begins_here = anchor.is_start() || starts.contains(&start);
            Bound {
                anchor,
                at: after - u32::from(!begins_here),
            }
        }));
    }

    /// What a step has to begin with if it is done again
    fn before(&self) -> Before<'t> {
        Before {
            innermost: self.open.last().map(|open| Arc::clone(&open.block)),
            empty: self.empty_blocks.clone(),
            anchors: self.anchors.clone(),
            floating: self.floating.clone(),
            floats: self.floats_before(),
        }
    }

    fn log(&mut self, step: Step<'t>, boxes: Range<usize>, before: Option<Before<'t>>) {
        self.done.push_back(Done {
            step,
            boxes,
            before,
            alone: std::mem::take(&mut self.alone),
        });
    }

    /// Forgets the steps whose boxes are final.
    #[inline(never)]
    fn forget(&mut self, out: &List<BlockItem>) {
        // Steps without boxes are done again only after others.
        let is_final = |done: &Done<'_>| {
            let last = done.boxes.clone().next_back();
            last.is_none_or(|last| out.get(last).is_none())
        };
        let count = self.done.len();
        while !keeps_all() && self.done.front().is_some_and(is_final) {
            self.done.pop_front();
        }
        if self.done.len() < count {
            self.tables.forget();
        }
    }

    /// How many steps that are done and that are to come it knows, and how many tables
    #[cfg(test)]
    pub(in crate::flow) fn kept(&self) -> [usize; 3] {
        [self.done.len(), self.again.len(), self.tables.len()]
    }

    /// Makes boxes from lines of the innermost block. If the text goes on after a page
    /// break, these are the lines for about `len`, and another step has the others.
    #[inline(never)]
    fn text(
        &mut self,
        text: Text<'t>,
        len: Mpt,
        out: &mut List<BlockItem>,
        cx: &mut LayoutContext<'_>,
    ) -> Result<()> {
        if text.collected.text.is_empty() {
            return self.floats_alone(text, out, cx);
        }
        let (start, before) = (out.len(), self.before());
        if text.from.is_none() {
            let ended: Vec<Anchor> = text.collected.text.ended.iter().copied().collect();
            self.bind(&ended);
        }
        let around = self.open.len().checked_sub(2);
        let around = around.and_then(|around| self.open.get(around));
        let around_width = around.map(|around| around.made.width);
        let around = around_width.unwrap_or(0);
        let Some(open) = self.open.last_mut() else {
            return Ok(());
        };
        open.block.note_box();
        open.at_start = false;
        let style = Arc::clone(&open.block.style);
        let frame = Arc::clone(&open.made.frame);
        // The lines of a cell begin and end where its own indents tell.
        let width = match around_width {
            Some(_) => open.made.width,
            None => open.block.width(self.measure),
        };
        let mut format = line_format(&style, width);
        if open.made.full != open.made.measure.column {
            let full = Length::from_mpt(open.made.full);
            let indent = style.stacking.start_indent.resolve(full);
            format.displaced = open.made.content.start - indent.to_mpt();
        }
        if text.from.is_none() && text.is_indented {
            let indent = style.text.indent.resolve(Length::from_mpt(around));
            format.indent = indent.to_mpt();
        }
        let (orphans, widows) = (style.stacking.orphans, style.stacking.widows);
        let lines = BlockLines::new(cx.services.fonts, &style);

        if self.is_beside(&text) {
            return self.text_beside(text, (format, &lines), (len, before), out, cx);
        }

        let mut next = None;
        // The lines that are not in `paragraph`, or fewer
        let mut others = 0;
        let paragraph = if let Some(from) = text.from {
            let height = lines.line(std::iter::empty()).height.min.max(1);
            let wanted = u32::try_from(len / height).unwrap_or(u32::MAX);
            // The last lines could be others if more of the text was known.
            let spare = widows.clamp(SPARE_LINES, COUNTED_LINES);
            let rest = Rest {
                text: &text.collected,
                from,
                format,
                lines: &lines,
            };
            let (mut paragraph, complete) =
                rest.lines(wanted.saturating_add(1), spare, cx.services)?;
            if !complete {
                let count = paragraph.lines.len() - spare as usize;
                let lines_before = from.1 + count as u32;
                let offset = paragraph.line_offset(count);
                next = offset.map(|offset| Text {
                    from: Some((offset, lines_before)),
                    ..text.clone()
                });
                paragraph.lines.truncate(count);
                others = rest.at_least(spare, widows);
            }
            paragraph
        } else {
            let mut paragraph = Paragraph::new(&text.collected, cx.services, format.narrowest())?;
            paragraph.break_lines(&lines, &format);
            paragraph
        };

        let paragraph = Arc::new(paragraph);
        let all = paragraph.lines_before + paragraph.lines.len() as u32 + others;
        for (line, number) in paragraph.lines.iter().zip(0..) {
            cx.services.ctx.checkpoint()?;
            let above = paragraph.lines_before + number;
            let few = too_few_lines(above, all - above, orphans, widows);
            let content = BoxContent::Line {
                paragraph: Arc::clone(&paragraph),
                line: number,
            };
            let frame = Arc::clone(&frame);
            self.push(out, line.height, frame, content, few);
        }
        if next.is_none() {
            self.bind(&text.collected.text.begun);
        }
        self.log(Step::Text(text), start..out.len(), Some(before));
        if let Some(next) = next {
            self.again.push_front(Step::Text(next));
        }
        Ok(())
    }

    /// Adds a box of the innermost block, `frame`, with the empty blocks before it.
    /// `few_lines` tells whether a break before it leaves too few lines.
    fn push(
        &mut self,
        out: &mut List<BlockItem>,
        len: Elastic,
        frame: Arc<Frame>,
        content: BoxContent,
        few_lines: bool,
    ) {
        self.separate_breaks(out, Some(&frame));
        self.push_box(out, len, frame, content, few_lines);
    }

    /// Gives boxes to what has to stay before a break, or between two, and has none: floats
    /// and empty blocks. `next` is what follows them, if there is something.
    fn separate_breaks(&mut self, out: &mut List<BlockItem>, next: Option<&Arc<Frame>>) {
        loop {
            self.stay_before_break(out, next);
            if !self.separate_break(out, next) {
                break;
            }
        }
    }

    /// Two breaks have a page between them, so that an empty block there gets a box. This is
    /// for the first two; gives whether there have been such.
    fn separate_break(&mut self, out: &mut List<BlockItem>, next: Option<&Arc<Frame>>) -> bool {
        let forced = |from: Option<&Arc<Frame>>, to: Option<&Arc<Frame>>| {
            between(from.map(|f| &**f), &[], to.map(|f| &**f)).forced_breaks() > 0
        };
        let mut before = last_box(out).map(|item| &item.frame);
        let mut alone = None;
        for (at, frame) in self.empty.iter().enumerate() {
            work(1);
            if forced(before, Some(frame)) {
                if alone.is_some() {
                    before = None;
                    break;
                }
                alone = Some(at);
            }
            before = Some(frame);
        }
        // At the end of the flow, a break before an empty block makes a last page. If the block
        // is on the first one, there has to be a break before the floats behind it.
        let is_forced = before.is_none_or(|_| match next {
            Some(_) => forced(before, next),
            None => !out.is_empty() || forced(before, self.float_at_end()),
        });
        let alone = alone.filter(|_| is_forced);
        if let Some(at) = alone {
            self.split_at(out, at);
        }
        alone.is_some()
    }

    /// Gives a box to one of the empty blocks. Those before it stay with it.
    fn split_at(&mut self, out: &mut List<BlockItem>, at: usize) {
        let after = self.empty.split_off(at + 1);
        let blocks = self.empty_blocks_after(at + 1);
        let Some(frame) = self.empty.pop() else {
            return;
        };
        let empty = self.empty_in_boxes() + at + 1;
        let later = bound_after(&mut self.anchors, at + 1);
        let floats = self.take_floats_after(at);
        self.push_box(out, Elastic::ZERO, frame, BoxContent::Empty, false);
        self.wait_again(floats, out);
        self.alone.push(Alone {
            empty,
            floats: self.floats_before().len(),
        });
        self.empty = after;
        self.empty_blocks = blocks;
        self.anchors = later;
    }

    /// Takes the empty blocks behind the first `count` ones.
    fn empty_blocks_after(&mut self, count: usize) -> Vec<Arc<Block>> {
        let count = count.min(self.empty_blocks.len());
        self.empty_blocks.split_off(count)
    }

    /// How many of the empty blocks that were there before this step have got into boxes
    fn empty_in_boxes(&self) -> usize {
        self.alone.last().map_or(0, |alone| alone.empty)
    }

    fn push_box(
        &mut self,
        out: &mut List<BlockItem>,
        len: Elastic,
        frame: Arc<Frame>,
        content: BoxContent,
        few_lines: bool,
    ) {
        let anchors = std::mem::take(&mut self.anchors);
        let mut payload = BlockItem {
            empty: std::mem::take(&mut self.empty),
            placed: self.take_placed(&anchors),
            anchors,
            ..BlockItem::new(frame, content)
        };
        self.empty_blocks.clear();
        let at = out.len();
        if let Some(settled) = self.settle_beside(&mut payload) {
            out.append(Elastic::rigid(len.opt), 0..0, few_lines, payload);
            self.hold(out, at, settled);
        } else {
            out.append(len, 0..0, few_lines, payload);
        }
        self.is_fresh = false;
    }

    /// The containers whose places are among these.
    fn take_placed(&mut self, anchors: &[Bound]) -> Vec<Arc<viewport::Placed>> {
        if self.floating.is_empty() {
            return Vec::new();
        }
        let nodes: HashSet<Anchor> = anchors.iter().map(|bound| bound.anchor).collect();
        let is_here =
            |floating: &mut Rc<Floating<'t>>| nodes.contains(&Anchor::Placed(floating.node()));
        let here = self.floating.extract_if(.., is_here);
        here.map(|floating| floating.made()).collect()
    }

    /// Closes the list.
    #[inline(never)]
    fn finish(&mut self, out: &mut List<BlockItem>) {
        let (start, before) = (out.len(), self.before());
        self.separate_breaks(out, None);
        self.stay_at_end(out);
        if out.is_empty() {
            // A flow without any content still has a page.
            if let Some(flow) = self.open.first() {
                let flow = Arc::clone(&flow.made.frame);
                self.push_box(out, Elastic::ZERO, flow, BoxContent::Empty, false);
            }
        }
        self.empty_blocks.clear();
        let placed = self.take_placed(&self.anchors.clone());
        if let Some(last) = out.last_payload_mut() {
            last.placed.extend(placed);
            let anchors = std::mem::take(&mut self.anchors).into_iter();
            last.anchors.extend(anchors.map(|bound| Bound {
                at: Bound::AT_END,
                ..bound
            }));
            out.finish(std::mem::take(&mut self.empty));
        }
        self.hold_end(out);
        self.log(Step::Finish, start..out.len(), Some(before));
    }

    /// Makes the frames of the blocks that are open before a step, at the present width.
    #[inline(never)]
    fn restore(
        &mut self,
        before: Before<'t>,
        out: &List<BlockItem>,
        cx: &mut LayoutContext<'_>,
    ) -> Result<()> {
        let mut known: HashMap<FrameId, Made> = HashMap::new();
        let open = match &before.innermost {
            Some(innermost) => self.remake(innermost, &mut known, cx)?,
            None => Vec::new(),
        };
        self.open = Vec::with_capacity(open.len());
        self.empty = Vec::new();
        let mut floats = before.floats;
        for (block, mut made) in open {
            let has_floats = !floats.is_empty() || self.floats.is_some();
            if has_floats && !self.open.is_empty() {
                // Those that are not in the block have been in front of it.
                let (later, now): (Vec<_>, Vec<_>) = floats
                    .into_iter()
                    .partition(|waits| waits.float.is_in(&block));
                self.wait(now, &mut known, out, cx)?;
                floats = later;
                if self.floats.is_some() {
                    self.empty = self.empty_before(&block, &before.empty, cx)?;
                    let around = self.open.last().map(|open| open.made.clone());
                    let repeat = self.repeats_in(&block, around.as_ref(), cx)?;
                    made = self.make_beside(&block, repeat);
                    known.insert(block.id, made.clone());
                }
            }
            self.open.push(Open {
                // Something is in it, or the step knows better.
                at_start: false,
                ..Open::new(block, made)
            });
        }
        for block in &before.empty {
            self.remake(block, &mut known, cx)?;
        }
        let frames = before.empty.iter().filter_map(|block| {
            let made = known.get(&block.id)?;
            Some(Arc::clone(&made.frame))
        });
        self.empty = frames.collect();
        self.empty_blocks = before.empty;
        self.anchors = before.anchors;
        for floating in &before.floating {
            let around = floating.around();
            self.remake(around, &mut known, cx)?;
            if let Some(made) = known.get(&around.id) {
                self.fit_floating(floating, made, cx)?;
            }
        }
        self.floating = before.floating;
        self.wait(floats, &mut known, out, cx)
    }

    /// The frames of those of the blocks without content that are in front of `block`, where
    /// that begins
    fn empty_before(
        &mut self,
        block: &Block,
        empty: &[Arc<Block>],
        cx: &mut LayoutContext<'_>,
    ) -> Result<Vec<Arc<Frame>>> {
        // Those around them can be pushed by floats later.
        let mut known = HashMap::new();
        for open in &self.open {
            known.insert(open.block.id, open.made.clone());
        }
        let mut frames = Vec::new();
        for empty in empty.iter().filter(|empty| !empty.is_in(block)) {
            self.remake(empty, &mut known, cx)?;
            let made = known.get(&empty.id);
            frames.extend(made.map(|made| Arc::clone(&made.frame)));
        }
        Ok(frames)
    }

    /// Makes the frames of a block and of those around it that are not `known` yet. Gives
    /// them from the outermost to the innermost one.
    fn remake(
        &mut self,
        block: &Arc<Block>,
        known: &mut HashMap<FrameId, Made>,
        cx: &mut LayoutContext<'_>,
    ) -> Result<Vec<(Arc<Block>, Made)>> {
        let mut inner = Vec::new();
        let mut next = Some(block);
        let mut around = None;
        while let Some(block) = next {
            if let Some(made) = known.get(&block.id) {
                around = Some(made.clone());
                break;
            }
            work(1);
            inner.push(Arc::clone(block));
            next = block.around.as_ref();
        }
        let mut made = Vec::with_capacity(inner.len());
        for block in inner.into_iter().rev() {
            let repeat = self.repeats_in(&block, around.as_ref(), cx)?;
            let (tree, place) = (self.walk.tree(), self.place.as_ref());
            let new = block.make(tree, around.as_ref(), self.measure, place, repeat, [0; 2]);
            known.insert(block.id, new.clone());
            around = Some(new.clone());
            made.push((block, new));
        }
        Ok(made)
    }
}

impl BlockSource for FlowSource<'_> {
    /// Adds one paragraph at a time. `len` is of importance only for the rest of one
    /// after a page break, of which so much is added.
    fn more(
        &mut self,
        len: Mpt,
        out: &mut List<BlockItem>,
        cx: &mut LayoutContext<'_>,
    ) -> Result<Progress> {
        if self.is_cut_off {
            return Ok(Progress::CutOff);
        }
        if let Some(before) = self.to_restore.take() {
            self.restore(before, out, cx)?;
        }
        self.forget(out);
        let boxes = out.len();
        while out.len() == boxes {
            cx.services.ctx.checkpoint()?;
            work(1);
            let progress = match self.again.pop_front() {
                Some(step) => self.repeat(step, len, out, cx)?,
                None => self.walk_on(len, out, cx)?,
            };
            if progress == Progress::Finished {
                return Ok(progress);
            }
            if self.is_cut_off && out.len() == boxes {
                return Ok(Progress::CutOff);
            }
        }
        Ok(Progress::More)
    }

    fn limit(&mut self, height: Mpt) {
        self.limit = height;
    }

    fn resume(&mut self, at: &Resume, measure: Measure) -> Result<()> {
        self.is_cut_off = false;
        self.floats = None;
        self.is_fresh = true;
        let unknown = || {
            let message = format!("box {} cannot be made at another width", at.joint);
            Err(FopError::Layout(message))
        };
        self.measure = measure;
        let found = self
            .done
            .iter()
            .rposition(|done| done.boxes.contains(&at.joint));
        let Some(found) = found else {
            return unknown();
        };
        let mut later = self.done.split_off(found);
        let Some(done) = later.pop_front() else {
            return unknown();
        };
        let Some(mut before) = done.before else {
            return unknown();
        };
        let given = at.joint - done.boxes.start;
        if let Some(last) = given.checked_sub(1) {
            // The empty blocks up to the box before have been in it.
            let alone = done.alone.get(last);
            let left = alone.map_or(0, |alone| alone.floats);
            before
                .floats
                .drain(..before.floats.len().saturating_sub(left));
            let stays = |anchors: &[Bound], floating: &Floating<'_>| {
                let place = Anchor::Placed(floating.node());
                anchors.iter().any(|bound| bound.anchor == place)
            };
            match alone.map(|alone| alone.empty.min(before.empty.len())) {
                Some(empty) => {
                    before.empty.drain(..empty);
                    for waits in &mut before.floats {
                        waits.at = waits.at.saturating_sub(empty);
                    }
                    before.anchors = bound_after(&mut before.anchors, empty);
                }
                None => {
                    before.empty.clear();
                    before.anchors.clear();
                }
            }
            let anchors = &before.anchors;
            before.floating.retain(|floating| stays(anchors, floating));
        }
        self.to_restore = Some(before);
        let mut step = done.step;
        if let (Step::Row(row), Some(cut)) = (&mut step, given.checked_sub(done.alone.len())) {
            if !row.go_on_at(cut, &at.cells) {
                return unknown();
            }
        }
        if let Step::Text(text) = &mut step {
            if given > done.alone.len() {
                text.from = Some((at.offset, at.lines_before));
                // Those up to the end of the line before have been placed with it.
                let floats = &text.collected.floats;
                text.done = floats.partition_point(|float| float.offset <= at.offset);
            }
        }
        // A text that has been divided has further steps. The first one makes them again.
        let text_of = |step: &Step<'_>| match step {
            Step::Text(text) => Some(Arc::clone(&text.collected.text)),
            _ => None,
        };
        let is_rest = |text: &Option<Arc<ParagraphText>>, step: &Step<'_>| {
            let same = text.as_ref().zip(text_of(step));
            same.is_some_and(|(text, other)| Arc::ptr_eq(text, &other))
        };
        let mut text = text_of(&step);
        let mut steps = Vec::with_capacity(later.len());
        for done in later {
            if !is_rest(&text, &done.step) {
                text = text_of(&done.step);
                steps.push(done.step);
            }
        }
        while self.again.front().is_some_and(|step| is_rest(&text, step)) {
            self.again.pop_front();
        }
        for step in steps.into_iter().rev() {
            self.again.push_front(step);
        }
        self.again.push_front(step);
        Ok(())
    }

    fn lines_after(
        &self,
        at: &Resume,
        measure: Measure,
        most: u32,
        cx: &LayoutContext<'_>,
    ) -> Result<u32> {
        let mut done = self.done.iter().rev();
        let done = done.find(|done| done.boxes.contains(&at.joint));
        let Some(Done {
            step: Step::Text(text),
            before: Some(before),
            ..
        }) = done
        else {
            return Ok(most);
        };
        let Some(block) = before.innermost.as_ref().filter(|_| at.lines_before > 0) else {
            return Ok(most);
        };
        let rest = Rest {
            text: &text.collected,
            from: (at.offset, at.lines_before),
            format: line_format(&block.style, block.width(measure)),
            lines: &BlockLines::new(cx.services.fonts, &block.style),
        };
        let counted = most.min(COUNTED_LINES);
        let (paragraph, complete) = rest.lines(counted, 1, cx.services)?;
        Ok(if complete {
            most.min(paragraph.lines.len() as u32)
        } else {
            rest.at_least(counted, most)
        })
    }

    fn has_few_lines(&self, at: &Resume, measure: Measure, cx: &LayoutContext<'_>) -> Result<bool> {
        self.few_lines(at, measure, cx)
    }
}

/// The rest of a paragraph after a page break
struct Rest<'r> {
    text: &'r Collected,
    /// Its first byte and the number of lines before it
    from: (u32, u32),
    format: LineFormat,
    lines: &'r BlockLines,
}

impl Rest<'_> {
    /// Whether there are `most` lines, if there are at least `counted`: the lower of the
    /// two if not. Every line has a byte; more than [`COUNTED_LINES`] are not made only to
    /// find out how they compare with `widows`.
    fn at_least(&self, counted: u32, most: u32) -> u32 {
        let bytes = self.text.text.shaped.text().len();
        if bytes.saturating_sub(self.from.0 as usize) < most as usize {
            counted.min(most)
        } else {
            most.max(counted)
        }
    }

    /// Its first lines: at least `most` and, unless it ends before, `spare` more. Tells
    /// whether they are all.
    fn lines(&self, most: u32, spare: u32, services: Services<'_>) -> Result<(Paragraph, bool)> {
        self.lines_beside(most, spare, &[], services)
    }

    /// The same with floats beside the first of them
    fn lines_beside(
        &self,
        most: u32,
        spare: u32,
        insets: &[Inset],
        services: Services<'_>,
    ) -> Result<(Paragraph, bool)> {
        let count = Mpt::from(most) + Mpt::from(spare);
        let mut len = (count + 1).saturating_mul(self.format.width.max(1));
        loop {
            let width = self.format.narrowest();
            let rest = Paragraph::rest(self.text, services, width, self.from, len)?;
            let (mut paragraph, complete) = rest;
            paragraph.break_lines_beside(self.lines, &self.format, insets);
            if complete || paragraph.lines.len() as Mpt >= count {
                return Ok((paragraph, complete));
            }
            // Lines that end early, or a font without widths
            len = len.saturating_mul(2);
        }
    }
}

/// The room for a table in the block `around`: the width of that, the widths of the
/// reference-area, and how far it is pushed there.
///
/// A table is never beside floats. If it is too wide for a block that they push, it stands
/// where it would without them.
fn table_room(block: &Block, around: Option<&Made>) -> (Mpt, Measure, [Mpt; 2]) {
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

/// How a block limits its lines, without `text-indent`
fn line_format(style: &ComputedStyle, width: Mpt) -> LineFormat {
    let end_indent = style.text.last_line_end_indent;
    LineFormat {
        width,
        indent: 0,
        end_indent: end_indent.resolve(Length::from_mpt(width)).to_mpt(),
        displaced: 0,
    }
}

/// What is bound to a paragraph without text: the anchors of all inlines around the
/// pieces, but of each of them once
fn anchors_of(collected: &Collected) -> Vec<Anchor> {
    let mut anchors = Vec::new();
    let mut known = HashSet::new();
    for piece in &collected.text.pieces {
        let mut inlines = Vec::new();
        let mut next = Some(&piece.frame);
        while let Some(frame) = next.filter(|frame| known.insert(Arc::as_ptr(frame))) {
            inlines.push(frame);
            next = frame.around();
        }
        let inlines = inlines.into_iter().rev();
        anchors.extend(inlines.flat_map(|frame| &frame.anchors));
    }
    anchors
}

/// Takes what is bound to places after the first `count` empty blocks out of `anchors`. The
/// blocks after them are counted anew.
fn bound_after(anchors: &mut Vec<Bound>, count: usize) -> Vec<Bound> {
    let (later, before): (Vec<_>, Vec<_>) = anchors.iter().partition(|bound| bound.is_after(count));
    *anchors = before;
    let shift = 2 * count as u32;
    let later = later.into_iter().map(|bound| Bound {
        at: bound.at - shift,
        ..bound
    });
    later.collect()
}

/// Reports what is wrong in the lines between two joints, when it is known that they
/// stay as they are.
///
/// # Errors
///
/// If one of the events stops the job
pub fn report_lines(
    list: &List<BlockItem>,
    joints: Range<usize>,
    tree: &FoTree,
    services: Services<'_>,
) -> Result<()> {
    let mut found: Option<(&Arc<Paragraph>, Range<usize>)> = None;
    let mut next = joints.start;
    while next < joints.end {
        let number = next;
        next += 1;
        if let Some(row) = list.row(number, joints.end) {
            for share in row.group.shares(row.from, row.to) {
                report_lines(&share.cell.list, share.from..share.to, tree, services)?;
            }
            report_placed(list, number..row.end, tree, services)?;
            next = row.end;
            continue;
        }
        report_placed(list, number..next, tree, services)?;
        let (paragraph, line) = match list.get(number).map(|item| &item.payload.content) {
            Some(BoxContent::Line { paragraph, line }) => (paragraph, line),
            Some(BoxContent::Viewport(viewport)) => {
                viewport.report(viewport.size, tree, services)?;
                continue;
            }
            _ => continue,
        };
        let line = *line as usize;
        match &mut found {
            Some((same, lines)) if Arc::ptr_eq(same, paragraph) => lines.end = line + 1,
            _ => {
                if let Some((paragraph, lines)) = found.replace((paragraph, line..line + 1)) {
                    paragraph.report_lines(lines, tree, services)?;
                }
            }
        }
    }
    match found {
        Some((paragraph, lines)) => paragraph.report_lines(lines, tree, services),
        None => Ok(()),
    }
}

/// Reports what is wrong in the containers with an absolute position at these boxes.
fn report_placed(
    list: &List<BlockItem>,
    boxes: Range<usize>,
    tree: &FoTree,
    services: Services<'_>,
) -> Result<()> {
    let items = boxes.filter_map(|number| list.get(number));
    for item in items {
        for placed in &item.payload.placed {
            placed.report(tree, services)?;
        }
        for float in item.payload.beside.iter().flat_map(|beside| &beside.floats) {
            float.viewport.report(float.viewport.size, tree, services)?;
        }
    }
    Ok(())
}

fn last_box(list: &List<BlockItem>) -> Option<&BlockItem> {
    let last = list.len().checked_sub(1)?;
    list.get(last).map(|item| &item.payload)
}

/// Border and padding at the before and the after edge of a block, with percentages
/// of the width `base`
pub(super) fn block_edges(style: &ComputedStyle, base: Length) -> [Edge; 2] {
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
