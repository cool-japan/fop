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
//! The search goes from page to page. For a page with several columns, `columns::Search` finds
//! what fits it, and which boxes are in which column is decided when the page is final. If a
//! column ends beside a float, what follows is made again for the next one, and the rest of the
//! page is looked for anew.

mod divide;
mod ends;
mod sheets;

use super::columns::{Found, Known, Room, Start, Trace};
use super::inserts::{InsertAt, InsertKind, InsertRange, Inserts, Series};
use crate::flow::block::{BlockItem, BlockSource, BoxContent, Measure, Progress, Resume};
use crate::flow::build::{height, work};
use crate::flow::element::{add_integers, BreakTo, Elastic, Integers, List};
use crate::flow::frame::too_few_lines;
use crate::flow::hash::NumberMap;
use crate::flow::{loads_all, LayoutContext, Mpt};
use ends::{Follows, Open};
use fop_core::{FopError, Result};
use std::cmp::Ordering;
use std::collections::btree_map::{BTreeMap, Entry};
use std::ops::Range;
use std::rc::Rc;

/// How many parts stay open at most
const WINDOW: u32 = 8;
/// How many states stay open at most
///
/// Footnotes make many of them. In 2,700 pages of random text with footnotes and before-floats,
/// 512 took 1% more pages than 4096 at most, and 256 took 2% more. No more footnotes were late.
const STATES: usize = 512;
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

/// A page with all of its columns
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Sheet {
    /// The number of columns
    pub columns: u16,
    /// The height of the columns, at most [`Part::UNLIMITED`]
    pub len: Mpt,
    /// The widths of a column and of the page
    pub measure: Measure,
}

impl Sheet {
    /// The page as one part
    const fn part(&self) -> Part {
        Part {
            len: self.len,
            width: self.measure.column,
            ends_page: true,
        }
    }

    fn room(&self, is_final: bool) -> Room {
        Room {
            columns: self.columns,
            len: self.len,
            is_final,
        }
    }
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

    /// All columns of the page at a place, for blocks of either `span`. Without a method of its
    /// own, a page has one column.
    fn sheet(&self, at: Place, last: bool) -> Sheet {
        let Part { len, width, .. } = self.part(at, section(), last);
        Sheet {
            columns: 1,
            len,
            measure: Measure {
                column: width,
                span: width,
            },
        }
    }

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
    /// Footnotes that are due in a part and begin after it, counted in each such part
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
    /// The joint at which it ends; equal to `from` if it holds only footnotes and before-floats
    pub to: usize,
    /// Where it is
    pub place: Place,
    /// How many columns there are side by side in its section
    pub columns: u16,
    /// Whether it is the last one of its page. This one has all footnotes and before-floats of
    /// the page.
    pub ends_page: bool,
    /// How high its text is. The list tells this only until what follows a column is made
    /// again, since the floats before a joint do not count for what is after it then.
    pub height: Mpt,
    /// How far spaces are shrunk: 0 not at all, -1 to their minimum
    pub ratio: f32,
    /// Its footnotes
    pub inserts: InsertRange,
    /// Its before-floats
    pub floats: InsertRange,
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
    /// `layout.content-overflow`: a line of a footnote or before-float is higher than the page.
    InsertOverflow(InsertKind, InsertAt, Mpt),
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
    /// `layout.keep-broken`: the same inside of a footnote or before-float.
    InsertKeepBroken(InsertKind, InsertAt),
    /// `layout.too-few-lines`: the same inside of a footnote or before-float.
    InsertTooFewLines(InsertKind, InsertAt),
    /// `layout.late-footnote`: a footnote begins after the page of its citation.
    LateNote(u32),
    /// `layout.header-not-repeated`: table headers and footers would leave no
    /// room for the box after a joint.
    HeaderNotRepeated(usize),
    /// `layout.many-columns`: the text from a joint on could be divided among columns in too
    /// many ways to try them all.
    ManyColumns(usize),
}

/// One way to end a part
#[derive(Clone, Debug)]
struct Step {
    joint: usize,
    inserts: InsertAt,
    floats: InsertAt,
    cost: Cost,
    ratio: f64,
    repeat: bool,
    /// Whether a keep of strength `always` is violated at the joint, and at those in a
    /// footnote and in a before-float
    broken: bool,
    broken_away: [bool; 2],
    /// Whether too few lines are on one side of the joint, and of those
    few: bool,
    few_away: [bool; 2],
    /// The footnotes cited in the part that begin after it
    late: Range<u32>,
    to: BreakTo,
    /// Whether nothing follows
    last: bool,
    /// Whether the part has another width than the boxes, so that its content is only
    /// known when it is laid out again
    unsure: bool,
    /// The height that its text can have
    room: Mpt,
    /// `None` for a page with one column, as nearly all of them are. There are many steps, so
    /// they should be small.
    text: Option<Rc<Text>>,
}

/// The text of a page with several columns, before it is divided among the columns
#[derive(Debug)]
struct Text {
    /// What the ends of the columns cost, but for the last one
    cost: Cost,
    height: Elastic,
    /// Where the way to divide it was found
    trace: Rc<Trace>,
}

/// The page that the root is in the middle of
#[derive(Clone, Copy, Debug)]
struct Begun {
    start: Start,
    /// The first footnote that is not cited before the page
    cited: u32,
}

