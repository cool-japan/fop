//! Where the pages of a flow end
//!
//! The breaker compares whole sequences of parts (columns or pages) by their
//! [`Cost`], field by field. A state of the search is a joint where a part may
//! begin, together with everything that the content after it depends on. States
//! are taken in the order of their joints, so the content is needed only a
//! little ahead, and a part is returned as soon as all open ways share it.
//!
//! This breaks flows with one column; joints with
//! [`section`](crate::flow::element::BreakCost::section) are not special.

use super::inserts::{InsertAt, InsertRange, Inserts};
use crate::flow::block::{BlockItem, BlockSource, Progress};
use crate::flow::element::{add_integers, BreakTo, Elastic, Integers, List};
use crate::flow::{LayoutContext, Mpt};
use fop_core::Result;
use std::cmp::Ordering;
use std::collections::BTreeMap;

/// How many parts stay open at most
const WINDOW: u32 = 8;
/// How many states stay open at most
const STATES: usize = 256;

/// Where a part begins
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Place {
    /// The page, counted from the start of the page sequence
    pub page: u32,
    /// The column
    pub column: u16,
    /// The height taken by earlier sections of this page
    pub used: Mpt,
    /// The height set aside for the footnotes of this page if it has several
    /// columns
    pub notes: Mpt,
}

/// Blocks of equal `span`
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Section {
    /// The number of columns
    pub columns: u16,
    /// The joint at which it begins
    pub first_joint: usize,
}

/// A column, or a page with one column
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Part {
    /// Its height, at most [`Part::UNLIMITED`]
    pub len: Mpt,
    /// Its width
    pub width: Mpt,
    /// Whether it is the last column of its page
    pub ends_page: bool,
}

impl Part {
    /// The height of a page that is as high as its content
    pub const UNLIMITED: Mpt = Mpt::MAX / 4;
}

/// The parts that a flow is broken into
pub trait Parts {
    /// The part at a place. `last` asks for the part after which nothing follows,
    /// which may have another page master. If the end of the text cites a
    /// footnote that goes on, this is the part with the end of the footnote.
    fn part(&self, at: Place, section: Section, last: bool) -> Part;

    /// The place of the part after the one at `at`.
    ///
    /// [`BreakTo::None`] is for a part that is full; the other breaks may skip
    /// columns and leave pages blank.
    fn after(&self, at: Place, section: Section, to: BreakTo) -> Place;

    /// A number for a page. If it is the same for two pages, all parts from
    /// them on are the same too.
    fn class(&self, page: u32) -> u32;
}

/// What a sequence of parts costs
///
/// The order is that of the fields: nothing makes up for a field above it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Cost {
    /// How far boxes that fit no part stick out
    pub overflow: Mpt,
    /// Violated keeps of strength `always`
    pub always: u32,
    /// Breaks that leave fewer lines than `orphans` or `widows`
    pub lines: u32,
    /// Parts that end before a footnote that is due there has begun
    pub late_notes: u32,
    /// Violated integer keeps
    pub keeps: Integers,
    /// Room left over, shrunk spaces and torn footnotes, in millipoints
    pub demerits: Mpt,
}

impl std::ops::Add for Cost {
    type Output = Self;
    fn add(self, other: Self) -> Self {
        Self {
            overflow: self.overflow.saturating_add(other.overflow),
            always: self.always + other.always,
            lines: self.lines + other.lines,
            late_notes: self.late_notes + other.late_notes,
            keeps: add_integers(self.keeps, other.keeps),
            demerits: self.demerits.saturating_add(other.demerits),
        }
    }
}

/// A part whose content is final
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Chosen {
    /// The joint at which it begins
    pub from: usize,
    /// The joint at which it ends; equal to `from` if it holds only footnotes
    pub to: usize,
    /// Where it is
    pub place: Place,
    /// How far spaces are shrunk: 0 not at all, -1 to their minimum
    pub ratio: f32,
    /// Its footnotes
    pub inserts: InsertRange,
    /// Whether table headers and footers are repeated in it
    pub repeat: bool,
    /// Whether nothing follows, neither text nor footnotes: it is the part that
    /// was asked for with `last`
    pub last: bool,
}

