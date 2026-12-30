//! Sections of equal `span`, and columns of equal height
//!
//! A page holds sections, one below the other: blocks with `span="all"` in one column, and what
//! is between them in as many as the region body has. `Search` finds all joints at which the
//! text of a page can end, with the least height that each of them needs. So a section that
//! another one follows is balanced: its columns are as low as they can be. `arrange` tells
//! which column has which boxes when the end of the page is known. The columns of the last
//! section of a page are filled one after the other.

use super::breaker::{is_too_long, too_long_for, Cost};
use super::inserts::InsertAt;
use crate::flow::block::{BlockItem, Measure};
use crate::flow::build::work;
use crate::flow::element::{BreakTo, Elastic, List};
use crate::flow::Mpt;
use fop_context::Context;
use fop_core::{FopError, Result};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::rc::Rc;

/// The columns of a region body, all of the same width
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Columns {
    /// How many there are
    pub count: u16,
    /// The width of each of them
    pub width: Mpt,
    /// What is between two of them
    pub gap: Mpt,
    /// The width of the region
    pub span: Mpt,
}

impl Columns {
    /// `None` if they would have no width.
    ///
    /// 6.4.14 has the formula for it.
    #[must_use]
    pub fn new(span: Mpt, count: u32, gap: Mpt) -> Option<Self> {
        let all = Mpt::from(count.max(1));
        let width = (span - (all - 1).saturating_mul(gap)) / all;
        let count = u16::try_from(count.max(1)).ok()?;
        (count == 1 || width > 0).then_some(Self {
            count,
            width,
            gap,
            span,
        })
    }

    /// The whole region as one column
    #[must_use]
    pub const fn one(span: Mpt) -> Self {
        Self {
            count: 1,
            width: span,
            gap: 0,
            span,
        }
    }

    /// The widths for blocks of either `span`
    #[must_use]
    pub const fn measure(&self) -> Measure {
        Measure {
            column: self.width,
            span: self.span,
        }
    }

    /// Where a column begins after the start-edge of the region
    #[must_use]
    pub fn start(&self, column: u16) -> Mpt {
        Mpt::from(column) * (self.width + self.gap)
    }
}

/// How many ways to one joint are kept, of which each costs less than the lower ones
const MOST: usize = 16;

/// More columns of boxes than this are not all tried out for a section. Three columns with 50
/// lines each are 22,500, and eight with 200 lines 2,560,000.
const MOST_TRIED: u64 = 4_000_000;

/// The columns of boxes that are tried out for a usual section. Since a page begins at a joint
/// only once, these are linear work.
const USUAL: u64 = 250_000;

/// How many of them can be tried out for other sections before the first joint and for every
/// box of the document. After that, there are fewer for each section.
const ALLOWED: [u64; 2] = [50_000_000, 3_000];

/// How many ways to end a page are kept to be used again
const MOST_WAYS: usize = 1 << 17;

/// How many heights of columns are kept to be used again
const MOST_KEPT: usize = 1 << 19;

/// How many empty lists are kept to be used again
const MOST_SPARE: usize = 1 << 12;

/// Which ways to divide a section are tried out
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tries {
    All,
    /// Those where a column begins at one of so many of the last joints that the one before it
    /// can end at, or of so many of the last ones that no keep is against
    Last(usize),
}

/// Where the text of a page begins
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Start {
    /// The joint
    pub joint: usize,
    /// The column. If it is not the first one, those before it are final.
    pub column: u16,
    /// The height of the sections above
    pub used: Mpt,
    /// The height of the highest of the columns that are final
    pub tallest: Mpt,
    /// The height of all of them
    pub text: Mpt,
}

impl Start {
    /// At the top of a page
    pub const fn page(joint: usize) -> Self {
        Self {
            joint,
            column: 0,
            used: 0,
            tallest: 0,
            text: 0,
        }
    }
}

/// The room that a page has for text
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Room {
    /// How many columns it has
    pub columns: u16,
    /// How high they can be
    pub len: Mpt,
    /// The height of the page. It is more than theirs if room is left for footnotes and
    /// before-floats.
    pub page: Mpt,
    /// Whether no column may end where what follows is laid out again
    pub is_final: bool,
}

/// A way to place the text of a page up to a joint
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Way {
    pub to: usize,
    /// What the ends of the columns before the last one cost
    pub cost: Cost,
    /// The height that the text needs
    pub height: Elastic,
    /// How much of this the columns leave empty, as if every line was as wide as the page. This
    /// depends only on what is in the sections.
    pub empty: Mpt,
    /// The [`Base`] of the last section
    base: usize,
}

impl Way {
    /// The text of a page with one column
    pub fn whole(to: usize, height: Elastic) -> Self {
        Self {
            to,
            cost: Cost::default(),
            height,
            empty: 0,
            base: 0,
        }
    }
}

