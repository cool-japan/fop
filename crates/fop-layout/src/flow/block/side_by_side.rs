//! Content side by side: the cells of a table row, the two parts of a list item
//!
//! The lists of the cells are merged into one list of boxes, each of which ends
//! at a cut. So a row breaks across pages like any other
//! content.
//!
//! If the content after a page break is made again at another width, what is left of
//! the row is a row of its own. The lists of its cells keep their numbers and begin at
//! the joint where the page ended, [`Cell::first`].
//!
//! Table rows that cells span together are one group with several [rows](Row). A cut is
//! inside of a row or between two of them. Cells of rows above it are complete there, and
//! those of rows below have not begun, so that a cut needs the places only for the cells
//! of one row.

use super::table::rows::TableRows;
use super::{BlockItem, BoxContent, Resume};
use crate::flow::axes::LogicalPoint;
use crate::flow::build::work;
use crate::flow::element::{BreakCost, BreakTo, Elastic, Item, List};
use crate::flow::frame::{between, violated, Frame};
use crate::flow::page::inserts::Note;
use crate::flow::Mpt;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

/// One of several parts side by side
#[derive(Clone, Debug)]
pub struct Cell {
    /// Its frame: a reference-area, or a part of a list, without a parent
    pub frame: Arc<Frame>,
    /// The width of the reference-area that its content is in. Indents are measured
    /// from the edges of this area, which begins at `at.i`.
    pub width: Mpt,
    /// Where it begins in its first row if nothing is broken
    pub at: LogicalPoint,
    /// Its content, complete; border and padding of the cell are part of the
    /// joints at the ends.
    pub list: List<BlockItem>,
    /// The joint at which it begins: 0, or where the page before ended
    pub first: usize,
    /// How much of the room left over goes above the content: 0 to 1
    pub align: f32,
    /// The rows of the group that it is in
    pub rows: Range<u32>,
    /// The distance of its box from the lines between the rows, where it begins and
    /// where it ends
    pub gap: Mpt,
    /// How high it is at least with both gaps if it is not broken. If it is in one row only,
    /// [`Row::least`] is for this.
    pub least: Mpt,
}

impl Cell {
    /// A cell in a group with one row, at its top
    #[must_use]
    pub const fn new(frame: Arc<Frame>, start: Mpt, width: Mpt, list: List<BlockItem>) -> Self {
        Self {
            frame,
            width,
            at: LogicalPoint { i: start, b: 0 },
            list,
            first: 0,
            align: 0.0,
            rows: 0..1,
            gap: 0,
            least: 0,
        }
    }
}

/// One of the rows in a group
#[derive(Clone, Debug, Default)]
pub struct Row {
    /// The frame of an `fo:table-row`, without a parent. Its keeps and breaks count at
    /// the edges of the row.
    pub frame: Option<Arc<Frame>>,
    /// How high it is at least; of a row that goes on from the page before, the rest
    pub least: Mpt,
}

/// A place where a group can be broken
#[derive(Clone, Debug)]
struct Cut {
    /// The first row that is not complete above it
    row: u32,
    /// Whether this row has begun above it
    inside: bool,
    /// How far it is from the start if nothing is broken
    height: Mpt,
    /// The number of boxes above it, for every cell of the row
    at: Box<[u32]>,
}

/// Rows or list items that can only be broken together
#[derive(Clone, Debug)]
pub struct SideBySide {
    /// The cells
    pub cells: Vec<Cell>,
    rows: Vec<Row>,
    /// For every row the numbers of the cells that are in it
    in_rows: Vec<Vec<u32>>,
    /// Where every row begins if nothing is broken, and where the last one ends
    tops: Vec<Mpt>,
    /// How high the group is from the start of a row on if it is broken there, for every
    /// row behind the first one and for the end
    rests: Vec<Mpt>,
    /// The first cut is the start of the group, the last one its end.
    cuts: Vec<Cut>,
    /// What the content asks for before the first box and after the last one of the
    /// row: breaks, and keeps of the first and last blocks in the cells
    outside: [BreakCost; 2],
    /// What the rows are in a table
    pub table: Option<TableRows>,
}

/// The rows that a part has something of
#[derive(Clone, Debug)]
pub struct PartRows {
    /// The number of the first one
    pub first: u32,
    /// Where each of them begins in the part, and where the last one ends
    pub tops: Vec<Mpt>,
    /// Whether the first one goes on from the page before, and the last one on the next
    pub broken: [bool; 2],
}

