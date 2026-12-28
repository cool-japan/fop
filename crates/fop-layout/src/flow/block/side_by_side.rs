//! Content side by side: the cells of a table row, the two parts of a list item
//!
//! The lists of the cells are merged into one list of boxes, each of which ends
//! at a [cut](SideBySide::cuts). So a row breaks across pages like any other
//! content.
//!
//! If the content after a page break is made again at another width, what is left of
//! the row is a row of its own. The lists of its cells keep their numbers and begin at
//! the joint where the page ended, [`Cell::first`].

use super::{BlockItem, BoxContent, Resume};
use crate::flow::axes::LogicalPoint;
use crate::flow::build::work;
use crate::flow::element::{BreakCost, BreakTo, Elastic, Item, List};
use crate::flow::frame::{between, Frame};
use crate::flow::Mpt;
use std::sync::Arc;

/// One of several parts side by side
#[derive(Clone, Debug)]
pub struct Cell {
    /// Its frame: a reference-area, or a part of a list, without a parent
    pub frame: Arc<Frame>,
    /// The width of the reference-area that its content is in. Indents are measured
    /// from the edges of this area, which begins at `at.i`.
    pub width: Mpt,
    /// Where it begins in the group if nothing is broken
    pub at: LogicalPoint,
    /// Its content, complete; border and padding of the cell are part of the
    /// joints at the ends.
    pub list: List<BlockItem>,
    /// The joint at which it begins: 0, or where the page before ended
    pub first: usize,
    /// How much of the room left over goes above the content: 0 to 1
    pub align: f32,
}

/// Rows or list items that can only be broken together
#[derive(Clone, Debug)]
pub struct SideBySide {
    /// The cells
    pub cells: Vec<Cell>,
    /// The number of boxes above each cut, for every cell. The first cut is the
    /// start of the group, the last one its end.
    pub cuts: Vec<Box<[u32]>>,
    /// How far each cut is from the start if nothing is broken
    heights: Vec<Mpt>,
    /// What the content asks for before the first box and after the last one of the
    /// row: breaks, and keeps of the first and last blocks in the cells
    outside: [BreakCost; 2],
}

/// What a part has of a cell
#[derive(Clone, Copy, Debug)]
pub struct Share<'g> {
    /// The cell
    pub cell: &'g Cell,
    /// The joint at which the part of it begins
    pub from: usize,
    /// The joint at which it ends, behind `from`
    pub to: usize,
    /// How far down it begins
    pub gap: Mpt,
}

impl Share<'_> {
    /// Its height
    #[must_use]
    pub fn height(&self) -> Mpt {
        self.cell.list.extent(self.from, self.to).opt
    }
}

/// The boxes of one row among those of a part
#[derive(Clone, Copy, Debug)]
pub struct RowPart<'l> {
    /// The row
    pub group: &'l Arc<SideBySide>,
    /// The cut at which the part begins
    pub from: u32,
    /// The cut at which it ends
    pub to: u32,
    /// The joint behind its last box
    pub end: usize,
}

impl List<BlockItem> {
    /// The part of a row that begins with the box `number` and ends at the joint `end` at
    /// the latest. `None` if the box is no part of a row.
    #[must_use]
    pub fn row(&self, number: usize, end: usize) -> Option<RowPart<'_>> {
        let BoxContent::Cut { group, cut } = &self.get(number)?.payload.content else {
            return None;
        };
        // Every cut has a box, one after the other.
        let left = (group.last_cut() - cut) as usize + 1;
        let count = left.min(end.saturating_sub(number));
        Some(RowPart {
            group,
            from: cut - 1,
            to: cut - 1 + count as u32,
            end: number + count,
        })
    }

    /// The distance from the top of a cell to the baseline of its first line
    #[must_use]
    pub fn first_baseline(&self) -> Option<Mpt> {
        let above = self.joint(0)?.after.opt;
        (0..self.len()).find_map(|number| {
            let item = self.get(number)?;
            let in_box = match &item.payload.content {
                BoxContent::Line { paragraph, line } => paragraph
                    .lines
                    .get(*line as usize)
                    .map(|line| line.baseline),
                BoxContent::Cut { group, cut: 1 } => {
                    let mut cells = group.cells.iter();
                    cells.find_map(|cell| Some(cell.at.b + cell.list.first_baseline()?))
                }
                BoxContent::Cut { .. } | BoxContent::Empty => None,
            };
            Some(above + self.inner(0, number + 1).opt - item.len.opt + in_box?)
        })
    }

    /// The object that has a break at a joint: in a row, the one in the first cell in
    /// which the break has a cost of the given kind
    #[must_use]
    pub fn broken_at(&self, joint: usize, is_cause: fn(&BreakCost) -> bool) -> Option<&Frame> {
        let item = self.get(joint)?;
        let in_cell = self.row(joint, joint + 1).and_then(|row| {
            let mut cells = row.group.going_on(row.from as usize);
            cells.find_map(|(cell, at)| {
                let cost = cell.list.joint(at).map(|joint| &joint.cost);
                cost.filter(|cost| is_cause(cost))?;
                cell.list.broken_at(at, is_cause)
            })
        });
        in_cell.or(Some(&*item.payload.frame))
    }

    /// What is asked for after the last box of a closed list. In the list itself a break
    /// there has no effect.
    fn asked_after(&self) -> BreakCost {
        let mut cost = self.joint(self.len()).map(|joint| joint.cost);
        let cost = cost.get_or_insert_default();
        if let Some(around) = self.between(self.len()) {
            cost.forced = around.forced();
        }
        let last = self.len().checked_sub(1).and_then(|last| self.get(last));
        if let Some(BoxContent::Cut { group, .. }) = last.map(|item| &item.payload.content) {
            cost.forced = cost.forced.or(group.outside[1].forced);
        }
        *cost
    }
}

