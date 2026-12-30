//! Boxes from formatting objects, on demand
//!
//! What the source does is a sequence of steps. Each of them depends only on
//! itself, the width and what is open, so that those of the last boxes can be done
//! again when the content goes on at another width. The text is neither collected nor
//! shaped a second time then, and nothing is reported twice.

mod again;
mod beside;
mod changing;
mod made;
mod notes;
mod report;
mod row;
mod section;
mod table;
pub(in crate::flow) mod window;

use super::table::Table;
use super::viewport::is_from_right;
use super::{list, viewport};
use super::{Anchor, BlockItem, BlockSource, Bound, BoxContent, Measure, Progress};
use crate::flow::build::work;
use crate::flow::element::{Elastic, List};
use crate::flow::frame::{between, too_few_lines, Frame, FrameKind, Repeat};
use crate::flow::inline::breaker::LineFormat;
use crate::flow::inline::collect::{Collected, Collector};
use crate::flow::inline::items::Paragraph;
use crate::flow::inline::metrics::BlockLines;
use crate::flow::page::inserts::Note;
use crate::flow::tree::{anchors_of_all, initial_property_set, Visit, Walk};
use crate::flow::unsupported::is_reported;
use crate::flow::{keeps_all, LayoutContext, Mpt};
use again::Rest;
use beside::{Floats, SideFloat, Waiting};
pub use changing::{height as table_end_height, Changing, OnePage};
use fop_context::{Event, Severity};
use fop_core::{ComputedStyle, FoNode, FoNodeData, FoTree, NodeId, Result};
use fop_types::NumberSet;
use fop_types::{DiagnosticCode, Length};
pub(super) use made::block_edges;
use made::{table_room, Block, Inside, Made, Open};
pub(in crate::flow) use notes::distance;
use notes::Away;
pub use report::report_lines;
use row::Row;
pub use row::{CellEdge, CellSpace, RowLayout};
use std::collections::VecDeque;
use std::iter::successors;
use std::ops::Range;
use std::rc::Rc;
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
    /// The footnotes and before-floats since the last box
    cited: Vec<Arc<Note>>,
    /// If this is the flow, the content of those that are in its list
    away: Option<Box<Away<'t>>>,
    /// Whether a part begins with the next box
    is_fresh: bool,
}

/// Text of the innermost block
#[derive(Clone, Debug)]
struct Text<'t> {
    collected: Collected,
    /// The same text as the first line of its block has it, if that has properties of its own
    first_line: Option<Rc<Collected>>,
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

