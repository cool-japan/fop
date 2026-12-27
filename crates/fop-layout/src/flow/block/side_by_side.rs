//! Content side by side: the cells of a table row, the two parts of a list item
//!
//! The lists of the cells are merged into one list of boxes, each of which ends
//! at a [cut](SideBySide::cuts). So a row breaks across pages like any other
//! content.

use super::{BlockItem, BoxContent};
use crate::flow::axes::LogicalPoint;
use crate::flow::element::{BreakTo, Elastic, Item, List, Tally};
use crate::flow::frame::{between, Frame};
use crate::flow::Mpt;
use std::sync::Arc;

/// One of several parts side by side
#[derive(Clone, Debug)]
pub struct Cell {
    /// Its frame: a reference-area without a parent
    pub frame: Arc<Frame>,
    /// Where it begins in the group if nothing is broken
    pub at: LogicalPoint,
    /// Its content, complete; border and padding of the cell are part of the
    /// joints at the ends.
    pub list: List<BlockItem>,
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

    /// All joints as places to end, from the first to the last one
    fn joints(&self) -> Vec<Stop> {
        let mut height = self.at.b;
        (0..=self.list.len())
            .map(|joint| {
                height = height.max(self.at.b + self.list.extent(0, joint).opt);
                let cost = self.list.joint(joint).map(|j| j.cost.forced);
                Stop {
                    height,
                    joint: joint as u32,
                    rank: self.rank(joint),
                    forced: 0 < joint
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
        let mut open = vec![(0, self.list.len(), root, None)];
        while let Some((from, to, joint, divided)) = open.pop() {
            if from >= to {
                continue;
            }
            let rank = joints[joint].rank;
            let divide = joint != 0
                && (rank == FREE
                    || divided == Some(rank)
                    || self.list.extent(from, to).opt > limit);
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
            cuts: vec![vec![0; cells.len()].into()],
            cells,
            heights: vec![0],
        };
        group.cut_at(&good);
        group.cut_between(&joints);
        group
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
                    let inside = &joints[from[cell] as usize..=to[cell] as usize];
                    let inside = inside.iter().skip(1);
                    let inside = inside.filter(|s| s.height > start && s.height < end);
                    stops.extend(inside.map(|&stop| (cell, stop)));
                }
                stops.sort_by_key(|(_, s)| s.height);
                let mut at = from.clone();
                for (n, (cell, stop)) in stops.iter().enumerate() {
                    let now = at[*cell];
                    let rank = joints[*cell][now as usize].rank;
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
        let (from, to) = (from as usize, to as usize);
        let above = self.heights[from];
        let cells = self
            .cells
            .iter()
            .zip(self.cuts[from].iter().zip(&self.cuts[to]));
        let height = cells
            .filter(|(_, (a, b))| a < b)
            .map(|(cell, (&a, &b))| {
                // A cell further down moves up by what stays on the old part.
                let gap = if a == 0 {
                    (cell.at.b - above).max(0)
                } else {
                    0
                };
                gap + cell.list.extent(a as usize, b as usize).opt
            })
            .max();
        Elastic::rigid(height.unwrap_or(0))
    }

    /// The conditions that a break at a cut violates in the cells that go on
    /// after it
    fn cost(&self, cut: usize) -> ([Tally; 2], bool, BreakTo) {
        let (mut keeps, mut lines, mut forced) = ([Tally::FREE; 2], false, BreakTo::None);
        for (index, (cell, &at)) in self.cells.iter().zip(&self.cuts[cut]).enumerate() {
            if at == 0 || at >= cell.end() {
                continue;
            }
            let Some(joint) = cell.list.joint(at as usize) else {
                continue;
            };
            if joint.cost.forced == BreakTo::None {
                keeps[0] += joint.cost.column;
                keeps[1] += joint.cost.page;
                lines |= joint.cost.lines;
            } else if self.cuts[cut - 1][index] < at {
                // The break is made where the cell arrives, not at later cuts
                // that it takes no part in.
                forced = forced.or(joint.cost.forced);
            }
        }
        (keeps, lines, forced)
    }

    /// Adds the group to a list, with one box for each cut.
    ///
    /// `first` has the frame of the group and what stands in front of it. The
    /// boxes cite the inserts of the cells up to their cut; if these are not
    /// numbered in the order of the cuts, a box may cite some that belong to a
    /// later one.
    pub fn append_to(self: Arc<Self>, list: &mut List<BlockItem>, first: BlockItem) {
        let last = self.last_cut();
        let total = self.extent(0, last).opt;
        let frame = Arc::clone(&first.frame);
        let inside = between(Some(&frame), &[], Some(&frame)).joint(false);
        let mut cited = list.cited(list.len());
        // How far the boxes reach that are in the list
        let mut done = 0;
        let mut first = Some(first);
        for cut in 1..=last {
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
                list.append(len, cited..cites, false, payload);
            } else {
                let mut joint = inside;
                let before = self.extent(0, cut - 1).opt - done;
                let after = self.extent(cut - 1, last).opt - (total - done);
                joint.before += Elastic::rigid(before);
                joint.after += Elastic::rigid(after);
                let ([column, page], lines, forced) = self.cost(cut as usize - 1);
                joint.cost.column += column;
                joint.cost.page += page;
                joint.cost.lines = lines;
                joint.cost.forced = forced;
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