/// The sections above another one
#[derive(Clone, Copy, Debug)]
struct Base {
    /// Where the next section begins
    joint: usize,
    cost: Cost,
    height: Elastic,
    empty: Mpt,
    /// An index below its own; the first one refers to itself.
    previous: usize,
}

/// The columns of a section up to one that ends at a joint
#[derive(Clone, Copy, Debug)]
struct Label {
    /// Its number in [`Costs`]
    cost: usize,
    /// The height of the highest one
    height: Elastic,
}

/// What the columns of a section cost, each cost once
///
/// Thousands of columns are compared for each joint where a page can begin, but nearly all of
/// them have one of a few costs. Their numbers are copied and compared faster.
#[derive(Debug)]
struct Costs {
    all: Vec<Cost>,
    numbers: HashMap<Cost, usize>,
}

impl Costs {
    /// With no cost as the first one
    fn new() -> Self {
        Self {
            all: vec![Cost::default()],
            numbers: HashMap::from([(Cost::default(), 0)]),
        }
    }

    /// The number of a cost with another one on top of it
    fn plus(&mut self, number: usize, more: Cost) -> usize {
        if more == Cost::default() {
            return number;
        }
        let sum = self.all[number] + more;
        let next = self.all.len();
        let number = *self.numbers.entry(sum).or_insert(next);
        if number == next {
            self.all.push(sum);
        }
        number
    }

    fn is_as_cheap(&self, a: &Label, b: &Label) -> bool {
        a.cost == b.cost || self.all[a.cost] <= self.all[b.cost]
    }

    fn is_as_good(&self, a: &Label, b: &Label) -> bool {
        // The heights tell most of them apart.
        a.height.opt <= b.height.opt && a.height.min <= b.height.min && self.is_as_cheap(a, b)
    }

    /// Adds a label unless another one is as good.
    fn add(&self, labels: &mut Vec<Label>, new: Label) {
        if let [only] = labels.as_mut_slice() {
            // Nearly always there is only one.
            if self.is_as_good(only, &new) {
                return;
            }
            if self.is_as_good(&new, only) {
                *only = new;
                return;
            }
            labels.push(new);
            return;
        }
        if labels.iter().any(|label| self.is_as_good(label, &new)) {
            return;
        }
        labels.retain(|label| !self.is_as_good(&new, label));
        labels.push(new);
        if labels.len() > MOST {
            let worst = (0..labels.len()).max_by_key(|&at| self.all[labels[at].cost]);
            worst.map(|worst| labels.swap_remove(worst));
        }
    }
}

/// The section that a [`Search`] looks at next
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Section {
    /// Where it begins
    pub joint: usize,
    /// How many columns it has, or how many are left of them
    pub columns: u16,
    /// How high they can be
    pub len: Mpt,
}

impl Section {
    /// How many columns there are to be tried out at most: the first, second or another one,
    /// from any joint to another one
    pub fn ways(&self, reach: Reach) -> u64 {
        let boxes = (reach.joint - self.joint) as u64;
        boxes
            .min(self.columns.into())
            .saturating_mul(boxes)
            .saturating_mul(reach.column as u64)
    }
}

/// Which boxes a [`Search`] has looked at for a section
#[derive(Clone, Copy, Debug)]
pub(super) struct Reach {
    /// The joint that no column goes beyond
    pub joint: usize,
    /// How many boxes a column can have
    pub column: usize,
}

/// How a section has been searched
#[derive(Clone, Copy, Debug)]
struct Looked {
    section: Section,
    reach: Reach,
    /// The joint up to which the ways are asked for
    to: usize,
    tries: Tries,
}

/// How the ways to end a page have been found, so that one of them can be found again
#[derive(Clone, Debug)]
pub(super) struct Trace {
    start: Start,
    room: Room,
    looked: Vec<Looked>,
}

/// Finds the ways to end one page.
#[derive(Debug)]
pub(super) struct Search {
    trace: Trace,
    bases: Vec<Base>,
    /// The first of the bases of the section that is looked at next
    first: usize,
    ways: Vec<Way>,
}

/// The ways to end one page
#[derive(Clone, Debug)]
pub(super) struct Found {
    pub ways: Rc<[Way]>,
    pub trace: Rc<Trace>,
    /// The joint that none goes beyond
    pub end: usize,
    /// The first footnote and before-float of the page, if others could give other ways
    pub inserts: Option<[InsertAt; 2]>,
}

/// What is known of the boxes from earlier searches, since several states of the page breaker
/// can be at one joint, and columns begin at the same joints in the ways from different ones
#[derive(Debug, Default)]
pub(super) struct Known {
    found: BTreeMap<usize, Vec<Found>>,
    ways: usize,
    heights: Heights,
    pub tried: Tried,
    /// Everything before this joint is final.
    joint: usize,
    /// Whether not all ways have been tried out since a page became final
    is_narrow: bool,
}

/// What has been tried out for sections with more ways than usual, in all page sequences so far.
/// Many short ones may not take longer than one that is long.
#[derive(Clone, Copy, Debug, Default)]
pub struct Tried {
    columns: u64,
    /// The boxes of the page sequences that are finished
    boxes: u64,
}