/// A place where a cell may end
#[derive(Clone, Copy, Debug)]
struct Stop {
    height: Mpt,
    joint: u32,
    rank: Rank,
    forced: bool,
}

/// What a break of a cell costs, in the order in which the page breaker compares
type Rank = (u16, bool, [(i64, u16); 3]);

const FREE: Rank = (0, false, [(0, 0); 3]);

impl Cell {
    fn end(&self) -> u32 {
        u32::try_from(self.list.len()).unwrap_or(u32::MAX)
    }

    /// What it costs to end at a joint
    fn rank(&self, joint: usize) -> Rank {
        let Some(joint) = self.list.joint(joint).filter(|_| joint < self.list.len()) else {
            return FREE;
        };
        let cost = joint.cost;
        if cost.forced == BreakTo::None {
            (cost.page.always, cost.lines, cost.page.integers)
        } else {
            FREE
        }
    }

    /// All joints as places to end, from the first to the last one. They are in this
    /// order in the list of the cell, too, but the first one has another number there if
    /// the cell goes on from another page.
    fn joints(&self) -> Vec<Stop> {
        let mut height = self.at.b;
        (self.first..=self.list.len())
            .map(|joint| {
                height = height.max(self.at.b + self.list.extent(self.first, joint).opt);
                let cost = self.list.joint(joint).map(|j| j.cost.forced);
                Stop {
                    height,
                    joint: joint as u32,
                    rank: self.rank(joint),
                    forced: self.first < joint
                        && joint < self.list.len()
                        && cost.is_some_and(|f| f != BreakTo::None),
                }
            })
            .collect()
    }

    /// The joints at which it had best end, from the top.
    ///
    /// These are the joints that cost least. More expensive ones are used only
    /// between two of them that are more than `limit` apart, since the content
    /// between them would fit no page.
    fn stops(&self, joints: &[Stop], limit: Mpt) -> Vec<Stop> {
        let mut stops = Vec::new();
        let (root, below) = cheapest_first(joints);
        // Stretches between two stops, the first one on top; their cheapest
        // joint; and the rank at which the stretch around them was divided
        let mut open = vec![(0, joints.len() - 1, root, None)];
        let extent = |from, to| self.list.extent(self.first + from, self.first + to).opt;
        while let Some((from, to, joint, divided)) = open.pop() {
            if from >= to {
                continue;
            }
            let rank = joints[joint].rank;
            let divide =
                joint != 0 && (rank == FREE || divided == Some(rank) || extent(from, to) > limit);
            if divide {
                let [before, after] = below[joint];
                open.push((joint, to, after, Some(rank)));
                open.push((from, joint, before, None));
            } else {
                stops.push(joints[to]);
            }
        }
        stops
    }
}

