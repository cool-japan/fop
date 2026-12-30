//! Boxes, and the joints before, between and after them
//!
//! | In Knuth and Plass | Here |
//! |---|---|
//! | box | [`Item`] |
//! | glue | [`Joint::none`]: a break has [`Joint::before`] and [`Joint::after`] instead |
//! | penalty with a width | [`Joint::before`], such as a hyphen |
//! | infinite penalty | none: every joint is a legal break, if an expensive one |
//! | forced break | [`BreakCost::forced`] |

use super::Mpt;
use fop_core::style::{Break, KeepStrength};
use std::collections::VecDeque;
use std::ops::{Add, AddAssign, Range, Sub};

/// A length that may shrink to `min` and stretch to `max`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Elastic {
    /// The least length
    pub min: Mpt,
    /// The best length
    pub opt: Mpt,
    /// The greatest length
    pub max: Mpt,
}

impl Elastic {
    /// No length
    pub const ZERO: Self = Self::rigid(0);

    /// A length that does not change
    #[must_use]
    pub const fn rigid(len: Mpt) -> Self {
        Self {
            min: len,
            opt: len,
            max: len,
        }
    }

    /// The length at a ratio: -1 is `min`, 0 is `opt` and 1 is `max`.
    #[must_use]
    pub fn at(self, ratio: f64) -> Mpt {
        let room = if ratio < 0.0 {
            self.opt - self.min
        } else {
            self.max - self.opt
        };
        // The product is as large as the room at most, for ratios of this kind.
        self.opt + (room as f64 * ratio) as Mpt
    }
}

impl Add for Elastic {
    type Output = Self;
    fn add(self, other: Self) -> Self {
        Self {
            min: self.min + other.min,
            opt: self.opt + other.opt,
            max: self.max + other.max,
        }
    }
}

impl AddAssign for Elastic {
    fn add_assign(&mut self, other: Self) {
        *self = *self + other;
    }
}

impl Sub for Elastic {
    type Output = Self;
    fn sub(self, other: Self) -> Self {
        Self {
            min: self.min - other.min,
            opt: self.opt - other.opt,
            max: self.max - other.max,
        }
    }
}

/// Where the content after a break has to begin
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BreakTo {
    /// No break is asked for
    #[default]
    None,
    /// In the next column
    Column,
    /// On the next page
    Page,
    /// On the next page with an even number
    EvenPage,
    /// On the next page with an odd number
    OddPage,
}

impl BreakTo {
    /// The stricter of two breaks at one place; `self` if they ask for pages of
    /// different parity.
    #[must_use]
    pub fn or(self, other: Self) -> Self {
        if self >= Self::EvenPage {
            self
        } else {
            self.max(other)
        }
    }
}

impl From<Break> for BreakTo {
    fn from(value: Break) -> Self {
        match value {
            Break::Auto => Self::None,
            Break::Column => Self::Column,
            Break::Page => Self::Page,
            Break::EvenPage => Self::EvenPage,
            Break::OddPage => Self::OddPage,
        }
    }
}

/// Integer keeps by strength, the strongest first, and how many there are
///
/// Strengths are stored as numbers above zero; `(0, 0)` is an unused entry.
pub type Integers = [(i64, u16); 3];

/// How many keep conditions a break violates, by their strength
///
/// The order is that of 4.8: a condition may be violated only for the sake of
/// stronger ones, however many weaker ones there are. The fourth and weaker
/// integers are not counted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Tally {
    /// Conditions of strength `always`
    pub always: u16,
    /// The three strongest integers
    pub integers: Integers,
}

impl Tally {
    /// Nothing is violated.
    pub const FREE: Self = Self {
        always: 0,
        integers: [(0, 0); 3],
    };

    /// One condition
    #[must_use]
    pub fn of(strength: KeepStrength) -> Self {
        let mut tally = Self::FREE;
        match strength {
            KeepStrength::Auto => {}
            KeepStrength::Integer(n) => {
                tally.integers[0] = (i64::from(n) - i64::from(i32::MIN) + 1, 1);
            }
            KeepStrength::Always => tally.always = 1,
        }
        tally
    }

