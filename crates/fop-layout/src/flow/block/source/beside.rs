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
use super::{last_box, Alone, Before, Block, FlowSource, Rest, Step, Text, SPARE_LINES};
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
use std::collections::HashSet;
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
        let mut around = std::iter::successors(Some(&self.around), |b| b.around.as_ref());
        around.any(|around| around.id == block.id)
    }

    /// The container that is its reference-area, unless that is the outermost one
    fn container(&self) -> Option<FrameId> {
        self.around.container_in().map(|block| block.id)
    }
}

/// A float that has its place, but no box yet
#[derive(Clone, Debug)]
struct Laid<'t> {
    float: Rc<SideFloat<'t>>,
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
    waiting: Vec<Rc<SideFloat<'t>>>,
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
            let above = |float: &Rc<SideFloat<'_>>| edges_in(&float.around, &between.opening);
            self.waiting.iter().map(|f| top - above(f)).collect()
        };
        for (float, top) in std::mem::take(&mut self.waiting).into_iter().zip(tops) {
            self.lay(float, top, spots);
        }
    }

    fn lay(&mut self, float: Rc<SideFloat<'t>>, top: Mpt, spots: &[Spot]) {
        let container = float.container();
        let level = spots.iter().rposition(|spot| spot.container == container);
        let level = level.unwrap_or(0).min(self.areas.len().saturating_sub(1));
        let (Some(spot), Some(floats)) = (spots.get(level), self.areas.get_mut(level)) else {
            return;
        };
        let size = float.window.borrow().made().size;
        let active = place(floats, float.kind, size, top, spot.width);
        floats.push(active.clone());
        self.laid.push(Laid {
            float,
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

    /// Lets floats wait for the next box.
    pub(super) fn wait(
        &mut self,
        floats: &[Rc<SideFloat<'t>>],
        out: &List<BlockItem>,
        cx: &mut LayoutContext<'_>,
    ) -> Result<()> {
        if floats.is_empty() {
            return Ok(());
        }
        let spots = self.spots();
        for float in floats {
            let container = float.container();
            let spot = spots.iter().rfind(|spot| spot.container == container);
            if let Some(spot) = spot {
                float.window.borrow_mut().fit(spot.width, cx)?;
            }
        }
        self.floats(out).waiting.extend_from_slice(floats);
        Ok(())
    }

    fn floats(&mut self, out: &List<BlockItem>) -> &mut Floats<'t> {
        let open = self.open.iter();
        let containers = open.filter(|open| open.block.is_container()).count();
        let is_fresh = self.is_fresh;
        self.floats.get_or_insert_with(|| {
            let tail = out.from_joint(out.len());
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
    pub(super) fn floats_before(&self) -> Vec<Rc<SideFloat<'t>>> {
        let Some(floats) = &self.floats else {
            return Vec::new();
        };
        let laid = floats.laid.iter().map(|laid| &laid.float);
        laid.chain(&floats.waiting).cloned().collect()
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
        if floats.is_forced(&item) {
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
                || floats.waiting.iter().any(is_inside)
                || floats.laid.iter().any(|laid| is_inside(&laid.float))
        })
    }

    /// Adds an empty box to the innermost block that reaches to the end of its floats.
    pub(super) fn fill(&mut self, out: &mut List<BlockItem>) {
        let (start, before) = (out.len(), self.before());
        let spots = self.spots();
        let Some(open) = self.open.last_mut() else {
            return;
        };
        open.has_box = true;
        let frame = Arc::clone(&open.made.frame);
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
    /// it. `next` is the frame of what follows.
    pub(super) fn stay_before_break(&mut self, out: &mut List<BlockItem>, next: &Arc<Frame>) {
        let has_waiting = self.floats.as_ref().is_some_and(|f| !f.waiting.is_empty());
        let last = last_box(out).filter(|_| has_waiting && !self.is_fresh);
        let Some(last) = last.map(|item| Arc::clone(&item.frame)) else {
            return;
        };
        // What follows the first break
        let mut before = &last;
        let mut after = None;
        for (number, frame) in self.empty.iter().chain([next]).enumerate() {
            if between(Some(before), &[], Some(frame)).forced_breaks() > 0 {
                after = Some(number);
                break;
            }
            before = frame;
        }
        let Some(after) = after else {
            return;
        };
        let chain = |frame| std::iter::successors(Some(frame), |f: &&Arc<Frame>| f.around());
        let known: HashSet<FrameId> = chain(before).map(|frame| frame.id).collect();
        let later = self.empty.iter().chain([next]).skip(after);
        let later = later.flat_map(chain).map(|frame| frame.id);
        let later: HashSet<FrameId> = later.filter(|id| !known.contains(id)).collect();
        let mut common = chain(next).filter(|frame| known.contains(&frame.id));
        let Some(common) = common.next().cloned() else {
            return;
        };
        self.stay(out, common, |float| later.contains(&float.around.id));
    }

    /// Gives a box to floats that nothing follows.
    pub(super) fn stay_at_end(&mut self, out: &mut List<BlockItem>) {
        let has_loose = self.floats.as_ref().is_some_and(|f| f.has_loose());
        let root = self.open.first().filter(|_| has_loose);
        if let Some(frame) = root.map(|open| Arc::clone(&open.made.frame)) {
            self.stay(out, frame, |_| false);
        }
    }

    /// Adds an empty box in `frame` for the floats that wait, but for those that are `later`.
    fn stay(
        &mut self,
        out: &mut List<BlockItem>,
        frame: Arc<Frame>,
        is_later: impl Fn(&SideFloat<'t>) -> bool,
    ) {
        let Some(floats) = &mut self.floats else {
            return;
        };
        let waiting = std::mem::take(&mut floats.waiting);
        let (later, now): (Vec<_>, Vec<_>) = waiting.into_iter().partition(|f| is_later(f));
        floats.waiting = now;
        if floats.has_loose() {
            let empty = std::mem::take(&mut self.empty);
            let blocks = std::mem::take(&mut self.empty_blocks);
            let anchors = std::mem::take(&mut self.anchors);
            let floating = std::mem::take(&mut self.floating);
            let id = frame.id;
            self.push_box(out, Elastic::ZERO, frame, BoxContent::Empty, false);
            self.empty = empty;
            self.empty_blocks = blocks;
            self.anchors = anchors;
            self.floating = floating;
            self.alone.push(Alone {
                id,
                floats: later.len(),
            });
        }
        if !later.is_empty() {
            self.floats(out).waiting = later;
        }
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
        floats.place_waiting(item, &spots);
        let top = floats.top(item);
        let (pushed, extra) = floats.pushes(item);
        floats.floors.clear();
        let laid = std::mem::take(&mut floats.laid).into_iter().map(|laid| {
            let viewport = laid.float.window.borrow().made();
            Floated {
                viewport,
                start: laid.active.start,
                down: laid.active.top - top,
                anchors: anchors(tree, laid.float.node),
                within: laid.within,
                container: laid.float.container(),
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
            is_made_again,
        })
    }

    /// Lets the joints of the boxes from `at` on hold their floats, when the boxes are in
    /// the list.
    pub(super) fn hold(&mut self, out: &mut List<BlockItem>, at: usize, settled: Settled) {
        let Settled {
            top,
            before,
            is_made_again,
        } = settled;
        let is_pushed = self.open.last().is_some_and(|open| open.made.is_pushed);
        let retained = self.retained();
        let Some(floats) = &mut self.floats else {
            return;
        };
        let bottom = floats.lowest(&retained, false);
        for number in at..out.len() {
            let is_first = number == at;
            let (end, lowest) = if is_first {
                (floats.end, before)
            } else {
                (top + out.inner(at, number).opt, bottom)
            };
            // Whether what follows has a place beside something before the joint
            let is_beside = lowest.is_some_and(|lowest| lowest > end) || is_pushed;
            let remake = is_beside && (!is_first || floats.goes_on) || is_first && is_made_again;
            if let Some(joint) = out.joint_mut(number).filter(|_| number > 0) {
                if let Some(lowest) = lowest {
                    hold_up(&mut joint.before, lowest - end);
                }
                joint.cost.remake |= remake;
            }
        }
        floats.end = top + out.inner(at, out.len()).opt;
        floats.is_start = false;
        floats.tail = out.from_joint(out.len());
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
        if let Some(frame) = self.open.last().map(|open| Arc::clone(&open.made.frame)) {
            self.stay_before_break(out, &frame);
        }
        self.floats(out);
        let own = self.open.last().map(|open| Arc::clone(&open.block));
        let Some(own) = own else {
            return Ok(());
        };
        let mut found = self.lines_beside(&text, (format, lines), len, cx)?;
        // How many of the lines are final
        let mut count = found.usable;
        let mut waiting = Vec::new();
        while let Some(float) = text.floats.get(text.done).cloned() {
            let offset = text
                .collected
                .floats
                .get(text.done)
                .map_or(0, |at| at.offset);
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
                let item = self.line_item(&found.paragraph, 0);
                if let Some(floats) = &mut self.floats {
                    if is_first {
                        floats.waiting.push(Rc::clone(&float));
                        floats.place_waiting(&item, &spots);
                    } else {
                        floats.place_waiting(&item, &spots);
                        let top = floats.top(&item);
                        let floor = found.slots.first().and_then(|slot| slot.floor);
                        floats.lay(Rc::clone(&float), floor.unwrap_or(top).max(top), &spots);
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
            waiting.push(float);
            count = 1;
        }
        self.add_lines(&found, count, &own, out, cx)?;
        self.wait(&waiting, out, cx)?;
        let is_complete = found.is_complete && count == found.paragraph.lines.len();
        if is_complete {
            self.bind(&text.collected.text.begun);
        }
        self.log(Step::Text(first), start..out.len(), Some(before));
        if !is_complete {
            let offset = found.paragraph.line_offset(count);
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
            let (paragraph, usable, is_complete) =
                self.broken(text, (format, lines), &insets, len, cx)?;
            let paragraph = Arc::new(paragraph);
            let Some(floats) = &self.floats else {
                return Ok(Lines {
                    paragraph,
                    usable,
                    is_complete,
                    slots,
                });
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
                return Ok(Lines {
                    paragraph,
                    usable,
                    is_complete,
                    slots,
                });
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
    ) -> Result<(Paragraph, usize, bool)> {
        let Some(from) = text.from else {
            let collected = &text.collected;
            let mut paragraph = Paragraph::new(collected, cx.services, format.narrowest())?;
            paragraph.break_lines_beside(lines, &format, insets);
            let count = paragraph.lines.len();
            return Ok((paragraph, count, true));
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
        Ok((paragraph, count, is_complete))
    }
}

/// Makes a length at the end of a part at least this long.
fn hold_up(len: &mut Elastic, least: Mpt) {
    len.min = len.min.max(least);
    len.opt = len.opt.max(least);
    len.max = len.max.max(least);
}
