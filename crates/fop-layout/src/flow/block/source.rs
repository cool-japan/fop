//! Boxes from formatting objects, on demand
//!
//! What the source does is a sequence of steps. Each of them depends only on
//! itself, the width and what is open, so that those of the last boxes can be done
//! again when the content goes on at another width. The text is neither collected nor
//! shaped a second time then, and nothing is reported twice.

use super::{float, list, table, viewport};
use super::{Anchor, BlockItem, BlockSource, Bound, BoxContent, Measure, Progress, Resume};
use crate::flow::build::work;
use crate::flow::element::{Elastic, Item, Joint, List};
use crate::flow::frame::{
    between, too_few_lines, Between, Case, Edge, Frame, FrameId, FrameKind, SpaceSpec,
};
use crate::flow::inline::breaker::LineFormat;
use crate::flow::inline::collect::{Collected, Collector};
use crate::flow::inline::items::Paragraph;
use crate::flow::inline::metrics::BlockLines;
use crate::flow::style::{inline_edges, space_spec};
use crate::flow::tree::{anchors, anchors_within, Visit, Walk};
use crate::flow::{LayoutContext, Mpt};
use crate::Services;
use fop_context::{Event, Severity};
use fop_core::style::{Conditionality, Keep, LengthConditional};
use fop_core::{ComputedStyle, FoNode, FoNodeData, FoTree, FopError, NodeId, Result};
use fop_types::{DiagnosticCode, Length};
use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::sync::Arc;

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
    pub(super) walk: Walk<'t>,
    /// One for the flow and for each block that has begun in the walk
    collectors: Vec<Collector>,
    measure: Measure,
    /// The flow itself, and the blocks in it that have begun
    open: Vec<Open>,
    /// The empty blocks since the last box
    empty: Vec<Arc<Frame>>,
    /// The same blocks at any width
    empty_blocks: Vec<Arc<Block>>,
    /// What is bound to them and to paragraphs without text
    anchors: Vec<Bound>,
    /// The empty blocks that have got a box in the present step
    alone: Vec<FrameId>,
    /// The steps from which the last boxes come
    done: VecDeque<Done>,
    /// Steps that come before those of the walk
    again: VecDeque<Step>,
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
}

/// The frame of a block at one width
#[derive(Clone, Debug)]
struct Made {
    frame: Arc<Frame>,
    /// The width of its content
    width: Mpt,
}

/// A block that has begun
#[derive(Debug)]
struct Open {
    block: Arc<Block>,
    made: Made,
    /// Whether nothing is in it, so that its text begins with `text-indent` (7.16.11)
    at_start: bool,
    /// Whether there is a box in it
    has_box: bool,
    /// Whether there is an empty block in it
    has_empty: bool,
    /// The number of empty blocks before it since the last box
    empty_before: usize,
}

/// Text of the innermost block
#[derive(Clone, Debug)]
struct Text {
    collected: Collected,
    /// Whether it begins with `text-indent`
    is_indented: bool,
    /// The byte where the next line begins and the number of lines before it, if some
    /// lines are done
    from: Option<(u32, u32)>,
}

/// Something that the source does
#[derive(Debug)]
enum Step {
    Begin(Arc<Block>),
    /// Ends the innermost block.
    End,
    Text(Text),
    /// An object that is left out leaves its ids.
    LeaveOut(Vec<Anchor>),
    /// Closes the list.
    Finish,
}

/// A step that has been done
#[derive(Debug)]
struct Done {
    step: Step,
    /// The boxes that come from it
    boxes: Range<usize>,
    /// What was there before, if there are any
    before: Option<Before>,
    /// The empty blocks that have the first of the boxes
    alone: Vec<FrameId>,
}

/// The state of the source without what depends on the width
#[derive(Debug)]
struct Before {
    innermost: Option<Arc<Block>>,
    empty: Vec<Arc<Block>>,
    anchors: Vec<Bound>,
}