    /// Whether no condition is violated
    #[must_use]
    pub fn is_free(self) -> bool {
        self == Self::FREE
    }
}

impl Add for Tally {
    type Output = Self;
    fn add(self, other: Self) -> Self {
        Self {
            always: self.always.saturating_add(other.always),
            integers: add_integers(self.integers, other.integers),
        }
    }
}

impl AddAssign for Tally {
    fn add_assign(&mut self, other: Self) {
        *self = *self + other;
    }
}

/// The sum of two counts of integer keeps
#[must_use]
pub fn add_integers(mut a: Integers, b: Integers) -> Integers {
    if b.iter().all(|&(_, count)| count == 0) {
        // Most breaks violate none.
        return a;
    }
    for (strength, count) in b.into_iter().filter(|e| e.1 > 0) {
        if let Some(same) = a.iter_mut().find(|e| e.0 == strength) {
            same.1 = same.1.saturating_add(count);
        } else if let Some(at) = a.iter().position(|e| e.0 < strength) {
            a[at..].rotate_right(1);
            a[at] = (strength, count);
        }
    }
    a
}

/// What a break at a joint costs
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct BreakCost {
    /// The conditions that are violated when the column ends here; in lists of
    /// inline content, when the line ends here
    pub column: Tally,
    /// The conditions that are violated when the page ends here; at least those
    /// of `column`
    pub page: Tally,
    /// Fewer lines than `orphans` or `widows` are on one side.
    pub lines: bool,
    /// The break is inside of a word that is longer than the line.
    pub emergency: bool,
    /// Whether the line that ends here gets a hyphen
    pub hyphen: LineHyphen,
    /// The list has to be broken here.
    pub forced: BreakTo,
    /// The box after the joint has another `span`, so that it is in another reference-area.
    /// The content can go on below, and then this joint costs nothing.
    pub section: bool,
    /// What follows stands beside a float before the joint, so that it is laid out again
    /// after a break here, although the next part is as wide.
    pub remake: bool,
    /// How far floats before the joint reach down below the box before it
    pub floats: Mpt,
}

/// The hyphen at the end of a line that ends inside of a word
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LineHyphen {
    /// There is none.
    #[default]
    None,
    /// It is at a soft hyphen in text without `hyphenate="true"`. The author has asked for
    /// it, so it costs nothing.
    Free,
    /// It is in text with `hyphenate="true"`, where other line ends are better.
    Costly,
}

impl BreakCost {
    /// Adds what the content of a row asks for at the same place. If breaks to pages of
    /// different parity are asked for, that of `self` counts.
    pub fn join(&mut self, other: &Self) {
        self.column += other.column;
        self.page += other.page;
        self.lines |= other.lines;
        self.forced = self.forced.or(other.forced);
        self.section |= other.section;
        self.remake |= other.remake;
        self.floats = self.floats.max(other.floats);
    }
}

/// What is between two boxes, in the three cases there are
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Joint {
    /// The length without a break
    pub none: Elastic,
    /// With a break: the length at the end of the old part
    pub before: Elastic,
    /// With a break: the length at the start of the new part
    pub after: Elastic,
    /// The share of repeated table footers in `before`, and that of repeated
    /// headers in `after`
    ///
    /// They are left out where they leave no room for anything else. Elastic
    /// spaces next to them may vanish as well.
    pub repeated: [Elastic; 2],
    /// What a break costs
    pub cost: BreakCost,
}

impl Joint {
    /// The space that a break drops
    pub fn dropped(&self) -> Mpt {
        (self.none - self.before - self.after).opt.max(0)
    }