impl Tried {
    /// The same after a page sequence with so many boxes
    #[must_use]
    pub const fn after(self, boxes: usize) -> Self {
        Self {
            boxes: self.boxes.saturating_add(boxes as u64),
            ..self
        }
    }

    /// How many columns can be tried out before the end of so many boxes of this page sequence
    const fn allowed(self, joint: usize) -> u64 {
        let boxes = self.boxes.saturating_add(joint as u64);
        ALLOWED[0].saturating_add(ALLOWED[1].saturating_mul(boxes))
    }
}

impl Known {
    /// The ways from a place
    pub fn find(&self, start: Start, room: Room, inserts: [InsertAt; 2]) -> Option<Found> {
        let found = self.found.get(&start.joint)?;
        let is_it = |found: &&Found| {
            found.trace.start == start
                && found.trace.room == room
                && found.inserts.is_none_or(|found| found == inserts)
        };
        found.iter().find(is_it).cloned()
    }

    /// Keeps the ways of a search. `inserts` are the first footnote and before-float of the page
    /// if they depend on these.
    pub fn add(&mut self, search: Search, end: usize, inserts: Option<[InsertAt; 2]>) -> Found {
        let joint = search.trace.start.joint;
        let found = Found {
            inserts,
            ..search.end(end)
        };
        // States are looked at in the order of their joints.
        while self.ways > MOST_WAYS && self.drop_first() {}
        self.ways += found.ways.len();
        self.found.entry(joint).or_default().push(found.clone());
        found
    }

    fn drop_first(&mut self) -> bool {
        let first = self.found.pop_first();
        let ways = first.iter().flat_map(|(_, found)| found);
        self.ways -= ways.map(|found| found.ways.len()).sum::<usize>();
        first.is_some()
    }

    /// Everything before a joint is final.
    pub fn drop_before(&mut self, joint: usize) {
        self.joint = joint;
        while self.found.keys().next().is_some_and(|&first| first < joint) {
            self.drop_first();
        }
        self.heights.drop_before(joint);
    }

    /// Boxes have been removed.
    pub fn clear(&mut self) {
        self.found.clear();
        self.ways = 0;
        self.heights = Heights::default();
    }

    /// Whether so much has been tried out that a page has to be chosen, if there are many ways
    /// to divide it
    pub fn is_exhausted(&self) -> bool {
        self.is_narrow && self.has_tried(2)
    }

    /// Whether so many times more has been tried out than is allowed
    fn has_tried(&self, times: u64) -> bool {
        self.tried.columns / times > self.tried.allowed(self.joint)
    }

    /// A page is final, so that the next one can be chosen from all ways again.
    pub fn end_page(&mut self) {
        self.is_narrow = false;
    }

    /// Whether so many ways are too many to try all of them
    pub fn is_many(&self, ways: u64) -> bool {
        ways > USUAL && (ways > MOST_TRIED || self.has_tried(1))
    }

    /// Which ways to try out if there are so many
    fn tries(&mut self, columns: u16, ways: u64, room: Room) -> Tries {
        // Room is left for footnotes only where the ways without it are too many already.
        if columns == 1 || !self.is_many(ways) && room.len == room.page {
            return Tries::All;
        }
        self.is_narrow = true;
        Tries::Last(if self.has_tried(2) { 1 } else { 16 })
    }
}

/// The heights of columns by the joints where they begin and end
#[derive(Debug, Default)]
struct Heights {
    first: usize,
    from: VecDeque<Vec<Height>>,
    count: usize,
    /// Empty lists with room, for the next search. Each one needs hundreds of them.
    spare: Vec<Vec<Label>>,
}

/// The height of some boxes in a column, on a page of any height
#[derive(Clone, Copy, Debug)]
struct Height {
    /// With the table headers and footers that are repeated, and without them
    len: [Elastic; 2],
    /// They are repeated on pages that are at least this high.
    repeated_from: Mpt,
    /// All higher columns are too long as well if they can only be less high than this.
    too_long_for: Mpt,
}

impl Heights {
    fn drop_before(&mut self, joint: usize) {
        while self.first < joint {
            let Some(dropped) = self.from.pop_front() else {
                self.first = joint;
                break;
            };
            self.count -= dropped.len();
            self.first += 1;
        }
    }

    /// Those of the columns that begin at a joint, from the shortest one on
    fn of(&mut self, from: usize) -> &mut Vec<Height> {
        if self.from.is_empty() || from < self.first {
            self.from.clear();
            (self.first, self.count) = (from, 0);
        }
        let at = from - self.first;
        if self.from.len() <= at {
            self.from.resize_with(at + 1, Vec::new);
        }
        &mut self.from[at]
    }

    /// So many empty lists
    fn lists(&mut self, count: usize) -> Vec<Vec<Label>> {
        let kept = self.spare.len().saturating_sub(count);
        let mut lists = self.spare.split_off(kept);
        lists.resize_with(count, Vec::new);
        lists
    }