/// A condition that could not be met, for the events of the layout
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Fault {
    /// `layout.content-overflow`: the box after a joint is higher than its part
    /// by this much.
    Overflow(usize, Mpt),
    /// `layout.content-overflow`: a line of a footnote is higher than the page.
    InsertOverflow(InsertAt, Mpt),
    /// `layout.keep-broken`: there is a break at a joint, although a keep of
    /// strength `always` forbids it.
    KeepBroken(usize),
    /// `layout.keep-broken`: the same inside of a footnote.
    InsertKeepBroken(InsertAt),
    /// `layout.header-not-repeated`: table headers and footers would leave no
    /// room for the box after a joint.
    HeaderNotRepeated(usize),
}

/// One way to end a part
#[derive(Clone, Copy, Debug)]
struct Step {
    joint: usize,
    inserts: InsertAt,
    cost: Cost,
    ratio: f64,
    repeat: bool,
    /// Whether a keep of strength `always` is violated at the joint, and at the
    /// one in a footnote
    broken: [bool; 2],
    to: BreakTo,
    /// Whether nothing follows
    last: bool,
}

/// A state of the search with the way that leads to it
#[derive(Clone, Copy, Debug)]
struct Node {
    joint: usize,
    place: Place,
    inserts: InsertAt,
    /// From the root on
    cost: Cost,
    /// The number of parts before it
    depth: u32,
    /// An index below its own; the root refers to itself.
    previous: usize,
    /// The part that ends here
    step: Step,
}

/// What two states must share so that their futures are equal
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Key {
    joint: usize,
    /// Whether the flow and its footnotes are at their end
    done: bool,
    /// `None` if all parts from there on are the same. The numbers of the pages
    /// make no difference then.
    class: Option<u32>,
    column: u16,
    used: Mpt,
    notes: Mpt,
    inserts: InsertAt,
}

/// Breaks the flow of one page sequence.
#[derive(Debug)]
pub struct PageBreaker {
    nodes: Vec<Node>,
    open: BTreeMap<Key, usize>,
    faults: Vec<Fault>,
    start: Place,
    begun: bool,
    /// The first page from which on all parts are known to be the same
    alike: Option<u32>,
    looks: u64,
}

impl PageBreaker {
    /// Begins at a place.
    #[must_use]
    pub fn new(start: Place) -> Self {
        Self {
            nodes: Vec::new(),
            open: BTreeMap::new(),
            faults: Vec::new(),
            start,
            begun: false,
            alike: None,
            looks: 0,
        }
    }

    /// How many ends of parts have been considered, a measure for the work
    #[must_use]
    pub fn looks(&self) -> u64 {
        self.looks
    }

    /// The conditions that the parts returned so far do not meet
    pub fn take_faults(&mut self) -> Vec<Fault> {
        std::mem::take(&mut self.faults)
    }

    /// Returns the next parts that are final, at least one until the flow and
    /// its footnotes are at their end.
    ///
    /// Boxes are taken from `source` as they are needed. How many it adds at a
    /// time has no influence on the breaks. The content before the last joint
    /// that was returned may be [dropped](List::drop_before).
    ///
    /// # Errors
    ///
    /// Those of `source`
    pub fn next(
        &mut self,
        list: &mut List<BlockItem>,
        source: &mut dyn BlockSource,
        parts: &dyn Parts,
        cx: &mut LayoutContext<'_>,
    ) -> Result<Vec<Chosen>> {
        if !self.begun {
            let longest = longest(parts, self.start);
            fill(list, source, cx, longest, |l| !l.is_empty())?;
            self.begin(list, parts);
        }
        loop {
            let Some(key) = self.open.keys().next() else {
                return Ok(Vec::new());
            };
            if key.done {
                return Ok(self.end());
            }
            let shared = self.common();
            if shared != 0 {
                return Ok(self.commit(shared));
            }
            if self.is_too_wide() {
                self.narrow();
                continue;
            }
            let Some((key, at)) = self.open.pop_first() else {
                return Ok(Vec::new());
            };
            if self.is_useless(key, at) {
                continue;
            }
            let ahead = self.load(at, list, source, parts, cx)?;
            for step in self.steps(at, ahead, list, parts, cx.inserts) {
                self.add(at, step, parts);
            }
        }
    }