    /// Lets another reference-area begin at the joint: nothing meets across it, no line is
    /// torn from another one, and a new column begins in any case.
    pub fn divide(&mut self) {
        self.none = self.before + self.after;
        self.cost.section = true;
        self.cost.lines = false;
        if self.cost.forced == BreakTo::Column {
            self.cost.forced = BreakTo::None;
        }
    }
}

/// A box: content that is never broken
#[derive(Clone, Debug)]
pub struct Item<P> {
    /// Its length
    pub len: Elastic,
    /// The footnotes cited in it, by number
    pub notes: Range<u32>,
    /// The before-floats in it, by number
    pub floats: Range<u32>,
    /// What it is
    pub payload: P,
}

/// What a [`List`] asks its boxes
pub trait Payload {
    /// The length of a part from the box `first` to the box `last`, if it is
    /// not the sum of its boxes and joints
    ///
    /// This is so if the part begins and ends inside of one table row or list
    /// item.
    fn within(first: &Self, last: &Self) -> Option<Elastic> {
        let _ = (first, last);
        None
    }
}

impl Payload for () {}

/// Boxes, and joints before, between and after them
///
/// Joint `i` is in front of box `i`. Numbers stay valid when boxes are dropped
/// at the front.
#[derive(Clone, Debug)]
pub struct List<P> {
    boxes: VecDeque<Item<P>>,
    /// One more than boxes if the list is closed
    joints: VecDeque<Joint>,
    /// Where every box begins if there are no breaks
    starts: VecDeque<Elastic>,
    dropped: usize,
}

impl<P> Default for List<P> {
    fn default() -> Self {
        Self {
            boxes: VecDeque::new(),
            joints: VecDeque::new(),
            starts: VecDeque::new(),
            dropped: 0,
        }
    }
}

impl<P: Payload> List<P> {
    /// An empty list
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The number of boxes, with those that are dropped
    #[must_use]
    pub fn len(&self) -> usize {
        self.dropped + self.boxes.len()
    }