    /// Takes lists back that are not needed any more.
    fn take_back(&mut self, lists: impl IntoIterator<Item = Vec<Label>>) {
        for mut list in lists.into_iter().filter(|list| list.capacity() > 0) {
            if self.spare.len() >= MOST_SPARE {
                break;
            }
            list.clear();
            self.spare.push(list);
        }
    }
}

impl Search {
    pub fn new(start: Start, room: Room) -> Self {
        let mut search = Self {
            trace: Trace {
                start,
                room,
                looked: Vec::new(),
            },
            bases: vec![Base {
                joint: start.joint,
                cost: Cost::default(),
                height: Elastic::rigid(start.used),
                empty: 0,
                previous: 0,
            }],
            first: 0,
            ways: Vec::new(),
        };
        if start.column > 0 {
            // Nothing else may fit this page.
            search.ways.push(Way {
                to: start.joint,
                cost: Cost::default(),
                height: Elastic::rigid(start.used + start.tallest),
                empty: empty(start.tallest, start.text, room.columns),
                base: 0,
            });
        }
        search
    }

    /// All ways, of which none goes beyond a joint
    pub fn end(self, end: usize) -> Found {
        Found {
            ways: self.ways.into(),
            trace: Rc::new(self.trace),
            end,
            inserts: None,
        }
    }

    /// The next section on the page, if there is room for one. The box after its first joint
    /// has to be known.
    pub fn section(&self, list: &List<BlockItem>) -> Option<Section> {
        let bases = self.bases.get(self.first..)?;
        let used = bases.iter().map(|base| base.height.min).min()?;
        let joint = bases.first()?.joint;
        let begun = if self.first == 0 {
            self.trace.start.column
        } else {
            0
        };
        Some(Section {
            joint,
            columns: columns_at(list, joint, self.trace.room.columns).saturating_sub(begun),
            len: self.trace.room.len - used,
        })
    }

    /// Adds the ways to end the page in the section.
    ///
    /// # Errors
    ///
    /// The job is cancelled or has no time left. Many columns with many lines are much work.
    pub fn look(
        &mut self,
        list: &List<BlockItem>,
        (section, reach): (Section, Reach),
        known: &mut Known,
        ctx: &Context,
    ) -> Result<()> {
        let ways = section.ways(reach);
        let looked = Looked {
            section,
            reach,
            to: reach.joint,
            tries: known.tries(section.columns, ways, self.trace.room),
        };
        self.trace.looked.push(looked);
        let columns = self.look_at(list, looked, &mut known.heights, ctx)?;
        if ways > USUAL {
            known.tried.columns = known.tried.columns.saturating_add(columns.tried);
        }
        Ok(())
    }

    /// Adds the ways to end the page in a section.
    fn look_at(
        &mut self,
        list: &List<BlockItem>,
        looked: Looked,
        heights: &mut Heights,
        ctx: &Context,
    ) -> Result<Columned> {
        let section = looked.section;
        let text = if self.first == 0 {
            self.trace.start.text
        } else {
            0
        };
        let all = columns_at(list, section.joint, self.trace.room.columns);
        let mut columns = self.trace.columns(list, looked, heights, ctx)?;
        let mut bases: Vec<Base> = Vec::new();
        let above = self.first..self.bases.len();
        for (to, labels) in (section.joint..).zip(&columns.found) {
            let mut ways: Vec<Way> = Vec::new();
            let text = text + list.inner(section.joint, to).opt;
            for (number, label) in above
                .clone()
                .flat_map(|n| labels.iter().map(move |l| (n, l)))
            {
                let base = self.bases[number];
                let way = Way {
                    to,
                    cost: base.cost + columns.costs.all[label.cost],
                    height: base.height + label.height,
                    empty: base.empty + empty(label.height.opt, text, all),
                    base: number,
                };
                let is_as_good = |a: &Way, b: &Way| {
                    a.cost <= b.cost && a.height.opt <= b.height.opt && a.height.min <= b.height.min
                };
                if way.height.min > self.trace.room.len || ways.iter().any(|w| is_as_good(w, &way))
                {
                    continue;
                }
                ways.retain(|w| !is_as_good(&way, w));
                ways.push(way);
            }
            if stops(list, to) == Stop::Section {
                bases.extend(ways.iter().map(|way| Base {
                    joint: to,
                    cost: way.cost,
                    height: way.height,
                    empty: way.empty,
                    previous: way.base,
                }));
            }
            self.ways.append(&mut ways);
        }
        self.first = self.bases.len();
        self.bases.append(&mut bases);
        heights.take_back(columns.found.drain(..));
        Ok(columns)
    }

    /// The sections on the way to the end of a page: where they begin and the height of each
    fn sections(&self, way: &Way) -> Vec<(usize, Elastic)> {
        let mut sections = Vec::new();
        let (mut at, mut end) = (way.base, way.height);
        loop {
            let base = self.bases[at];
            sections.push((base.joint, end - base.height));
            if at == 0 {
                break;
            }
            (at, end) = (base.previous, base.height);
        }
        sections.reverse();
        sections
    }
}