/// A page that is final, before its text is divided among the columns
#[derive(Clone, Debug)]
struct Passed {
    from: Node,
    step: Step,
    begun: Option<Begun>,
}

/// A state of the search with the way that leads to it
#[derive(Clone, Debug)]
struct Node {
    joint: usize,
    place: Place,
    inserts: InsertAt,
    floats: InsertAt,
    /// From the root on
    cost: Cost,
    /// The number of parts before it
    depth: u32,
    /// An index below its own; the root refers to itself.
    previous: usize,
    /// The first state after the root on the way to it. A way that takes a float as high as
    /// hundreds of pages has hundreds of states.
    first: usize,
    /// The part that ends here
    step: Step,
}

/// What is to come: the joint after which the text goes on, and where the footnotes and the
/// before-floats do
type Begins = (usize, [InsertAt; 2]);

impl Node {
    fn begins(&self) -> (Place, Begins) {
        (self.place, (self.joint, [self.inserts, self.floats]))
    }
}

/// What two states must share so that their futures are equal
///
/// The order of the fields is that in which the states are looked at. Every part goes on in the
/// text, or in the footnotes or before-floats if it has only these, so that no way comes to a
/// state after it has been looked at. If the class were before them, the pages that are all the
/// same would be gone through to the end of the flow for each state on a page before them.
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
    inserts: InsertAt,
    floats: InsertAt,
    /// `None` if all parts from there on are the same. The numbers of the pages
    /// make no difference then.
    class: Option<u32>,
    column: u16,
    used: Mpt,
    notes: Mpt,
}

/// Breaks the flow of one page sequence.
#[derive(Debug)]
pub struct PageBreaker {
    nodes: Vec<Node>,
    /// No state has more parts before it.
    deepest: u32,
    open: BTreeMap<Key, usize>,
    faults: Vec<Fault>,
    start: Place,
    begun: bool,
    /// The widths for which the boxes are made
    measure: Measure,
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
    /// A state after which the content does not fit the master for the last page, so that
    /// another page has to come first
    too_much: Option<Begins>,
    /// Whether the text from the root on is to be laid out for the last part
    unsure: bool,
    /// The first page from which on all parts are known to be the same
    alike: Option<u32>,
    /// The classes of the columns before it that have been asked for
    classes: NumberMap<(u32, u16), u32>,
    /// If the root is not at the start of a page, what is before it there
    inside: Option<Begun>,
    /// The pages that are returned next
    passed: Vec<Passed>,
    /// What is known of pages with several columns
    known: Known,
    looks: u64,
}

impl PageBreaker {
    /// Begins at a place.
    #[must_use]
    pub fn new(start: Place) -> Self {
        Self {
            nodes: Vec::new(),
            deepest: 0,
            open: BTreeMap::new(),
            faults: Vec::new(),
            start,
            begun: false,
            measure: Measure::default(),
            lowest: 0,
            limit: Mpt::MAX,
            turned: None,
            is_cut_off: false,
            refused: None,
            too_much: None,
            unsure: false,
            alike: None,
            classes: NumberMap::default(),
            inside: None,
            passed: Vec::new(),
            known: Known::default(),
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
        let parts = &sheets::Sheets::new(parts);
        let pages = self.choose(list, source, parts, cx)?;
        if let Some(first) = pages.first().filter(|_| self.known.end_page()) {
            self.faults.push(Fault::ManyColumns(first.from));
        }
        let mut chosen = self.divide(pages, list, parts, cx.services.ctx)?;
        for part in &mut chosen {
            part.height = height(list, part);
        }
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
            self.measure = measure(parts, self.start);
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
                self.turn(measure(parts, self.nodes[0].place), list, source, parts, cx)?;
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
            if let Some(best) = self.best_of_many(list, parts, &cx.inserts.notes) {
                self.narrow(best);
                continue;
            }
            if let Some(best) = self.decide(list, source, parts, cx)? {
                return Ok(self.commit_to(best));
            }
            let Some((key, at)) = self.open.pop_first() else {
                return Ok(Vec::new());
            };
            if self.is_useless(key, at, list, cx.inserts) {
                continue;
            }
            let ahead = self.load(at, list, source, parts, cx)?;
            if self.is_cut_off {
                // It is enough to begin at the root, since everything before it is final.
                let joint = self.nodes[0].joint;
                if self.turned.as_ref().is_some_and(|at| at.joint == joint) {
                    self.limit = self.limit.saturating_mul(2);
                }
                self.make_again(self.measure, list, source, parts, cx)?;
                continue;
            }
            for step in self.steps(at, &ahead, list, parts, cx.inserts) {
                self.add(at, step, list, parts);
            }
            if self.open.is_empty() {
                // The rest would be lost without a word.
                let message = "no page can take what is left of the flow";
                return Err(FopError::Layout(message.into()));
            }
        }
    }