/// The box of a cell in a part
#[derive(Clone, Copy, Debug)]
pub struct Placed<'g> {
    /// The number of the cell
    pub number: usize,
    /// The cell
    pub cell: &'g Cell,
    /// The joints of its content that is in the part. They are equal if there is none.
    pub joints: [usize; 2],
    /// Where the box begins and ends in the part
    pub edges: [Mpt; 2],
    /// How far its content is moved down in it
    pub shift: Mpt,
    /// Whether it goes on from the page before, and on the next one
    pub broken: [bool; 2],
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
                    cells.find_map(|cell| Some(cell.gap + cell.at.b + cell.list.first_baseline()?))
                }
                BoxContent::Viewport(viewport) => viewport.first_baseline(),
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

/// The places where a cell may end
#[derive(Debug, Default)]
struct Stops {
    /// All of them
    all: Vec<Stop>,
    /// For each of them the cheapest one up to it, the last of equal ones. The start is
    /// left out.
    cheapest: Vec<u32>,
    /// Those that cost least
    best: Vec<Stop>,
}

impl Stops {
    fn new(all: Vec<Stop>, best: Vec<Stop>) -> Self {
        let mut least: Option<Stop> = None;
        let cheapest = all.iter().enumerate().map(|(number, &stop)| {
            if number > 0 && least.is_none_or(|least| stop.rank <= least.rank) {
                least = Some(stop);
            }
            least.map_or(0, |stop| stop.joint)
        });
        Self {
            cheapest: cheapest.collect(),
            all,
            best,
        }
    }
}

/// A cell in a row
#[derive(Debug)]
struct Column {
    /// Its number
    cell: usize,
    /// Whether this is the last row that it is in
    is_ending: bool,
    stops: Arc<Stops>,
    /// How many of the best places are in this row or above it
    count: usize,
}

impl Column {
    /// The last one of the joints behind the first box and above `bottom` that cost least,
    /// or 0 if there is none
    fn cheapest_above(&self, bottom: Mpt) -> u32 {
        // The heights never fall.
        let above = self.stops.all.partition_point(|stop| stop.height <= bottom);
        let last = above.checked_sub(1);
        last.map_or(0, |last| self.stops.cheapest[last])
    }

    fn best(&self) -> &[Stop] {
        &self.stops.best[..self.count]
    }
}

/// What a break of a cell costs, in the order in which the page breaker compares
type Rank = (u16, bool, [(i64, u16); 3]);

const FREE: Rank = (0, false, [(0, 0); 3]);