/// By the joint where a section begins, those at which each of its columns can begin
type Begun = BTreeMap<usize, Vec<Vec<usize>>>;

/// The columns that have been tried out for a section
struct Columned {
    /// The best ones up to each joint
    found: Vec<Vec<Label>>,
    costs: Costs,
    /// If they are not all, the joints at which each column can begin
    begun: Vec<Vec<usize>>,
    tried: u64,
}

impl Trace {
    /// Where the text of the page begins
    pub const fn start(&self) -> Start {
        self.start
    }

    /// Whether not all ways to divide the page have been tried out
    pub fn is_narrow(&self) -> bool {
        self.looked.iter().any(|looked| looked.tries != Tries::All)
    }

    /// The best columns of a section up to each joint, however many they are
    fn columns(
        &self,
        list: &List<BlockItem>,
        looked: Looked,
        known: &mut Heights,
        ctx: &Context,
    ) -> Result<Columned> {
        let Looked {
            section,
            reach,
            to: asked,
            tries,
        } = looked;
        let first = section.joint;
        let is_first = first == self.start.joint;
        let pieces = Pieces {
            list,
            page: self.room.page,
            len: section.len,
            is_top: is_first && self.start.column == 0 && self.start.used == 0,
        };
        let height = if is_first { self.start.tallest } else { 0 };
        let mut costs = Costs::new();
        let begin = Label {
            cost: 0,
            height: Elastic::rigid(height),
        };
        let count = reach.joint - first + 1;
        let (mut found, mut ends) = (known.lists(count), known.lists(count));
        let (mut begun, mut tried) = (Vec::new(), 0);
        let stops: Vec<Stop> = (first..=reach.joint).map(|to| stops(list, to)).collect();
        let mut starts = vec![(first, vec![begin])];
        for _ in 0..section.columns {
            if starts.first().is_none_or(|(from, _)| *from >= asked) {
                break;
            }
            if tries != Tries::All {
                begun.push(starts.iter().map(|(from, _)| *from).collect());
            }
            // The joints that these columns end at
            let mut range = [usize::MAX, 0];
            // Up to this joint, this column or a better one is known for every end: a column
            // before it is as high there. What costs and measures no less is of no use.
            let mut known_best: Option<(Label, usize)> = None;
            for (from, labels) in &mut starts {
                ctx.checkpoint()?;
                let from = *from;
                let left = if from == first {
                    Cost::default()
                } else {
                    column_break(list, from)
                };
                for label in labels.iter_mut() {
                    label.cost = costs.plus(label.cost, left);
                }
                let of_no_use = known_best
                    .filter(|(best, _)| labels.iter().all(|label| costs.is_as_good(best, label)))
                    .map_or(from, |(_, end)| end);
                let Some(&first_label) = labels.first() else {
                    continue;
                };
                let mut best_until = of_no_use.max(from);
                let is_kept = known.count < MOST_KEPT;
                let heights = known.of(from);
                let had = heights.len();
                for to in from + 1..=reach.joint {
                    work(1);
                    tried += 1;
                    let height = match heights.get(to - from - 1) {
                        Some(&height) => height,
                        None => {
                            let height = pieces.height(from, to);
                            if is_kept {
                                heights.push(height);
                            }
                            height
                        }
                    };
                    let piece = if to > of_no_use {
                        pieces.fit(height, to == from + 1)
                    } else {
                        None
                    };
                    if let Some(piece) = piece {
                        let is_lower = piece.len.opt <= first_label.height.opt
                            && piece.len.min <= first_label.height.min;
                        if is_lower && piece.overflow == 0 && best_until + 1 == to {
                            best_until = to;
                        }
                        let ends = &mut ends[to - first];
                        range = [range[0].min(to), range[1].max(to)];
                        for label in labels.iter() {
                            let height = Elastic {
                                min: label.height.min.max(piece.len.min),
                                opt: label.height.opt.max(piece.len.opt),
                                max: label.height.max.max(piece.len.max),
                            };
                            let cost = match piece.overflow {
                                0 => label.cost,
                                overflow => {
                                    let overflow = Cost {
                                        overflow,
                                        ..Cost::default()
                                    };
                                    costs.plus(label.cost, overflow)
                                }
                            };
                            costs.add(ends, Label { cost, height });
                        }
                    }
                    if stops[to - first] != Stop::No || section.len < height.too_long_for {
                        break;
                    }
                }
                known.count += heights.len() - had;
                let is_better = known_best.is_none_or(|(best, end)| {
                    best_until > end && costs.is_as_cheap(&first_label, &best)
                });
                if is_better {
                    known_best = Some((first_label, best_until));
                }
            }
            known.take_back(starts.drain(..).map(|(_, labels)| labels));
            for to in range[0]..=range[1] {
                let found = &mut found[to - first];
                let new = &mut ends[to - first];
                // More columns for the same boxes are of no use.
                new.retain(|label| !found.iter().any(|known| costs.is_as_good(known, label)));
                if new.is_empty() {
                    continue;
                }
                new.iter().for_each(|&label| costs.add(found, label));
                let goes_on = matches!(stops[to - first], Stop::No | Stop::Column);
                if goes_on && !(self.room.is_final && is_remade(list, to)) {
                    let mut empty = known.spare.pop().unwrap_or_default();
                    std::mem::swap(new, &mut empty);
                    starts.push((to, empty));
                } else {
                    new.clear();
                }
            }
            if let Tries::Last(count) = tries {
                keep_last(&mut starts, count, list);
            }
        }
        known.take_back(starts.into_iter().map(|(_, labels)| labels));
        known.take_back(ends);
        Ok(Columned {
            found,
            costs,
            begun,
            tried,
        })
    }

