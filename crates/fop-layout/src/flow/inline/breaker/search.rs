//! The search for the lines of one paragraph
//!
//! In a word that is longer than its line nearly every joint is open for a whole line, so
//! what does not depend on both ends of a line is found out once. Three things keep the work
//! for each joint small, and none of them changes the result:
//!
//! - Joints that cost the same and at which lines end later and later form a run. Within a
//!   run, the lines from an open joint are of no use until they are half full, and none has
//!   to be looked at before that.
//! - The last joint that is not too far moves on with the start of the line.
//! - A line that costs so much more than another one that ends at the same joint that it
//!   cannot be of use any more is dropped at once, unless breaks are so close that some of
//!   them count as one.

use super::{Broken, LineCost, Spaces, Widths, TOLERANCE};
use crate::flow::element::{BreakCost, BreakTo, Elastic, LineHyphen, List, Payload};
use crate::flow::Mpt;
use fop_types::NumberMap;
use std::cmp::Ordering;

/// The demerits for neighbours whose spaces differ by more than one class
const UNEVEN: u64 = 10_000;

/// The demerits for a hyphen that nobody has asked for: those of the penalty 50, as in TeX
const HYPHEN: u64 = 2_500;

/// Those for two such lines in a row, also as in TeX
const TWO_HYPHENS: u64 = 10_000;

/// If more lines than this have a width of their own, such as beside a high float, short ones
/// among them are considered only where others are, too. Else every joint could begin any of
/// them, and each of these states would be looked at.
const FREE_LINES: usize = 64;

/// How many classes of lines there are
const CLASSES: usize = 4;

/// A line that ends at a joint, as far as the lines before it matter for the result
#[derive(Clone, Copy, Debug)]
struct Node {
    joint: usize,
    previous: usize,
}

/// Which lines that are less than half full may begin at a joint
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ShortLines {
    /// All of them
    All,
    /// Those that cost less than this, apart from demerits. This is the cost of
    /// the best line, which is the one to the given joint.
    Cheaper(LineCost, usize),
}

/// A [`Node`] that can still lead on, with what the search needs to know of it at
/// every joint
#[derive(Clone, Copy, Debug)]
struct Open {
    /// The number of the node
    at: usize,
    joint: usize,
    /// The number of the line that begins there, but no more than there are
    /// special widths
    line: usize,
    /// The class of the line that ends there: 0 is tight, 3 very loose.
    fitness: usize,
    /// The hyphen at the end of that line
    hyphen: LineHyphen,
    /// How many lines in a row end with a hyphen there, but no more than are allowed. 0 if
    /// there is no limit
    ladder: u32,
    cost: LineCost,
    /// Where its line would have begun without a break
    origin: Elastic,
    /// The width of its line
    width: Mpt,
    /// The lines from here that are considered although they are short
    short: ShortLines,
}

/// The best line of a class that ends at a joint, wherever it begins
#[derive(Clone, Copy, Debug)]
struct Offer {
    fitness: usize,
    line: usize,
    ladder: u32,
    cost: LineCost,
    previous: usize,
}

/// What a line that ends at a joint costs and how long it is, wherever it begins. All
/// lengths are what they can become in this paragraph.
#[derive(Clone, Copy, Debug)]
struct Stop {
    /// Where the box in front of the joint ends if there are no breaks. The distance to
    /// the [`origin`](List::origin) of another joint is the length of a line without the
    /// break at its end.
    reach: Elastic,
    /// The same with the break
    end: Elastic,
    /// The first and the last joint of its run
    run: [usize; 2],
    /// The next joint at which a line must end; the joint itself if it is one
    forced: usize,
    hyphen: LineHyphen,
}

impl Stop {
    /// Whether a line must end there
    fn is_forced(&self) -> bool {
        // A forced joint is alone in its run.
        self.forced == self.run[0]
    }
}

