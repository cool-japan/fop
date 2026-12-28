//! Where the pages of a flow end
//!
//! The breaker compares whole sequences of parts (columns or pages) by their
//! [`Cost`], field by field. A state of the search is a joint where a part may
//! begin, together with everything that the content after it depends on. States
//! are taken in the order of their joints, so the content is needed only a
//! little ahead, and a part is returned as soon as all open ways share it.
//!
//! The boxes are made for one width. A way that leads to a part of another width waits
//! there. When all of them wait, the best one is final, and the source goes on at its
//! end with the new width.
//!
//! This breaks flows with one column; joints with
//! [`section`](crate::flow::element::BreakCost::section) are not special.

use super::inserts::{InsertAt, InsertRange, Inserts};
use crate::flow::block::{BlockItem, BlockSource, BoxContent, Measure, Progress, Resume};
use crate::flow::build::work;
use crate::flow::element::{add_integers, BreakTo, Elastic, Integers, List};
use crate::flow::frame::too_few_lines;
use crate::flow::{loads_all, LayoutContext, Mpt};
use fop_core::Result;
use std::cmp::Ordering;
use std::collections::BTreeMap;

/// How many parts stay open at most
const WINDOW: u32 = 8;
/// How many states stay open at most
const STATES: usize = 256;
/// For pages that are lower than this, rows are made as if they were so high.
const LOWEST_LIMIT: Mpt = 50_000;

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
    /// Whether it is the part that was asked for with `last`. Neither text nor
    /// footnotes follow then. If they do not fit it at its width, there is none.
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
    /// `layout.too-few-lines`: there is a break at a joint, although it leaves fewer
    /// lines than `orphans` or `widows` ask for.
    TooFewLines(usize),
    /// `layout.last-page-too-small`: the last page has another width, at which not even
    /// the box after a joint fits it, which is all that is left. It is laid out like a
    /// page before the last one.
    LastPageTooSmall(usize),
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
    /// Whether too few lines are on one side of the joint
    few: bool,
    to: BreakTo,
    /// Whether nothing follows
    last: bool,
    /// Whether the part has another width than the boxes, so that its content is only
    /// known when it is laid out again
    unsure: bool,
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
    /// Whether the next part has another width than the boxes, or the last one had it, or
    /// the boxes are made for a place beside a float that is on the part before.
    /// These states come after all others.
    waits: bool,
    /// For a last part that had another width, the joint where it begins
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
    /// The width for which the boxes are made
    width: Mpt,
    /// The height of the lowest part
    lowest: Mpt,
    /// How high rows are made after a change of width
    limit: Mpt,
    /// The place after which the content has been made again last
    turned: Option<Resume>,
    /// Whether boxes are missing because of the limit
    is_cut_off: bool,
    /// The page that is the last one although the text does not fit its master for the
    /// last page
    refused: Option<u32>,
    /// A joint after which the text does not fit the master for the last page, so that
    /// another page has to come first
    too_much: Option<usize>,
    /// Whether the text from the root on is to be laid out for the last part
    unsure: bool,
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
            width: 0,
            lowest: 0,
            limit: Mpt::MAX,
            turned: None,
            is_cut_off: false,
            refused: None,
            too_much: None,
            unsure: false,
            alike: None,
            looks: 0,
        }
    }

    /// How many ends of parts have been considered, a measure for the work
    #[must_use]
    pub fn looks(&self) -> u64 {
        self.looks
    }

    fn look(&mut self) {
        self.looks += 1;
        work(1);
    }

    /// How many states of the search it knows
    #[cfg(test)]
    pub(in crate::flow) fn kept(&self) -> usize {
        self.nodes.len()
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
        let chosen = self.choose(list, source, parts, cx)?;
        // The lines after a break are known now, with the width that they have.
        for part in chosen.iter().filter(|part| part.to > part.from) {
            let cost = list.joint(part.from).map(|joint| joint.cost);
            if cost.is_some_and(|cost| cost.lines && cost.forced == BreakTo::None) {
                self.faults.push(Fault::TooFewLines(part.from));
            }
        }
        Ok(chosen)
    }

    fn choose(
        &mut self,
        list: &mut List<BlockItem>,
        source: &mut dyn BlockSource,
        parts: &dyn Parts,
        cx: &mut LayoutContext<'_>,
    ) -> Result<Vec<Chosen>> {
        if !self.begun {
            self.width = width(parts, self.start);
            self.lowest = lowest(parts, self.start);
            self.fill(list, source, cx, |l| !l.is_empty())?;
            self.begin(list, parts);
        }
        loop {
            if self.unsure {
                let last = self.last_part(list, source, parts, cx)?;
                if !last.is_empty() {
                    return Ok(last);
                }
            }
            cx.services.ctx.checkpoint()?;
            let Some((&key, &first)) = self.open.first_key_value() else {
                return Ok(Vec::new());
            };
            if key.done && first == 0 {
                // There is nothing to break.
                return Ok(Vec::new());
            }
            if key.waits && first == 0 {
                self.turn(width(parts, self.nodes[0].place), list, source, parts)?;
                continue;
            }
            if key.waits || key.done {
                let chosen = self.settle(list, source, parts, cx)?;
                if chosen.is_empty() {
                    continue;
                }
                return Ok(chosen);
            }
            let shared = self.common();
            if shared != 0 {
                return Ok(self.commit(shared));
            }
            if self.is_too_wide() {
                self.narrow();
                continue;
            }
            if let Some(best) = self.decide(list, source, parts, cx)? {
                return Ok(self.commit_to(best));
            }
            let Some((key, at)) = self.open.pop_first() else {
                return Ok(Vec::new());
            };
            if self.is_useless(key, at) {
                continue;
            }
            let ahead = self.load(at, list, source, parts, cx)?;
            if self.is_cut_off {
                // It is enough to begin at the root, since everything before it is final.
                let joint = self.nodes[0].joint;
                if self.turned.as_ref().is_some_and(|at| at.joint == joint) {
                    self.limit = self.limit.saturating_mul(2);
                }
                self.make_again(self.width, list, source, parts)?;
                continue;
            }
            for step in self.steps(at, ahead, list, parts, cx.inserts) {
                self.add(at, step, list, parts);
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
            few: false,
            to: BreakTo::None,
            last: false,
            unsure: false,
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
            done: list.is_empty(),
            ..self.key(0, list, parts)
        };
        self.open.insert(key, 0);
    }

    /// The key of a state at which something follows
    fn key(&mut self, at: usize, list: &List<BlockItem>, parts: &dyn Parts) -> Key {
        let node = self.nodes[at];
        let place = node.place;
        Key {
            // Footnotes have a width of their own.
            waits: (width(parts, place) != self.width || is_to_remake(list, node.joint))
                && !is_end(list, node.joint),
            joint: node.joint,
            done: false,
            class: self.class(place, parts),
            column: place.column,
            used: place.used,
            notes: place.notes,
            inserts: node.inserts,
        }
    }

    /// Lets the content from the root on be made again if it has another width.
    fn turn(
        &mut self,
        width: Mpt,
        list: &mut List<BlockItem>,
        source: &mut dyn BlockSource,
        parts: &dyn Parts,
    ) -> Result<()> {
        if width != self.width {
            let place = self.nodes[0].place;
            let next = parts.after(place, section(), BreakTo::None);
            self.limit = if self::width(parts, next) == width {
                Mpt::MAX
            } else {
                // What is behind the next break is made again. Another part of it is
                // needed to choose this break.
                let lens = [false, true].map(|last| parts.part(place, section(), last).len);
                lens[0].max(lens[1]).max(LOWEST_LIMIT).saturating_mul(3)
            };
        }
        self.make_again(width, list, source, parts)
    }

    /// Goes on with the root as the only state, and with content of this width.
    fn make_again(
        &mut self,
        width: Mpt,
        list: &mut List<BlockItem>,
        source: &mut dyn BlockSource,
        parts: &dyn Parts,
    ) -> Result<()> {
        let is_missing = std::mem::take(&mut self.is_cut_off);
        let joint = self.nodes[0].joint;
        let place = list.resume(joint).or_else(|| {
            // No box has been made since, perhaps because of the limit.
            self.turned.clone().filter(|at| at.joint == joint)
        });
        let is_other = is_missing || width != self.width || is_to_remake(list, joint);
        if let Some(at) = place.filter(|_| is_other) {
            list.truncate(at.joint);
            source.limit(self.limit);
            source.resume(&at, measure(width))?;
            self.turned = Some(at);
        }
        self.width = width;
        self.open.clear();
        let key = self.key(0, list, parts);
        self.open.insert(key, 0);
        Ok(())
    }

    /// Chooses the best way when all of them are at the end or wait, and returns its
    /// parts. If there are none, the root waits or is before an unsure part.
    fn settle(
        &mut self,
        list: &List<BlockItem>,
        source: &dyn BlockSource,
        parts: &dyn Parts,
        cx: &LayoutContext<'_>,
    ) -> Result<Vec<Chosen>> {
        self.count_lines(list, source, parts, cx)?;
        let best = self.best();
        let node = self.nodes[best];
        if !node.step.last {
            return Ok(self.commit_to(best));
        }
        if !node.step.unsure {
            self.open.clear();
            return Ok(self.path(best));
        }
        self.unsure = true;
        let before = node.previous;
        let key = self.key(before, list, parts);
        self.open.clear();
        self.open.insert(key, before);
        Ok(self.commit_to(before))
    }

    /// Chooses among the ways if one of them waits because the content after its break
    /// stands beside a float now, and all others are as long. Those that wait cannot go on
    /// to be compared further ahead.
    fn decide(
        &mut self,
        list: &List<BlockItem>,
        source: &dyn BlockSource,
        parts: &dyn Parts,
        cx: &LayoutContext<'_>,
    ) -> Result<Option<usize>> {
        let mut least = None;
        for (key, &at) in self.open.iter().rev().take_while(|(key, _)| key.waits) {
            let node = &self.nodes[at];
            if key.done || node.step.unsure || width(parts, node.place) != self.width {
                return Ok(None);
            }
            least = Some(least.map_or(node.depth, |least: u32| least.min(node.depth)));
        }
        let Some(depth) = least.filter(|&depth| depth > 0) else {
            return Ok(None);
        };
        let is_short = |(key, &at): (&Key, &usize)| key.done || self.nodes[at].depth < depth;
        if self.open.iter().any(is_short) {
            return Ok(None);
        }
        self.count_lines(list, source, parts, cx)?;
        let mut best = None;
        for &at in self.open.values() {
            let mut at = at;
            while self.nodes[at].depth > depth {
                at = self.nodes[at].previous;
            }
            best = match best {
                Some(best) if best == at || !self.is_better(at, best) => Some(best),
                _ => Some(at),
            };
        }
        Ok(best)
    }

    /// Whether a state is on the way to another one
    fn is_on_way(&self, state: usize, mut to: usize) -> bool {
        // A state comes after its ancestors.
        while to > state {
            to = self.nodes[to].previous;
        }
        to == state
    }

    /// Ends all ways but those over a state, and returns the parts up to there.
    fn commit_to(&mut self, at: usize) -> Vec<Chosen> {
        let mut open = std::mem::take(&mut self.open);
        open.retain(|_, &mut open| self.is_on_way(at, open));
        self.open = open;
        if at == 0 {
            Vec::new()
        } else {
            self.commit(at)
        }
    }

    /// Finds out for the ways that wait inside of a paragraph whether there are too few
    /// lines after the break, now that it is known how wide they are.
    fn count_lines(
        &mut self,
        list: &List<BlockItem>,
        source: &dyn BlockSource,
        parts: &dyn Parts,
        cx: &LayoutContext<'_>,
    ) -> Result<()> {
        // The ways into one paragraph for pages of one width, in the order of the joints
        // where these begin
        let mut groups: BTreeMap<_, Vec<(usize, usize)>> = BTreeMap::new();
        let mut rows = Vec::new();
        for (&key, &at) in self.open.iter().filter(|(key, _)| key.waits) {
            let node = &self.nodes[at];
            let (joint, width) = if key.done {
                if node.previous == 0 {
                    // The break before it is final.
                    continue;
                }
                let place = self.nodes[node.previous].place;
                (key.joint, parts.part(place, section(), true).width)
            } else {
                (node.joint, width(parts, node.place))
            };
            let content = list.get(joint).map(|item| &item.payload.content);
            if let Some(BoxContent::Cut { .. }) = content {
                rows.push((width, joint, at));
            }
            let Some(BoxContent::Line { paragraph, line }) = content else {
                continue;
            };
            if paragraph.lines_before + line > 0 {
                let group = (width, paragraph.frame.id);
                groups.entry(group).or_default().push((joint, at));
            }
        }
        for (width, joint, at) in rows {
            let Some(resume) = list.resume(joint) else {
                continue;
            };
            self.look();
            let few = source.has_few_lines(&resume, measure(width), cx)?;
            self.set_few(at, few);
        }
        for ((width, _), mut ways) in groups {
            ways.sort_unstable();
            let Some(item) = list.get(ways[0].0) else {
                continue;
            };
            let stacking = &item.payload.frame.style.stacking;
            let (orphans, widows) = (stacking.orphans, stacking.widows);
            let mut has_enough = |(joint, _): (usize, usize)| -> Result<bool> {
                let Some(resume) = list.resume(joint) else {
                    return Ok(true);
                };
                self.look();
                Ok(source.lines_after(&resume, measure(width), widows, cx)? >= widows)
            };
            // The further on a break is, the fewer lines are after it.
            let (mut enough, mut few) = (0, ways.len());
            if has_enough(ways[few - 1])? {
                enough = few;
            }
            while enough < few {
                let middle = enough + (few - enough) / 2;
                if has_enough(ways[middle])? {
                    enough = middle + 1;
                } else {
                    few = middle;
                }
            }
            for (number, &(joint, at)) in ways.iter().enumerate() {
                let before = list.resume(joint);
                let before = before.map_or(0, |resume| resume.lines_before);
                let after = if number < enough { widows } else { 0 };
                let few = too_few_lines(before, after.max(1), orphans, widows);
                self.set_few(at, few);
            }
        }
        Ok(())
    }

    /// Corrects the cost of a way when it is known whether too few lines are on one side
    /// of the break where it waits.
    fn set_few(&mut self, at: usize, few: bool) {
        // For a last part, the way to the break before it can be that of others. The
        // difference is on its own step then.
        let node = &self.nodes[at];
        let before = &self.nodes[node.previous].step;
        let was = if node.step.last {
            before.few
        } else {
            node.step.few
        };
        let node = &mut self.nodes[at];
        node.cost.lines = node.cost.lines + u32::from(few) - u32::from(was);
    }

    /// Lays out the last part at its own width. Returns nothing if the text does not
    /// fit it. Then the part ends earlier and another one follows, or it is a part like
    /// the others if only one box is left.
    fn last_part(
        &mut self,
        list: &mut List<BlockItem>,
        source: &mut dyn BlockSource,
        parts: &dyn Parts,
        cx: &mut LayoutContext<'_>,
    ) -> Result<Vec<Chosen>> {
        self.unsure = false;
        let root = self.nodes[0];
        let part = parts.part(root.place, section(), true);
        let is_single = is_end(list, root.joint + 1);
        self.turn(part.width, list, source, parts)?;
        let end = self.load_part(root.joint, part.len, list, source, cx)?;
        if is_end(list, end) {
            let mut open = Open::new(list, cx.inserts, &root);
            if end > root.joint + 1 {
                // This tells whether table headers are repeated.
                open.end_at(root.joint + 1, part, Follows::Text);
                open.steps.clear();
            }
            open.end_at(end, part, Follows::Nothing);
            let step = open.steps.into_iter().min_by_key(|step| step.cost);
            if let Some(step) = step.filter(|step| step.cost.overflow == 0) {
                self.nodes.push(Node {
                    joint: end,
                    inserts: step.inserts,
                    step,
                    previous: 0,
                    ..root
                });
                self.open.clear();
                return Ok(self.path(self.nodes.len() - 1));
            }
        }
        if is_single {
            self.faults.push(Fault::LastPageTooSmall(root.joint));
            self.refused = Some(root.place.page);
        } else {
            self.too_much = Some(root.joint);
        }
        self.turn(width(parts, root.place), list, source, parts)?;
        Ok(Vec::new())
    }

    /// The part at a place, and that for the end of the text
    fn both(&self, place: Place, parts: &dyn Parts) -> [Part; 2] {
        let normal = parts.part(place, section(), false);
        if self.refused == Some(place.page) {
            [normal; 2]
        } else {
            [normal, parts.part(place, section(), true)]
        }
    }

    /// Takes as many boxes from the source as the steps from a state depend on.
    ///
    /// Returns what is ahead of it.
    fn load(
        &mut self,
        at: usize,
        list: &mut List<BlockItem>,
        source: &mut dyn BlockSource,
        parts: &dyn Parts,
        cx: &mut LayoutContext<'_>,
    ) -> Result<Ahead> {
        let node = self.nodes[at];
        let [normal, last] = self.both(node.place, parts);
        let longest = normal.len.max(self.room(last));
        let end = self.load_part(node.joint, longest, list, source, cx)?;
        let next = parts.after(node.place, section(), BreakTo::None);
        if width(parts, next) != self.width {
            // What is behind the next break is made again.
            return Ok(Ahead {
                notes: end,
                is_last_near: false,
            });
        }
        let last = parts.part(next, section(), true);
        let is_last_near = last.width != self.width && {
            let mut end = self.load_part(node.joint, normal.len, list, source, cx)?;
            if end < list.len() {
                end = self.load_part(end, self.room(last), list, source, cx)?;
            }
            end >= list.len()
        };
        let ahead = end + (end - node.joint);
        self.fill(list, source, cx, |l| ahead < l.len())?;
        Ok(Ahead {
            notes: ahead.min(list.len()),
            is_last_near,
        })
    }

    /// How high the boxes can be, at the width that they have now, that fit a part of
    /// another width. This is about right for full lines.
    fn room(&self, part: Part) -> Mpt {
        if part.width <= self.width {
            return part.len;
        }
        let scale = part.width as f64 / self.width.max(1) as f64;
        ((part.len as f64 * scale) as Mpt).clamp(part.len, Part::UNLIMITED)
    }

    /// Takes boxes from the source until there are enough or the list is closed. If the
    /// source has reached its limit, `is_cut_off` is set.
    fn fill(
        &mut self,
        list: &mut List<BlockItem>,
        source: &mut dyn BlockSource,
        cx: &mut LayoutContext<'_>,
        enough: impl Fn(&List<BlockItem>) -> bool,
    ) -> Result<()> {
        while !self.is_cut_off && !list.is_closed() && (loads_all() || !enough(list)) {
            match source.more(self.lowest, list, cx)? {
                Progress::Finished if !list.is_closed() => list.finish(Vec::new()),
                Progress::CutOff => self.is_cut_off = true,
                _ => {}
            }
        }
        Ok(())
    }

    /// Takes boxes until a part that begins at `from` is too long, a break is forced or the
    /// flow ends, and returns this joint. No part reaches beyond it. Without the forced
    /// breaks, a flow of boxes without a height would be read to its end for each of its pages.
    fn load_part(
        &mut self,
        from: usize,
        longest: Mpt,
        list: &mut List<BlockItem>,
        source: &mut dyn BlockSource,
        cx: &mut LayoutContext<'_>,
    ) -> Result<usize> {
        let mut end = from + 1;
        while {
            // Joint `end` has to be known, and whether the flow ends there.
            self.look();
            self.fill(list, source, cx, |l| end < l.len())?;
            let is_forced = list
                .joint(end)
                .is_some_and(|joint| joint.cost.forced != BreakTo::None);
            end < list.len() && !is_forced && !is_too_long(list, from, end, longest)
        } {
            end += 1;
        }
        Ok(end)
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

    fn add(&mut self, at: usize, step: Step, list: &List<BlockItem>, parts: &dyn Parts) {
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
        self.nodes.push(node);
        let new = self.nodes.len() - 1;
        let mut key = self.key(new, list, parts);
        key.done = step.last;
        if step.unsure {
            // The part is laid out again from its beginning.
            key.waits = true;
            key.joint = from.joint;
        }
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
    fn steps(
        &mut self,
        at: usize,
        ahead: Ahead,
        list: &List<BlockItem>,
        parts: &dyn Parts,
        inserts: &Inserts,
    ) -> Vec<Step> {
        let node = self.nodes[at];
        let from = node.joint;
        let [normal, last] = self.both(node.place, parts);
        let mut open = Open::new(list, inserts, &node);
        open.width = self.width;
        if is_end(list, from) {
            // Only footnotes are left.
            self.look();
            open.end_at(from, last, Follows::Nothing);
            open.end_at(from, normal, Follows::Notes);
            return open.steps;
        }
        let longest = normal.len.max(self.room(last));
        let is_too_much = self.too_much == Some(from);
        for to in from + 1..=list.len() {
            self.look();
            if is_end(list, to) {
                if !is_too_much {
                    open.end_at(to, last, Follows::Nothing);
                }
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
        // alike and no footnote changes the room in them. In front of a last part of
        // another width, the lines after a break are not yet known.
        let next = parts.after(node.place, section(), BreakTo::None);
        if node.inserts.0 >= list.cited(ahead.notes)
            && !ahead.is_last_near
            && width(parts, next) == self.width
            && all_alike(parts, next)
        {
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
        // Those that wait make no work.
        let open = self.open.iter().take_while(|(key, _)| !key.waits);
        let depths = open.map(|(_, &at)| self.nodes[at].depth);
        let (count, least) = depths.fold((0, u32::MAX), |(n, least), d| (n + 1, least.min(d)));
        count > STATES || count > 0 && least > WINDOW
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
                last: node.step.last && self.refused != Some(from.place.page),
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

/// Whether the content after a joint is another one after a break there
fn is_to_remake(list: &List<BlockItem>, joint: usize) -> bool {
    list.joint(joint).is_some_and(|joint| joint.cost.remake)
}

fn is_end(list: &List<BlockItem>, joint: usize) -> bool {
    list.is_closed() && joint == list.len()
}

/// The width of the part at a place, unless it is the last one
fn width(parts: &dyn Parts, place: Place) -> Mpt {
    parts.part(place, section(), false).width
}

/// The widths of a region body with one column
const fn measure(width: Mpt) -> Measure {
    Measure {
        column: width,
        span: width,
    }
}

/// The height of the lowest part from a place on. Rows of cells need places for breaks
/// that are close enough for it, wherever they come to stand.
fn lowest(parts: &dyn Parts, mut place: Place) -> Mpt {
    /// More different pages are not looked at.
    const MOST: usize = 64;
    let mut lowest = Mpt::MAX;
    let mut seen = Vec::new();
    while seen.len() < MOST && !seen.contains(&(parts.class(place.page), place.column)) {
        seen.push((parts.class(place.page), place.column));
        for last in [false, true] {
            lowest = lowest.min(parts.part(place, section(), last).len);
        }
        place = parts.after(place, section(), BreakTo::None);
    }
    lowest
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
    let boxes = (start.after + list.inner(a, b)).min;
    // Floats do not go up again.
    if end.cost.floats > 0 && boxes + end.cost.floats > longest {
        return true;
    }
    boxes > longest && list.extent(a, b).min > longest + end.repeated[0].min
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
    /// The width for which the boxes are made; 0 if that is the one of the part
    width: Mpt,
    /// Whether table headers and footers are repeated in this part
    repeat: bool,
    /// For each footnote from the first unfinished one on: the height of the
    /// footnotes up to its end, and the greatest height up to there
    wholes: Vec<(Mpt, Mpt)>,
    steps: Vec<Step>,
}

/// What follows a state
#[derive(Clone, Copy)]
struct Ahead {
    /// The joint up to which footnotes matter: about two parts ahead
    notes: usize,
    /// Whether the part after the next break can be the last one and have a width of its
    /// own
    is_last_near: bool,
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

impl<'a> Open<'a> {
    fn new(list: &'a List<BlockItem>, inserts: &'a Inserts, node: &'a Node) -> Self {
        Self {
            list,
            inserts,
            node,
            width: 0,
            repeat: true,
            wholes: Vec::new(),
            steps: Vec::new(),
        }
    }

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
        let unsure = last && to > from && self.width != 0 && self.width != part.width;
        if unsure {
            // Whether they fit is tried out later.
            body += self.list.least_growth(from, to, part.width - self.width);
        }
        if body.min > part.len && !first {
            return;
        }
        let mut cost = Cost::default();
        let mut few = false;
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
                few = joint.cost.lines;
                cost.lines = u32::from(few);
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
                few,
                to: to_place,
                last,
                unsure,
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
