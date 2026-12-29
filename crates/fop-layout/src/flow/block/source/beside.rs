//! Side floats in a flow, and the content beside them
//!
//! A float is painted with a box: that of the line where it is anchored, or the next one. Its
//! place counts from the end of the last box that there was before the first of the floats.
//! While floats go on, all spaces have their best length, so that the lines are where they
//! have been broken for.
//!
//! A page has room for the floats of all of its boxes. After a break beside a float the
//! content is made again without it.

use super::window::FloatWindow;
use super::{
    anchors_of, bound_after, last_box, Alone, Before, Block, FlowSource, Made, Rest, Step, Text,
    SPARE_LINES,
};
use crate::flow::block::float::{
    bottom, displacement, inset, next_end, place, Active, Beside, Column, Floated,
};
use crate::flow::block::viewport::Within;
use crate::flow::block::{BlockItem, BoxContent};
use crate::flow::element::{Elastic, List};
use crate::flow::frame::{
    between, too_few_lines, Between, Case, Frame, FrameId, FrameKind, MarkKind,
};
use crate::flow::inline::breaker::{Inset, LineFormat};
use crate::flow::inline::collect::FloatAt;
use crate::flow::inline::items::Paragraph;
use crate::flow::inline::metrics::BlockLines;
use crate::flow::tree::anchors;
use crate::flow::{LayoutContext, Mpt};
use fop_core::style::{Clear, Float, IntrusionDisplace};
use fop_core::{FoNodeData, NodeId, Result};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

/// After so many attempts to find the lines beside floats, they get only narrower.
const FREE_ATTEMPTS: usize = 4;
/// After so many more, they stay.
const MOST_ATTEMPTS: usize = 200;

/// A side float at any width
#[derive(Debug)]
pub(super) struct SideFloat<'t> {
    node: NodeId,
    kind: (Float, Clear),
    /// The block that it is anchored in
    around: Arc<Block>,
    window: RefCell<FloatWindow<'t>>,
}

impl SideFloat<'_> {
    /// Whether it is anchored inside of a block
    pub(super) fn is_in(&self, block: &Block) -> bool {
        self.around.is_in(block)
    }

    /// The container that is its reference-area, unless that is the outermost one
    fn container(&self) -> Option<FrameId> {
        self.around.container_in().map(|block| block.id)
    }
}

/// A float in front of the next box
#[derive(Clone, Debug)]
pub(super) struct Waiting<'t> {
    pub float: Rc<SideFloat<'t>>,
    /// How many of the blocks without content in front of that box are before it
    pub at: usize,
}

/// The same with the frame of the block that it is anchored in
#[derive(Clone, Debug)]
pub(super) struct Loose<'t> {
    float: Rc<SideFloat<'t>>,
    at: usize,
    frame: Arc<Frame>,
}

/// A float that has its place, but no box yet
#[derive(Clone, Debug)]
struct Laid<'t> {
    waits: Loose<'t>,
    active: Active,
    within: Option<Within>,
}

/// The floats that go on at the end of the list, and those that wait for a place
#[derive(Clone, Debug, Default)]
pub(super) struct Floats<'t> {
    /// The last box, if there is one
    tail: List<BlockItem>,
    /// Where it ends, or the top of the part
    end: Mpt,
    /// Whether a part begins after it
    is_start: bool,
    /// The floats in each reference-area that is open, the outermost one first
    areas: Vec<Vec<Active>>,
    /// Floats in front of the next box
    waiting: Vec<Loose<'t>>,
    laid: Vec<Laid<'t>>,
    /// Whether some of these have been placed for the start of a block around the next box.
    /// The spaces between the two are not the same at the start of a part.
    is_early: bool,
    /// Where blocks have to begin that clear floats, with the block around each of them
    floors: Vec<(Arc<Block>, Mpt)>,
    /// Whether a float or a block that one has displaced goes on after the last box
    goes_on: bool,
}

/// Whether a block is displaced as a whole
#[derive(Clone, Copy, PartialEq, Eq)]
enum Displaced {
    No,
    AsAWhole,
    /// It has no place beside floats.
    Never,
}

/// A line beside floats
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Slot {
    inset: Inset,
    /// Where it has to begin, because it has no room higher up
    floor: Option<Mpt>,
}

/// A reference-area that is open
#[derive(Clone, Copy, Debug)]
struct Spot {
    /// Its container; the outermost one has none.
    container: Option<FrameId>,
    width: Mpt,
    within: Option<Within>,
}

/// The place of a box
#[derive(Clone, Copy, Debug)]
pub(super) struct Settled {
    top: Mpt,
    /// The lowest end of the floats that are painted before it
    before: Option<Mpt>,
    /// How far those before it reach down below the last one
    below: Mpt,
    /// Whether it has another place after a break in front of it, whatever is there
    is_made_again: bool,
}

/// Lines with their places
struct Lines {
    paragraph: Arc<Paragraph>,
    /// How many of them are final if there is more text after them
    usable: usize,
    /// Whether they reach the end of the text
    is_complete: bool,
    /// The byte that follows them, if the paragraph does not have it
    next: Option<u32>,
    slots: Vec<Slot>,
}

impl Block {
    /// This block and those around it
    fn chain(self: &Arc<Self>) -> HashSet<FrameId> {
        let blocks = std::iter::successors(Some(self), |block| block.around.as_ref());
        blocks.map(|block| block.id).collect()
    }
}

/// The edges of the frames that begin at a joint inside of the block `around`
fn edges_in(around: &Arc<Block>, opening: &[&Frame]) -> Mpt {
    let outer = around.chain();
    let inner = opening.iter().filter(|frame| !outer.contains(&frame.id));
    inner.map(|frame| frame.edge[0].len()).sum()
}