/// The search for the lines of one paragraph
pub(super) struct Search<'a, P> {
    list: &'a List<P>,
    widths: Widths<'a>,
    spaces: Spaces,
    from: usize,
    /// How many lines in a row may end with a hyphen
    ladder: Option<u32>,
    /// For the joints after `from`
    stops: Vec<Stop>,
    /// Whether no line gets shorter by another box
    is_rising: bool,
    /// Whether every line begins later than those from the joints before
    is_ordered: bool,
    /// Whether, besides, no two of them are so close that they could count as one
    is_sparse: bool,
    /// Where the last search for a joint that is too far has ended
    over: usize,
    looks: u64,
}

impl<'a, P: Payload> Search<'a, P> {
    pub fn new(
        list: &'a List<P>,
        from: usize,
        widths: Widths<'a>,
        spaces: Spaces,
        ladder: Option<u32>,
    ) -> Self {
        let mut search = Self {
            list,
            widths,
            spaces,
            from,
            ladder,
            stops: Vec::with_capacity(list.len().saturating_sub(from)),
            is_rising: true,
            is_ordered: true,
            is_sparse: true,
            over: 0,
            looks: 0,
        };
        search.find_stops();
        search
    }

    fn find_stops(&mut self) {
        let (from, end) = (self.from, self.list.len());
        if from >= end {
            return;
        }
        let begin = self.list.joint(from).map_or(Elastic::ZERO, |j| j.after);
        let begin = self.list.origin(from) + begin;
        let mut start = self.list.origin(from).opt;
        let widest = self.widths.first.iter().copied().max();
        let near = widest.map_or(self.widths.rest, |w| w.max(self.widths.rest)) / 256;
        for joint in from + 1..=end {
            let found = self.list.joint(joint);
            let reach = begin + self.list.inner(from, joint);
            let before = found.map_or(Elastic::ZERO, |j| j.before);
            let is_forced = joint == end || found.is_some_and(|j| j.cost.forced != BreakTo::None);
            let mut stop = Stop {
                reach: self.limited(reach),
                end: self.limited(reach + before),
                run: [joint; 2],
                forced: if is_forced { joint } else { end },
                hyphen: self.hyphen(joint),
            };
            if let Some(last) = self.stops.last() {
                self.is_rising &= stop.reach.min >= last.reach.min;
                let is_alike = !is_forced
                    && !last.is_forced()
                    && stop.end.min >= last.end.min
                    && stop.end.opt >= last.end.opt
                    && self.has_equal_rank(joint - 1, joint);
                if is_alike {
                    stop.run[0] = last.run[0];
                }
            }
            if joint < end {
                let origin = self.list.origin(joint).opt;
                self.is_ordered &= origin >= start;
                self.is_sparse &= origin - start >= near.max(0);
                start = origin;
            }
            self.stops.push(stop);
        }
        let (mut last, mut forced) = (end, end);
        for (joint, stop) in (from + 1..end + 1).zip(&mut self.stops).rev() {
            forced = forced.min(stop.forced);
            stop.forced = forced;
            stop.run[1] = last;
            if stop.run[0] == joint {
                last = joint - 1;
            }
        }
    }

    /// The hyphen of a line that ends at a joint
    fn hyphen(&self, joint: usize) -> LineHyphen {
        let joint = self.list.joint(joint);
        let joint = joint.filter(|joint| joint.cost.forced == BreakTo::None);
        joint.map_or(LineHyphen::None, |joint| joint.cost.hyphen)
    }

    /// The number of lines in a row with a hyphen, if one with this hyphen follows on `before`
    /// of them, and whether that is one too many
    fn climb(&self, before: u32, hyphen: LineHyphen) -> (u32, u32) {
        match self.ladder {
            Some(limit) if hyphen != LineHyphen::None && before >= limit => (limit, 1),
            Some(_) if hyphen != LineHyphen::None => (before + 1, 0),
            _ => (0, 0),
        }
    }

