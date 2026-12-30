//! Making content again from a place on, usually at another width

use super::super::{Anchor, BlockItem, BlockSource, Bound, Measure, Progress, Resume};
use super::{
    bound_after, line_format, Before, Block, Done, Floating, FlowSource, Made, Open, Step,
    COUNTED_LINES,
};
use crate::flow::build::work;
use crate::flow::element::List;
use crate::flow::frame::{Frame, FrameId};
use crate::flow::inline::breaker::{Inset, LineFormat};
use crate::flow::inline::collect::Collected;
use crate::flow::inline::items::{Paragraph, ParagraphText};
use crate::flow::inline::metrics::BlockLines;
use crate::flow::page::inserts::InsertAt;
use crate::flow::style::font_request;
use crate::flow::{LayoutContext, Mpt};
use crate::Services;
use fop_core::{FopError, Result};
use std::collections::HashMap;
use std::sync::Arc;

/// The rest of a paragraph after a page break
pub(super) struct Rest<'r> {
    pub(super) text: &'r Collected,
    /// Its first byte and the number of lines before it
    pub(super) from: (u32, u32),
    pub(super) format: LineFormat,
    pub(super) lines: &'r BlockLines,
}

impl Rest<'_> {
    /// Whether there are `most` lines, if there are at least `counted`: the lower of the
    /// two if not. Every line has a byte; more than [`COUNTED_LINES`] are not made only to
    /// find out how they compare with `widows`.
    pub(super) fn at_least(&self, counted: u32, most: u32) -> u32 {
        let bytes = self.text.text.shaped.text().len();
        if bytes.saturating_sub(self.from.0 as usize) < most as usize {
            counted.min(most)
        } else {
            most.max(counted)
        }
    }

    /// Its first lines: at least `most` and, unless it ends before, `spare` more. Tells
    /// whether they are all.
    pub(super) fn lines(
        &self,
        most: u32,
        spare: u32,
        services: Services<'_>,
    ) -> Result<(Paragraph, bool)> {
        self.lines_beside(most, spare, &[], services)
    }

    /// The same with floats beside the first of them
    pub(super) fn lines_beside(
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

impl<'t> FlowSource<'t> {
    /// Makes the frames of the blocks that are open before a step, at the present width.
    #[inline(never)]
    pub(super) fn restore(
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
        self.cited = before.cited;
        self.wait(floats, &mut known, out, cx)
    }

    /// The frames of those of the blocks without content that are in front of `block`, where
    /// that begins
    pub(super) fn empty_before(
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
    pub(super) fn remake(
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

impl<'t> FlowSource<'t> {
    /// Does the next steps, until there is another box.
    fn add_boxes(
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
        let boxes = out.len();
        let progress = self.add_boxes(len, out, cx)?;
        self.number_notes(boxes, len, out, cx)?;
        Ok(progress)
    }

    fn fit_inserts(
        &mut self,
        from: [InsertAt; 2],
        width: Mpt,
        lens: [Mpt; 2],
        cx: &mut LayoutContext<'_>,
    ) -> Result<()> {
        self.fit_notes(from, width, lens, cx)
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
            before.cited.clear();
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
        let (style, fonts) = (&block.style, cx.services.fonts);
        let metrics = fonts.primary_metrics(&font_request(style), style.font.size);
        let rest = Rest {
            text: &text.collected,
            from: (at.offset, at.lines_before),
            format: line_format(&block.style, block.width(measure)),
            lines: &BlockLines::new(metrics, style),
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
