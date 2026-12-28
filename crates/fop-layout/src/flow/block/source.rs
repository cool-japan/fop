//! Boxes from formatting objects, on demand

use super::{float, list, table, viewport};
use super::{Anchor, BlockItem, BlockSource, BoxContent, Measure, Progress, Resume};
use crate::flow::build::work;
use crate::flow::element::{Elastic, Item, Joint, List};
use crate::flow::frame::{
    between, too_few_lines, Between, Case, Edge, Frame, FrameKind, SpaceSpec,
};
use crate::flow::inline::breaker::LineFormat;
use crate::flow::inline::collect::{Collected, Collector};
use crate::flow::inline::items::Paragraph;
use crate::flow::inline::metrics::BlockLines;
use crate::flow::style::{inline_edges, space_spec};
use crate::flow::tree::{anchors, Visit, Walk};
use crate::flow::{LayoutContext, Mpt};
use fop_context::{Event, Severity};
use fop_core::style::{Conditionality, Keep, LengthConditional};
use fop_core::{ComputedStyle, FoNode, FoNodeData, FoTree, NodeId, Result};
use fop_types::{DiagnosticCode, Length};
use std::collections::HashSet;
use std::sync::Arc;

/// The content of an `fo:flow` as boxes: lines of text in blocks of any depth
///
/// The blocks that have begun are on a stack of its own, so that the depth of the
/// document does not matter. Other block-level objects have a function in a file of
/// their own, which gets the source with the walk inside of the object.
#[derive(Debug)]
pub struct FlowSource<'t> {
    pub(super) walk: Walk<'t>,
    measure: Measure,
    /// The flow itself, and the blocks in it that have begun
    open: Vec<Open>,
    /// Where the last box is; `None` before the first one
    previous: Option<Previous>,
    /// The empty blocks since then
    empty: Vec<Arc<Frame>>,
    /// What is bound to them and to paragraphs without text
    anchors: Vec<Anchor>,
}

/// A block that has begun
#[derive(Debug)]
struct Open {
    collector: Collector,
    style: Arc<ComputedStyle>,
    frame: Arc<Frame>,
    /// The width of its content
    width: Mpt,
    /// `text-indent`, until something is in the block (7.16.11)
    indent: Mpt,
    /// Whether there is a box in it
    has_box: bool,
    /// Whether there is an empty block in it
    has_empty: bool,
}

/// The last box
#[derive(Debug)]
struct Previous {
    frame: Arc<Frame>,
    /// The half-leading of a line
    leading: Option<[SpaceSpec; 2]>,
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
        let id = cx.ids.assign();
        let mut frame = Frame::new(id, flow, Arc::clone(&style), FrameKind::Flow, None);
        frame.inline = 0..measure.column;
        frame.anchors = anchors(tree, flow);
        let frame = frame.seal(Keep::default());
        let base = Length::from_mpt(measure.column);
        let block = (flow, Arc::clone(&style));
        Self {
            walk: Walk::inside(tree, flow),
            measure,
            open: vec![Open {
                collector: Collector::new(block, Some(&frame), base),
                style,
                frame,
                width: measure.column,
                indent: 0,
                has_box: false,
                has_empty: false,
            }],
            previous: None,
            empty: Vec::new(),
            anchors: Vec::new(),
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
        self.anchors.extend(anchors(self.walk.tree(), id));
        self.walk.skip_content();
        self.walk.next();
        if let Some(block) = self.open.last_mut() {
            block.indent = 0;
        }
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
        let Some(around) = self.open.last_mut() else {
            return;
        };
        // Text after a block is never the first line of the block around it.
        around.indent = 0;
        let containing = Length::from_mpt(around.width);
        let column = Length::from_mpt(self.measure.column);

        let parent = around.collector.frame();
        let link = around.collector.link(self.walk.tree());
        let number = cx.ids.assign();
        let shared = Arc::clone(&style);
        let mut frame = Frame::new(number, id, shared, kind, parent);
        // Indents are measured from the reference-area to the content (4.4.1).
        let stacking = &style.stacking;
        let start = stacking.start_indent.resolve(column).to_mpt();
        let end = self.measure.column - stacking.end_indent.resolve(column).to_mpt();
        let [before, after] = inline_edges(&style, containing);
        frame.inline = start - before.len()..end + after.len();
        let margin = &style.margin;
        frame.space =
            [margin.space_before, margin.space_after].map(|space| space_spec(&space, containing));
        frame.edge = block_edges(&style, containing);
        frame.keep_next = style.breaks.keep_with_next;
        frame.keep_previous = style.breaks.keep_with_previous;
        frame.break_before = style.breaks.before.into();
        frame.break_after = style.breaks.after.into();
        frame.anchors = anchors(self.walk.tree(), id);
        let frame = frame.seal(stacking.keep_together);

        let width = end - start;
        let base = Length::from_mpt(width);
        let collector = Collector::new((id, Arc::clone(&style)), Some(&frame), base);
        let collector = collector.with_link(link);
        self.open.push(Open {
            collector,
            frame,
            width,
            indent: style.text.indent.resolve(containing).to_mpt(),
            style,
            has_box: false,
            has_empty: false,
        });
    }

    /// Ends the innermost block. One without any content has a box only if it has a
    /// border or padding.
    pub(super) fn leave(&mut self, out: &mut List<BlockItem>) {
        let Some(block) = self.open.pop() else {
            return;
        };
        let has_edge = block.frame.edge.iter().any(|edge| !edge.is_empty());
        if !block.has_box && has_edge {
            self.push(out, Elastic::ZERO, block.frame, BoxContent::Empty, None);
        } else if !block.has_box {
            // No box is inside of it, so nothing else leads to these.
            self.anchors.extend(&block.frame.anchors);
            if !block.has_empty {
                self.empty.push(block.frame);
            }
        }
        if let Some(around) = self.open.last_mut() {
            around.has_box |= block.has_box || has_edge;
            around.has_empty = true;
        }
    }