/// Frees the blocks around it one after the other, as [`Frame`] does.
impl Drop for Block {
    fn drop(&mut self) {
        let mut next = self.around.take();
        while let Some(mut block) = next.and_then(Arc::into_inner) {
            next = block.around.take();
        }
    }
}

impl Block {
    /// Where its content begins and ends. Indents are measured from the reference-area
    /// to the content (4.4.1).
    fn content(&self, measure: Measure) -> Range<Mpt> {
        let column = Length::from_mpt(measure.column);
        if self.kind == FrameKind::Flow {
            return 0..measure.column;
        }
        let stacking = &self.style.stacking;
        let start = stacking.start_indent.resolve(column).to_mpt();
        start..measure.column - stacking.end_indent.resolve(column).to_mpt()
    }

    /// Makes its frame. `around` is that of the block around it.
    fn make(&self, tree: &FoTree, around: Option<&Made>, measure: Measure) -> Made {
        let content = self.content(measure);
        let width = content.end - content.start;
        let style = Arc::clone(&self.style);
        let Some(around) = around else {
            let mut frame = Frame::new(self.id, self.node, style, self.kind, None);
            frame.inline = content;
            frame.anchors = anchors(tree, self.node);
            let frame = frame.seal(Keep::default());
            return Made { frame, width };
        };
        let inline = self.inline.as_ref();
        let parent = inline.map(|inline| rehang(inline, &around.frame));
        let parent = parent.as_ref().unwrap_or(&around.frame);
        let mut frame = Frame::new(self.id, self.node, style, self.kind, Some(parent));
        let style = &self.style;
        let containing = Length::from_mpt(around.width);
        let [before, after] = inline_edges(style, containing);
        frame.inline = content.start - before.len()..content.end + after.len();
        let margin = &style.margin;
        frame.space =
            [margin.space_before, margin.space_after].map(|space| space_spec(&space, containing));
        frame.edge = block_edges(style, containing);
        frame.keep_next = style.breaks.keep_with_next;
        frame.keep_previous = style.breaks.keep_with_previous;
        frame.break_before = style.breaks.before.into();
        frame.break_after = style.breaks.after.into();
        frame.anchors = anchors(tree, self.node);
        let frame = frame.seal(style.stacking.keep_together);
        Made { frame, width }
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
            has_box: false,
            has_empty: false,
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
        });
        let made = block.make(tree, None, measure);
        let base = Length::from_mpt(made.width);
        Self {
            walk: Walk::inside(tree, flow),
            collectors: vec![Collector::new((flow, style), Some(&made.frame), base)],
            measure,
            open: vec![Open::new(block, made)],
            empty: Vec::new(),
            empty_blocks: Vec::new(),
            anchors: Vec::new(),
            alone: Vec::new(),
            done: VecDeque::new(),
            again: VecDeque::new(),
        }
    }

    /// Lays out a block-level object whose [`Visit::Enter`] has been taken.
    fn object(
        &mut self,
        id: NodeId,
        node: &'t FoNode,
        out: &mut List<BlockItem>,
        cx: &mut LayoutContext<'_>,
    ) -> Result<()> {
        match &node.data {
            FoNodeData::Block => {
                self.enter(id, node, FrameKind::Block, cx);
                Ok(())
            }
            FoNodeData::ListBlock => list::list_block(self, id, node, out, cx),
            FoNodeData::Table | FoNodeData::TableAndCaption => {
                table::table(self, id, node, out, cx)
            }
            FoNodeData::BlockContainer => viewport::block_container(self, id, node, out, cx),
            // Collectors take the floats in and before the text of a block.
            FoNodeData::Float => float::float(self, id, node, out, cx),
            _ => self.leave_out(id, node, "this formatting object is not laid out yet", cx),
        }
    }

    /// Reports an object and goes on behind it. A link to it leads to what follows it.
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
        self.leave_ids([anchors(tree, id), anchors_within(tree, id)].concat());
        self.walk.skip_content();
        self.walk.next();
        Ok(())
    }

    /// Begins a block or another object with the spaces, borders, indents, breaks and
    /// keeps of a block. Its content is laid out inside of it until [`Self::leave`].
    pub(super) fn enter(
        &mut self,
        id: NodeId,
        node: &'t FoNode,
        kind: FrameKind,
        cx: &mut LayoutContext<'_>,
    ) {
        let style = Arc::clone(self.walk.style(id, node));
        let around = self.collectors.last();
        let link = around.and_then(|around| around.link(self.walk.tree()));
        let inline = around.and_then(Collector::frame);
        let inline = inline.filter(|frame| frame.kind == FrameKind::Inline);
        self.begin(Arc::new(Block {
            id: cx.ids.assign(),
            node: id,
            kind,
            style: Arc::clone(&style),
            inline: inline.cloned(),
            around: self.open.last().map(|open| Arc::clone(&open.block)),
        }));
        let made = self.open.last().map(|open| &open.made);
        let base = Length::from_mpt(made.map_or(0, |made| made.width));
        let frame = made.map(|made| &made.frame);
        let collector = Collector::new((id, style), frame, base);
        self.collectors.push(collector.with_link(link));
    }

    /// Ends the innermost block. One without any content has a box only if it has a
    /// border or padding.
    pub(super) fn leave(&mut self, out: &mut List<BlockItem>) {
        self.collectors.pop();
        self.end(out);
    }

    /// Does a step that has been made before.
    fn repeat(
        &mut self,
        step: Step,
        len: Mpt,
        out: &mut List<BlockItem>,
        cx: &LayoutContext<'_>,
    ) -> Result<Progress> {
        match step {
            Step::Begin(block) => self.begin(block),
            Step::End => self.end(out),
            Step::Text(text) => self.text(text, len, out, cx)?,
            Step::LeaveOut(anchors) => self.leave_ids(anchors),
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
        if let (Some(collector), Some(open)) = (self.collectors.last_mut(), self.open.last()) {
            // The width can have changed since the collector was made.
            collector.resize(&open.made.frame, Length::from_mpt(open.made.width));
            let is_indented = open.at_start;
            let found = collector.paragraph(&mut self.walk, &mut cx.sources())?;
            if let Some(collected) = found {
                let text = Text {
                    collected,
                    is_indented,
                    from: None,
                };
                self.text(text, len, out, cx)?;
            }
        }
        match self.walk.next() {
            Some(Visit::Enter(id, node)) => self.object(id, node, out, cx)?,
            Some(Visit::Leave(..)) => self.leave(out),
            None => {
                self.finish(out);
                return Ok(Progress::Finished);
            }
        }
        Ok(Progress::More)
    }

    fn begin(&mut self, block: Arc<Block>) {
        // Text after a block is never the first line of the block around it.
        let around = self.open.last_mut().map(|around| {
            around.at_start = false;
            &around.made
        });
        let made = block.make(self.walk.tree(), around, self.measure);
        self.open.push(Open {
            empty_before: self.empty.len(),
            ..Open::new(Arc::clone(&block), made)
        });
        self.log(Step::Begin(block), 0..0, None);
    }

    fn end(&mut self, out: &mut List<BlockItem>) {
        let start = out.len();
        let has_box = self
            .open
            .last()
            .is_some_and(|open| !open.has_box && open.has_edge());
        let before = has_box.then(|| self.before());
        let Some(block) = self.open.pop() else {
            return;
        };
        let has_edge = block.has_edge();
        let frame = block.made.frame;
        if !block.has_box && has_edge {
            self.push(out, Elastic::ZERO, frame, BoxContent::Empty, None);
        } else {
            if block.has_box || block.has_empty {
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
            if !block.has_box {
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
            around.has_box |= block.has_box || has_edge;
            around.has_empty = true;
        }
        self.log(Step::End, start..out.len(), before);
    }

    fn leave_ids(&mut self, anchors: Vec<Anchor>) {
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
    fn before(&self) -> Before {
        Before {
            innermost: self.open.last().map(|open| Arc::clone(&open.block)),
            empty: self.empty_blocks.clone(),
            anchors: self.anchors.clone(),
        }
    }

    fn log(&mut self, step: Step, boxes: Range<usize>, before: Option<Before>) {
        self.done.push_back(Done {
            step,
            boxes,
            before,
            alone: std::mem::take(&mut self.alone),
        });
    }

    /// Forgets the steps whose boxes are final.
    fn forget(&mut self, out: &List<BlockItem>) {
        // Steps without boxes are done again only after others.
        let is_final = |done: &Done| {
            let last = done.boxes.clone().next_back();
            last.is_none_or(|last| out.get(last).is_none())
        };
        while self.done.front().is_some_and(is_final) {
            self.done.pop_front();
        }
    }

    /// Makes boxes from lines of the innermost block. If the text goes on after a page
    /// break, these are the lines for about `len`, and another step has the others.
    fn text(
        &mut self,
        text: Text,
        len: Mpt,
        out: &mut List<BlockItem>,
        cx: &LayoutContext<'_>,
    ) -> Result<()> {
        if text.collected.text.is_empty() {
            self.bind(&anchors_of(&text.collected));
            self.log(Step::Text(text), 0..0, None);
            return Ok(());
        }
        let (start, before) = (out.len(), self.before());
        if text.from.is_none() {
            let ended: Vec<Anchor> = text.collected.text.ended.iter().copied().collect();
            self.bind(&ended);
        }
        let around = self.open.len().checked_sub(2);
        let around = around.and_then(|around| self.open.get(around));
        let around = around.map_or(0, |around| around.made.width);
        let Some(open) = self.open.last_mut() else {
            return Ok(());
        };
        open.has_box = true;
        open.at_start = false;
        let style = Arc::clone(&open.block.style);
        let frame = Arc::clone(&open.made.frame);
        let mut format = line_format(&style, open.made.width);
        let (orphans, widows) = (style.stacking.orphans, style.stacking.widows);
        let lines = BlockLines::new(cx.services.fonts, &style);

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
            if text.is_indented {
                let indent = style.text.indent.resolve(Length::from_mpt(around));
                format.indent = indent.to_mpt();
            }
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
            self.push(out, line.height, frame, content, Some((line.leading, few)));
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

    /// Adds a box of the innermost block, `frame`, with the empty blocks before it. For a
    /// line there is its half-leading, and whether a break before it leaves too few lines.
    fn push(
        &mut self,
        out: &mut List<BlockItem>,
        len: Elastic,
        frame: Arc<Frame>,
        content: BoxContent,
        line: Option<([SpaceSpec; 2], bool)>,
    ) {
        self.separate_breaks(out, Some(&frame));
        self.push_box(out, len, frame, content, line);
    }

    /// Two breaks have a page between them, so that an empty block there gets a box.
    /// `next` is what follows the empty blocks.
    fn separate_breaks(&mut self, out: &mut List<BlockItem>, next: Option<&Arc<Frame>>) {
        let forced = |from: Option<&Arc<Frame>>, to: Option<&Arc<Frame>>| {
            between(from.map(|f| &**f), &[], to.map(|f| &**f)).forced_breaks() > 0
        };
        let empty = std::mem::take(&mut self.empty);
        work(empty.len());
        let mut waiting: Option<Arc<Frame>> = None;
        for frame in empty {
            let before = self.empty.last();
            let before = before.or(last_box(out).map(|item| &item.frame));
            if forced(before, Some(&frame)) {
                if let Some(alone) = waiting.replace(Arc::clone(&frame)) {
                    self.split_at(out, &alone);
                }
            }
            self.empty.push(frame);
        }
        // At the end of the flow, a break before an empty block makes a last page.
        let is_forced = next.map_or(!out.is_empty(), |_| forced(self.empty.last(), next));
        if let Some(alone) = waiting.filter(|_| is_forced) {
            self.split_at(out, &alone);
        }
    }

    /// Gives a box to one of the empty blocks. Those before it stay with it.
    fn split_at(&mut self, out: &mut List<BlockItem>, alone: &Arc<Frame>) {
        let at = self.empty.iter().position(|f| Arc::ptr_eq(f, alone));
        let Some(at) = at else {
            return;
        };
        let after = self.empty.split_off(at + 1);
        self.empty.pop();
        let later = bound_after(&mut self.anchors, at + 1);
        let frame = Arc::clone(alone);
        self.alone.push(frame.id);
        self.push_box(out, Elastic::ZERO, frame, BoxContent::Empty, None);
        self.empty = after;
        self.anchors = later;
    }

    fn push_box(
        &mut self,
        out: &mut List<BlockItem>,
        len: Elastic,
        frame: Arc<Frame>,
        content: BoxContent,
        line: Option<([SpaceSpec; 2], bool)>,
    ) {
        let few_lines = line.as_ref().is_some_and(|(_, few)| *few);
        let leading = line.map(|(leading, _)| leading);
        let previous = last_box(out);
        let around = between(previous.map(|p| &*p.frame), &self.empty, Some(&frame));
        let mut joint = around.joint(few_lines);
        let leading_before = previous.and_then(|item| item.content.leading());
        add_leading(&mut joint, &around, leading_before, leading);
        let payload = BlockItem {
            empty: std::mem::take(&mut self.empty),
            anchors: std::mem::take(&mut self.anchors),
            ..BlockItem::new(frame, content)
        };
        self.empty_blocks.clear();
        let item = Item {
            len,
            inserts: 0..0,
            payload,
        };
        out.push(joint, item);
    }

    /// Closes the list.
    fn finish(&mut self, out: &mut List<BlockItem>) {
        let (start, before) = (out.len(), self.before());
        self.separate_breaks(out, None);
        if out.is_empty() {
            // A flow without any content still has a page.
            if let Some(flow) = self.open.first() {
                let flow = Arc::clone(&flow.made.frame);
                self.push_box(out, Elastic::ZERO, flow, BoxContent::Empty, None);
            }
        }
        let joint = last_box(out).map(|previous| {
            let around = between(Some(&previous.frame), &self.empty, None);
            let mut joint = around.joint(false);
            add_leading(&mut joint, &around, previous.content.leading(), None);
            joint
        });
        self.empty_blocks.clear();
        if let (Some(joint), Some(last)) = (joint, out.last_payload_mut()) {
            last.trailing = std::mem::take(&mut self.empty);
            let anchors = std::mem::take(&mut self.anchors).into_iter();
            last.anchors.extend(anchors.map(|bound| Bound {
                at: Bound::AT_END,
                ..bound
            }));
            out.close(joint);
        }
        self.log(Step::Finish, start..out.len(), Some(before));
    }

    /// Makes the frames of the blocks that are open before a step, at the present width.
    fn restore(&mut self, before: Before) {
        let tree = self.walk.tree();
        let mut known: HashMap<FrameId, Made> = HashMap::new();
        let mut remake = |block: &Arc<Block>, measure| -> Vec<(Arc<Block>, Made)> {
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
                let new = block.make(tree, around.as_ref(), measure);
                known.insert(block.id, new.clone());
                around = Some(new.clone());
                made.push((block, new));
            }
            made
        };
        let open = before.innermost.iter();
        let open = open.flat_map(|block| remake(block, self.measure));
        self.open = open
            .map(|(block, made)| Open {
                // Something is in it, or the step knows better.
                at_start: false,
                ..Open::new(block, made)
            })
            .collect();
        for block in &before.empty {
            remake(block, self.measure);
        }
        let frames = before.empty.iter().filter_map(|block| {
            let made = known.get(&block.id)?;
            Some(Arc::clone(&made.frame))
        });
        self.empty = frames.collect();
        self.empty_blocks = before.empty;
        self.anchors = before.anchors;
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
        }
        Ok(Progress::More)
    }

    fn resume(&mut self, at: &Resume, measure: Measure) -> Result<()> {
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
        let mut again: VecDeque<Step> = later.into_iter().map(|done| done.step).collect();
        again.append(&mut self.again);
        self.again = again;

        let Some(mut before) = done.before else {
            return unknown();
        };
        let given = at.joint - done.boxes.start;
        if let Some(last) = given.checked_sub(1) {
            // The empty blocks up to the box before have been in it.
            let last = done.alone.get(last);
            let last = last.and_then(|id| before.empty.iter().position(|b| b.id == *id));
            match last {
                Some(at) => {
                    before.empty.drain(..=at);
                    before.anchors = bound_after(&mut before.anchors, at + 1);
                }
                None => {
                    before.empty.clear();
                    before.anchors.clear();
                }
            }
        }
        self.restore(before);
        let mut step = done.step;
        if let Step::Text(text) = &mut step {
            if given > done.alone.len() {
                text.from = Some((at.offset, at.lines_before));
            }
            // The rest of it has steps of its own if it was long.
            let goes_on = |step: &Step| match step {
                Step::Text(rest) => Arc::ptr_eq(&rest.collected.text, &text.collected.text),
                _ => false,
            };
            while self.again.front().is_some_and(goes_on) {
                self.again.pop_front();
            }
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
        let content = block.content(measure);
        let rest = Rest {
            text: &text.collected,
            from: (at.offset, at.lines_before),
            format: line_format(&block.style, content.end - content.start),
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
        let count = Mpt::from(most) + Mpt::from(spare);
        let mut len = (count + 1).saturating_mul(self.format.width.max(1));
        loop {
            let width = self.format.narrowest();
            let rest = Paragraph::rest(self.text, services, width, self.from, len)?;
            let (mut paragraph, complete) = rest;
            paragraph.break_lines(self.lines, &self.format);
            if complete || paragraph.lines.len() as Mpt >= count {
                return Ok((paragraph, complete));
            }
            // Lines that end early, or a font without widths
            len = len.saturating_mul(2);
        }
    }
}

/// How a block limits its lines, without `text-indent`
fn line_format(style: &ComputedStyle, width: Mpt) -> LineFormat {
    let end_indent = style.text.last_line_end_indent;
    LineFormat {
        width,
        indent: 0,
        end_indent: end_indent.resolve(Length::from_mpt(width)).to_mpt(),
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
    for number in joints {
        let Some(BoxContent::Line { paragraph, line }) =
            list.get(number).map(|item| &item.payload.content)
        else {
            continue;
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

fn last_box(list: &List<BlockItem>) -> Option<&BlockItem> {
    let last = list.len().checked_sub(1)?;
    list.get(last).map(|item| &item.payload)
}

/// Adds the half-leading of the lines around a joint that is no part of them.
fn add_leading(
    joint: &mut Joint,
    around: &Between<'_>,
    before: Option<[SpaceSpec; 2]>,
    after: Option<[SpaceSpec; 2]>,
) {
    let spaces = before.iter().chain(&after).flatten();
    if spaces.into_iter().all(|space| space.len == Elastic::ZERO) {
        return;
    }
    let add = |len: &mut Elastic, case| {
        let spaces = around.leading(case, before.map(|b| b[1]), after.map(|a| a[0]));
        spaces.into_iter().for_each(|space| *len += space);
    };
    add(&mut joint.none, Case::None);
    add(&mut joint.before, Case::Before);
    add(&mut joint.after, Case::After);
}

/// Border and padding at the before and the after edge of a block, with percentages
/// of the width `base`
fn block_edges(style: &ComputedStyle, base: Length) -> [Edge; 2] {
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