impl Text<'_> {
    /// Its first line, if that has properties of its own and is still to come
    fn first_line(&self) -> Option<&Rc<Collected>> {
        self.first_line.as_ref().filter(|_| self.from.is_none())
    }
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
    /// Goes on in another reference-area, with this for the flow itself.
    Section(Arc<Block>),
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
    cited: Vec<Arc<Note>>,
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
            spans: false,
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
            cited: Vec::new(),
            away: None,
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
        if self.surroundings.has_columns {
            self.enter_section(id, node, out, cx)?;
        }
        match &node.data {
            // The body of a footnote is only here if it has no other place.
            FoNodeData::Block | FoNodeData::FootnoteBody => {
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
        if !is_reported(&node.data) {
            cx.services.ctx.report(event)?;
        }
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
            spans: around.is_some_and(|around| around.spans),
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
            Step::Section(root) => self.change_section(root, out),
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
        let set = Some(open.block.node).filter(|_| is_indented);
        let set = set.and_then(|block| initial_property_set(self.walk.tree(), block));
        let walk = &mut self.walk;
        let (collected, first_line) = match set {
            Some(set) => {
                let sources = &mut cx.sources();
                let paragraph = collector.paragraph_with_first_line(set, walk, sources)?;
                let is_block = matches!(walk.peek(), Some(Visit::Enter(..)));
                let is_empty = paragraph.as_ref().is_none_or(|(_, first)| first.is_none());
                if is_block && is_empty {
                    report_first_line(walk.tree(), set, cx)?;
                }
                paragraph.unzip()
            }
            None => (collector.paragraph(walk, &mut cx.sources())?, None),
        };
        let Some(collected) = collected else {
            return Ok(None);
        };
        let floats = self.side_floats(&collected.floats, cx)?;
        Ok(Some(Box::new(Text {
            collected,
            first_line: first_line.flatten().map(Rc::new),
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
        // What is cited in a header or footer counts where that is for the first time.
        self.cited.extend(cited_in(repeat[0].as_deref()));
        let footer = repeat[1].as_deref().filter(|footer| footer.at_breaks);
        self.cited.extend(cited_in(footer));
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
        let footer = block.made.frame.repeat[1].as_deref();
        let footer = footer.filter(|footer| !footer.at_breaks);
        if let Some(last) = out.last_payload_mut() {
            last.notes.extend(cited_in(footer));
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
        let starts: NumberSet<Anchor> = anchors.iter().copied().filter(Anchor::is_start).collect();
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
            cited: self.cited.clone(),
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
        format.overhang = label_separation(self.walk.tree(), &frame, open.made.full);
        let (orphans, widows) = (style.stacking.orphans, style.stacking.widows);
        let lines = BlockLines::new(cx.ids.styles.metrics(cx.services.fonts, &style), &style);

        if self.is_beside(&text) {
            return self.text_beside(text, (format, &lines), (len, before), out, cx);
        }

        let mut next = None;
        // The lines that are not in `paragraph`, or fewer
        let mut others = 0;
        let paragraph = if let Some(first) = text.first_line().cloned() {
            let mut paragraph = Paragraph::new(&first, cx.services, format.narrowest())?;
            paragraph.break_lines(&lines, &format);
            let offset = paragraph.after_first_line(&text.collected.text);
            paragraph.lines.truncate(1);
            next = offset.map(|offset| Text {
                from: Some((offset, 1)),
                ..text.clone()
            });
            others = u32::from(next.is_some());
            paragraph
        } else if let Some(from) = text.from {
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
        let mut notes = std::mem::take(&mut self.cited);
        match &content {
            BoxContent::Line { paragraph, line } => {
                notes.extend(paragraph.line_notes(*line as usize).cloned());
            }
            BoxContent::Viewport(viewport) => {
                let list = &viewport.list;
                notes.extend(list.notes_in(0..list.len()).cloned());
            }
            BoxContent::Cut { .. } | BoxContent::Empty => {}
        }
        let mut payload = BlockItem {
            empty: std::mem::take(&mut self.empty),
            placed: self.take_placed(&anchors),
            anchors,
            notes,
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
        let nodes: NumberSet<Anchor> = anchors.iter().map(|bound| bound.anchor).collect();
        let is_here =
            |floating: &mut Rc<Floating<'t>>| nodes.contains(&Anchor::Placed(floating.node()));
        let here = self.floating.extract_if(.., is_here);
        here.map(|floating| floating.made()).collect()
    }

    /// Closes the list.
    #[inline(never)]
    fn finish(&mut self, out: &mut List<BlockItem>) {
        let (start, before) = (out.len(), self.before());
        self.end_section(out);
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
            last.notes.append(&mut self.cited);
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
}

/// How a block limits its lines, without `text-indent`
fn line_format(style: &ComputedStyle, width: Mpt) -> LineFormat {
    let end_indent = style.text.last_line_end_indent;
    LineFormat {
        width,
        indent: 0,
        end_indent: end_indent.resolve(Length::from_mpt(width)).to_mpt(),
        displaced: 0,
        overhang: 0,
    }
}

/// The room between a list item label around `frame` and the body beside it, as far as it is
/// the `provisional-label-separation`. A number that needs a little of it is better than one
/// that is broken. Percentages of both properties are those of `column`, the reference area,
/// as `label-end()` and `body-start()` have them.
fn label_separation(tree: &FoTree, frame: &Frame, column: Mpt) -> Mpt {
    let around = successors(Some(frame), |frame| frame.parent.as_deref());
    // Another area has edges of its own.
    let mut around = around.take_while(|around| around.within.is_none());
    let Some(label) = around.find(|frame| frame.kind == FrameKind::ListPart) else {
        return 0;
    };
    let is_label = |node: &FoNode| matches!(node.data, FoNodeData::ListItemLabel);
    if !tree.get(label.node).is_some_and(is_label) {
        return 0;
    }
    let lists = &label.style.stacking;
    let column = Length::from_mpt(column);
    let separation = lists.provisional_label_separation.resolve(column);
    let distance = lists.provisional_distance_between_starts.resolve(column);
    let (separation, body) = (separation.to_mpt(), label.inline.start + distance.to_mpt());
    (body - label.inline.end).clamp(0, separation.max(0))
}

/// Reports an `fo:initial-property-set` whose block has no line before the first block in it.
#[inline(never)]
fn report_first_line(tree: &FoTree, set: NodeId, cx: &LayoutContext<'_>) -> Result<()> {
    let Some(node) = tree.get(set) else {
        return Ok(());
    };
    let message = "fo:initial-property-set: this formatting object has no effect on a block \
                   that begins with another one";
    let event = Event::new(
        DiagnosticCode::UnsupportedElement.event_id(),
        Severity::Warning,
        message,
    );
    let event = event.with_param("element", node.data.element_name());
    Ok(cx.services.ctx.report(event.at(node.location))?)
}

/// What is bound to a paragraph without text: the anchors of all inlines around the
/// pieces, but of each of them once
fn anchors_of(collected: &Collected) -> Vec<Anchor> {
    let mut anchors = Vec::new();
    let mut known = NumberSet::default();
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

/// What is cited in a table header or footer
fn cited_in(repeat: Option<&Repeat>) -> impl Iterator<Item = Arc<Note>> + '_ {
    let content = repeat.map(|repeat| &repeat.content).into_iter();
    content.flat_map(|content| content.notes_in(0..content.len()).cloned())
}

fn last_box(list: &List<BlockItem>) -> Option<&BlockItem> {
    let last = list.len().checked_sub(1)?;
    list.get(last).map(|item| &item.payload)
}