impl<'t> Floats<'t> {
    /// At the end of a list, of which the last box is given
    fn new(tail: List<BlockItem>, is_start: bool, containers: usize) -> Self {
        Self {
            tail,
            is_start,
            areas: vec![Vec::new(); containers + 1],
            ..Self::default()
        }
    }

    /// The floats in the innermost reference-area
    fn active(&self) -> &[Active] {
        self.areas.last().map_or(&[], Vec::as_slice)
    }

    /// Where a box begins if nothing holds it up, and what is between it and the last one
    fn natural_top<'b>(&'b self, item: &'b BlockItem) -> (Mpt, Between<'b>) {
        let last = self.tail.len().checked_sub(1);
        let last = last.and_then(|last| self.tail.get(last));
        let between = between(
            last.map(|last| &*last.payload.frame),
            &item.empty,
            Some(&item.frame),
        );
        let joint = self.tail.joint_before(item, false);
        let distance = if self.is_start {
            joint.after
        } else {
            joint.none
        };
        (self.end + distance.opt, between)
    }

    /// Whether a page ends between the last box and another one in any case
    fn is_forced(&self, item: &BlockItem) -> bool {
        !self.is_start && self.natural_top(item).1.forced_breaks() > 0
    }

    /// The floats without a box, those that have a place first
    fn loose(&self) -> impl Iterator<Item = &Loose<'t>> {
        let laid = self.laid.iter().map(|laid| &laid.waits);
        laid.chain(&self.waiting)
    }

    /// If there is a page break between the last box and `next` or the end that has `least` of
    /// the [loose](Self::loose) floats in front of it or more, how many those are. `empty` are
    /// the blocks without content there.
    fn after_break<'l>(
        &'l self,
        empty: &'l [Arc<Frame>],
        next: Option<&'l Arc<Frame>>,
        least: usize,
    ) -> Option<usize> {
        let last = self.tail.len().checked_sub(1);
        let last = last.and_then(|last| self.tail.get(last));
        // Breaks of blocks that the last box is in are behind the start of the part as well.
        let mut before = last.map(|last| &*last.payload.frame);
        // The box, the blocks and the floats in their order. Without anything that has its
        // place in front of it, the first break is the one that the part begins with.
        let mut has_place = before.is_some() && !self.is_start;
        let mut is_break = |frame: &'l Arc<Frame>, is_float: bool| {
            let is_forced = between(before, &[], Some(frame)).forced_breaks() > 0;
            before = Some(frame);
            let is_break = is_forced && has_place;
            has_place |= is_forced || is_float;
            is_break
        };
        let mut waiting = self.loose().enumerate().peekable();
        waiting.peek()?;
        for (number, frame) in empty.iter().chain(next).enumerate() {
            while let Some((float, waits)) = waiting.next_if(|(_, waits)| waits.at <= number) {
                if is_break(&waits.frame, true) && float >= least {
                    return Some(float);
                }
            }
            if is_break(frame, false) {
                let later = waiting.peek().map(|(float, _)| *float);
                let later = later.unwrap_or_else(|| self.loose().count());
                if later >= least {
                    return Some(later);
                }
            }
        }
        // Those that nothing follows
        waiting
            .find(|(float, waits)| is_break(&waits.frame, true) && *float >= least)
            .map(|(float, _)| float)
    }

    /// Where the border-rectangles of the blocks begin that open with a box, if nothing
    /// holds them up, the outermost one first
    fn natural_starts(&self, item: &BlockItem) -> Vec<(FrameId, Mpt)> {
        let (_, between) = self.natural_top(item);
        let last = self.tail.len().checked_sub(1);
        let last = last.and_then(|last| self.tail.get(last));
        let above = last.and_then(|last| last.payload.content.leading());
        let below = item.content.leading();
        let case = if self.is_start {
            Case::After
        } else {
            Case::None
        };
        let leading = between.leading(case, above.map(|s| s[1]), below.map(|s| s[0]));
        let start = self.end + leading[0].opt;
        let mut starts = Vec::new();
        between.place(
            case,
            true,
            |space| space.opt,
            |mark| {
                if mark.side == 0 && matches!(mark.kind, MarkKind::Edge) {
                    starts.push((mark.frame.id, start + mark.at));
                }
            },
        );
        starts
    }

    /// How far each block is pushed down that opens with a box, the outermost one first, and
    /// the box itself
    fn pushes(&self, item: &BlockItem) -> (Vec<(FrameId, Mpt)>, Mpt) {
        if self.floors.is_empty() {
            return (Vec::new(), 0);
        }
        let (top, _) = self.natural_top(item);
        let mut pushes = self.natural_starts(item);
        let starts = pushes.clone();
        pushes.iter_mut().for_each(|(_, push)| *push = 0);
        let mut last = 0;
        for (around, floor) in &self.floors {
            // It is the place of the first of the blocks in this one, or of the box.
            let outer = around.chain();
            let first = starts.iter().position(|(id, _)| !outer.contains(id));
            let start = first
                .and_then(|first| starts.get(first))
                .map_or(top, |s| s.1);
            let push = (floor - start).max(0);
            for (_, all) in pushes.iter_mut().skip(first.unwrap_or(starts.len())) {
                *all = push.max(*all);
            }
            last = push.max(last);
        }
        pushes.retain(|(_, push)| *push > 0);
        (pushes, last)
    }

    /// Where a box begins
    fn top(&self, item: &BlockItem) -> Mpt {
        self.natural_top(item).0 + self.pushes(item).1
    }

    /// Gives the floats that wait a place at a box.
    fn place_waiting(&mut self, item: &BlockItem, spots: &[Spot]) {
        if self.waiting.is_empty() {
            return;
        }
        let top = self.top(item);
        let tops: Vec<Mpt> = {
            let (_, between) = self.natural_top(item);
            let above = |waits: &Loose<'_>| edges_in(&waits.float.around, between.opening());
            self.waiting.iter().map(|f| top - above(f)).collect()
        };
        for (waits, top) in std::mem::take(&mut self.waiting).into_iter().zip(tops) {
            self.lay(waits, top, spots);
        }
    }

    fn lay(&mut self, waits: Loose<'t>, top: Mpt, spots: &[Spot]) {
        let container = waits.float.container();
        let level = spots.iter().rposition(|spot| spot.container == container);
        let level = level.unwrap_or(0).min(self.areas.len().saturating_sub(1));
        let (Some(spot), Some(floats)) = (spots.get(level), self.areas.get_mut(level)) else {
            return;
        };
        let size = waits.float.window.borrow().made().size;
        let active = place(floats, waits.float.kind, size, top, spot.width);
        floats.push(active.clone());
        self.laid.push(Laid {
            waits,
            active,
            within: spot.within,
        });
    }

    /// Goes on behind a box that has been added.
    fn pass(&mut self, item: BlockItem, top: Mpt, len: Mpt) {
        self.tail.append(Elastic::rigid(len), 0..0, false, item);
        self.end = top + len;
        self.is_start = false;
        self.tail.drop_before(self.tail.len());
    }

    /// Whether some of them go on after the last box or have none yet
    pub(super) fn reach_on(&self) -> bool {
        self.has_loose() || self.bottom().is_some_and(|bottom| bottom > self.end)
    }

    /// The lowest end of all floats
    fn bottom(&self) -> Option<Mpt> {
        self.areas.iter().filter_map(|floats| bottom(floats)).max()
    }

    /// How far down a part goes that ends here: to the ends of the floats, and for those in
    /// containers to the edges around them, which are `retained` for every reference-area.
    fn lowest(&self, retained: &[Mpt], is_old: bool) -> Option<Mpt> {
        let areas = self.areas.iter().zip(retained);
        let ends = areas.flat_map(|(floats, retained)| {
            let floats = floats.iter().filter(move |float| !is_old || !float.is_laid);
            floats.map(move |float| float.bottom + retained)
        });
        ends.max()
    }

    /// How far the floats reach down below the last box
    fn below(&self, is_old: bool) -> Mpt {
        let edges = vec![0; self.areas.len()];
        let lowest = self.lowest(&edges, is_old);
        lowest.map_or(0, |lowest| (lowest - self.end).max(0))
    }

    /// Whether some of them have no box yet
    fn has_loose(&self) -> bool {
        !(self.waiting.is_empty() && self.laid.is_empty())
    }

    fn is_over(&self) -> bool {
        self.areas.iter().all(Vec::is_empty) && !self.has_loose() && self.floors.is_empty()
    }
}