    /// What a break at a joint after `from` has to do with the lines before it
    fn stop(&self, joint: usize) -> &Stop {
        &self.stops[joint - self.from - 1]
    }

    /// Whether breaks at two joints that are not forced cost the same
    fn has_equal_rank(&self, a: usize, b: usize) -> bool {
        match (self.list.joint(a), self.list.joint(b)) {
            (Some(a), Some(b)) => {
                let has_hyphen = |cost: &BreakCost| cost.hyphen != LineHyphen::None;
                a.cost.emergency == b.cost.emergency
                    && a.cost.column == b.cost.column
                    && (self.ladder.is_none() || has_hyphen(&a.cost) == has_hyphen(&b.cost))
            }
            _ => false,
        }
    }

    /// What a break costs at most, without the demerits of the line before it
    fn rank(&self, joint: usize) -> LineCost {
        if self.stop(joint).is_forced() {
            return LineCost::default();
        }
        self.list
            .joint(joint)
            .map_or_else(LineCost::default, |joint| LineCost {
                emergency: u32::from(joint.cost.emergency),
                // It depends on the lines before whether it is one too many.
                ladder: u32::from(self.ladder.is_some() && joint.cost.hyphen != LineHyphen::None),
                keeps: joint.cost.column,
                ..LineCost::default()
            })
    }

    /// What a length in a line can become
    fn limited(&self, len: Elastic) -> Elastic {
        match self.spaces {
            Spaces::Elastic => len,
            Spaces::Rigid => Elastic::rigid(len.opt),
            Spaces::Shrinking => Elastic {
                max: len.opt,
                ..len
            },
        }
    }

    /// Where a line that begins at a joint would have begun without a break
    fn origin(&self, joint: usize) -> Elastic {
        if joint == self.list.len() {
            Elastic::ZERO
        } else {
            self.limited(self.list.origin(joint))
        }
    }

    /// The demerits of a line of this length and its class, and how much too long it is.
    /// A line takes one box, whether it fits or not.
    fn demerits(&self, len: Elastic, forced: bool, width: Mpt) -> (Mpt, u64, usize) {
        if len.min > width + TOLERANCE {
            return (len.min - width, 0, 0);
        }
        let slack = (width - len.opt) as f64;
        let give = (len.opt - len.min) as f64;
        let room = if self.spaces == Spaces::Elastic {
            (len.max - len.opt) as f64
        } else {
            width as f64 / 6.0
        };
        let ratio = if slack < 0.0 && self.spaces == Spaces::Shrinking {
            0.0
        } else if slack < 0.0 && give > 0.0 {
            (slack / give).max(-1.0)
        } else if slack <= 0.0 || forced {
            0.0
        } else {
            slack / room.max(width as f64 / 200.0)
        };
        let size = ratio.abs();
        let badness = 10.0 + (100.0 * size * size * size).min(1_000_000.0);
        let fitness = match ratio {
            r if r < -0.5 => 0,
            r if r <= 0.5 => 1,
            r if r <= 1.0 => 2,
            _ => 3,
        };
        (0, (badness * badness) as u64, fitness)
    }

    /// The last joint that is not too far from the start of a line, or the one after it
    fn farthest(&mut self, a: usize, origin: Elastic, width: Mpt) -> usize {
        let is_usual = width == self.widths.rest;
        let width = width + TOLERANCE;
        let is_too_long = |search: &mut Self, b: usize| {
            search.looks += 1;
            (search.stop(b).reach - origin).min > width
        };
        let end = self.stop(a + 1).forced + 1;
        if self.is_rising && is_usual {
            // There is one place from which on lines are too long, close to that of the line
            // before.
            let mut over = self.over.max(a + 2).min(end);
            while over < end && !is_too_long(self, over) {
                over += 1;
            }
            while over > a + 2 && is_too_long(self, over - 1) {
                over -= 1;
            }
            self.over = over;
            return over - 1;
        }
        // In growing steps beyond it, so that the length of the paragraph does not matter,
        // and then between the last two
        let mut fits = a + 1;
        let mut step = 1;
        let mut over = loop {
            let next = fits + step;
            if next >= end {
                break end;
            }
            if is_too_long(self, next) {
                break next;
            }
            fits = next;
            step *= 2;
        };
        while over - fits > 1 {
            let middle = fits + (over - fits) / 2;
            if is_too_long(self, middle) {
                over = middle;
            } else {
                fits = middle;
            }
        }
        fits
    }