    fn begin(&mut self, list: &List<BlockItem>, parts: &dyn Parts) {
        self.begun = true;
        let forced = list.joint(0).map_or(BreakTo::None, |j| j.cost.forced);
        let section = section();
        let mut place = self.start;
        if !list.is_empty() && forced >= BreakTo::EvenPage {
            // Pages of a sequence are numbered one by one. If the second page
            // is right, the first one is not, and stays blank.
            let next = parts.after(place, section, forced);
            if next.page == place.page + 1 {
                place = next;
            }
        }
        let first = list.get(0).map_or(0, |item| item.inserts.start);
        let inserts = (first, 0);
        let step = Step {
            joint: 0,
            inserts,
            cost: Cost::default(),
            ratio: 0.0,
            repeat: true,
            broken: [false; 2],
            to: BreakTo::None,
            last: false,
        };
        self.nodes.push(Node {
            joint: 0,
            place,
            inserts,
            cost: Cost::default(),
            depth: 0,
            previous: 0,
            step,
        });
        let key = Key {
            joint: 0,
            done: list.is_empty(),
            class: self.class(place, parts),
            column: place.column,
            used: place.used,
            notes: place.notes,
            inserts,
        };
        self.open.insert(key, 0);
    }

    /// Takes as many boxes from the source as the steps from a state depend on.
    ///
    /// Returns the joint up to which footnotes matter: about two parts ahead.
    fn load(
        &mut self,
        at: usize,
        list: &mut List<BlockItem>,
        source: &mut dyn BlockSource,
        parts: &dyn Parts,
        cx: &mut LayoutContext<'_>,
    ) -> Result<usize> {
        let node = self.nodes[at];
        let longest = longest(parts, node.place);
        let mut end = node.joint + 1;
        while {
            // Joint `end` has to be known, and whether the flow ends there.
            self.looks += 1;
            fill(list, source, cx, longest, |l| end < l.len())?;
            end < list.len() && !is_too_long(list, node.joint, end, longest)
        } {
            end += 1;
        }
        let ahead = end + (end - node.joint);
        fill(list, source, cx, longest, |l| ahead < l.len())?;
        Ok(ahead.min(list.len()))
    }

    /// The class of a place for the [`Key`] of a state
    fn class(&mut self, place: Place, parts: &dyn Parts) -> Option<u32> {
        if self.alike.is_none_or(|page| place.page < page) {
            if !all_alike(parts, place) {
                return Some(parts.class(place.page));
            }
            self.alike = Some(place.page);
        }
        None
    }

    fn add(&mut self, at: usize, step: Step, parts: &dyn Parts) {
        let from = self.nodes[at];
        let place = parts.after(from.place, section(), step.to);
        let node = Node {
            joint: step.joint,
            place,
            inserts: step.inserts,
            cost: from.cost + step.cost,
            depth: from.depth + 1,
            previous: at,
            step,
        };
        let key = Key {
            joint: step.joint,
            done: step.last,
            class: self.class(place, parts),
            column: place.column,
            used: place.used,
            notes: place.notes,
            inserts: step.inserts,
        };
        self.nodes.push(node);
        let new = self.nodes.len() - 1;
        match self.open.get(&key) {
            Some(&old) if !self.is_better(new, old) => {
                self.nodes.pop();
            }
            _ => {
                self.open.insert(key, new);
            }
        }
    }