    /// Finds the ways to a joint again. If not all have been tried out, this gives also the
    /// joints at which the columns can begin, by the joint where their section does.
    fn again(
        &self,
        to: usize,
        list: &List<BlockItem>,
        heights: &mut Heights,
        ctx: &Context,
    ) -> Result<(Search, Begun)> {
        let mut begun = Begun::new();
        let mut search = Search::new(self.start, self.room);
        for looked in self.looked.iter().filter(|l| l.section.joint < to) {
            let mut looked = Looked { to, ..*looked };
            if looked.tries == Tries::All {
                looked.reach.joint = looked.reach.joint.min(to);
            }
            let columns = search.look_at(list, looked, heights, ctx)?;
            if looked.tries != Tries::All {
                begun.insert(looked.section.joint, columns.begun);
            }
        }
        Ok((search, begun))
    }
}

/// How much of a section with columns of this height is empty, spread over all columns. `text` is
/// the height that its content would have in one of them. It can be a little higher than all
/// columns together, because a break drops the space around it.
fn empty(height: Mpt, text: Mpt, columns: u16) -> Mpt {
    height - text / Mpt::from(columns.max(1))
}

/// Keeps some of the last joints where the next column can begin.
fn keep_last(starts: &mut Vec<(usize, Vec<Label>)>, count: usize, list: &List<BlockItem>) {
    let (mut last, mut free) = (count, count);
    starts.reverse();
    starts.retain(|(joint, _)| {
        let is_last = last > 0;
        last = last.saturating_sub(1);
        let is_free = free > 0 && column_break(list, *joint) == Cost::default();
        free -= usize::from(is_free);
        is_last || is_free
    });
    starts.reverse();
}

/// What ends at a joint in any case
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stop {
    No,
    Column,
    Section,
    Page,
}

fn stops(list: &List<BlockItem>, joint: usize) -> Stop {
    let is_end = list.is_closed() && joint == list.len();
    match list.joint(joint).map(|joint| joint.cost) {
        _ if is_end => Stop::Page,
        Some(cost) if cost.forced > BreakTo::Column => Stop::Page,
        Some(cost) if cost.section => Stop::Section,
        Some(cost) if cost.forced == BreakTo::Column => Stop::Column,
        _ => Stop::No,
    }
}

/// Whether the content after a joint is another one after a break there
fn is_remade(list: &List<BlockItem>, joint: usize) -> bool {
    list.joint(joint).is_some_and(|joint| joint.cost.remake)
}

/// Whether what begins at a joint has a break before it in any case: another section begins
/// there, or a break is asked for
pub(super) fn is_stop(list: &List<BlockItem>, joint: usize) -> bool {
    stops(list, joint) != Stop::No
}

/// Whether no other column of the same section can begin at a joint
pub(super) fn is_last_column(list: &List<BlockItem>, joint: usize) -> bool {
    matches!(stops(list, joint), Stop::Section | Stop::Page)
}

/// The number of columns of the section with the box after a joint
fn columns_at(list: &List<BlockItem>, joint: usize, columns: u16) -> u16 {
    let spans = list.get(joint).is_some_and(|box_| box_.payload.frame.spans);
    if spans {
        1
    } else {
        columns.max(1)
    }
}

/// What it costs that a column ends at a joint and the next one begins there
fn column_break(list: &List<BlockItem>, joint: usize) -> Cost {
    let cost = list.joint(joint).map(|joint| joint.cost);
    let cost = cost.filter(|cost| cost.forced == BreakTo::None);
    cost.map_or_else(Cost::default, |cost| Cost {
        always: u32::from(cost.column.always),
        keeps: cost.column.integers,
        lines: u32::from(cost.lines),
        ..Cost::default()
    })
}

/// The boxes of one column
struct Pieces<'a> {
    list: &'a List<BlockItem>,
    /// The height of the page
    page: Mpt,
    /// The height of the column
    len: Mpt,
    /// Whether nothing is above the columns
    is_top: bool,
}