    /// Whether not all short lines may be one with this number
    fn is_limited(&self, line: usize) -> bool {
        let special = self.widths.first.len();
        line >= special || special > FREE_LINES
    }

    /// Finds out which short lines may begin at a joint. Lines that are less
    /// than half full are of use only if a longer one costs more; so few lines
    /// are open, however wide they are.
    fn short_lines(&mut self, a: usize, line: usize) -> ShortLines {
        if !self.is_limited(line) || a == self.list.len() {
            return ShortLines::All;
        }
        let (width, origin) = (self.widths.get(line), self.origin(a));
        let is_short = |stop: &Stop| 2 * (stop.end - origin).opt < width;
        let mut b = self.farthest(a, origin, width);
        // From there back to one that costs nothing
        let mut least: Option<(LineCost, usize)> = None;
        while b > a {
            self.looks += 1;
            let stop = *self.stop(b);
            let over = (stop.end - origin).min - width;
            if over <= TOLERANCE || b == a + 1 {
                let mut cost = self.rank(b);
                if over > TOLERANCE {
                    cost.overflow = over;
                }
                if least.is_none_or(|(l, _)| cost < l) {
                    least = Some((cost, b));
                }
                if cost == LineCost::default() || is_short(&stop) {
                    break;
                }
                // The other lines of the run cost the same. The first one is the shortest.
                let first = stop.run[0].max(a + 1);
                if first < b {
                    if is_short(self.stop(first)) {
                        break;
                    }
                    b = first;
                }
            }
            b -= 1;
        }
        least.map_or(ShortLines::All, |(cost, at)| ShortLines::Cheaper(cost, at))
    }

    pub fn run(mut self) -> Broken {
        let end = self.list.len();
        if self.stops.is_empty() {
            return Broken {
                ends: Vec::new(),
                cost: LineCost::default(),
                looks: 0,
            };
        }
        let mut nodes = vec![Node {
            joint: self.from,
            previous: 0,
        }];
        let first = Offer {
            fitness: 1,
            line: 0,
            ladder: self.climb(0, self.hyphen(self.from)).0,
            cost: LineCost::default(),
            previous: 0,
        };
        let short = self.short_lines(self.from, 0);
        // The open joints in their order. They are small, since they are moved often.
        let mut active = Active::default();
        active.add(self.open(0, self.from, first, short));
        // For each class there is one break, or few if first lines are different.
        let mut best = Best::new(self.widths.first.len(), self.is_sparse);
        for b in self.from + 1..=end {
            self.end_lines(b, &mut active, &mut best);
            // The width of the last line that begins here, and which short ones may do so
            let mut last: Option<(usize, Mpt, ShortLines)> = None;
            for offer in best.lines.drain(..) {
                if self.crowded(&mut active, b, &offer) {
                    continue;
                }
                let width = self.widths.get(offer.line);
                let short = match last {
                    Some((line, w, short))
                        if line == offer.line
                            || w == width
                                && self.is_limited(line) == self.is_limited(offer.line) =>
                    {
                        short
                    }
                    _ => self.short_lines(b, offer.line),
                };
                last = Some((offer.line, width, short));
                nodes.push(Node {
                    joint: b,
                    previous: offer.previous,
                });
                active.add(self.open(nodes.len() - 1, b, offer, short));
            }
        }
        let last = active.iter().min_by_key(|open| open.cost);
        let (mut at, cost) = last.map_or_else(Default::default, |open| (open.at, open.cost));
        let mut ends = Vec::new();
        while at != 0 {
            ends.push(nodes[at].joint);
            at = nodes[at].previous;
        }
        ends.reverse();
        Broken {
            ends,
            cost,
            looks: self.looks,
        }
    }