    /// The ways to end the part that begins at a state.
    ///
    /// `ahead` is the joint up to which footnotes matter.
    fn steps(
        &mut self,
        at: usize,
        ahead: usize,
        list: &List<BlockItem>,
        parts: &dyn Parts,
        inserts: &Inserts,
    ) -> Vec<Step> {
        let node = self.nodes[at];
        let from = node.joint;
        let [normal, last] = [false, true].map(|l| parts.part(node.place, section(), l));
        let mut open = Open {
            list,
            inserts,
            node: &node,
            repeat: true,
            wholes: Vec::new(),
            steps: Vec::new(),
        };
        if is_end(list, from) {
            // Only footnotes are left.
            self.looks += 1;
            open.end_at(from, last, Follows::Nothing);
            open.end_at(from, normal, Follows::Notes);
            return open.steps;
        }
        let longest = normal.len.max(last.len);
        for to in from + 1..=list.len() {
            self.looks += 1;
            if is_end(list, to) {
                open.end_at(to, last, Follows::Nothing);
                open.end_at(to, normal, Follows::Notes);
            } else {
                open.end_at(to, normal, Follows::Text);
            }
            let forced = list.joint(to).map(|j| j.cost.forced);
            if is_end(list, to)
                || forced != Some(BreakTo::None)
                || is_too_long(list, from, to, longest)
            {
                break;
            }
        }
        let mut steps = open.steps;
        // A later break leaves less for the parts after it, so an earlier one
        // is of use only if it costs less. This holds as long as the parts are
        // alike and no footnote changes the room in them.
        let next = parts.after(node.place, section(), BreakTo::None);
        if node.inserts.0 >= list.cited(ahead) && all_alike(parts, next) {
            let next = [false, true].map(|l| parts.part(next, section(), l).len);
            prune(&mut steps, list, next[0].min(next[1]));
        }
        steps
    }

    /// Whether the way to `a` is cheaper than that to `b`, or as cheap and
    /// fuller on the first part where the two differ.
    fn is_better(&self, mut a: usize, mut b: usize) -> bool {
        match self.nodes[a].cost.cmp(&self.nodes[b].cost) {
            Ordering::Less => return true,
            Ordering::Greater => return false,
            Ordering::Equal => {}
        }
        let mut fuller = false;
        while a != b {
            let (na, nb) = (&self.nodes[a], &self.nodes[b]);
            fuller = (na.joint, na.inserts) > (nb.joint, nb.inserts);
            if na.depth >= nb.depth {
                a = na.previous;
            }
            if nb.depth >= na.depth {
                b = nb.previous;
            }
        }
        fuller
    }

    /// The last state that all open ways share
    fn common(&self) -> usize {
        let mut open = self.open.values().copied();
        let first = open.next().unwrap_or(0);
        open.fold(first, |mut common, mut other| {
            // A state comes after its ancestors, so the later one of two is
            // never an ancestor of the other.
            while common != other {
                if other > common {
                    other = self.nodes[other].previous;
                } else {
                    common = self.nodes[common].previous;
                }
            }
            common
        })
    }

    /// The best of the open ways
    fn best(&self) -> usize {
        let mut open = self.open.values().copied();
        let first = open.next().unwrap_or(0);
        open.fold(first, |best, other| {
            if self.is_better(other, best) {
                other
            } else {
                best
            }
        })
    }

    /// Whether another way to the same joint has placed more of the footnotes and
    /// costs no more
    fn is_useless(&self, key: Key, at: usize) -> bool {
        let last = Key {
            inserts: (u32::MAX, u32::MAX),
            ..key
        };
        let mut others = self.open.range(key..=last);
        others.any(|(_, &other)| self.nodes[other].cost <= self.nodes[at].cost)
    }

    /// Whether no way is final for so long that one has to be chosen.
    ///
    /// The way with the fewest parts counts. Others may have many parts that
    /// are nearly empty, but not more content.
    fn is_too_wide(&self) -> bool {
        let depths = self.open.values().map(|&at| self.nodes[at].depth);
        self.open.len() > STATES || depths.min().is_some_and(|depth| depth > WINDOW)
    }