/// Puts the joints inside of a cell into a tree in which each stands above the
/// more expensive ones around it, and of equal ones the first above the others.
///
/// Returns the first joint of all, and for each joint the next ones before and
/// after it. 0 is for none. So the cheapest joint of a stretch is known without
/// a look at the others.
fn cheapest_first(joints: &[Stop]) -> (usize, Vec<[usize; 2]>) {
    let mut below = vec![[0; 2]; joints.len()];
    let mut path: Vec<usize> = Vec::new();
    for joint in 1..joints.len().saturating_sub(1) {
        while let Some(last) = path.pop_if(|last| joints[*last].rank > joints[joint].rank) {
            below[joint][0] = last;
        }
        if let Some(&last) = path.last() {
            below[last][1] = joint;
        }
        path.push(joint);
    }
    (path.first().copied().unwrap_or(0), below)
}

impl SideBySide {
    /// Finds the cuts of a group.
    ///
    /// At a cut each cell ends with the last joint above it that costs least.
    /// `limit` is the height of the lowest part that may follow, without
    /// repeated headers and footers: where a cell has no good joint for longer
    /// than that, all of its joints are used. Between two of these cuts there
    /// are more expensive ones as far as they do not stand in the way, for the
    /// case that a break elsewhere costs even more.
    #[must_use]
    pub fn new(cells: Vec<Cell>, limit: Mpt) -> Self {
        let joints: Vec<Vec<Stop>> = cells.iter().map(Cell::joints).collect();
        let good = cells.iter().zip(&joints).map(|(c, j)| c.stops(j, limit));
        let good: Vec<Vec<Stop>> = good.collect();
        let mut group = Self {
            cuts: vec![cells.iter().map(|c| c.first as u32).collect()],
            cells,
            heights: vec![0],
            outside: Default::default(),
        };
        group.cut_at(&good);
        group.cut_between(&joints);
        work(group.cuts.len() * group.cells.len());
        // What is before the rest of a row is on another page.
        let is_rest = group.cells.iter().any(|cell| cell.first > 0);
        for cell in &group.cells {
            let [before, after] = &mut group.outside;
            let joint = cell.list.joint(0).filter(|_| !is_rest);
            before.join(&joint.map(|joint| joint.cost).unwrap_or_default());
            after.join(&cell.list.asked_after());
        }
        group
    }

    /// What the content of the cells asks for before the row (0) and after it (1): these
    /// keeps and breaks are at the edge of the row, not inside of it.
    #[must_use]
    pub const fn outside(&self, side: usize) -> &BreakCost {
        &self.outside[side]
    }

    /// The places in the cells at a cut
    ///
    /// # Panics
    ///
    /// If there is no such cut.
    #[must_use]
    pub fn places(&self, cut: u32) -> Vec<Resume> {
        let cells = self.cells.iter().zip(&self.cuts[cut as usize]);
        let places = cells.map(|(cell, &at)| {
            let joint = at as usize;
            cell.list.resume(joint).unwrap_or(Resume {
                joint,
                node: cell.frame.node,
                offset: 0,
                cells: Vec::new(),
                lines_before: 0,
            })
        });
        places.collect()
    }

    /// The cells as they are behind a cut. The lists of those that go on there are open,
    /// and their content is to be made again.
    ///
    /// # Panics
    ///
    /// If there is no such cut.
    #[must_use]
    pub fn rest(&self, cut: u32) -> Vec<Cell> {
        let above = self.heights[cut as usize];
        let cells = self.cells.iter().zip(&self.cuts[cut as usize]);
        let rest = cells.map(|(cell, &at)| {
            let first = at as usize;
            let mut list = cell.list.from_joint(first);
            if let Some(&end) = cell.list.joint(first).filter(|_| at == cell.end()) {
                list.close(end);
            }
            Cell {
                frame: Arc::clone(&cell.frame),
                at: LogicalPoint {
                    b: if at == 0 {
                        (cell.at.b - above).max(0)
                    } else {
                        0
                    },
                    ..cell.at
                },
                list,
                first,
                ..*cell
            }
        });
        rest.collect()
    }