    /// Whether there has never been a box
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Whether the joint after the last box is known, so that no box follows
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.joints.len() > self.boxes.len()
    }

    /// Adds a box and the joint in front of it.
    ///
    /// A closed list is opened again: its last joint gives way to `joint`. A
    /// box that cites nothing may have any empty range of footnotes or floats.
    pub fn push(&mut self, joint: Joint, mut item: Item<P>) {
        self.joints.truncate(self.boxes.len());
        let start = match (self.starts.back(), self.boxes.back()) {
            (Some(&start), Some(last)) => start + last.len + joint.none,
            _ => Elastic::ZERO,
        };
        let last = self.boxes.back();
        let ends = last.map_or([0; 2], |last| [last.notes.end, last.floats.end]);
        for (range, end) in [&mut item.notes, &mut item.floats].into_iter().zip(ends) {
            if range.start == range.end {
                *range = end..end;
            }
        }
        self.starts.push_back(start);
        self.joints.push_back(joint);
        self.boxes.push_back(item);
    }

    /// Ends the list with the joint after its last box.
    pub fn close(&mut self, joint: Joint) {
        self.joints.truncate(self.boxes.len());
        self.joints.push_back(joint);
    }

    /// A box, unless it is dropped or not there yet
    #[must_use]
    pub fn get(&self, index: usize) -> Option<&Item<P>> {
        self.boxes.get(index.checked_sub(self.dropped)?)
    }

    /// The last box, to change what it holds
    pub fn last_payload_mut(&mut self) -> Option<&mut P> {
        self.boxes.back_mut().map(|item| &mut item.payload)
    }

    /// The joint in front of box `index`, or after the last box of a closed list
    #[must_use]
    pub fn joint(&self, index: usize) -> Option<&Joint> {
        self.joints.get(index.checked_sub(self.dropped)?)
    }

    /// A joint, to change what a break at it costs or takes. Its length without a break has
    /// to stay.
    pub fn joint_mut(&mut self, index: usize) -> Option<&mut Joint> {
        self.joints.get_mut(index.checked_sub(self.dropped)?)
    }

    /// Sets the footnotes and before-floats of a box.
    pub fn cite(&mut self, index: usize, notes: Range<u32>, floats: Range<u32>) {
        let index = index.checked_sub(self.dropped);
        if let Some(item) = index.and_then(|index| self.boxes.get_mut(index)) {
            (item.notes, item.floats) = (notes, floats);
        }
    }

    /// The number of the first footnote that is not cited before a joint
    #[must_use]
    pub fn cited(&self, joint: usize) -> u32 {
        joint
            .checked_sub(1)
            .and_then(|last| self.get(last))
            .map_or(0, |item| item.notes.end)
    }

    /// The number of the first before-float that is not before a joint
    #[must_use]
    pub fn floated(&self, joint: usize) -> u32 {
        let last = joint.checked_sub(1);
        let last = last.and_then(|last| self.get(last));
        last.map_or(0, |item| item.floats.end)
    }

    /// The boxes from `a` to `b` with the joints between them. O(1).
    ///
    /// The lengths of the breaks around them are not included.
    ///
    /// # Panics
    ///
    /// If one of the boxes is dropped or not there yet.
    #[must_use]
    pub fn inner(&self, a: usize, b: usize) -> Elastic {
        if a >= b {
            return Elastic::ZERO;
        }
        let (first, last) = (a - self.dropped, b - 1 - self.dropped);
        self.starts[last] - self.starts[first] + self.boxes[last].len
    }

    /// The length of the boxes from `a` to `b` between breaks at these two
    /// joints. O(1).
    ///
    /// # Panics
    ///
    /// If one of the boxes or joints is dropped or not there yet.
    #[must_use]
    pub fn extent(&self, a: usize, b: usize) -> Elastic {
        if a >= b {
            return Elastic::ZERO;
        }
        let (first, end) = (a - self.dropped, b - self.dropped);
        P::within(&self.boxes[first].payload, &self.boxes[end - 1].payload).unwrap_or_else(|| {
            self.joints[first].after + self.inner(a, b) + self.joints[end].before
        })
    }

    /// Where a part that begins at a joint would have begun if there were no
    /// break
    ///
    /// Of two joints the one with the lower value leaves the longer rest,
    /// whatever its end is.
    ///
    /// # Panics
    ///
    /// If the box after the joint is dropped or not there yet.
    #[must_use]
    pub fn origin(&self, joint: usize) -> Elastic {
        let at = joint - self.dropped;
        self.starts[at] - self.joints[at].after
    }

    /// Drops what is not needed any more when everything before a joint is
    /// final.
    ///
    /// The box in front of the joint stays, because the joint depends on the
    /// frames that end there.
    pub fn drop_before(&mut self, joint: usize) {
        let count = joint
            .saturating_sub(self.dropped + 1)
            .min(self.boxes.len().saturating_sub(1));
        self.boxes.drain(..count);
        self.joints.drain(..count);
        self.starts.drain(..count);
        self.dropped += count;
    }

    /// An open list for what comes after a joint, with the same numbers. Of the boxes
    /// before it only the last one is there, as after [`List::drop_before`].
    #[must_use]
    pub fn tail_from(&self, joint: usize) -> Self
    where
        P: Clone,
    {
        let mut rest = Self {
            dropped: joint,
            ..Self::default()
        };
        let last = joint.checked_sub(1);
        if let Some((last, item)) = last.and_then(|last| Some((last, self.get(last)?))) {
            rest.boxes.push_back(item.clone());
            rest.joints.extend(self.joint(last).copied());
            rest.starts.push_back(Elastic::ZERO);
            rest.dropped = last;
        }
        rest
    }

    /// Removes a joint and everything after it, because the content goes on
    /// with another width there.
    pub fn truncate(&mut self, joint: usize) {
        let count = joint.saturating_sub(self.dropped);
        self.boxes.truncate(count);
        self.starts.truncate(count);
        self.joints.truncate(count);
    }
}