#[derive(Clone, Copy)]
struct Fitting {
    len: Elastic,
    overflow: Mpt,
    repeat: bool,
}

impl Pieces<'_> {
    /// The boxes between two joints, unless they are too high for a column
    fn get(&self, from: usize, to: usize) -> Option<Fitting> {
        self.fit(self.height(from, to), to == from + 1)
    }

    fn height(&self, from: usize, to: usize) -> Height {
        let list = self.list;
        let repeated = |joint, side: usize| {
            let joint = list.joint(joint);
            joint.map_or(Elastic::ZERO, |joint| joint.repeated[side])
        };
        let len = list.extent(from, to);
        let too_long_for = too_long_for(list, from, to, len.min);
        let first = if to == from + 1 {
            len
        } else {
            list.extent(from, from + 1)
        };
        let is_free = |to| repeated(from, 1) + repeated(to, 0) == Elastic::ZERO;
        Height {
            len: [len, len - repeated(from, 1) - repeated(to, 0)],
            repeated_from: if is_free(from + 1) {
                Mpt::MIN
            } else {
                first.min
            },
            too_long_for,
        }
    }

    /// One box that is higher than the page is in a column at the top of a page.
    fn fit(&self, height: Height, is_one: bool) -> Option<Fitting> {
        let repeat = height.repeated_from <= self.page;
        let len = height.len[usize::from(!repeat)];
        let is_high = self.is_top && is_one && len.min > self.page;
        if len.min > self.len && !is_high {
            return None;
        }
        Some(if is_high {
            Fitting {
                len: Elastic::rigid(self.page),
                overflow: len.min - self.page,
                repeat,
            }
        } else {
            Fitting {
                len,
                overflow: 0,
                repeat,
            }
        })
    }
}

/// The boxes in one column of a page
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Piece {
    pub from: usize,
    pub to: usize,
    pub column: u16,
    /// The number of columns of its section
    pub columns: u16,
    /// The height of the sections above
    pub used: Mpt,
    /// How far spaces are shrunk
    pub ratio: f64,
    pub repeat: bool,
    pub overflow: Mpt,
}

/// Divides the text of a page among its columns. The page ends at `to`, where the
/// [way](Search::ways) there has this cost and height. The text can be as high as `len`.
pub(super) fn arrange(
    list: &List<BlockItem>,
    (trace, known): (&Trace, &mut Known),
    (to, cost, height): (usize, Cost, Elastic),
    len: Mpt,
    ctx: &Context,
) -> Result<Vec<Piece>> {
    let (start, room) = (trace.start, trace.room);
    let (search, tried) = trace.again(to, list, &mut known.heights, ctx)?;
    let is_it = |way: &&Way| way.to == to && way.cost == cost && way.height == height;
    let ways = search.ways.iter();
    let Some(way) = ways.rev().find(is_it) else {
        // Its text would be lost without a word.
        let message = format!("the columns of a page do not hold the boxes up to {to}");
        return Err(FopError::Layout(message));
    };
    let sections = search.sections(way);
    let give = height.opt - height.min;
    let over = (height.opt - len).clamp(0, give);
    let mut pieces = Vec::new();
    let mut used = start.used;
    for (number, &(from, height)) in sections.iter().enumerate() {
        let next = sections.get(number + 1).map(|next| next.0);
        let end = next.unwrap_or(to);
        let less = height.opt - height.min;
        let less = if over == 0 {
            0
        } else {
            (less as f64 * (over as f64 / give as f64)) as Mpt
        };
        let mut len_here = height.opt - less;
        if next.is_none() {
            len_here = len_here.max(len - used);
        }
        let is_first = number == 0;
        let begun = if is_first { start.column } else { 0 };
        let is_top = is_first && start.column == 0 && start.used == 0;
        let fill = Fill {
            pieces: Pieces {
                list,
                page: room.page,
                len: len_here.max(height.min),
                is_top,
            },
            is_final: room.is_final,
            columns: columns_at(list, from, room.columns),
            begun,
            used,
        };
        let starts = tried.get(&from).map(Vec::as_slice);
        pieces.extend(fill.fill([from, end], starts, ctx)?);
        used += len_here;
    }
    Ok(pieces)
}

/// Fills the columns of a section one after the other.
struct Fill<'a> {
    pieces: Pieces<'a>,
    is_final: bool,
    columns: u16,
    /// The first column that is not final
    begun: u16,
    used: Mpt,
}

/// What the columns up to the end of a section cost, how much their spaces are shrunk, and
/// where the first of them ends
type Rest = (Cost, Mpt, usize);

/// The same for each joint from one on, if a column can begin there
#[derive(PartialEq)]
struct Rests {
    first: usize,
    rests: Vec<Option<Rest>>,
}

impl Rests {
    fn at(&self, joint: usize) -> Option<&Rest> {
        self.rests.get(joint.checked_sub(self.first)?)?.as_ref()
    }
}