impl<'t> FlowSource<'t> {
    /// Lays out the floats of a paragraph. The walk is behind them.
    pub(super) fn side_floats(
        &self,
        given: &[FloatAt],
        cx: &mut LayoutContext<'_>,
    ) -> Result<Rc<[Rc<SideFloat<'t>>]>> {
        let mut floats = Vec::with_capacity(given.len());
        for at in given {
            let Some(open) = self.open.last() else {
                break;
            };
            let object = (at.node, Arc::clone(&at.style));
            let around = (self.surroundings, at.link.clone(), open.made.mode);
            let area = open.made.full;
            let window = FloatWindow::new(&self.walk, object, around, area, cx)?;
            floats.push(Rc::new(SideFloat {
                node: at.node,
                kind: (at.style.position.float, at.style.position.clear),
                around: Arc::clone(&open.block),
                window: RefCell::new(window),
            }));
        }
        Ok(floats.into())
    }

    /// Lets floats wait for the next box. `known` are the blocks that are not open, as far as
    /// they have been made for the present width.
    pub(super) fn wait(
        &mut self,
        floats: Vec<Waiting<'t>>,
        known: &mut HashMap<FrameId, Made>,
        out: &List<BlockItem>,
        cx: &mut LayoutContext<'_>,
    ) -> Result<()> {
        if floats.is_empty() {
            return Ok(());
        }
        let spots = self.spots();
        for Waiting { float, at } in floats {
            let container = float.container();
            let spot = spots.iter().rfind(|spot| spot.container == container);
            if let Some(spot) = spot {
                float.window.borrow_mut().fit(spot.width, cx)?;
            }
            let id = float.around.id;
            let mut open = self.open.iter().rev();
            let mut frame = open.find(|open| open.block.id == id).map(|open| &open.made);
            if frame.is_none() {
                self.remake(&float.around, known, cx)?;
                frame = known.get(&id);
            }
            if let Some(frame) = frame.map(|made| Arc::clone(&made.frame)) {
                let waiting = &mut self.floats(out).waiting;
                waiting.push(Loose { float, at, frame });
            }
        }
        Ok(())
    }