    /// Enough looking ahead: keeps only the ways that begin like the best one.
    fn narrow(&mut self) {
        let first = self.first_step(self.best());
        let open = std::mem::take(&mut self.open);
        self.open = open
            .into_iter()
            .filter(|&(_, at)| self.first_step(at) == first)
            .collect();
    }

    /// The first state after the root on the way to another one
    fn first_step(&self, mut at: usize) -> usize {
        while self.nodes[at].previous != 0 {
            at = self.nodes[at].previous;
        }
        at
    }

    /// All ways are at the end of the flow: returns the rest of the best one.
    fn end(&mut self) -> Vec<Chosen> {
        let best = self.best();
        self.open.clear();
        self.path(best)
    }

    /// Returns the parts up to a state that all open ways share, and makes it
    /// the root.
    fn commit(&mut self, shared: usize) -> Vec<Chosen> {
        let chosen = self.path(shared);
        let mut used = vec![false; self.nodes.len()];
        used[shared] = true;
        for &at in self.open.values() {
            let mut at = at;
            while !used[at] {
                used[at] = true;
                at = self.nodes[at].previous;
            }
        }
        // Costs count from the new root on. The keeps violated before it would
        // otherwise hide weaker ones in the counts.
        let mut index = vec![0; self.nodes.len()];
        let mut nodes: Vec<Node> = Vec::new();
        for (at, node) in self.nodes.iter().enumerate().filter(|(at, _)| used[*at]) {
            index[at] = nodes.len();
            nodes.push(if at == shared {
                Node {
                    cost: Cost::default(),
                    depth: 0,
                    previous: 0,
                    ..*node
                }
            } else {
                let previous = index[node.previous];
                Node {
                    cost: nodes[previous].cost + node.step.cost,
                    depth: nodes[previous].depth + 1,
                    previous,
                    ..*node
                }
            });
        }
        for at in self.open.values_mut() {
            *at = index[*at];
        }
        self.nodes = nodes;
        chosen
    }

    /// The parts from the root to a state
    fn path(&mut self, mut at: usize) -> Vec<Chosen> {
        let (mut chosen, mut steps) = (Vec::new(), Vec::new());
        while at != 0 {
            let node = self.nodes[at];
            let from = self.nodes[node.previous];
            chosen.push(Chosen {
                from: from.joint,
                to: node.joint,
                place: from.place,
                ratio: node.step.ratio as f32,
                inserts: InsertRange {
                    from: from.inserts,
                    to: node.inserts,
                },
                repeat: node.step.repeat,
                last: node.step.last,
            });
            steps.push((from, node.step));
            at = node.previous;
        }
        chosen.reverse();
        for (from, step) in steps.iter().rev() {
            self.note_faults(from, step);
        }
        chosen
    }

    fn note_faults(&mut self, from: &Node, step: &Step) {
        if !step.repeat {
            self.faults.push(Fault::HeaderNotRepeated(from.joint));
        }
        let over = step.cost.overflow;
        if over > 0 && step.joint == from.joint {
            self.faults.push(Fault::InsertOverflow(from.inserts, over));
        } else if over > 0 {
            self.faults.push(Fault::Overflow(from.joint, over));
        }
        if step.broken[0] {
            self.faults.push(Fault::KeepBroken(step.joint));
        }
        if step.broken[1] {
            self.faults.push(Fault::InsertKeepBroken(step.inserts));
        }
    }
}

/// The flow as one section
const fn section() -> Section {
    Section {
        columns: 1,
        first_joint: 0,
    }
}

fn is_end(list: &List<BlockItem>, joint: usize) -> bool {
    list.is_closed() && joint == list.len()
}

fn longest(parts: &dyn Parts, place: Place) -> Mpt {
    let len = |last| parts.part(place, section(), last).len;
    len(false).max(len(true))
}