impl Fill<'_> {
    /// The columns from `from` to `to` that cost least, and of these the fullest first ones.
    /// If the ways have not all been tried out, `starts` are the joints at which each column
    /// begins in those that have been.
    fn fill(
        &self,
        [from, to]: [usize; 2],
        starts: Option<&[Vec<usize>]>,
        ctx: &Context,
    ) -> Result<Vec<Piece>> {
        let count = usize::from(self.columns.saturating_sub(self.begun));
        // For so many columns after each one, what the boxes from a joint on cost there
        let mut rests: Vec<Rests> = Vec::new();
        for left in 0..count {
            let is_first = left + 1 == count;
            let starts = starts.map(|starts| starts.get(count - 1 - left));
            let joints = match starts {
                None if is_first => from..(from + 1).min(to),
                None => from..to,
                Some(starts) => {
                    let ends = starts.and_then(|starts| starts.first().zip(starts.last()));
                    ends.map_or(from..from, |(first, last)| *first..(last + 1).min(to))
                }
            };
            let mut best = Rests {
                first: joints.start,
                rests: vec![None; joints.len()],
            };
            for (start, rest) in joints.zip(&mut best.rests) {
                ctx.checkpoint()?;
                let is_there = |starts: &Vec<usize>| starts.binary_search(&start).is_ok();
                if starts.is_none_or(|starts| starts.is_some_and(is_there)) {
                    *rest = self.rest(start, to, rests.last());
                }
            }
            if starts.is_none() && !is_first && rests.last() == Some(&best) {
                // Further columns make no difference.
                break;
            }
            rests.push(best);
        }
        let mut pieces = Vec::new();
        let mut at = from;
        for column in self.begun..self.columns {
            let left = usize::from(self.columns - 1 - column);
            let rest = rests.get(left).or(rests.last());
            let rest = rest.and_then(|best| best.at(at).copied());
            let Some((_, _, end)) = rest else {
                break;
            };
            if let Some(piece) = self.pieces.get(at, end) {
                pieces.push(Piece {
                    from: at,
                    to: end,
                    column,
                    columns: self.columns,
                    used: self.used,
                    ratio: self.ratio(piece.len),
                    repeat: piece.repeat,
                    overflow: piece.overflow,
                });
            }
            at = end;
            if at == to {
                return Ok(pieces);
            }
        }
        debug_assert!(from == to, "no columns for the boxes {from} to {to}");
        let one = Piece {
            from,
            to,
            column: self.begun,
            columns: self.columns,
            used: self.used,
            ratio: 0.0,
            repeat: true,
            overflow: 0,
        };
        // Nothing may be lost.
        Ok((from < to).then_some(one).into_iter().collect())
    }

    fn ratio(&self, len: Elastic) -> f64 {
        let (over, give) = (len.opt - self.pieces.len, len.opt - len.min);
        if over > 0 && give > 0 {
            -(over.min(give) as f64) / give as f64
        } else {
            0.0
        }
    }

    fn rest(&self, from: usize, to: usize, next: Option<&Rests>) -> Option<Rest> {
        let list = self.pieces.list;
        let mut best: Option<Rest> = None;
        for end in from + 1..=to {
            work(1);
            if let Some(piece) = self.pieces.get(from, end) {
                let own = (self.pieces.page as f64 / 10.0 * -self.ratio(piece.len).powi(3)) as Mpt;
                let mut cost = Cost {
                    overflow: piece.overflow,
                    ..Cost::default()
                };
                let mut shrunk = own;
                let is_open = end == to || !(self.is_final && is_remade(list, end));
                let after = if end == to {
                    Some((Cost::default(), 0))
                } else {
                    let after = next.and_then(|next| next.at(end));
                    after.map(|&(cost, shrunk, _)| (column_break(list, end) + cost, shrunk))
                };
                if let Some((later, more)) = after.filter(|_| is_open) {
                    cost = cost + later;
                    shrunk += more;
                    if best.is_none_or(|best| (cost, shrunk) <= (best.0, best.1)) {
                        best = Some((cost, shrunk, end));
                    }
                }
            }
            // With the height of these columns, the look at a joint could end earlier than that
            // of the search, and miss the columns that it has found.
            if end < to && is_stop(list, end) || is_too_long(list, from, end, self.pieces.page) {
                break;
            }
        }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page sequence begins with what those before it have tried out, and what their boxes
    /// allow counts for it as well.
    #[test]
    fn all_page_sequences_share_what_can_be_tried_out() {
        let mut known = Known::default();
        assert!(!known.is_many(MOST_TRIED) && known.is_many(MOST_TRIED + 1));
        known.tried.columns = ALLOWED[0] + 10 * ALLOWED[1] + 1;
        assert!(known.is_many(USUAL + 1) && !known.is_many(USUAL));
        let mut next = Known {
            tried: known.tried.after(10),
            ..Known::default()
        };
        assert!(next.is_many(USUAL + 1));
        next.drop_before(1);
        assert!(!next.is_many(MOST_TRIED), "one box more");
    }
}