impl Cell {
    /// The height of a part of its content, which is not empty, with the room around it.
    /// `used` is what the page before has of the room above it.
    fn len(&self, [from, to]: [usize; 2], used: Mpt) -> Mpt {
        let [is_start, is_end] = [from == 0, to == self.list.len()];
        let above = if is_start {
            (self.gap + self.at.b - used).max(0)
        } else {
            0
        };
        let below = if is_end { self.gap } else { 0 };
        let len = above + self.list.extent(from, to).opt + below;
        if is_start && is_end && used == 0 {
            len.max(self.least)
        } else {
            len
        }
    }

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
    /// the cell goes on from another page. `top` is the place of its first row.
    fn joints(&self, top: Mpt) -> Vec<Stop> {
        let mut height = top;
        (self.first..=self.list.len())
            .map(|joint| {
                if joint > self.first {
                    height = height.max(top + self.len([self.first, joint], 0));
                }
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
    /// Finds the cuts of a group of rows. It begins with the row `start.0`, which goes on from
    /// another page if `start.1` is set. The cells of the rows before it are complete.
    ///
    /// At a cut each cell ends with the last joint above it that costs least.
    /// `limit` is the height of the lowest part that may follow, without
    /// repeated headers and footers: where a cell has no good joint for longer
    /// than that, all of its joints are used. Between two of these cuts there
    /// are more expensive ones as far as they do not stand in the way, for the
    /// case that a break elsewhere costs even more.
    #[must_use]
    pub fn with_rows(cells: Vec<Cell>, rows: Vec<Row>, start: (u32, bool), limit: Mpt) -> Self {
        let mut in_rows = vec![Vec::new(); rows.len()];
        for (number, cell) in (0..).zip(&cells) {
            for row in cell.rows.clone() {
                if let Some(cells) = in_rows.get_mut(row as usize) {
                    cells.push(number);
                }
            }
        }
        let (row, inside) = start;
        let mut group = Self {
            tops: vec![0; row as usize + 1],
            rests: Vec::new(),
            cuts: Vec::new(),
            cells,
            rows,
            in_rows,
            outside: Default::default(),
            table: None,
        };
        let first = Cut {
            row,
            inside,
            height: 0,
            at: group.at_start(row),
        };
        let last = group.rows.len() as u32;
        let end = Cut {
            row: last,
            inside: false,
            height: 0,
            at: Box::default(),
        };
        let tops = group.tops_between(&first, &end, &Cell::len);
        group.tops.extend(tops.into_iter().skip(1));
        group.rests = group.rests_from(row as usize);
        let mut at = first.at.to_vec();
        group.cuts.push(first);
        let mut stops = HashMap::new();
        for row in row as usize..group.rows.len() {
            at = group.cut_row(row, at, limit, &mut stops);
        }
        work(group.cuts.iter().map(|cut| 1 + cut.at.len()).sum());
        // What is before the rest of a row is on another page.
        if row == 0 && !inside {
            group.outside[0] = group.asked_between(0);
        }
        group.outside[1] = group.asked_between(last);
        group
    }

    /// How high its rows are together if they are not broken
    #[must_use]
    pub fn height(&self) -> Mpt {
        match &*self.tops {
            [top, .., bottom] => bottom - top,
            _ => 0,
        }
    }

    /// The same cells in the same rows, the last of which is higher by `more`
    #[must_use]
    pub fn with_last_row(
        &self,
        cells: Vec<Cell>,
        mut rows: Vec<Row>,
        more: Mpt,
        limit: Mpt,
    ) -> Self {
        if let (Some(row), &[.., top, bottom]) = (rows.last_mut(), &*self.tops) {
            row.least = bottom - top + more;
        }
        Self::with_rows(cells, rows, (0, false), limit)
    }

    /// For every cell of a row the joint at which it begins
    fn at_start(&self, row: u32) -> Box<[u32]> {
        let cells = self.in_rows.get(row as usize).into_iter().flatten();
        cells
            .map(|&c| self.cells[c as usize].first as u32)
            .collect()
    }

    /// What the content of the cells asks for before the row (0) and after it (1): these
    /// keeps and breaks are at the edge of the row, not inside of it.
    #[must_use]
    pub const fn outside(&self, side: usize) -> &BreakCost {
        &self.outside[side]
    }

    /// The number of boxes of a cell above a cut
    fn above(&self, cut: &Cut, number: usize) -> usize {
        let cell = &self.cells[number];
        if cell.rows.end <= cut.row {
            return cell.list.len();
        }
        let cells = self.in_rows.get(cut.row as usize);
        let place = cells.and_then(|cells| cells.binary_search(&(number as u32)).ok());
        place.map_or(cell.first, |place| cut.at[place] as usize)
    }

    /// The number of boxes above a cut, for every cell
    ///
    /// # Panics
    ///
    /// If there is no such cut.
    #[must_use]
    pub fn boxes_above(&self, cut: u32) -> Vec<u32> {
        let cut = &self.cuts[cut as usize];
        let cells = 0..self.cells.len();
        cells.map(|cell| self.above(cut, cell) as u32).collect()
    }

    /// The first row that is not complete above a cut, and whether it has begun there
    ///
    /// # Panics
    ///
    /// If there is no such cut.
    #[must_use]
    pub fn row_at(&self, cut: u32) -> (u32, bool) {
        let cut = &self.cuts[cut as usize];
        (cut.row, cut.inside)
    }

    /// The places in the cells at a cut
    ///
    /// # Panics
    ///
    /// If there is no such cut.
    #[must_use]
    pub fn places(&self, cut: u32) -> Vec<Resume> {
        let cells = self.cells.iter().zip(self.boxes_above(cut));
        let places = cells.map(|(cell, at)| {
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
        let above = self.used(&self.cuts[cut as usize]);
        let (row, _) = self.row_at(cut);
        let cells = self.cells.iter().zip(self.boxes_above(cut));
        let rest = cells.map(|(cell, at)| {
            let first = at as usize;
            let mut list = cell.list.tail_from(first);
            if let Some(&end) = cell.list.joint(first).filter(|_| at == cell.end()) {
                list.close(end);
            }
            // What the page before has of the room above it
            let used = if cell.rows.start == row { above } else { 0 };
            Cell {
                frame: Arc::clone(&cell.frame),
                at: LogicalPoint {
                    b: if at == 0 {
                        (cell.at.b - used).max(-cell.gap)
                    } else {
                        0
                    },
                    ..cell.at
                },
                list,
                first,
                rows: cell.rows.clone(),
                ..*cell
            }
        });
        rest.collect()
    }

    /// The rows as they are behind a cut
    ///
    /// # Panics
    ///
    /// If there is no such cut.
    #[must_use]
    pub fn rows_after(&self, cut: u32) -> Vec<Row> {
        let mut rows = self.rows.clone();
        let cut = &self.cuts[cut as usize];
        let used = self.used(cut);
        if let Some(row) = rows.get_mut(cut.row as usize) {
            row.least -= used;
        }
        rows
    }

    /// How much of the row that is not complete is above a cut
    fn used(&self, cut: &Cut) -> Mpt {
        if cut.inside {
            cut.height - self.tops[cut.row as usize]
        } else {
            0
        }
    }

    /// The rows
    #[must_use]
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// The rows of a part between two cuts
    ///
    /// # Panics
    ///
    /// If there is no such cut.
    #[must_use]
    pub fn part_rows(&self, from: u32, to: u32) -> PartRows {
        let (from, to) = (&self.cuts[from as usize], &self.cuts[to as usize]);
        PartRows {
            first: from.row,
            tops: self.tops_between(from, to, &Cell::len),
            broken: [from.inside, to.inside],
        }
    }

    /// Where the rows of a part begin in it, and where the last one ends. `len` gives the
    /// height of a part of a cell, as [`Cell::len`] does.
    fn tops_between(
        &self,
        from: &Cut,
        to: &Cut,
        len: &dyn Fn(&Cell, [usize; 2], Mpt) -> Mpt,
    ) -> Vec<Mpt> {
        let first = from.row as usize;
        let end = to.row as usize + usize::from(to.inside);
        let used = self.used(from);
        let mut tops = vec![0];
        for row in first..end {
            let top = tops[row - first];
            let mut bottom = top;
            if row < to.row as usize {
                let used = if row == first { used } else { 0 };
                bottom += (self.rows[row].least - used).max(0);
            }
            work(1);
            for &number in &self.in_rows[row] {
                work(1);
                let number = number as usize;
                let cell = &self.cells[number];
                let start = cell.rows.start as usize;
                if cell.rows.end as usize != row + 1 && row + 1 != end {
                    continue;
                }
                let joints = [from, to].map(|cut| self.above(cut, number));
                if joints[0] < joints[1] {
                    let used = if start == first { used } else { 0 };
                    let len = len(cell, joints, used);
                    bottom = bottom.max(tops[start.max(first) - first] + len);
                }
            }
            tops.push(bottom);
        }
        tops
    }

    /// [`Self::rests`] of a group that begins in the row `first`. The last row ends below
    /// every chain of cells and rows, one after the other, so that this is the height of
    /// the highest chain. It is found from the end upwards.
    fn rests_from(&self, first: usize) -> Vec<Mpt> {
        let mut rests = vec![0; self.rows.len() + 1];
        for row in (first + 1..self.rows.len()).rev() {
            work(1);
            let mut rest = rests[row + 1] + self.rows[row].least.max(0);
            for &number in &self.in_rows[row] {
                work(1);
                let cell = &self.cells[number as usize];
                // Those of the rows above are on both sides of the break.
                if cell.rows.start as usize == row && cell.first < cell.list.len() {
                    let len = cell.len([cell.first, cell.list.len()], 0);
                    rest = rest.max(len + rests[cell.rows.end as usize]);
                }
            }
            rests[row] = rest;
        }
        rests
    }

    /// How high the group is below a cut
    fn rest_after(&self, cut: &Cut) -> Mpt {
        let row = cut.row as usize;
        let Some(cells) = self.in_rows.get(row) else {
            return 0;
        };
        let used = self.used(cut);
        let mut rest = self.rests[row + 1] + (self.rows[row].least - used).max(0);
        for (&number, &from) in cells.iter().zip(&cut.at) {
            work(1);
            let cell = &self.cells[number as usize];
            let joints = [from as usize, cell.list.len()];
            if joints[0] < joints[1] {
                let used = if cell.rows.start == cut.row { used } else { 0 };
                rest = rest.max(cell.len(joints, used) + self.rests[cell.rows.end as usize]);
            }
        }
        rest
    }

    /// The cells that a part between two cuts has a box of, in the order of their numbers
    ///
    /// # Panics
    ///
    /// If there is no such cut.
    #[must_use]
    pub fn placed(&self, from: u32, to: u32) -> Vec<Placed<'_>> {
        let rows = self.part_rows(from, to);
        let (first, count) = (rows.first as usize, rows.tops.len() - 1);
        let (from, to) = (&self.cuts[from as usize], &self.cuts[to as usize]);
        let mut numbers: Vec<u32> = Vec::new();
        for row in first..first + count {
            let begins = |&&number: &&u32| {
                row == first || self.cells[number as usize].rows.start as usize == row
            };
            numbers.extend(self.in_rows[row].iter().filter(begins));
        }
        numbers.sort_unstable();
        let used = self.used(from);
        let place = |number: u32| {
            let number = number as usize;
            let cell = &self.cells[number];
            let range = cell.rows.start as usize..cell.rows.end as usize;
            let last = first + count;
            // It has begun before if the part begins in one of its rows.
            let has_begun = range.start < first || range.start == first && from.inside;
            let goes_on = range.end > last || range.end == last && to.inside;
            let joints = [from, to].map(|cut| self.above(cut, number));
            let top = rows.tops[range.start.max(first) - first];
            let bottom = rows.tops[range.end.min(last) - first];
            let used = if range.start == first { used } else { 0 };
            let top = top + if has_begun { 0 } else { cell.gap };
            let bottom = (bottom - if goes_on { 0 } else { cell.gap }).max(top);
            let mut shift = 0;
            if joints[0] < joints[1] {
                if joints[0] == 0 {
                    let gap = if has_begun { 0 } else { cell.gap };
                    shift = (cell.gap + cell.at.b - used - gap).max(0);
                }
                if joints[1] == cell.list.len() {
                    let len = cell.list.extent(joints[0], joints[1]).opt;
                    let room = (bottom - top - shift - len).max(0);
                    // `align` is one of three numbers that are exact.
                    shift += (room as f64 * f64::from(cell.align)) as Mpt;
                }
            }
            Placed {
                number,
                cell,
                joints,
                edges: [top, bottom],
                shift,
                broken: [has_begun, goes_on],
            }
        };
        numbers.into_iter().map(place).collect()
    }

    /// The cells that a part between two cuts has something of
    ///
    /// # Panics
    ///
    /// If there is no such cut.
    pub fn shares(&self, from: u32, to: u32) -> impl Iterator<Item = Share<'_>> {
        let placed = self.placed(from, to).into_iter();
        let shares = placed.filter(|placed| placed.joints[0] < placed.joints[1]);
        shares.map(|placed| Share {
            cell: placed.cell,
            from: placed.joints[0],
            to: placed.joints[1],
            gap: placed.edges[0] + placed.shift,
        })
    }

    /// The cells that are broken at a cut, and where
    fn going_on(&self, cut: usize) -> impl Iterator<Item = (&Cell, usize)> {
        let cut = &self.cuts[cut];
        let cells = self.in_rows.get(cut.row as usize).into_iter().flatten();
        let cells = cells
            .zip(&cut.at)
            .map(|(&c, &at)| (&self.cells[c as usize], at));
        let cells = cells.filter(|(cell, at)| *at > 0 && *at < cell.end());
        cells.map(|(cell, at)| (cell, at as usize))
    }

    /// How much higher the part between two cuts is at least if every reference-area is
    /// `wider`; see [`List::least_growth`]
    #[must_use]
    pub fn least_growth(&self, from: u32, to: u32, wider: Mpt) -> Mpt {
        // How the columns of a table share a loss is not known here.
        let wider = if self.table.is_some() {
            wider.max(0)
        } else {
            wider
        };
        let len = |cell: &Cell, joints: [usize; 2], used| {
            let growth = cell.list.least_growth(joints[0], joints[1], wider).opt;
            (cell.len(joints, used) + growth).max(0)
        };
        let (a, b) = (&self.cuts[from as usize], &self.cuts[to as usize]);
        let height = self.tops_between(a, b, &len).pop();
        height.unwrap_or(0) - self.extent(from, to).opt
    }

    /// Adds the cuts in a row and the one at its end. `start` has the number of boxes above
    /// it for each of its cells, and the result those for the next row.
    fn cut_row(
        &mut self,
        row: usize,
        start: Vec<u32>,
        limit: Mpt,
        known: &mut HashMap<u32, Arc<Stops>>,
    ) -> Vec<u32> {
        let numbers = std::mem::take(&mut self.in_rows[row]);
        let (top, bottom) = (self.tops[row], self.tops[row + 1]);
        let mut columns = Vec::with_capacity(numbers.len());
        for &number in &numbers {
            let cell = &self.cells[number as usize];
            let stops = known.entry(number).or_insert_with(|| {
                let all = cell.joints(self.tops[cell.rows.start as usize]);
                let best = cell.stops(&all, limit);
                Arc::new(Stops::new(all, best))
            });
            let stops = Arc::clone(stops);
            let is_ending = cell.rows.end as usize == row + 1;
            if is_ending {
                known.remove(&number);
            }
            // The rest of a cell that goes on is for the rows below.
            let best = &stops.best;
            let count = if is_ending {
                best.len()
            } else {
                best.partition_point(|stop| stop.height <= bottom)
            };
            columns.push(Column {
                cell: number as usize,
                is_ending,
                count,
                stops,
            });
        }

        let mut found = vec![(start, top)];
        self.cut_at(&columns, &mut found);
        // How far every cell has come at the end of the row
        let last = &found[found.len() - 1].0;
        let ends = columns.iter().zip(last).map(|(column, &at)| {
            if column.is_ending {
                self.cells[column.cell].end()
            } else {
                let best = column.best().last();
                let at = best.map_or(at, |stop| stop.joint.max(at));
                // Rather a bad place than no break between the rows at all
                if at == 0 {
                    column.cheapest_above(bottom)
                } else {
                    at
                }
            }
        });
        let end: Vec<u32> = ends.collect();
        let mut going_on = columns.iter().zip(&end).filter(|(c, _)| !c.is_ending);
        let is_break = going_on.all(|(_, &at)| at > 0);
        found.push((end.clone(), bottom));
        for (at, height) in self.cut_between(&columns, &found) {
            self.cuts.push(Cut {
                row: row as u32,
                inside: true,
                height,
                at: at.into(),
            });
        }

        let below = self.in_rows.get(row + 1).into_iter().flatten();
        let below = below.map(|number| {
            let place = numbers.binary_search(number).ok();
            place.map_or(self.cells[*number as usize].first as u32, |at| end[at])
        });
        let below: Vec<u32> = below.collect();
        self.in_rows[row] = numbers;
        if is_break {
            self.cuts.push(Cut {
                row: row as u32 + 1,
                inside: false,
                height: bottom,
                at: below.clone().into(),
            });
        }
        below
    }

    /// Whether a cut with these places is inside of a row. If all cells that end in the row
    /// are complete, only the end of the row is left.
    fn is_inside(&self, columns: &[Column], at: &[u32]) -> bool {
        let mut places = columns.iter().zip(at);
        places.any(|(column, &at)| column.is_ending && at < self.cells[column.cell].end())
    }

    /// Finds the cuts at which every cell ends well, except for that at the end.
    fn cut_at(&self, columns: &[Column], found: &mut Vec<(Vec<u32>, Mpt)>) {
        let mut at = found[0].0.clone();
        // Cells of the rows above have passed some of their stops.
        let next = columns.iter().zip(&at);
        let next = next.map(|(column, &at)| {
            let is_known = |stop: &Stop| stop.joint <= at;
            column.best().partition_point(is_known)
        });
        let mut next: Vec<usize> = next.collect();
        let stops = columns.iter().zip(&next);
        let stops = stops.flat_map(|(column, &next)| column.best().iter().skip(next));
        let mut heights: Vec<Mpt> = stops.map(|stop| stop.height).collect();
        work(heights.len());
        heights.sort_unstable();
        heights.dedup();
        for height in heights {
            loop {
                let mut forced = false;
                for (cell, column) in columns.iter().enumerate() {
                    let stops = column.best();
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
                let is_new = found.last().is_none_or(|(last, _)| *last != at);
                let is_cut = forced || self.have_begun(columns, &at, height);
                if is_new && is_cut && self.is_inside(columns, &at) {
                    found.push((at.clone(), height));
                }
                if !forced {
                    break;
                }
            }
        }
    }

    /// Adds the cuts at other joints between those that are there, and gives all but the
    /// first and the last one.
    fn cut_between(&self, columns: &[Column], found: &[(Vec<u32>, Mpt)]) -> Vec<(Vec<u32>, Mpt)> {
        let mut cuts: Vec<(Vec<u32>, Mpt)> = Vec::new();
        for (n, pair) in found.windows(2).enumerate() {
            let [(from, start), (to, end)] = pair else {
                continue;
            };
            if n > 0 {
                cuts.push((from.clone(), *start));
            }
            let mut stops: Vec<(usize, Stop)> = Vec::new();
            let index = |cell: usize, at: u32| at as usize - self.cells[columns[cell].cell].first;
            for (cell, column) in columns.iter().enumerate() {
                let [from, to] = [from[cell], to[cell]].map(|at| index(cell, at));
                let inside = column.stops.all[from..=to].iter().skip(1);
                let inside = inside.filter(|s| s.height > *start && s.height < *end);
                stops.extend(inside.map(|&stop| (cell, stop)));
            }
            stops.sort_by_key(|(_, s)| s.height);
            let mut at = from.clone();
            for (n, (cell, stop)) in stops.iter().enumerate() {
                let now = at[*cell];
                let rank = columns[*cell].stops.all[index(*cell, now)].rank;
                if now == from[*cell] || stop.rank <= rank {
                    at[*cell] = stop.joint;
                }
                let next = stops.get(n + 1);
                let is_last = next.is_none_or(|(_, next)| next.height > stop.height);
                let is_new = *cuts.last().map_or(from, |(last, _)| last) != at && *from != at;
                if is_last
                    && is_new
                    && at != *to
                    && self.have_begun(columns, &at, stop.height)
                    && self.is_inside(columns, &at)
                {
                    cuts.push((at.clone(), stop.height));
                }
            }
        }
        cuts
    }

    /// Whether every cell has content above a cut, unless it stands below it
    fn have_begun(&self, columns: &[Column], at: &[u32], height: Mpt) -> bool {
        let mut cells = columns.iter().zip(at);
        cells.all(|(column, &at)| {
            let cell = &self.cells[column.cell];
            let top = self.tops[cell.rows.start as usize] + cell.at.b;
            at > 0 || cell.end() == 0 || cell.at.b > 0 && top >= height
        })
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
        let cuts = [from, to].map(|cut| &self.cuts[cut as usize]);
        let last = cuts[1].row as usize;
        let height = if from == 0 && !cuts[1].inside {
            self.tops[last]
        } else if cuts[1].inside && (from == 0 || cuts[0].row == cuts[1].row) {
            // The rows above are as high as without a break.
            let used = self.used(cuts[0]);
            let needed = self.in_rows[last].iter().map(|&number| {
                work(1);
                let cell = &self.cells[number as usize];
                let joints = cuts.map(|cut| self.above(cut, number as usize));
                if joints[0] < joints[1] {
                    let is_first = cell.rows.start == cuts[0].row;
                    let top = if from == 0 {
                        self.tops[cell.rows.start as usize]
                    } else {
                        0
                    };
                    top + cell.len(joints, if is_first { used } else { 0 })
                } else {
                    0
                }
            });
            let least = if from == 0 { self.tops[last] } else { 0 };
            needed.max().unwrap_or(0).max(least)
        } else if to == self.last_cut() {
            self.rest_after(cuts[0])
        } else {
            let tops = self.tops_between(cuts[0], cuts[1], &Cell::len);
            tops.last().copied().unwrap_or(0)
        };
        Elastic::rigid(height)
    }

    /// What is asked for between a row and the one before it: breaks, and keeps of the
    /// rows and of the first and last blocks in their cells
    fn asked_between(&self, row: u32) -> BreakCost {
        let mut asked = BreakCost::default();
        let row = row as usize;
        let mut add = |frame: Option<&Arc<Frame>>, side: usize| {
            let Some(frame) = frame else { return };
            let (keep, forced) = if side == 0 {
                (frame.keep_previous, frame.break_before)
            } else {
                (frame.keep_next, frame.break_after)
            };
            let [column, page] = violated(frame.kind, keep);
            asked.join(&BreakCost {
                column,
                page,
                forced,
                ..BreakCost::default()
            });
        };
        let above = row.checked_sub(1).and_then(|row| self.rows.get(row));
        add(self.rows.get(row).and_then(|row| row.frame.as_ref()), 0);
        add(above.and_then(|row| row.frame.as_ref()), 1);
        for &number in self.in_rows.get(row).into_iter().flatten() {
            let cell = &self.cells[number as usize];
            if cell.rows.start as usize == row {
                let joint = cell.list.joint(0).map(|joint| joint.cost);
                asked.join(&joint.unwrap_or_default());
            }
        }
        let above = row.checked_sub(1).and_then(|row| self.in_rows.get(row));
        for &number in above.into_iter().flatten() {
            let cell = &self.cells[number as usize];
            if cell.rows.end as usize == row {
                asked.join(&cell.list.asked_after());
            }
        }
        asked
    }

    /// What a break at a cut costs in the cells that go on after it
    fn cost(&self, cut: usize) -> BreakCost {
        let here = &self.cuts[cut];
        let mut cost = BreakCost::default();
        let row = here.row as usize;
        if cut > 0 && !here.inside {
            cost.join(&self.asked_between(here.row));
        } else if cut == 0 {
            // What is before the group has a say here, not its rows.
        } else if let Some(frame) = self.rows.get(row).and_then(|row| row.frame.as_ref()) {
            let [column, page] = frame.keep_together;
            cost.column += column;
            cost.page += page;
        }
        let cells = self.in_rows.get(row).into_iter().flatten();
        for (&number, &at) in cells.zip(&here.at) {
            let cell = &self.cells[number as usize];
            if at == 0 || at >= cell.end() {
                continue;
            }
            let Some(joint) = cell.list.joint(at as usize) else {
                continue;
            };
            let before = cut.checked_sub(1).map(|before| &self.cuts[before]);
            let before = before.map(|before| self.above(before, number as usize) as u32);
            cost.remake |= joint.cost.remake;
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
        let cut_off = is_complete.iter().enumerate().filter(|(_, &is)| !is);
        let cut_off: Vec<usize> = cut_off.map(|(number, _)| number).collect();
        let goes_on = |cut: &Cut| {
            let mut cells = cut_off.iter();
            cells.all(|&number| self.above(cut, number) < self.cells[number].list.len())
        };
        // The cuts are in order. At the first one everything goes on.
        let count = self.cuts.partition_point(goes_on);
        u32::try_from(count.saturating_sub(1)).unwrap_or(u32::MAX)
    }

    /// The first cut that has a height of at least `limit` above it, or the last one of all
    #[must_use]
    pub fn first_cut_from(&self, limit: Mpt) -> u32 {
        let count = self.cuts.partition_point(|cut| cut.height < limit);
        self.last_cut()
            .min(u32::try_from(count).unwrap_or(u32::MAX))
    }

    /// Adds the group to a list up to the cut `to`, with one box for each cut.
    ///
    /// `first` has the frame of the group and what stands in front of it. Every box has the
    /// notes that the cells cite between the cut before it and its own, in the order of the
    /// cells.
    pub fn append_up_to(self: Arc<Self>, to: u32, list: &mut List<BlockItem>, first: BlockItem) {
        let last = self.last_cut();
        let total = self.extent(0, last).opt;
        let frame = Arc::clone(&first.frame);
        let inside = between(Some(&frame), &[], Some(&frame)).joint(false);
        // How far the boxes reach that are in the list
        let mut done = 0;
        let mut first = Some(first);
        // What is below the cut before
        let mut below = total;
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
            let cited = self.cited_at(cut);
            let content = BoxContent::Cut {
                group: Arc::clone(&self),
                cut,
            };
            if let Some(mut first) = first.take() {
                first.notes.extend(cited);
                let payload = BlockItem { content, ..first };
                let mut joint = list.joint_before(&payload, false);
                joint.cost.join(&self.cost(0));
                list.push(
                    joint,
                    Item {
                        len,
                        notes: 0..0,
                        floats: 0..0,
                        payload,
                    },
                );
            } else {
                let mut joint = inside;
                let before = self.extent(0, cut - 1).opt - done;
                let after = below - (total - done);
                joint.before += Elastic::rigid(before);
                joint.after += Elastic::rigid(after);
                let mut cost = self.cost(cut as usize - 1);
                // The part above the cut holds the floats in it, and the box before the joint
                // can be higher than the lines beside them.
                cost.floats = cost.floats.min(before.max(0));
                joint.cost.join(&cost);
                list.push(
                    joint,
                    Item {
                        len,
                        notes: 0..0,
                        floats: 0..0,
                        payload: BlockItem {
                            notes: cited,
                            ..BlockItem::new(Arc::clone(&frame), content)
                        },
                    },
                );
            }
            done = end;
            below = rest;
        }
    }

    /// What is cited between a cut and the one before it
    fn cited_at(&self, cut: u32) -> Vec<Arc<Note>> {
        let (before, cut) = (&self.cuts[cut as usize - 1], &self.cuts[cut as usize]);
        // Those of the rows above are counted at the cuts above.
        let rows = before.row as usize..(cut.row as usize + 1).min(self.rows.len());
        let mut numbers: Vec<u32> = self.in_rows[rows].iter().flatten().copied().collect();
        // A cell can be in several rows. The cells are in the order of the document.
        numbers.sort_unstable();
        numbers.dedup();
        let mut cited = Vec::new();
        for number in numbers {
            let number = number as usize;
            let boxes = self.above(before, number)..self.above(cut, number);
            cited.extend(self.cells[number].list.notes_in(boxes).cloned());
        }
        cited
    }
}