    /// Finds the best lines that end at a joint, and closes the open joints from which the
    /// next ones are too long.
    fn end_lines(&mut self, b: usize, active: &mut Active, best: &mut Best) {
        let special = self.widths.first.len();
        let (stop, rank) = (*self.stop(b), self.rank(b));
        let (is_forced, is_free) = (stop.is_forced(), rank.keeps.is_free());
        let mut looks = 0;
        let search = &*self;
        let slots = &active.slots;
        // With negative spaces a line can be too long at first and fit later. Every open
        // joint has to lead on.
        let is_over = |open: &Open| (stop.reach - open.origin).min > open.width + TOLERANCE;
        let is_done = |awake: &mut Awake| {
            if awake.from > b {
                return false;
            }
            looks += 1;
            let open = &slots[awake.slot as usize];
            let waits = matches!(open.short, ShortLines::Cheaper(_, last) if b < last);
            let len = stop.end - open.origin;
            // Most lines are less than half full and of no use.
            let useful = match open.short {
                ShortLines::All => true,
                ShortLines::Cheaper(least, _) => {
                    !waits || is_forced || 2 * len.opt >= open.width || rank < least
                }
            };
            if useful {
                let is_done = || is_forced || (!waits && is_over(open));
                let number = (open.line + 1).min(special);
                let (ladder, beyond) = search.climb(open.ladder, stop.hyphen);
                let sums = Sums {
                    overflow: open.cost.overflow,
                    emergency: open.cost.emergency + rank.emergency,
                    ladder: open.cost.ladder + beyond,
                };
                // Most lines cost far more than the best one. That is found out before
                // anything else is.
                let is_free = is_free && open.cost.keeps.is_free();
                if best.excludes(number, sums, open.cost.demerits, is_free) {
                    return is_done();
                }
                let (over, demerits, fitness) = search.demerits(len, is_forced, open.width);
                if over == 0 || b == open.joint + 1 {
                    let uneven = u64::from(fitness.abs_diff(open.fitness) > 1) * UNEVEN;
                    let hyphens = match (open.hyphen, stop.hyphen) {
                        (LineHyphen::Costly, LineHyphen::Costly) => HYPHEN + TWO_HYPHENS,
                        (_, LineHyphen::Costly) => HYPHEN,
                        _ => 0,
                    };
                    let demerits = demerits + hyphens + uneven;
                    let demerits = open.cost.demerits.saturating_add(demerits);
                    let sums = Sums {
                        overflow: sums.overflow.saturating_add(over),
                        ..sums
                    };
                    if best.excludes(number, sums, demerits, is_free) {
                        return is_done();
                    }
                    let line = Offer {
                        fitness,
                        line: number,
                        ladder,
                        cost: LineCost {
                            overflow: sums.overflow,
                            emergency: sums.emergency,
                            ladder: sums.ladder,
                            keeps: if rank.keeps.is_free() {
                                open.cost.keeps
                            } else {
                                open.cost.keeps + rank.keeps
                            },
                            demerits,
                        },
                        previous: open.at,
                    };
                    best.offer(line);
                }
            } else {
                awake.from = search.half_full(b, open);
                return false;
            }
            is_forced || (!waits && is_over(open))
        };
        let done = active.awake.extract_if(.., is_done);
        active.free.extend(done.map(|awake| awake.slot));
        self.looks += looks;
        best.finish();
    }