    fn begin(&mut self, list: &List<BlockItem>, parts: &dyn Parts) {
        self.begun = true;
        let forced = list.joint(0).map_or(BreakTo::None, |j| j.cost.forced);
        let mut place = self.start;
        if !list.is_empty() && forced >= BreakTo::EvenPage {
            // Pages of a sequence are numbered one by one. If the second page
            // is right, the first one is not, and stays blank.
            let next = after(parts, place, forced);
            if next.page == place.page + 1 {
                place = next;
            }
        }
        let first = list.get(0);
        let inserts = (first.map_or(0, |item| item.notes.start), 0);
        let floats = (first.map_or(0, |item| item.floats.start), 0);
        let step = Step {
            joint: 0,
            inserts,
            floats,
            cost: Cost::default(),
            ratio: 0.0,
            repeat: true,
            broken: false,
            broken_away: [false; 2],
            few: false,
            few_away: [false; 2],
            late: 0..0,
            to: BreakTo::None,
            last: false,
            unsure: false,
            room: 0,
            text: None,
        };
        self.nodes.push(Node {
            joint: 0,
            place,
            inserts,
            floats,
            cost: Cost::default(),
            depth: 0,
            previous: 0,
            first: 0,
            step,
        });
        let key = Key {
            done: list.is_empty(),
            ..self.key(self.nodes[0].begins(), list, parts)
        };
        self.open.insert(key, 0);
    }

    /// The key of a state at which something follows
    fn key(
        &mut self,
        (place, (joint, [inserts, floats])): (Place, Begins),
        list: &List<BlockItem>,
        parts: &dyn Parts,
    ) -> Key {
        Key {
            // What is left of the footnotes and floats at the end is made again as well.
            waits: measure(parts, place) != self.measure
                || is_to_remake(list, joint) && !is_end(list, joint),
            joint,
            done: false,
            class: self.class(place, parts),
            column: place.column,
            used: place.used,
            notes: place.notes,
            inserts,
            floats,
        }
    }

    /// Lets the content from the root on be made again if it has another width.
    fn turn(
        &mut self,
        measure: Measure,
        list: &mut List<BlockItem>,
        source: &mut dyn BlockSource,
        parts: &dyn Parts,
        cx: &mut LayoutContext<'_>,
    ) -> Result<()> {
        if measure != self.measure {
            let place = self.nodes[0].place;
            let next = after(parts, place, BreakTo::None);
            self.limit = if self::measure(parts, next) == measure {
                Mpt::MAX
            } else {
                // What is behind the next break is made again. Another part of it is
                // needed to choose this break.
                let lens = [false, true].map(|last| {
                    let sheet = parts.sheet(place, last);
                    sheet.len.saturating_mul(sheet.columns.into())
                });
                lens[0].max(lens[1]).max(LOWEST_LIMIT).saturating_mul(3)
            };
        }
        self.make_again(measure, list, source, parts, cx)
    }