/// Whether all parts from a place on are the same
fn all_alike(parts: &dyn Parts, mut place: Place) -> bool {
    /// More different pages are not looked at.
    const MOST: usize = 8;
    let both = |place| [false, true].map(|last| parts.part(place, section(), last));
    let first = both(place);
    let mut seen = Vec::with_capacity(MOST);
    while seen.len() < MOST && both(place) == first {
        seen.push((parts.class(place.page), place.column));
        place = parts.after(place, section(), BreakTo::None);
        // From here on everything is as it was from there.
        if seen.contains(&(parts.class(place.page), place.column)) {
            return true;
        }
    }
    false
}

/// Whether a part from `a` to `b` is too long, and all longer ones are as well,
/// even without repeated headers and footers
fn is_too_long(list: &List<BlockItem>, a: usize, b: usize, longest: Mpt) -> bool {
    let (Some(start), Some(end)) = (list.joint(a), list.joint(b)) else {
        return false;
    };
    // The joint at `b` does not count for longer parts. Inside of a table row
    // the sum of the boxes is not exact, though, so that both have to be too
    // long.
    let longest = longest + start.repeated[1].min;
    (start.after + list.inner(a, b)).min > longest
        && list.extent(a, b).min > longest + end.repeated[0].min
}

/// Takes boxes from the source until there are enough or the list is closed.
fn fill(
    list: &mut List<BlockItem>,
    source: &mut dyn BlockSource,
    cx: &mut LayoutContext<'_>,
    len: Mpt,
    enough: impl Fn(&List<BlockItem>) -> bool,
) -> Result<()> {
    while !list.is_closed() && !enough(list) {
        if source.more(len, list, cx)? == Progress::Finished && !list.is_closed() {
            list.finish(Vec::new());
        }
    }
    Ok(())
}

/// Drops the steps for which another one is at least as good.
///
/// Steps that shrink spaces stay, since they are compared by their demerits. No
/// step is compared across a box that leaves no room for a table header or
/// footer in the `next` part: without them the longer rest can be the lower one.
fn prune(steps: &mut Vec<Step>, list: &List<BlockItem>, next: Mpt) {
    let hard = |step: &Step| Cost {
        demerits: 0,
        ..step.cost
    };
    let mut kept: Vec<(Cost, Elastic)> = Vec::new();
    steps.reverse();
    let has_no_header = |joint: usize| {
        let ends = list.joint(joint).zip(list.joint(joint + 1));
        ends.is_some_and(|(a, b)| a.repeated[1] + b.repeated[0] != Elastic::ZERO)
            && list.extent(joint, joint + 1).min > next
    };
    steps.retain(|step| {
        if has_no_header(step.joint) {
            kept.clear();
        }
        if step.ratio < 0.0 || is_end(list, step.joint) {
            return true;
        }
        let (cost, origin) = (hard(step), list.origin(step.joint));
        let worse = kept
            .iter()
            .any(|(c, o)| *c <= cost && o.min >= origin.min && o.opt >= origin.opt);
        if !worse {
            kept.push((cost, origin));
        }
        !worse
    });
}

/// The ways to end one part, as they are found
struct Open<'a> {
    list: &'a List<BlockItem>,
    inserts: &'a Inserts,
    node: &'a Node,
    /// Whether table headers and footers are repeated in this part
    repeat: bool,
    /// For each footnote from the first unfinished one on: the height of the
    /// footnotes up to its end, and the greatest height up to there
    wholes: Vec<(Mpt, Mpt)>,
    steps: Vec<Step>,
}

/// What comes after a part
#[derive(Clone, Copy, PartialEq, Eq)]
enum Follows {
    /// More text
    Text,
    /// Only the rest of the footnotes
    Notes,
    /// Nothing
    Nothing,
}

/// How far the footnotes of a part go
#[derive(Clone, Copy, PartialEq)]
struct Notes {
    to: InsertAt,
    used: Mpt,
    cost: Cost,
}