    /// Makes boxes from the lines of a paragraph of the innermost block.
    fn paragraph(
        &mut self,
        collected: &Collected,
        out: &mut List<BlockItem>,
        cx: &LayoutContext<'_>,
    ) -> Result<()> {
        if collected.text.is_empty() {
            // Those of all inlines around the pieces, but of each of them once
            let mut known = HashSet::new();
            for piece in &collected.text.pieces {
                let mut inlines = Vec::new();
                let mut next = Some(&piece.frame);
                while let Some(frame) = next.filter(|frame| known.insert(Arc::as_ptr(frame))) {
                    inlines.push(frame);
                    next = frame.around();
                }
                let inlines = inlines.into_iter().rev();
                self.anchors
                    .extend(inlines.flat_map(|frame| &frame.anchors));
            }
            return Ok(());
        }
        let Some(block) = self.open.last_mut() else {
            return Ok(());
        };
        block.has_box = true;
        let end_indent = block.style.text.last_line_end_indent;
        let format = LineFormat {
            width: block.width,
            indent: std::mem::take(&mut block.indent),
            end_indent: end_indent.resolve(Length::from_mpt(block.width)).to_mpt(),
        };
        let mut paragraph = Paragraph::new(collected, cx.services, format.narrowest())?;
        let lines = BlockLines::new(cx.services.fonts, &block.style);
        paragraph.break_lines(&lines, &format);
        paragraph.report_lines(cx.tree, cx.services)?;

        let frame = Arc::clone(&block.frame);
        let (orphans, widows) = (block.style.stacking.orphans, block.style.stacking.widows);
        let paragraph = Arc::new(paragraph);
        let count = paragraph.lines.len() as u32;
        for (number, line) in (0..count).zip(&paragraph.lines) {
            cx.services.ctx.checkpoint()?;
            let few = number > 0 && too_few_lines(number, count - number, orphans, widows);
            let content = BoxContent::Line {
                paragraph: Arc::clone(&paragraph),
                line: number,
            };
            let frame = Arc::clone(&frame);
            self.push(out, line.height, frame, content, Some((line.leading, few)));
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
            let before = before.or(self.previous.as_ref().map(|p| &p.frame));
            if forced(before, Some(&frame)) {
                if let Some(alone) = waiting.replace(Arc::clone(&frame)) {
                    self.split_at(out, &alone);
                }
            }
            self.empty.push(frame);
        }
        // At the end of the flow, a break before an empty block makes a last page.
        let is_forced = next.map_or(self.previous.is_some(), |_| forced(self.empty.last(), next));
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
        let frame = Arc::clone(alone);
        self.push_box(out, Elastic::ZERO, frame, BoxContent::Empty, None);
        self.empty = after;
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
        let previous = self.previous.as_ref();
        let around = between(previous.map(|p| &*p.frame), &self.empty, Some(&frame));
        let mut joint = around.joint(few_lines);
        add_leading(
            &mut joint,
            &around,
            previous.and_then(|p| p.leading),
            leading,
        );
        let payload = BlockItem {
            empty: std::mem::take(&mut self.empty),
            anchors: std::mem::take(&mut self.anchors),
            ..BlockItem::new(Arc::clone(&frame), content)
        };
        let item = Item {
            len,
            inserts: 0..0,
            payload,
        };
        out.push(joint, item);
        self.previous = Some(Previous { frame, leading });
    }

    /// Closes the list.
    fn finish(&mut self, out: &mut List<BlockItem>) {
        self.separate_breaks(out, None);
        if self.previous.is_none() {
            // A flow without any content still has a page.
            if let Some(flow) = self.open.first().map(|flow| Arc::clone(&flow.frame)) {
                self.push_box(out, Elastic::ZERO, flow, BoxContent::Empty, None);
            }
        }
        let Some(previous) = self.previous.as_ref() else {
            return;
        };
        let around = between(Some(&previous.frame), &self.empty, None);
        let mut joint = around.joint(false);
        add_leading(&mut joint, &around, previous.leading, None);
        if let Some(last) = out.last_payload_mut() {
            last.trailing = std::mem::take(&mut self.empty);
            last.anchors.append(&mut self.anchors);
        }
        out.close(joint);
    }
}

impl BlockSource for FlowSource<'_> {
    /// Adds one paragraph at a time, whatever length is asked for.
    fn more(
        &mut self,
        _len: Mpt,
        out: &mut List<BlockItem>,
        cx: &mut LayoutContext<'_>,
    ) -> Result<Progress> {
        let boxes = out.len();
        while out.len() == boxes {
            cx.services.ctx.checkpoint()?;
            work(1);
            if let Some(block) = self.open.last_mut() {
                let found = block
                    .collector
                    .paragraph(&mut self.walk, &mut cx.sources())?;
                if let Some(collected) = found {
                    self.paragraph(&collected, out, cx)?;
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
        }
        Ok(Progress::More)
    }

    /// Only the width changes: what has been laid out is not laid out again, so all
    /// parts of a flow need the same width for now.
    fn resume(&mut self, _at: &Resume, measure: Measure) {
        self.measure = measure;
    }

    /// Unknown before lines are made again at another width; the greatest number
    /// makes no break worse than it is.
    fn lines_after(&self, _at: &Resume, _measure: Measure, most: u32) -> u32 {
        most
    }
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