    /// The cells that a part between two cuts has something of
    ///
    /// # Panics
    ///
    /// If there is no such cut.
    pub fn shares(&self, from: u32, to: u32) -> impl Iterator<Item = Share<'_>> {
        let (from, to) = (from as usize, to as usize);
        let above = self.heights[from];
        let ends = self.cuts[from].iter().zip(&self.cuts[to]);
        let cells = self.cells.iter().zip(ends).filter(|(_, (a, b))| a < b);
        cells.map(move |(cell, (&a, &b))| Share {
            cell,
            from: a as usize,
            to: b as usize,
            // A cell further down moves up by what stays on the old part.
            gap: if a == 0 {
                (cell.at.b - above).max(0)
            } else {
                0
            },
        })
    }

    /// The cells that are broken at a cut, and where
    fn going_on(&self, cut: usize) -> impl Iterator<Item = (&Cell, usize)> {
        let cells = self.cells.iter().zip(&self.cuts[cut]);
        let cells = cells.filter(|(cell, &at)| at > 0 && at < cell.end());
        cells.map(|(cell, &at)| (cell, at as usize))
    }

    /// How much higher the part between two cuts is at least if every reference-area is
    /// `wider`; see [`List::least_growth`]
    #[must_use]
    pub fn least_growth(&self, from: u32, to: u32, wider: Mpt) -> Mpt {
        let heights = self.shares(from, to).map(|share| {
            let growth = share.cell.list.least_growth(share.from, share.to, wider);
            share.gap + share.height() + growth.opt
        });
        heights.max().unwrap_or(0) - self.extent(from, to).opt
    }

    /// Adds the cuts at which every cell ends well, and the one at the end.
    fn cut_at(&mut self, stops: &[Vec<Stop>]) {
        let ends: Box<[u32]> = self.cells.iter().map(Cell::end).collect();
        let mut heights: Vec<Mpt> = stops.iter().flatten().map(|s| s.height).collect();
        heights.sort_unstable();
        heights.dedup();
        let (mut at, mut next) = (self.cuts[0].clone(), vec![0; stops.len()]);
        for height in heights {
            loop {
                let mut forced = false;
                for (cell, stops) in stops.iter().enumerate() {
                    while let Some(stop) = stops.get(next[cell]).filter(|s| s.height <= height) {
                        at[cell] = stop.joint;
                        next[cell] += 1;
                        // Nothing goes past a forced break before the cut.
                        if stop.forced {
                            forced = true;
                            break;
                        }
                    }
                }
                if at != ends && (forced || self.have_begun(&at, height)) {
                    self.cut(&at, height);
                }
                if !forced {
                    break;
                }
            }
        }
        self.cuts.push(ends);
        self.heights.push(0);
        let last = self.last_cut();
        self.heights[last as usize] = self.extent(0, last).opt;
    }

    /// Adds the cuts at other joints between those that are there.
    fn cut_between(&mut self, joints: &[Vec<Stop>]) {
        let cuts = std::mem::take(&mut self.cuts);
        let heights = std::mem::take(&mut self.heights);
        for (n, (to, &end)) in cuts.iter().zip(&heights).enumerate() {
            if let Some(n) = n.checked_sub(1) {
                let (from, start) = (&cuts[n], heights[n]);
                let mut stops: Vec<(usize, Stop)> = Vec::new();
                for (cell, joints) in joints.iter().enumerate() {
                    let first = self.cells[cell].first;
                    let [from, to] = [from[cell], to[cell]].map(|at| at as usize - first);
                    let inside = &joints[from..=to];
                    let inside = inside.iter().skip(1);
                    let inside = inside.filter(|s| s.height > start && s.height < end);
                    stops.extend(inside.map(|&stop| (cell, stop)));
                }
                stops.sort_by_key(|(_, s)| s.height);
                let mut at = from.clone();
                for (n, (cell, stop)) in stops.iter().enumerate() {
                    let now = at[*cell];
                    let rank = joints[*cell][now as usize - self.cells[*cell].first].rank;
                    if now == from[*cell] || stop.rank <= rank {
                        at[*cell] = stop.joint;
                    }
                    let same = stops
                        .get(n + 1)
                        .is_some_and(|(_, s)| s.height == stop.height);
                    if !same && at != *to && self.have_begun(&at, stop.height) {
                        self.cut(&at, stop.height);
                    }
                }
            }
            self.cuts.push(to.clone());
            self.heights.push(end);
        }
    }

    /// Whether every cell has content above a cut, unless it stands below it
    fn have_begun(&self, at: &[u32], height: Mpt) -> bool {
        let mut cells = self.cells.iter().zip(at);
        cells.all(|(c, &at)| at > 0 || c.end() == 0 || c.at.b >= height)
    }

    /// Adds a cut if it is not the same as the one before.
    fn cut(&mut self, at: &[u32], height: Mpt) {
        if self.cuts.last().is_some_and(|last| **last != *at) {
            self.cuts.push(at.into());
            self.heights.push(height);
        }
    }

    /// The number of the cut at the end
    #[must_use]
    pub fn last_cut(&self) -> u32 {
        u32::try_from(self.cuts.len() - 1).unwrap_or(u32::MAX)
    }

    /// The exact height of the content between two cuts, without anything that
    /// is repeated.
    ///
    /// # Panics
    ///
    /// If there is no such cut.
    #[must_use]
    pub fn extent(&self, from: u32, to: u32) -> Elastic {
        let heights = self
            .shares(from, to)
            .map(|share| share.gap + share.height());
        Elastic::rigid(heights.max().unwrap_or(0))
    }

    /// What a break at a cut costs in the cells that go on after it
    fn cost(&self, cut: usize) -> BreakCost {
        let mut cost = BreakCost::default();
        for (index, (cell, &at)) in self.cells.iter().zip(&self.cuts[cut]).enumerate() {
            if at == 0 || at >= cell.end() {
                continue;
            }
            let Some(joint) = cell.list.joint(at as usize) else {
                continue;
            };
            let before = cut.checked_sub(1).map(|cut| self.cuts[cut][index]);
            if joint.cost.forced == BreakTo::None {
                cost.join(&joint.cost);
            } else if before.is_some_and(|before| before < at) {
                // The break is made where the cell arrives, not at later cuts
                // that it takes no part in.
                cost.forced = cost.forced.or(joint.cost.forced);
            }
        }
        cost
    }

    /// The last cut before which every cell goes on that is not complete, whose list ends
    /// too early. What follows it is not to be used.
    #[must_use]
    pub fn last_cut_within(&self, is_complete: &[bool]) -> u32 {
        let goes_on = |cut: &[u32]| {
            let mut cells = self.cells.iter().zip(cut).zip(is_complete);
            cells.all(|((cell, &at), &is_complete)| is_complete || at < cell.end())
        };
        // The cuts are in order. At the first one everything goes on.
        let count = self.cuts.partition_point(|cut| goes_on(cut));
        u32::try_from(count.saturating_sub(1)).unwrap_or(u32::MAX)
    }

    /// Adds the group to a list, with one box for each cut.
    ///
    /// `first` has the frame of the group and what stands in front of it. The
    /// boxes cite the inserts of the cells up to their cut; if these are not
    /// numbered in the order of the cuts, a box may cite some that belong to a
    /// later one.
    pub fn append_to(self: Arc<Self>, list: &mut List<BlockItem>, first: BlockItem) {
        let last = self.last_cut();
        self.append_up_to(last, list, first);
    }

    /// Adds only the boxes up to the cut `to`; see [`SideBySide::append_to`].
    pub fn append_up_to(self: Arc<Self>, to: u32, list: &mut List<BlockItem>, first: BlockItem) {
        let last = self.last_cut();
        let total = self.extent(0, last).opt;
        let frame = Arc::clone(&first.frame);
        let inside = between(Some(&frame), &[], Some(&frame)).joint(false);
        let mut cited = list.cited(list.len());
        // How far the boxes reach that are in the list
        let mut done = 0;
        let mut first = Some(first);
        for cut in 1..=to.min(last) {
            // What is above the cut and what is below it have exact heights.
            // The box ends where the rest begins, and the joint makes up for the
            // difference on both sides.
            let rest = self.extent(cut, last).opt;
            let end = if cut == last {
                total
            } else {
                (total - rest).max(done)
            };
            let len = Elastic::rigid(end - done);
            let cites = self.cites(cut).max(cited);
            let content = BoxContent::Cut {
                group: Arc::clone(&self),
                cut,
            };
            if let Some(first) = first.take() {
                let payload = BlockItem { content, ..first };
                let mut joint = list.joint_before(&payload, false);
                joint.cost.join(&self.cost(0));
                let inserts = cited..cites;
                list.push(
                    joint,
                    Item {
                        len,
                        inserts,
                        payload,
                    },
                );
            } else {
                let mut joint = inside;
                let before = self.extent(0, cut - 1).opt - done;
                let after = self.extent(cut - 1, last).opt - (total - done);
                joint.before += Elastic::rigid(before);
                joint.after += Elastic::rigid(after);
                joint.cost.join(&self.cost(cut as usize - 1));
                list.push(
                    joint,
                    Item {
                        len,
                        inserts: cited..cites,
                        payload: BlockItem::new(Arc::clone(&frame), content),
                    },
                );
            }
            cited = cites;
            done = end;
        }
    }

    /// The number after the last insert that is cited above a cut
    fn cites(&self, cut: u32) -> u32 {
        let cells = self.cells.iter().zip(&self.cuts[cut as usize]);
        let cited = cells.map(|(cell, &at)| cell.list.cited(at as usize));
        cited.max().unwrap_or(0)
    }
}