    /// The next joint at which a line can be of use that is of none at joint `b`, because it
    /// is less than half full. It is looked at again at the end of the run at the latest.
    fn half_full(&self, b: usize, open: &Open) -> usize {
        let last = match open.short {
            ShortLines::All => return b + 1,
            ShortLines::Cheaper(_, last) => last,
        };
        let is_short = |at: usize| 2 * (self.stop(at).end - open.origin).opt < open.width;
        let (mut short, mut end) = (b, last.min(self.stop(b).run[1] + 1));
        while end - short > 1 {
            let middle = short + (end - short) / 2;
            if is_short(middle) {
                short = middle;
            } else {
                end = middle;
            }
        }
        end
    }

    /// An open joint after a line. `at` is the number of its node.
    fn open(&self, at: usize, joint: usize, line: Offer, short: ShortLines) -> Open {
        Open {
            at,
            joint,
            line: line.line,
            fitness: line.fitness,
            hyphen: self.hyphen(joint),
            ladder: line.ladder,
            cost: line.cost,
            origin: self.origin(joint),
            width: self.widths.get(line.line),
            short,
        }
    }

    /// Breaks closer than 1/256 of the line count as one, so that a very wide
    /// line does not keep thousands of them open.
    ///
    /// Returns whether an open break near `joint` is at least as cheap and leads
    /// on beyond it; one that is more expensive is closed.
    fn crowded(&mut self, active: &mut Active, joint: usize, line: &Offer) -> bool {
        if joint == self.list.len() {
            return false;
        }
        let near = self.widths.get(line.line) / 256;
        let origin = self.origin(joint).opt;
        let hyphen = self.hyphen(joint);
        let mut alike = None;
        for (number, awake) in active.awake.iter().enumerate().rev() {
            self.looks += 1;
            let open = &active.slots[awake.slot as usize];
            if origin - open.origin.opt >= near {
                if self.is_ordered {
                    break;
                }
                continue;
            }
            if open.joint > self.from
                && matches!(open.short, ShortLines::Cheaper(_, last) if last > joint)
                && (open.fitness, open.line) == (line.fitness, line.line)
                && (open.hyphen, open.ladder) == (hyphen, line.ladder)
            {
                alike = Some((number, open.cost));
                break;
            }
        }
        let Some((number, cost)) = alike else {
            return false;
        };
        if cost <= line.cost {
            return true;
        }
        active.free.push(active.awake.remove(number).slot);
        false
    }
}

/// The open joints
#[derive(Debug, Default)]
struct Active {
    /// In the order of the joints
    awake: Vec<Awake>,
    slots: Vec<Open>,
    /// The slots that are not used
    free: Vec<u32>,
}

/// An open joint, and the next one that a line from there can be of use to
#[derive(Clone, Copy, Debug)]
struct Awake {
    from: usize,
    slot: u32,
}

impl Active {
    fn add(&mut self, open: Open) {
        let from = open.joint + 1;
        let slot = match self.free.pop() {
            Some(slot) => {
                self.slots[slot as usize] = open;
                slot
            }
            None => {
                self.slots.push(open);
                (self.slots.len() - 1) as u32
            }
        };
        self.awake.push(Awake { from, slot });
    }

    fn iter(&self) -> impl Iterator<Item = &Open> {
        self.awake
            .iter()
            .map(|awake| &self.slots[awake.slot as usize])
    }
}

/// The parts of a cost that are plain sums, so that a difference stays
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Sums {
    overflow: Mpt,
    emergency: u32,
    ladder: u32,
}

impl Sums {
    fn of(cost: &LineCost) -> Self {
        Self {
            overflow: cost.overflow,
            emergency: cost.emergency,
            ladder: cost.ladder,
        }
    }
}

/// What the best line to a joint costs. One that costs so much more that it would have to be
/// an even neighbour of all that follows, and still not make up for it, is of no use.
#[derive(Clone, Copy, Debug)]
struct Bound {
    sums: Sums,
    /// The greatest demerits of use for a line with these sums that violates no keep
    demerits: u64,
}