impl Open<'_> {
    /// Adds the ways in which the part can end at a joint.
    fn end_at(&mut self, to: usize, part: Part, follows: Follows) {
        let from = self.node.joint;
        let last = follows == Follows::Nothing;
        // Every part takes one box, whether it fits or not.
        let first = to <= from + 1;
        let mut body = self.list.extent(from, to);
        if to > from {
            let repeated = |joint, side: usize| {
                let joint = self.list.joint(joint);
                joint.map_or(Elastic::ZERO, |j| j.repeated[side])
            };
            let repeated = repeated(from, 1) + repeated(to, 0);
            if first {
                self.repeat = body.min <= part.len || repeated == Elastic::ZERO;
            }
            if !self.repeat {
                body = body - repeated;
            }
        }
        if body.min > part.len && !first {
            return;
        }
        let mut cost = Cost::default();
        let mut to_place = BreakTo::None;
        if let Some(joint) = self.list.joint(to).filter(|_| follows == Follows::Text) {
            to_place = joint.cost.forced;
            if to_place == BreakTo::None {
                let keeps = if part.ends_page {
                    joint.cost.page
                } else {
                    joint.cost.column
                };
                cost.always = u32::from(keeps.always);
                cost.keeps = keeps.integers;
                cost.lines = u32::from(joint.cost.lines);
            }
        }
        let broken = cost.always > 0;
        let cited = self.list.cited(to);
        self.measure_notes(cited);
        let mut found = Vec::new();
        // Footnotes may use the room that shrunk spaces give, but the less the
        // better.
        self.notes(
            cited,
            part.len - body.opt,
            part,
            (to == from, follows),
            &mut found,
        );
        if body.min < body.opt {
            self.notes(
                cited,
                part.len - body.min,
                part,
                (to == from, follows),
                &mut found,
            );
        }
        for (index, notes) in found.iter().enumerate() {
            let complete = notes.to.0 >= cited;
            if follows != Follows::Text && complete != last || found[..index].contains(notes) {
                continue;
            }
            let mut cost = cost + notes.cost;
            let give = body.opt - body.min;
            let over = body.opt + notes.used - part.len;
            let mut ratio = 0.0;
            if over > 0 {
                if over > give {
                    // Only a first box or a first line of a footnote
                    cost.overflow = over - give;
                }
                if give > 0 {
                    ratio = -(over.min(give) as f64) / give as f64;
                    let shrunk = part.len as f64 / 10.0 * -ratio.powi(3);
                    cost.demerits += shrunk as Mpt;
                }
            } else if !last && part.len < Part::UNLIMITED {
                cost.demerits -= over;
            }
            self.steps.push(Step {
                joint: to,
                inserts: notes.to,
                cost,
                ratio,
                repeat: self.repeat,
                broken: [broken, notes.cost.always > 0],
                to: to_place,
                last,
            });
        }
    }

    /// Finds the heights of the footnotes that are due up to a joint.
    fn measure_notes(&mut self, cited: u32) {
        let (from, start) = self.node.inserts;
        while let Some(note) = u32::try_from(self.wholes.len())
            .ok()
            .and_then(|count| from.checked_add(count))
            .filter(|&note| note < cited)
        {
            let start = if note == from { start as usize } else { 0 };
            // If there is no insert with this number, there is nothing to place.
            let len = self
                .inserts
                .get(note)
                .map_or(0, |insert| insert.list.extent(start, insert.list.len()).opt);
            let last = self.wholes.last().copied();
            let (used, most) = last.unwrap_or((self.inserts.separator, Mpt::MIN));
            self.wholes.push((used + len, most.max(used + len)));
        }
    }

    /// The ways to fill `room` with the footnotes that are due: all that is
    /// cited before `cited`, or as much as fits.
    ///
    /// `only` is set if the part has nothing else and has to take something.
    /// Before a part with [`Follows::Notes`] something is always left over.
    ///
    /// A footnote takes the room that it finds. That less of it here would spare
    /// a fault on a last page of another height is not considered.
    fn notes(
        &self,
        cited: u32,
        room: Mpt,
        part: Part,
        (only, follows): (bool, Follows),
        out: &mut Vec<Notes>,
    ) {
        let from = self.node.inserts;
        if from.0 >= cited {
            out.push(Notes {
                to: from,
                used: 0,
                cost: Cost::default(),
            });
            return;
        }
        let due = &self.wholes[..(cited - from.0) as usize];
        let mut whole = due.partition_point(|&(_, most)| most <= room);
        if whole == due.len() {
            if follows != Follows::Notes {
                out.push(Notes {
                    to: (cited, 0),
                    used: due[whole - 1].0,
                    cost: Cost::default(),
                });
                return;
            }
            whole -= 1;
        }
        let (at, used) = match whole.checked_sub(1) {
            None => (from, self.inserts.separator),
            Some(last) => ((from.0 + whole as u32, 0), due[last].0),
        };
        self.tear(at, used, room, cited, part, out);
        // To place nothing of this note is an alternative only if every break in
        // it costs more.
        let nothing = interrupted(at, cited, part);
        let least = out.iter().filter(|n| n.to.0 == at.0 && n.to != at);
        if least.map(|n| n.cost).min().is_some_and(|c| c <= nothing) {
            return;
        }
        let (start, end) = (
            at.1 as usize,
            self.inserts.get(at.0).map_or(0, |insert| insert.list.len()),
        );
        if at != from || !only {
            out.push(Notes {
                to: at,
                used: if at == from { 0 } else { used },
                cost: nothing,
            });
        } else if start + 1 >= end {
            // The only line that is left is too high.
            out.push(Notes {
                to: (at.0 + 1, 0),
                used: due[0].0,
                cost: Cost::default(),
            });
        } else if !out.iter().any(|n| n.to != from) {
            let line = self.inserts.get(at.0);
            let line = line.map_or(0, |insert| insert.list.extent(start, start + 1).opt);
            out.push(Notes {
                to: (at.0, at.1 + 1),
                used: used + line,
                cost: Cost::default(),
            });
        }
    }

    /// The ways to end the part inside of a footnote: the last joint that fits,
    /// and earlier ones that cost less
    fn tear(
        &self,
        at: InsertAt,
        used: Mpt,
        room: Mpt,
        cited: u32,
        part: Part,
        out: &mut Vec<Notes>,
    ) {
        let Some(insert) = self.inserts.get(at.0) else {
            return;
        };
        let list = &insert.list;
        let start = at.1 as usize;
        let fits = |joint| used + list.extent(start, joint).opt <= room;
        // Finds the end of what fits without a look at every line, since a long
        // footnote is measured again for every line of the text beside it.
        let (mut end, mut over) = (start, list.len().max(start + 1));
        while over - end > 1 {
            let middle = end + (over - end) / 2;
            if fits(middle) {
                end = middle;
            } else {
                over = middle;
            }
        }
        let mut least: Option<Cost> = None;
        for joint in (start + 1..=end).rev().filter(|&joint| fits(joint)) {
            let broken = list.joint(joint).map(|j| j.cost).unwrap_or_default();
            let cost = Cost {
                always: u32::from(broken.page.always),
                lines: u32::from(broken.lines),
                keeps: broken.page.integers,
                ..interrupted((at.0, joint as u32), cited, part)
            };
            if least.is_none_or(|l| cost < l) {
                least = Some(cost);
                out.push(Notes {
                    to: (at.0, joint as u32),
                    used: used + list.extent(start, joint).opt,
                    cost,
                });
            }
            // Nothing before a free break costs less.
            if cost == interrupted((at.0, joint as u32), cited, part) {
                break;
            }
        }
    }
}

/// What it costs that the footnotes of a part end before all that are due are
/// complete, apart from the joint there
fn interrupted(to: InsertAt, cited: u32, part: Part) -> Cost {
    // A torn note has begun, the others have not.
    let begun = to.0 + u32::from(to.1 > 0);
    Cost {
        late_notes: u32::from(begun < cited),
        demerits: if to.1 > 0 { part.len / 10 * 3 } else { 0 },
        ..Cost::default()
    }
}