    fn floats(&mut self, out: &List<BlockItem>) -> &mut Floats<'t> {
        let open = self.open.iter();
        let containers = open.filter(|open| open.block.is_container()).count();
        let is_fresh = self.is_fresh;
        self.floats.get_or_insert_with(|| {
            let tail = out.tail_from(out.len());
            Box::new(Floats::new(tail, is_fresh, containers))
        })
    }

    /// The reference-areas that are open, the outermost one first
    fn spots(&self) -> Vec<Spot> {
        let spot = |open: &super::Open, container| Spot {
            container,
            width: open.made.full,
            within: open.made.within,
        };
        let outermost = self.open.first().map(|open| spot(open, None));
        let containers = self.open.iter().filter(|open| open.block.is_container());
        let inner = containers.map(|open| spot(open, Some(open.block.id)));
        outermost.into_iter().chain(inner).collect()
    }

    /// The width of the innermost reference-area
    fn width_around(&self) -> Mpt {
        let open = self.open.last();
        open.map_or(self.measure.column, |open| open.made.full)
    }

    /// The floats that a step has to begin with if it is done again: those without a box
    pub(super) fn floats_before(&self) -> Vec<Waiting<'t>> {
        let Some(floats) = &self.floats else {
            return Vec::new();
        };
        let all = floats.loose().map(|waits| Waiting {
            float: Rc::clone(&waits.float),
            at: waits.at,
        });
        all.collect()
    }

    /// Where the content of the innermost blocks begins and ends in their reference-area,
    /// from the outermost to the innermost one
    fn columns(&self) -> Vec<Column> {
        let mut columns = Vec::new();
        for open in self.open.iter().rev() {
            columns.push(Column {
                block: open.block.id,
                start: open.made.content.start,
                end: open.made.content.end,
            });
            if open.block.is_container() {
                break;
            }
        }
        columns.reverse();
        columns
    }

    /// Puts a block that is about to begin beside the floats, or below those that it clears.
    /// `content` is where its content begins and ends in the reference-area. Gives how far its
    /// edges are pushed.
    pub(super) fn stand_beside(
        &mut self,
        block: &Arc<Block>,
        (frame, content): (&Arc<Frame>, Range<Mpt>),
    ) -> [Mpt; 2] {
        let data = self.walk.tree().get(block.node).map(|node| &node.data);
        let displaced = match (block.style.stacking.intrusion_displace, data) {
            _ if block.is_place => return [0; 2],
            (IntrusionDisplace::None, _) => Displaced::No,
            // The columns of a table have no place for floats.
            (_, Some(FoNodeData::Table | FoNodeData::TableAndCaption)) => Displaced::Never,
            (_, Some(FoNodeData::BlockContainer | FoNodeData::ListItem))
            | (IntrusionDisplace::Block, _) => Displaced::AsAWhole,
            _ => Displaced::No,
        };
        let clear = block.style.position.clear;
        let is_plain = clear == Clear::None && displaced == Displaced::No;
        if block.kind == FrameKind::RowGroup || is_plain && !block.is_container() {
            return [0; 2];
        }
        let (spots, width_around) = (self.spots(), self.width_around());
        let mut columns = self.columns();
        columns.push(Column {
            block: block.id,
            start: content.start,
            end: content.end,
        });
        let Some(floats) = &mut self.floats else {
            return [0; 2];
        };
        let item = BlockItem {
            empty: self.empty.clone(),
            ..BlockItem::new(Arc::clone(frame), BoxContent::Empty)
        };
        if floats.is_forced(&item) || floats.after_break(&self.empty, Some(frame), 0).is_some() {
            // Its place is found when the part before it is final.
            return [0; 2];
        }
        floats.place_waiting(&item, &spots);
        floats.is_early |= !floats.laid.is_empty();
        // Where its border-rectangle begins
        let natural = floats.top(&item) - frame.edge[0].len();
        let active = floats.active();
        let cleared = active.iter().filter(|f| f.is_cleared_by(clear));
        let mut top = cleared.map(|float| float.bottom).fold(natural, Mpt::max);
        let widths = &block.style.dimensions.inline_progression;
        let is_given = block.is_container() && widths.optimum.given().is_some();
        let width = content.end - content.start;
        // Where an area as wide as the one around it would have to end
        let whole = [Column {
            block: block.id,
            start: content.start,
            end: width_around,
        }];
        let area = (width_around, false);
        let fits = |[start, end]: [Mpt; 2], ends: [Mpt; 2]| {
            if is_given {
                // It keeps its width.
                let [_, beyond] = displacement(active, ends, &whole, false, area);
                let limit = if beyond > 0 {
                    width_around - beyond
                } else {
                    content.end.max(width_around)
                };
                content.end + start <= limit
            } else {
                // Less than a third of its width is too little.
                (width - start - end) * 3 >= width
            }
        };
        let pushed = loop {
            // It is not known how high it is, so that all floats count that go on.
            let ends = [top, Mpt::MAX];
            let end = next_end(active, ends).filter(|_| displaced != Displaced::No);
            let Some(end) = end else {
                break [0; 2];
            };
            let mut below = active.iter().filter(|float| float.bottom > top);
            let has_turning = below.any(Active::is_turning);
            let pushed = displacement(active, ends, &columns, true, area);
            if displaced == Displaced::AsAWhole && !has_turning && fits(pushed, ends) {
                break pushed;
            }
            top = end;
        };
        if top > natural {
            if let Some(around) = self.open.last() {
                floats.floors.push((Arc::clone(&around.block), top));
            }
        }
        pushed
    }

    /// Notes that a container has begun: floats outside of it do not matter to its content,
    /// and it is as high as those inside.
    pub(super) fn enter_area(&mut self) {
        if let Some(floats) = &mut self.floats {
            floats.areas.push(Vec::new());
        }
    }

    pub(super) fn leave_area(&mut self) {
        if let Some(floats) = &mut self.floats {
            floats.areas.pop();
            if floats.is_over() {
                self.floats = None;
            }
        }
    }

    /// Whether the innermost block is a container that has to reach further down so that its
    /// floats are in it
    pub(super) fn has_floats_inside(&self) -> bool {
        let block = self.open.last().map(|open| &open.block);
        let Some(block) = block.filter(|block| block.is_container()) else {
            return false;
        };
        self.floats.as_ref().is_some_and(|floats| {
            let is_inside = |float: &Rc<SideFloat<'_>>| float.container() == Some(block.id);
            bottom(floats.active()).is_some_and(|bottom| bottom > floats.end)
                || floats.waiting.iter().any(|waits| is_inside(&waits.float))
                || floats.laid.iter().any(|laid| is_inside(&laid.waits.float))
        })
    }

    /// Adds an empty box to the innermost block that reaches to the end of its floats.
    pub(super) fn fill(&mut self, out: &mut List<BlockItem>) {
        let (start, before) = (out.len(), self.before());
        let spots = self.spots();
        let Some(open) = self.open.last_mut() else {
            return;
        };
        open.block.note_box();
        let frame = Arc::clone(&open.made.frame);
        self.separate_breaks(out, Some(&frame));
        let mut len = 0;
        if let Some(floats) = &mut self.floats {
            let item = BlockItem {
                empty: self.empty.clone(),
                ..BlockItem::new(Arc::clone(&frame), BoxContent::Empty)
            };
            floats.place_waiting(&item, &spots);
            let top = floats.top(&item);
            len = bottom(floats.active()).map_or(0, |bottom| (bottom - top).max(0));
        }
        self.push(out, Elastic::rigid(len), frame, BoxContent::Empty, false);
        self.log(Step::Fill, start..out.len(), Some(before));
    }

    /// Gives a box to floats that are anchored in front of a break, so that they stay before
    /// it. `next` is the frame of what follows, if there is something.
    pub(super) fn stay_before_break(
        &mut self,
        out: &mut List<BlockItem>,
        next: Option<&Arc<Frame>>,
    ) {
        let Some(floats) = &self.floats else {
            return;
        };
        let Some(later) = floats.after_break(&self.empty, next, 1) else {
            return;
        };
        if let Some((frame, at)) = self.place_of_floats(out, later) {
            self.stay(out, (frame, at), later);
        }
    }

    /// Where a box for the first `count` floats without one has to be: in the innermost block
    /// around the last of them that is no block without content itself, and behind how many of
    /// those. If one of those is behind a break, in front of the float or around it, that has
    /// to get a box before.
    fn place_of_floats(&self, out: &List<BlockItem>, count: usize) -> Option<(Arc<Frame>, usize)> {
        let float = self.floats.as_ref()?.loose().take(count).last()?;
        let empty: HashSet<FrameId> = self.empty.iter().map(|frame| frame.id).collect();
        let mut around = std::iter::successors(Some(&float.frame), |frame| frame.around());
        let frame = around.find(|frame| !empty.contains(&frame.id))?;
        let at = float.at.min(self.empty.len());
        let in_front = self.empty.get(..at).unwrap_or(&self.empty);
        let last = last_box(out).map(|item| &*item.frame);
        let is_behind = if empty.contains(&float.frame.id) {
            between(last, in_front, Some(&float.frame)).forced_breaks() > 0
        } else {
            let blocks = in_front.split_last();
            blocks.is_some_and(|(to, others)| between(last, others, Some(to)).forced_breaks() > 0)
        };
        (!is_behind).then(|| (Arc::clone(frame), at))
    }

    /// The frame of the first float that waits behind all blocks without content
    pub(super) fn float_at_end(&self) -> Option<&Arc<Frame>> {
        let mut floats = self.floats.as_ref()?.loose();
        let first = floats.find(|waits| waits.at >= self.empty.len());
        first.map(|waits| &waits.frame)
    }

    /// Takes the floats that wait behind the block without content of the number `empty`. They
    /// are counted from the next one then.
    pub(super) fn take_floats_after(&mut self, empty: usize) -> Vec<Loose<'t>> {
        let Some(floats) = &mut self.floats else {
            return Vec::new();
        };
        let later = floats.waiting.partition_point(|waits| waits.at <= empty);
        let mut later = floats.waiting.split_off(later);
        later.iter_mut().for_each(|waits| waits.at -= empty + 1);
        later
    }

    /// Lets floats wait again that have been taken away for a box in front of them.
    pub(super) fn wait_again(&mut self, floats: Vec<Loose<'t>>, out: &List<BlockItem>) {
        if !floats.is_empty() {
            self.floats(out).waiting = floats;
        }
    }

    /// Gives a box to floats that nothing follows.
    pub(super) fn stay_at_end(&mut self, out: &mut List<BlockItem>) {
        if self.floats.as_ref().is_some_and(|f| f.has_loose()) {
            let root = self.open.first().map(|open| Arc::clone(&open.made.frame));
            let root = root.map(|root| (root, self.empty.len()));
            if let Some(place) = self.place_of_floats(out, usize::MAX).or(root) {
                self.stay(out, place, usize::MAX);
            }
        }
    }

    /// Adds an empty box in a block, behind the first `at` blocks without content, for the
    /// first `count` of the floats without one.
    fn stay(&mut self, out: &mut List<BlockItem>, (frame, at): (Arc<Frame>, usize), count: usize) {
        let Some(floats) = &mut self.floats else {
            return;
        };
        // Those that have a place are never behind a break.
        let count = count.saturating_sub(floats.laid.len());
        let mut later = floats.waiting.split_off(count.min(floats.waiting.len()));
        for waits in &mut later {
            waits.at = waits.at.saturating_sub(at);
        }
        let float = floats.loose().last().map(|waits| &waits.float.around);
        let around = std::iter::successors(float, |block| block.around.as_ref());
        // The blocks around the box
        let around = around.skip_while(|block| block.id != frame.id);
        around.for_each(|block| block.note_box());
        let after = self.empty.split_off(at);
        let blocks = self.empty_blocks_after(at);
        let anchors = bound_after(&mut self.anchors, at);
        let empty = self.empty_in_boxes() + at;
        self.push_box(out, Elastic::ZERO, frame, BoxContent::Empty, false);
        self.empty = after;
        self.empty_blocks = blocks;
        self.anchors = anchors;
        self.alone.push(Alone {
            empty,
            floats: later.len(),
        });
        self.wait_again(later, out);
    }

    /// For every reference-area that is open, what blocks keep of their edges at the end of a
    /// part below the floats in it: nothing for the outermost one, because blocks do not
    /// have to be as high as their floats
    fn retained(&self) -> Vec<Mpt> {
        let mut retained = vec![0];
        let mut sum = 0;
        for open in &self.open {
            sum += open.made.frame.edge[1].retained();
            if open.block.is_container() {
                retained.push(sum);
            }
        }
        retained
    }

    /// Finds the place of the next box, and gives it the floats that wait.
    pub(super) fn settle_beside(&mut self, item: &mut BlockItem) -> Option<Settled> {
        let spots = self.spots();
        let retained = self.retained();
        let tree = self.walk.tree();
        let floats = self.floats.as_mut()?;
        let is_early = std::mem::take(&mut floats.is_early) && !floats.is_start;
        let is_made_again = is_early || floats.is_forced(item);
        // Floats without a box go to the next part with this one.
        let before = floats.lowest(&retained, true);
        let below = floats.below(true);
        floats.place_waiting(item, &spots);
        let top = floats.top(item);
        let (pushed, extra) = floats.pushes(item);
        floats.floors.clear();
        let laid = std::mem::take(&mut floats.laid).into_iter().map(|laid| {
            let viewport = laid.waits.float.window.borrow().made();
            Floated {
                viewport,
                start: laid.active.start,
                down: laid.active.top - top,
                anchors: anchors(tree, laid.waits.float.node),
                within: laid.within,
                container: laid.waits.float.container(),
            }
        });
        item.beside = Some(Box::new(Beside {
            extra,
            pushed,
            floats: laid.collect(),
        }));
        let all = floats.areas.iter_mut().flatten();
        all.for_each(|float| float.is_laid = false);
        Some(Settled {
            top,
            before,
            below,
            is_made_again,
        })
    }

    /// Lets the joints of the boxes from `at` on hold their floats, when the boxes are in
    /// the list.
    pub(super) fn hold(&mut self, out: &mut List<BlockItem>, at: usize, settled: Settled) {
        let Settled {
            top,
            before,
            below,
            is_made_again,
        } = settled;
        let is_pushed = self.open.last().is_some_and(|open| open.made.is_pushed);
        let retained = self.retained();
        let Some(floats) = &mut self.floats else {
            return;
        };
        let bottom = floats.lowest(&retained, false);
        let all_below = floats.end + floats.below(false);
        for number in at..out.len() {
            let is_first = number == at;
            let (end, lowest) = if is_first {
                (floats.end, before)
            } else {
                (top + out.inner(at, number).opt, bottom)
            };
            let below = if is_first {
                below
            } else {
                (all_below - end).max(0)
            };
            // Whether what follows has a place beside something before the joint
            let is_beside = lowest.is_some_and(|lowest| lowest > end) || is_pushed;
            let remake = is_beside && (!is_first || floats.goes_on) || is_first && is_made_again;
            if let Some(joint) = out.joint_mut(number).filter(|_| number > 0) {
                if let Some(lowest) = lowest {
                    hold_up(&mut joint.before, lowest - end);
                }
                joint.cost.remake |= remake;
                joint.cost.floats = joint.cost.floats.max(below);
            }
        }
        floats.end = top + out.inner(at, out.len()).opt;
        floats.is_start = false;
        floats.tail = out.tail_from(out.len());
        let end = floats.end;
        for area in &mut floats.areas {
            area.retain(|float| float.bottom > end);
        }
        floats.goes_on = is_pushed || floats.bottom().is_some();
        if floats.is_over() && !is_pushed {
            self.floats = None;
        }
    }

    /// Lets the end of a list that is closed hold the floats.
    pub(super) fn hold_end(&mut self, out: &mut List<BlockItem>) {
        let Some(floats) = self.floats.take() else {
            return;
        };
        let end = out.len();
        if let (Some(bottom), Some(joint)) = (floats.bottom(), out.joint_mut(end)) {
            hold_up(&mut joint.before, bottom - floats.end);
        }
    }

    /// Lets the floats of a paragraph without text wait. If there are so many that they could
    /// be too high for a page, they get a box, so that a page can end behind them.
    pub(super) fn floats_alone(
        &mut self,
        mut text: Text<'t>,
        out: &mut List<BlockItem>,
        cx: &mut LayoutContext<'_>,
    ) -> Result<()> {
        let (start, before) = (out.len(), self.before());
        // A step that has got a box gets one again, whatever is in front of it then.
        let boxed = text.boxed.take();
        let mut first = text.clone();
        // What is behind a break in front of these is not left for later: it could be much.
        if let Some(frame) = self.open.last().map(|open| Arc::clone(&open.made.frame)) {
            self.separate_breaks(out, Some(&frame));
        }
        let in_front = self.alone.len();
        if text.done == 0 {
            self.bind(&anchors_of(&text.collected));
            self.cited.extend(text.collected.text.all_notes().cloned());
        }
        let at = self.empty.len();
        let mut is_crowded = false;
        while let Some(float) = text.floats.get(text.done).filter(|_| !is_crowded) {
            let float = Rc::clone(float);
            self.wait(vec![Waiting { float, at }], &mut HashMap::new(), out, cx)?;
            text.done += 1;
            is_crowded = boxed.map_or_else(|| self.is_crowded(), |boxed| boxed == text.done);
        }
        let open = self.open.last_mut().filter(|_| is_crowded);
        let Some(open) = open else {
            let before = Some(before).filter(|_| out.len() > start);
            self.log(Step::Text(first), start..out.len(), before);
            return Ok(());
        };
        first.boxed = Some(text.done);
        open.block.note_box();
        let frame = Arc::clone(&open.made.frame);
        self.push(out, Elastic::ZERO, frame, BoxContent::Empty, false);
        // Those of the text itself have not been there before the step.
        let own = text.done - first.done;
        for alone in self.alone.iter_mut().skip(in_front) {
            alone.floats = alone.floats.saturating_sub(own);
        }
        self.log(Step::Text(first), start..out.len(), Some(before));
        if text.done < text.floats.len() {
            self.again.push_front(Step::Text(text));
        }
        Ok(())
    }

    /// Whether the floats without a box take more than half of a page if they stand below each
    /// other
    fn is_crowded(&self) -> bool {
        let page = self
            .surroundings
            .height
            .unwrap_or(self.surroundings.page[1]);
        let height = |waits: &Loose<'_>| waits.float.window.borrow().made().size[1];
        let floats = self.floats.as_ref();
        let heights = floats.map(|floats| floats.loose().map(height).sum());
        heights.is_some_and(|height: Mpt| height * 2 > page)
    }

    /// Whether text has to be laid out line by line because of floats
    pub(super) fn is_beside(&self, text: &Text<'t>) -> bool {
        self.floats.is_some() || text.done < text.floats.len()
    }

    /// Makes boxes from the lines up to the next float of the text, or from all lines for
    /// about `len`. Another step has the others.
    pub(super) fn text_beside(
        &mut self,
        mut text: Text<'t>,
        (format, lines): (LineFormat, &BlockLines),
        (len, before): (Mpt, Before<'t>),
        out: &mut List<BlockItem>,
        cx: &mut LayoutContext<'_>,
    ) -> Result<()> {
        let start = out.len();
        let first = text.clone();
        let (spots, width) = (self.spots(), self.width_around());
        for float in text.floats.iter().skip(text.done) {
            float.window.borrow_mut().fit(width, cx)?;
        }
        let open = self.open.last();
        let open = open.map(|open| (Arc::clone(&open.block), Arc::clone(&open.made.frame)));
        let Some((own, frame)) = open else {
            return Ok(());
        };
        // What has a box of its own in front of the text has nothing to do with the floats in
        // it.
        self.separate_breaks(out, Some(&frame));
        self.floats(out);
        let mut found = self.lines_beside(&text, (format, lines), len, cx)?;
        // How many of the lines are final
        let mut count = found.usable;
        let mut waiting = Vec::new();
        while let Some(float) = text.floats.get(text.done).cloned() {
            let of_line = text.first_line().map_or(&text.collected, |first| first);
            let offset = of_line.floats.get(text.done).map_or(0, |at| at.offset);
            let ends = |line: usize| found.paragraph.line_end_offset(line);
            let at = (0..found.paragraph.lines.len())
                .find(|&line| ends(line).is_some_and(|end| offset <= end));
            let Some(at) = at else {
                break;
            };
            if at > 0 {
                // It is looked at again when its line is the first one.
                count = count.min(at);
                break;
            }
            text.done += 1;
            let is_first = !found.paragraph.has_text_before(0, offset);
            if waiting.is_empty() {
                let before = self.floats.clone();
                let waits = Loose {
                    float: Rc::clone(&float),
                    at: self.empty.len(),
                    frame: Arc::clone(&frame),
                };
                let item = self.line_item(&found.paragraph, 0);
                if let Some(floats) = &mut self.floats {
                    if is_first {
                        floats.waiting.push(waits);
                        floats.place_waiting(&item, &spots);
                    } else {
                        floats.place_waiting(&item, &spots);
                        let top = floats.top(&item);
                        let floor = found.slots.first().and_then(|slot| slot.floor);
                        floats.lay(waits, floor.unwrap_or(top).max(top), &spots);
                    }
                }
                let beside = self.lines_beside(&text, (format, lines), len, cx)?;
                let end = beside.paragraph.line_end_offset(0);
                let floors =
                    [&found, &beside].map(|lines| lines.slots.first().and_then(|s| s.floor));
                let stays = end.is_some_and(|end| offset <= end) && floors[0] == floors[1];
                if is_first || stays {
                    found = beside;
                    count = found.usable;
                    continue;
                }
                self.floats = before;
            }
            // The float would push the text in front of it out of the line. It begins below
            // the line, and so do all that follow it there.
            waiting.push(Waiting { float, at: 0 });
            count = 1;
        }
        self.add_lines(&found, count, &own, out, cx)?;
        self.wait(waiting, &mut HashMap::new(), out, cx)?;
        let is_complete = found.is_complete && count == found.paragraph.lines.len();
        if is_complete {
            self.bind(&text.collected.text.begun);
        }
        self.log(Step::Text(first), start..out.len(), Some(before));
        if !is_complete {
            let offset = found.next.or_else(|| found.paragraph.line_offset(count));
            let lines_before = found.paragraph.lines_before + count as u32;
            if let Some(offset) = offset {
                text.from = Some((offset, lines_before));
                self.again.push_front(Step::Text(text));
            }
        }
        Ok(())
    }

    /// The box of a line of the innermost block, with what is in front of it if it is the
    /// first one
    fn line_item(&self, paragraph: &Arc<Paragraph>, line: usize) -> BlockItem {
        let frame = self.open.last().map(|open| Arc::clone(&open.made.frame));
        let frame = frame.unwrap_or_else(|| Arc::clone(&paragraph.frame));
        let content = BoxContent::Line {
            paragraph: Arc::clone(paragraph),
            line: line as u32,
        };
        BlockItem {
            empty: if line == 0 {
                self.empty.clone()
            } else {
                Vec::new()
            },
            ..BlockItem::new(frame, content)
        }
    }

    /// Adds the first lines of a paragraph.
    fn add_lines(
        &mut self,
        found: &Lines,
        count: usize,
        own: &Arc<Block>,
        out: &mut List<BlockItem>,
        cx: &LayoutContext<'_>,
    ) -> Result<()> {
        let paragraph = &found.paragraph;
        let stacking = &own.style.stacking;
        let (orphans, widows) = (stacking.orphans, stacking.widows);
        let mut all = paragraph.lines_before + paragraph.lines.len() as u32;
        if !found.is_complete {
            all = all.saturating_add(widows);
        }
        let spots = self.spots();
        for number in 0..count {
            cx.services.ctx.checkpoint()?;
            let Some(line) = paragraph.lines.get(number) else {
                break;
            };
            let slot = found.slots.get(number).copied().unwrap_or_default();
            let item = self.line_item(paragraph, number);
            if let Some(floats) = &mut self.floats {
                floats.place_waiting(&item, &spots);
                if let Some(floor) = slot.floor {
                    floats.floors.push((Arc::clone(own), floor));
                }
                if slot.inset != Inset::default() {
                    let top = floats.top(&item);
                    let height = line.height.opt.max(1);
                    let beside = floats.areas.last_mut().into_iter().flatten();
                    for float in beside.filter(|f| f.top < top + height && f.bottom > top) {
                        if !float.blocks.contains(&own.id) {
                            float.blocks.push(own.id);
                        }
                    }
                }
            }
            let above = paragraph.lines_before + number as u32;
            let few = too_few_lines(above, all - above, orphans, widows);
            let BlockItem { frame, content, .. } = item;
            self.push(out, line.height, frame, content, few);
        }
        Ok(())
    }

    /// Breaks the text into lines beside the floats that have their places. They are
    /// broken again until each is as narrow as it has to be where it is.
    fn lines_beside(
        &self,
        text: &Text<'t>,
        (format, lines): (LineFormat, &BlockLines),
        len: Mpt,
        cx: &LayoutContext<'_>,
    ) -> Result<Lines> {
        let displace = self.open.last().map(|open| &open.block.style.stacking);
        let displace = displace.map_or(IntrusionDisplace::None, |s| s.intrusion_displace);
        let (spots, width) = (self.spots(), self.width_around());
        let columns = self.columns();
        let mut slots: Vec<Slot> = Vec::new();
        let mut attempt = 0;
        loop {
            attempt += 1;
            let insets: Vec<Inset> = slots.iter().map(|slot| slot.inset).collect();
            let mut broken = self.broken(text, (format, lines), &insets, len, cx)?;
            let paragraph = Arc::clone(&broken.paragraph);
            let Some(floats) = &self.floats else {
                broken.slots = slots;
                return Ok(broken);
            };
            let mut place = Floats::clone(floats);
            let mut item = self.line_item(&paragraph, 0);
            place.place_waiting(&item, &spots);
            let lowest = bottom(place.active());
            let mut found: Vec<Slot> = Vec::new();
            let mut is_moved = false;
            for (number, line) in paragraph.lines.iter().enumerate() {
                let known = slots.get(number).copied().unwrap_or_default();
                if number > 0 {
                    item = self.line_item(&paragraph, number);
                }
                let top = place.top(&item);
                let top = known.floor.map_or(top, |floor| floor.max(top));
                if lowest.is_none_or(|lowest| top >= lowest) && known == Slot::default() {
                    // All others are below the floats.
                    break;
                }
                let height = line.height.opt.max(1);
                let ends = [top, top + height];
                let mut inset = inset(place.active(), ends, &columns, displace, width);
                if attempt >= FREE_ATTEMPTS && inset.both < known.inset.both {
                    inset = known.inset;
                }
                let is_too_long = known.inset == inset && paragraph.excess(line) > 0;
                if is_too_long && inset.both > 0 {
                    if let Some(end) = next_end(place.active(), ends) {
                        let mut slot = known;
                        slot.floor = Some(end);
                        slot.inset = Inset::default();
                        found.push(slot);
                        is_moved = true;
                        break;
                    }
                }
                found.push(Slot { inset, ..known });
                place.floors.clear();
                place.pass(item.clone(), top, line.height.opt);
            }
            while !is_moved && found.last().is_some_and(|slot| *slot == Slot::default()) {
                found.pop();
            }
            if found == slots || attempt >= MOST_ATTEMPTS {
                broken.slots = slots;
                return Ok(broken);
            }
            slots = found;
        }
    }

    /// The lines of a text with some of the first ones narrower
    fn broken(
        &self,
        text: &Text<'t>,
        (format, lines): (LineFormat, &BlockLines),
        insets: &[Inset],
        len: Mpt,
        cx: &LayoutContext<'_>,
    ) -> Result<Lines> {
        let made = |paragraph, usable, is_complete| Lines {
            paragraph: Arc::new(paragraph),
            usable,
            is_complete,
            next: None,
            slots: Vec::new(),
        };
        if let Some(first) = text.first_line() {
            let mut paragraph = Paragraph::new(first, cx.services, format.narrowest())?;
            paragraph.break_lines_beside(lines, &format, insets);
            let next = paragraph.after_first_line(&text.collected.text);
            // The others stay, although only the first one is used: where it ends depends on
            // how narrow they are.
            return Ok(Lines {
                next,
                ..made(paragraph, 1, next.is_none())
            });
        }
        let Some(from) = text.from else {
            let collected = &text.collected;
            let mut paragraph = Paragraph::new(collected, cx.services, format.narrowest())?;
            paragraph.break_lines_beside(lines, &format, insets);
            let count = paragraph.lines.len();
            return Ok(made(paragraph, count, true));
        };
        let height = lines.line(std::iter::empty()).height.min.max(1);
        let wanted = u32::try_from(len.max(0) / height).unwrap_or(u32::MAX);
        // More lines are needed beside floats.
        let wanted = wanted.saturating_add(insets.len() as u32 + 1);
        let rest = Rest {
            text: &text.collected,
            from,
            format,
            lines,
        };
        // The last lines could be others if more of the text was known.
        let spare = SPARE_LINES;
        let (paragraph, is_complete) = rest.lines_beside(wanted, spare, insets, cx.services)?;
        let mut count = paragraph.lines.len();
        if !is_complete {
            count = count.saturating_sub(spare as usize).max(1);
        }
        Ok(made(paragraph, count, is_complete))
    }
}

/// Makes a length at the end of a part at least this long.
fn hold_up(len: &mut Elastic, least: Mpt) {
    len.min = len.min.max(least);
    len.opt = len.opt.max(least);
    len.max = len.max.max(least);
}