impl Bound {
    const NONE: Self = Self {
        sums: Sums {
            overflow: Mpt::MAX,
            emergency: u32::MAX,
            ladder: u32::MAX,
        },
        demerits: u64::MAX,
    };

    fn include(&mut self, cost: &LineCost) {
        let sums = Sums::of(cost);
        if sums < self.sums {
            *self = Self { sums, ..Self::NONE };
        }
        if sums == self.sums && cost.demerits < self.demerits && cost.keeps.is_free() {
            let demerits = cost.demerits.saturating_add(UNEVEN);
            self.demerits = self.demerits.min(demerits);
        }
    }

    /// Whether another line is better, whatever follows. `is_free` tells whether this one
    /// violates no keep.
    fn excludes(&self, sums: Sums, demerits: u64, is_free: bool) -> bool {
        match sums.cmp(&self.sums) {
            Ordering::Less => false,
            Ordering::Greater => true,
            Ordering::Equal => demerits > self.demerits && is_free,
        }
    }
}

/// The best lines that end at a joint: the cheapest one of each class and line number, and
/// the first one of several that cost the same
#[derive(Debug)]
struct Best {
    lines: Vec<Offer>,
    /// For each line number and class one more than the index of the line
    places: Vec<[u32; CLASSES]>,
    /// The same for lines that others with a hyphen are before, by [`ladder_key`]. There are
    /// only some if their number is limited.
    ladders: NumberMap<u64, u32>,
    /// For each line number. If breaks are close, all lines are kept, since one that is of
    /// no use can still count for another one near it.
    bounds: Vec<Bound>,
    is_sparse: bool,
}

/// Tells apart the lines of a joint that others with a hyphen are before.
fn ladder_key(line: &Offer) -> u64 {
    // Neither is ever as large as 2^31.
    (line.line as u64) << 33 | u64::from(line.ladder) << 2 | line.fitness as u64
}

impl Best {
    fn new(special: usize, is_sparse: bool) -> Self {
        Self {
            lines: Vec::new(),
            places: vec![[0; CLASSES]; special + 1],
            ladders: NumberMap::default(),
            bounds: vec![Bound::NONE; special + 1],
            is_sparse,
        }
    }

    fn excludes(&self, line: usize, sums: Sums, demerits: u64, is_free: bool) -> bool {
        self.is_sparse && self.bounds[line].excludes(sums, demerits, is_free)
    }

    fn offer(&mut self, line: Offer) {
        // At one joint, none has fewer lines with a hyphen before it than 1, or all have 0.
        // One with more of them says nothing about others, because it can cost more later.
        if line.ladder <= 1 {
            self.bounds[line.line].include(&line.cost);
        }
        let place = if line.ladder == 0 {
            &mut self.places[line.line][line.fitness]
        } else {
            self.ladders.entry(ladder_key(&line)).or_default()
        };
        match place.checked_sub(1) {
            Some(at) => {
                let old = &mut self.lines[at as usize];
                if line.cost < old.cost {
                    *old = line;
                }
            }
            None => {
                self.lines.push(line);
                *place = self.lines.len() as u32;
            }
        }
    }

    /// Drops the lines of no use when all are known.
    fn finish(&mut self) {
        for line in &self.lines {
            self.places[line.line] = [0; CLASSES];
        }
        self.ladders.clear();
        let (bounds, is_sparse) = (&self.bounds, self.is_sparse);
        self.lines.retain(|Offer { line, cost, .. }| {
            let is_free = cost.keeps.is_free();
            !is_sparse || !bounds[*line].excludes(Sums::of(cost), cost.demerits, is_free)
        });
        // Each number has a line that stays.
        for line in &self.lines {
            self.bounds[line.line] = Bound::NONE;
        }
    }
}