    /// Goes on with the root as the only state, and with content of this width.
    fn make_again(
        &mut self,
        measure: Measure,
        list: &mut List<BlockItem>,
        source: &mut dyn BlockSource,
        parts: &dyn Parts,
        cx: &mut LayoutContext<'_>,
    ) -> Result<()> {
        let is_missing = std::mem::take(&mut self.is_cut_off);
        let joint = self.nodes[0].joint;
        let place = list.resume(joint).or_else(|| {
            // No box has been made since, perhaps because of the limit.
            self.turned.clone().filter(|at| at.joint == joint)
        });
        let is_other = is_missing || measure != self.measure || is_to_remake(list, joint);
        if let Some(at) = place.filter(|_| is_other) {
            list.truncate(at.joint);
            self.known.clear();
            // The content that is made again cites them again.
            cx.inserts.notes.truncate(list.cited(at.joint));
            cx.inserts.floats.truncate(list.floated(at.joint));
            source.limit(self.limit);
            source.resume(&at, measure)?;
            self.turned = Some(at);
        }
        if measure != self.measure {
            let root = &self.nodes[0];
            let from = [root.inserts, root.floats];
            source.fit_inserts(from, measure.span, [self.lowest, self.limit], cx)?;
        }
        self.measure = measure;
        self.open.clear();
        let key = self.key(self.nodes[0].begins(), list, parts);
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
        let node = &self.nodes[best];
        if !node.step.last {
            return Ok(self.commit_to(best));
        }
        if !node.step.unsure {
            self.open.clear();
            return Ok(self.path(best));
        }
        self.unsure = true;
        let before = node.previous;
        let key = self.key(self.nodes[before].begins(), list, parts);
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
            if key.done || node.step.unsure || measure(parts, node.place) != self.measure {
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
            let at = self.up_to(at, depth);
            best = match best {
                Some(best) if best == at || !is_better(&self.nodes, at, best) => Some(best),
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
            let (joint, measure) = if key.done {
                if node.previous == 0 {
                    // The break before it is final.
                    continue;
                }
                let place = self.nodes[node.previous].place;
                (key.joint, parts.sheet(place, true).measure)
            } else {
                (node.joint, measure(parts, node.place))
            };
            let content = list.get(joint).map(|item| &item.payload.content);
            if let Some(BoxContent::Cut { .. }) = content {
                rows.push((measure, joint, at));
            }
            let Some(BoxContent::Line { paragraph, line }) = content else {
                continue;
            };
            if paragraph.lines_before + line > 0 {
                let widths = [measure.column, measure.span];
                let group = (widths, paragraph.frame.id);
                groups.entry(group).or_default().push((joint, at));
            }
        }
        for (measure, joint, at) in rows {
            let Some(resume) = list.resume(joint) else {
                continue;
            };
            self.look();
            let few = source.has_few_lines(&resume, measure, cx)?;
            self.set_few(at, few);
        }
        for (([column, span], _), mut ways) in groups {
            let measure = Measure { column, span };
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
                Ok(source.lines_after(&resume, measure, widows, cx)? >= widows)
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
        let root = self.nodes[0].clone();
        let sheet = parts.sheet(root.place, true);
        let part = sheet.part();
        let has_text = !is_end(list, root.joint);
        let is_single = if has_text {
            is_end(list, root.joint + 1)
        } else {
            boxes_left(cx.inserts, &root) == 1
        };
        self.turn(sheet.measure, list, source, parts, cx)?;
        let mut ways = None;
        let end = if has_text && sheet.columns > 1 {
            let start = Start::page(root.joint);
            let found = self.ways(start, sheet.room(true), list, source, cx)?;
            let end = found.end;
            ways = Some(found);
            end
        } else if has_text {
            self.load_part(root.joint, part.len, list, source, cx)?
        } else {
            root.joint
        };
        if is_end(list, end) {
            let mut open = Open::new(list, cx.inserts, &root);
            if let Some(found) = &ways {
                open.trace = Some(Rc::clone(&found.trace));
                for way in found.ways.iter().filter(|way| is_end(list, way.to)) {
                    open.end_way(way, part, Follows::Nothing);
                }
            } else {
                if end > root.joint + 1 {
                    // This tells whether table headers are repeated.
                    open.end_at(root.joint + 1, part, Follows::Text);
                    open.steps.clear();
                }
                open.end_at(end, part, Follows::Nothing);
            }
            let step = open.steps.into_iter().min_by_key(|step| step.cost);
            if let Some(step) = step.filter(|step| step.cost.overflow == 0) {
                self.nodes.push(Node {
                    joint: end,
                    inserts: step.inserts,
                    floats: step.floats,
                    step,
                    previous: 0,
                    first: self.nodes.len(),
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
            self.too_much = Some((root.joint, [root.inserts, root.floats]));
        }
        self.turn(measure(parts, root.place), list, source, parts, cx)?;
        Ok(Vec::new())
    }

    /// The part at a place, and that for the end of the text
    fn both(&self, place: Place, parts: &dyn Parts) -> [Sheet; 2] {
        let normal = parts.sheet(place, false);
        if self.refused == Some(place.page) {
            [normal; 2]
        } else {
            [normal, parts.sheet(place, true)]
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
        let node = self.nodes[at].clone();
        let sheets = self.both(node.place, parts);
        let normal = sheets[0].part();
        let longest = normal.len.max(self.room(sheets[1]));
        let mut ways = None;
        let is_page = sheets.iter().any(|sheet| sheet.columns > 1);
        let end = if is_page && !is_end(list, node.joint) {
            let start = self.start_of(at);
            let found = self.load_page(start, sheets, list, source, cx)?;
            let end = found[0].end.max(found[1].end);
            ways = Some(found);
            end
        } else {
            self.load_part(node.joint, longest, list, source, cx)?
        };
        let next = after(parts, node.place, BreakTo::None);
        if self.is_cut_off || measure(parts, next) != self.measure {
            // What is behind the next break is made again.
            return Ok(Ahead {
                notes: end,
                is_last_near: false,
                ways,
            });
        }
        let last = parts.sheet(next, true);
        if is_page {
            let ahead = end + (end - node.joint);
            self.fill(list, source, cx, |l| ahead < l.len())?;
            return Ok(Ahead {
                notes: ahead.min(list.len()),
                is_last_near: last.measure != self.measure && list.is_closed(),
                ways,
            });
        }
        let is_last_near = last.measure != self.measure && {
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
            ways: None,
        })
    }

    /// How high the boxes can be, at the width that they have now, that fit a part of
    /// another width. This is about right for full lines.
    fn room(&self, sheet: Sheet) -> Mpt {
        let (from, to) = (self.measure, sheet.measure);
        let scale = |from: Mpt, to: Mpt| to as f64 / from.max(1) as f64;
        // Blocks over all columns can become lower although the columns are as wide as before.
        let scale = scale(from.column, to.column).max(scale(from.span, to.span));
        if scale <= 1.0 {
            return sheet.len;
        }
        ((sheet.len as f64 * scale) as Mpt).clamp(sheet.len, Part::UNLIMITED)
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
            let at = (place.page, place.column);
            if let Some(&class) = self.classes.get(&at) {
                return Some(class);
            }
            if !all_alike(parts, place) {
                let class = parts.class(place.page);
                self.classes.insert(at, class);
                return Some(class);
            }
            self.alike = Some(place.page);
        }
        None
    }

    fn add(&mut self, at: usize, step: Step, list: &List<BlockItem>, parts: &dyn Parts) {
        let from = &self.nodes[at];
        let (joint, depth, first) = (from.joint, from.depth, from.first);
        let cost = from.cost + step.cost;
        let place = after(parts, from.place, step.to);
        let to = (step.joint, [step.inserts, step.floats]);
        let mut key = self.key((place, to), list, parts);
        key.done = step.last;
        key.waits &= !step.last;
        if step.unsure {
            // The part is laid out again from its beginning.
            key.waits = true;
            key.joint = joint;
        }
        let new = self.nodes.len();
        self.deepest = self.deepest.max(depth + 1);
        let node = Node {
            joint: step.joint,
            place,
            inserts: step.inserts,
            floats: step.floats,
            cost,
            depth: depth + 1,
            previous: at,
            first: if at == 0 { new } else { first },
            step,
        };
        match self.open.entry(key) {
            Entry::Vacant(open) => {
                self.nodes.push(node);
                open.insert(new);
            }
            Entry::Occupied(mut open) => {
                let old = *open.get();
                // Most ways cost more than the one that is known.
                if cost > self.nodes[old].cost {
                    return;
                }
                self.nodes.push(node);
                if is_better(&self.nodes, new, old) {
                    open.insert(new);
                } else {
                    self.nodes.pop();
                }
            }
        }
    }

    /// The ways to end the part that begins at a state.
    fn steps(
        &mut self,
        at: usize,
        ahead: &Ahead,
        list: &List<BlockItem>,
        parts: &dyn Parts,
        inserts: &Inserts,
    ) -> Vec<Step> {
        let node = self.nodes[at].clone();
        let from = node.joint;
        let begins = (from, [node.inserts, node.floats]);
        let sheets = self.both(node.place, parts);
        let [normal, last] = sheets.map(|sheet| sheet.part());
        let mut open = Open::new(list, inserts, &node);
        open.width = self.measure.column;
        open.is_last_other = sheets[1].measure != self.measure;
        let begun = self.inside.filter(|_| at == 0);
        open.begun = begun.map(|begun| begun.cited);
        if is_end(list, from) {
            // Only footnotes and before-floats are left.
            self.look();
            if self.too_much != Some(begins) {
                open.end_at(from, last, Follows::Nothing);
            }
            open.end_at(from, normal, Follows::Notes);
            return open.steps;
        }
        let longest = normal.len.max(self.room(sheets[1]));
        let is_too_much = self.too_much == Some(begins);
        if node.floats.0 < list.floated(from) && begun.is_none() {
            // A float can need a page of its own.
            open.end_at(from, normal, Follows::Text);
        }
        if let Some([ways, last_ways]) = &ahead.ways {
            open.trace = Some(Rc::clone(&last_ways.trace));
            let last_ways = last_ways.ways.iter().filter(|_| !is_too_much);
            for way in last_ways.filter(|way| is_end(list, way.to)) {
                self.look();
                open.end_way(way, last, Follows::Nothing);
            }
            open.trace = Some(Rc::clone(&ways.trace));
            let farthest = ways.ways.iter().map(|way| way.to).max().unwrap_or(from);
            // If every line has a keep, each column costs as much as a page, so that pages with
            // one column would be as good as full ones. There is not the time to find out that
            // they are not, so the last column has to be half full, or the page ends at the last
            // joint that no keep is against. Notes and floats take room from every column.
            let is_full_only = ways.trace.is_narrow() && begun.is_none();
            let mut spare = 0;
            if is_full_only {
                let columns = Mpt::from(sheets[0].columns.max(1));
                let due = |to: usize| {
                    waiting(&inserts.notes, node.inserts, list.cited(to), normal.len)
                        + waiting(&inserts.floats, node.floats, list.floated(to), normal.len)
                };
                // As far as the page can reach if its columns were full and nothing were
                // between them and the notes.
                let (mut low, mut high) = (from, farthest);
                while low < high {
                    let middle = high - (high - low) / 2;
                    if list.extent(from, middle).min / columns + due(middle) <= normal.len {
                        low = middle;
                    } else {
                        high = middle - 1;
                    }
                }
                // With the spaces around the notes there is room for less, but not for half, and
                // twice the height of the notes is enough for the spaces, too.
                let text = list.extent(low, farthest).min + list.extent(from, low).min / 2;
                let height = due(farthest).saturating_mul(2 * columns);
                spare = text.min(height) + normal.len / 2;
            }
            let is_far = |to: usize| list.extent(to, farthest).min > spare;
            let is_free = |to: &usize| {
                let joint = list.joint(*to);
                joint.is_none_or(|joint| joint.cost.page.always == 0)
            };
            let free = ways.ways.iter().map(|way| way.to).filter(is_free).max();
            for way in ways.ways.iter() {
                if is_full_only && is_far(way.to) && Some(way.to) != free {
                    continue;
                }
                self.look();
                let follows = if is_end(list, way.to) {
                    Follows::Notes
                } else {
                    Follows::Text
                };
                open.end_way(way, normal, follows);
            }
            open.steps.sort_by_key(|step| step.joint);
        }
        let ends = if ahead.ways.is_some() {
            0..0
        } else {
            from + 1..list.len() + 1
        };
        for to in ends {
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
        let next = after(parts, node.place, BreakTo::None);
        if node.inserts.0 >= list.cited(ahead.notes)
            && node.floats.0 >= list.floated(ahead.notes)
            && !ahead.is_last_near
            && measure(parts, next) == self.measure
            && all_alike(parts, next)
        {
            let next = [false, true].map(|last| parts.sheet(next, last).len);
            let is_divided = ahead.ways.is_some();
            prune(&mut steps, list, next[0].min(next[1]), is_divided);
        }
        steps
    }

    /// The last state that all open ways share
    fn common(&self) -> usize {
        let mut open = self.open.values().copied();
        let mut common = open.next().unwrap_or(0);
        let first = self.nodes[common].first;
        if open.any(|other| self.nodes[other].first != first) {
            return 0;
        }
        for mut other in self.open.values().copied() {
            // A state comes after its ancestors, so the later one of two is
            // never an ancestor of the other.
            while common != other {
                work(1);
                if other > common {
                    other = self.nodes[other].previous;
                } else {
                    common = self.nodes[common].previous;
                }
            }
        }
        common
    }

    /// The best of the open ways
    fn best(&self) -> usize {
        let mut open = self.open.values().copied();
        let first = open.next().unwrap_or(0);
        open.fold(first, |best, other| {
            if is_better(&self.nodes, other, best) {
                other
            } else {
                best
            }
        })
    }

    /// Whether another way to the same joint has placed as many of the footnotes and
    /// before-floats, or more of them, and costs no more
    ///
    /// If a footnote is late, a float that is left over can be of use: a page with only the
    /// float has room for the footnote.
    fn is_useless(&self, key: Key, at: usize, list: &List<BlockItem>, inserts: &Inserts) -> bool {
        let is_late = key.inserts.0 < list.cited(self.nodes[at].joint);
        let last = Key {
            inserts: (u32::MAX, u32::MAX),
            ..key
        };
        let place = |key: &Key| (key.class, key.column, key.used, key.notes);
        let others = self.open.range(key..=last);
        let mut others = others.filter(|(other, _)| place(other) == place(&key));
        others.any(|(other, &at_other)| {
            let has_floats = if is_late {
                other.floats == key.floats
            } else {
                other.floats >= key.floats
            };
            // What is not yet placed fills a later part that has room over.
            let more = placed(&inserts.notes, key.inserts, other.inserts)
                + placed(&inserts.floats, key.floats, other.floats);
            let cost = self.nodes[at_other].cost;
            let cost = Cost {
                demerits: cost.demerits.saturating_add(more),
                ..cost
            };
            has_floats && cost <= self.nodes[at].cost
        })
    }

    /// The best way, or one that begins like it, if none is final for so long that one has to
    /// be chosen.
    ///
    /// The way with the fewest parts counts. Others may have many parts that
    /// are nearly empty, but not more content.
    fn best_of_many(
        &self,
        list: &List<BlockItem>,
        parts: &dyn Parts,
        notes: &Series,
    ) -> Option<usize> {
        // Those that wait make no work.
        let open = self.open.iter().take_while(|(key, _)| !key.waits);
        if self.open.len() <= STATES && self.deepest <= WINDOW && !self.known.is_exhausted() {
            return None;
        }
        let depths = open.map(|(_, &at)| self.nodes[at].depth);
        let (count, least) = depths.fold((0, u32::MAX), |(n, least), d| (n + 1, least.min(d)));
        let is_long = count > 0 && least > WINDOW;
        let is_much = count > 1 && self.known.is_exhausted();
        if !is_long && !is_much && count <= STATES {
            return None;
        }
        let depths = self.open.values().map(|&at| self.nodes[at].depth);
        let most = depths.max().unwrap_or(0);
        if is_long && most - least > WINDOW {
            // One that takes a float as high as hundreds of pages has as many parts, which
            // all cost something. They are compared by those that every way has.
            return self.best_by(|at| {
                let at = self.up_to(at, least);
                (at, self.nodes[at].cost)
            });
        }
        // Some have only one part yet, where the comparison would tell little about what it
        // leads to. All of them are compared, but footnotes that wait and will not fit the
        // next part cost something on every part that a way does not have yet. Otherwise that
        // with the fewest parts would be the best one while hundreds wait.
        let cited = |at: usize| list.cited(self.nodes[at].joint);
        let last = self.open.values().map(|&at| cited(at)).max().unwrap_or(0);
        // The first footnote that does not fit a page any more, by the one that is next and
        // the height of the page. Many ways are at the same one.
        let mut ends: NumberMap<(InsertAt, Mpt), u32> = NumberMap::default();
        self.best_by(|at| {
            let node = &self.nodes[at];
            let len = parts.sheet(node.place, false).len;
            let end = *ends.entry((node.inserts, len)).or_insert_with(|| {
                let (mut waiting, mut start) = (node.inserts.0, node.inserts.1 as usize);
                let mut room = len;
                while waiting < last && room > 0 {
                    work(1);
                    room -= notes.rest(waiting, start);
                    (waiting, start) = (waiting + 1, 0);
                }
                waiting
            });
            let waiting = cited(at).saturating_sub(end.max(node.inserts.0));
            let mut cost = node.cost;
            let later = waiting.saturating_mul(most - node.depth);
            cost.late_notes = cost.late_notes.saturating_add(later);
            (at, cost)
        })
    }

    /// The best of the open ways by what they are to be compared by: a state and its cost
    fn best_by(&self, mut compared: impl FnMut(usize) -> (usize, Cost)) -> Option<usize> {
        let open = self.open.values().map(|&at| compared(at));
        let best = open.reduce(|best, other| {
            let is_better = match other.1.cmp(&best.1) {
                Ordering::Less => true,
                Ordering::Greater => false,
                Ordering::Equal => is_fuller(&self.nodes, other.0, best.0),
            };
            if is_better {
                other
            } else {
                best
            }
        });
        best.map(|(at, _)| at)
    }

    /// Enough looking ahead: keeps only the ways that begin like the best one.
    fn narrow(&mut self, best: usize) {
        let first = self.nodes[best].first;
        let nodes = &self.nodes;
        self.open.retain(|_, at| nodes[*at].first == first);
    }

    /// The state on the way to another one that has so many parts before it, or this one if it
    /// has fewer
    fn up_to(&self, mut at: usize, depth: u32) -> usize {
        while self.nodes[at].depth > depth {
            work(1);
            at = self.nodes[at].previous;
        }
        at
    }

    /// Returns the parts up to a state that all open ways share, and makes it
    /// the root.
    fn commit(&mut self, shared: usize) -> Vec<Chosen> {
        let chosen = self.path(shared);
        self.inside = self.inside.filter(|_| shared == 0);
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
                    first: 0,
                    ..node.clone()
                }
            } else {
                let previous = index[node.previous];
                Node {
                    cost: nodes[previous].cost + node.step.cost,
                    depth: nodes[previous].depth + 1,
                    previous,
                    first: if previous == 0 {
                        nodes.len()
                    } else {
                        nodes[previous].first
                    },
                    ..node.clone()
                }
            });
        }
        for at in self.open.values_mut() {
            *at = index[*at];
        }
        self.deepest = nodes.iter().map(|node| node.depth).max().unwrap_or(0);
        self.nodes = nodes;
        chosen
    }

    /// The parts from the root to a state
    fn path(&mut self, mut at: usize) -> Vec<Chosen> {
        let (mut chosen, mut steps) = (Vec::new(), Vec::new());
        while at != 0 {
            let node = &self.nodes[at];
            let from = &self.nodes[node.previous];
            chosen.push(Chosen {
                from: from.joint,
                to: node.joint,
                place: from.place,
                columns: 1,
                ends_page: true,
                height: 0,
                ratio: node.step.ratio as f32,
                inserts: InsertRange {
                    from: from.inserts,
                    to: node.inserts,
                },
                floats: InsertRange {
                    from: from.floats,
                    to: node.floats,
                },
                repeat: node.step.repeat,
                last: node.step.last && self.refused != Some(from.place.page),
            });
            steps.push(Passed {
                from: from.clone(),
                step: node.step.clone(),
                begun: self.inside.filter(|_| node.previous == 0),
            });
            at = node.previous;
        }
        chosen.reverse();
        steps.reverse();
        self.passed = steps;
        chosen
    }

    /// Notes what is wrong with a page. If it is divided, its columns tell what does not fit them.
    fn note_faults(&mut self, from: &Node, step: &Step, is_divided: bool) {
        if !step.repeat && !is_divided {
            self.faults.push(Fault::HeaderNotRepeated(from.joint));
        }
        let over = step.cost.overflow - step.text.as_ref().map_or(0, |text| text.cost.overflow);
        let (note, float) = (InsertKind::Footnote, InsertKind::BeforeFloat);
        if over > 0 && step.joint == from.joint && !is_divided {
            let (kind, at) = if step.floats == from.floats {
                (note, from.inserts)
            } else {
                (float, from.floats)
            };
            self.faults.push(Fault::InsertOverflow(kind, at, over));
        } else if over > 0 {
            self.faults.push(Fault::Overflow(from.joint, over));
        }
        if step.broken {
            self.faults.push(Fault::KeepBroken(step.joint));
        }
        let places = [(note, step.inserts), (float, step.floats)];
        for (number, (kind, at)) in places.into_iter().enumerate() {
            if step.broken_away[number] {
                self.faults.push(Fault::InsertKeepBroken(kind, at));
            }
            if step.few_away[number] {
                self.faults.push(Fault::InsertTooFewLines(kind, at));
            }
        }
        self.faults.extend(step.late.clone().map(Fault::LateNote));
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

/// How high the footnotes or before-floats between two places are
fn placed(series: &Series, from: InsertAt, to: InsertAt) -> Mpt {
    let height = |number: u32| {
        let start = if number == from.0 { from.1 as usize } else { 0 };
        let end = if number == to.0 {
            to.1 as usize
        } else {
            series.len(number)
        };
        series.extent(number, start, end.max(start))
    };
    (from.0..to.0 + u32::from(to.1 > 0)).map(height).sum()
}

/// How many boxes the footnotes and before-floats have that are left at the end of the text;
/// more than one of them are not counted
fn boxes_left(inserts: &Inserts, node: &Node) -> usize {
    let series = [
        (&inserts.notes, node.inserts),
        (&inserts.floats, node.floats),
    ];
    let left = series.into_iter().flat_map(|(series, from)| {
        (from.0..series.end()).map(move |number| {
            let start = if number == from.0 { from.1 as usize } else { 0 };
            series.len(number).saturating_sub(start)
        })
    });
    left.sum()
}

fn is_end(list: &List<BlockItem>, joint: usize) -> bool {
    list.is_closed() && joint == list.len()
}

/// The height of the footnotes or before-floats that wait from a place on and are due before
/// `due`, or of so many of them that nothing else fits a page of this length
fn waiting(series: &Series, (first, start): InsertAt, due: u32, len: Mpt) -> Mpt {
    let mut height = 0;
    for number in first..due {
        work(1);
        let start = if number == first { start as usize } else { 0 };
        height += series.rest(number, start);
        if height > len {
            break;
        }
    }
    height
}

fn is_section(list: &List<BlockItem>, joint: usize) -> bool {
    list.joint(joint).is_some_and(|joint| joint.cost.section)
}

/// Whether the way to `a` is cheaper than that to `b`, or as cheap and
/// fuller on the first part where the two differ.
fn is_better(nodes: &[Node], a: usize, b: usize) -> bool {
    match nodes[a].cost.cmp(&nodes[b].cost) {
        Ordering::Less => true,
        Ordering::Greater => false,
        Ordering::Equal => is_fuller(nodes, a, b),
    }
}

/// Whether the way to `a` has more than that to `b` on the first part where the two differ
fn is_fuller(nodes: &[Node], mut a: usize, mut b: usize) -> bool {
    let mut fuller = false;
    while a != b {
        let (na, nb) = (&nodes[a], &nodes[b]);
        fuller = (na.joint, na.inserts, na.floats) > (nb.joint, nb.inserts, nb.floats);
        if na.depth >= nb.depth {
            a = na.previous;
        }
        if nb.depth >= na.depth {
            b = nb.previous;
        }
    }
    fuller
}

/// The widths of the page at a place, unless it is the last one
fn measure(parts: &dyn Parts, place: Place) -> Measure {
    parts.sheet(place, false).measure
}

/// The first place on the next page
fn after(parts: &dyn Parts, place: Place, to: BreakTo) -> Place {
    let columns = parts.sheet(place, false).columns;
    let last = Place {
        column: columns.saturating_sub(1),
        ..place
    };
    Place {
        column: 0,
        used: 0,
        notes: 0,
        ..parts.after(last, section(), to)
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
            lowest = lowest.min(parts.sheet(place, last).len);
        }
        place = after(parts, place, BreakTo::None);
    }
    lowest
}

/// Whether all parts from a place on are the same
fn all_alike(parts: &dyn Parts, mut place: Place) -> bool {
    /// More different pages are not looked at.
    const MOST: usize = 8;
    let both = |place| [false, true].map(|last| parts.sheet(place, last));
    let first = both(place);
    let mut seen = Vec::with_capacity(MOST);
    while seen.len() < MOST && both(place) == first {
        seen.push((parts.class(place.page), place.column));
        place = after(parts, place, BreakTo::None);
        // From here on everything is as it was from there.
        if seen.contains(&(parts.class(place.page), place.column)) {
            return true;
        }
    }
    false
}

/// Whether a part from `a` to `b` is too long, and all longer ones are as well,
/// even without repeated headers and footers
pub(super) fn is_too_long(list: &List<BlockItem>, a: usize, b: usize, longest: Mpt) -> bool {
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

/// The least height of a part from `a` to `b`, which are `extent` high, that is not
/// [too long](is_too_long)
pub(super) fn too_long_for(list: &List<BlockItem>, a: usize, b: usize, extent: Mpt) -> Mpt {
    let (Some(start), Some(end)) = (list.joint(a), list.joint(b)) else {
        return Mpt::MIN;
    };
    let boxes = (start.after + list.inner(a, b)).min;
    let mut least = boxes.min(extent - end.repeated[0].min);
    if end.cost.floats > 0 {
        least = least.max(boxes + end.cost.floats);
    }
    least - start.repeated[1].min
}

/// Drops the steps for which another one is at least as good.
///
/// Steps that shrink spaces stay, since they are compared by their demerits. No
/// step is compared across a box that leaves no room for a table header or
/// footer in the `next` part: without them the longer rest can be the lower one.
///
/// On a page that is divided among columns, a space that a break drops counts as room that is
/// left over. A break that drops more is then no better than the ones before it.
fn prune(steps: &mut Vec<Step>, list: &List<BlockItem>, next: Mpt, is_divided: bool) {
    let hard = |step: &Step| Cost {
        demerits: 0,
        ..step.cost
    };
    let mut kept: Vec<(Cost, Elastic, Mpt)> = Vec::new();
    // The least cost of them. Often every step costs less than all later ones.
    let mut least: Option<Cost> = None;
    steps.reverse();
    let has_no_header = |joint: usize| {
        let ends = list.joint(joint).zip(list.joint(joint + 1));
        ends.is_some_and(|(a, b)| a.repeated[1] + b.repeated[0] != Elastic::ZERO)
            && list.extent(joint, joint + 1).min > next
    };
    steps.retain(|step| {
        if has_no_header(step.joint) {
            kept.clear();
            least = None;
        }
        if step.ratio < 0.0 || is_end(list, step.joint) {
            return true;
        }
        let (cost, origin) = (hard(step), list.origin(step.joint));
        let dropped = list.joint(step.joint).filter(|_| is_divided);
        let dropped = dropped.map_or(0, |joint| joint.none.opt);
        let worse = least.is_some_and(|least| least <= cost)
            && kept.iter().any(|(c, o, d)| {
                *c <= cost && o.min >= origin.min && o.opt >= origin.opt && *d <= dropped
            });
        if !worse {
            kept.push((cost, origin, dropped));
            least = Some(least.map_or(cost, |least| least.min(cost)));
        }
        !worse
    });
}

/// What follows a state
struct Ahead {
    /// The joint up to which footnotes matter: about two parts ahead
    notes: usize,
    /// Whether the part after the next break can be the last one and have a width of its
    /// own
    is_last_near: bool,
    /// The ways to end a page with several columns, and those to end it as the last one
    ways: Option<[Found; 2]>,
}
