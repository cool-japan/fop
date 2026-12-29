//! The search for the ends of lines without anything that only makes it faster: it looks at
//! every open joint for every box. The search of the engine has to find the same lines at
//! the same cost.

use super::support::Rng;
use crate::flow::element::{BreakTo, Elastic, Item, Joint, LineHyphen, List, Payload, Tally};
use crate::flow::inline::breaker::{break_lines, LineCost, Spaces, Widths};
use crate::flow::Mpt;
use fop_core::style::KeepStrength;

const TOLERANCE: Mpt = 50;
const UNEVEN: u64 = 10_000;
const HYPHEN: u64 = 2_500;
const TWO_HYPHENS: u64 = 10_000;

/// A state of the search: a joint at which a line may begin
#[derive(Clone, Copy, Debug)]
struct Node {
    joint: usize,
    /// The number of the line that begins there, but no more than there are
    /// special widths
    line: usize,
    /// The class of the line that ends there: 0 is tight, 3 very loose.
    fitness: usize,
    /// Lines in a row with a hyphen up to there, if their number is limited
    ladder: u32,
    cost: LineCost,
    previous: usize,
    /// The lines from here that are considered although they are short
    short: ShortLines,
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
    /// Where its line would have begun without a break
    origin: Elastic,
    /// The width of its line
    width: Mpt,
    short: ShortLines,
}

/// The end of a line, wherever it begins
#[derive(Clone, Copy, Debug)]
struct End {
    /// What the break costs
    rank: LineCost,
    /// Whether a line must end there
    forced: bool,
}

/// The search for the lines of one paragraph
struct Search<'a, P> {
    list: &'a List<P>,
    widths: Widths<'a>,
    spaces: Spaces,
    /// For every joint the next one after it at which a line must end
    forced: Vec<usize>,
    from: usize,
    ladder: Option<u32>,
}

impl<'a, P: Payload> Search<'a, P> {
    fn new(list: &'a List<P>, from: usize, widths: Widths<'a>, spaces: Spaces) -> Self {
        let end = list.len();
        let mut search = Self {
            list,
            widths,
            spaces,
            forced: vec![end; end.saturating_sub(from) + 1],
            from,
            ladder: None,
        };
        let mut next = end;
        for joint in (from..end).rev() {
            search.forced[joint - from] = next;
            if search.is_forced(joint) {
                next = joint;
            }
        }
        search
    }

    fn hyphen(&self, joint: usize) -> LineHyphen {
        let joint = self.list.joint(joint).filter(|_| !self.is_forced(joint));
        joint.map_or(LineHyphen::None, |joint| joint.cost.hyphen)
    }

    fn width(&self, line: usize) -> Mpt {
        let first = self.widths.first.get(line).copied();
        first.unwrap_or(self.widths.rest)
    }

    fn is_forced(&self, joint: usize) -> bool {
        let forced = |cost: BreakTo| cost != BreakTo::None;
        joint == self.list.len()
            || self
                .list
                .joint(joint)
                .is_some_and(|j| forced(j.cost.forced))
    }

    /// What a break costs, without the demerits of the line before it
    fn rank(&self, joint: usize) -> LineCost {
        if self.is_forced(joint) {
            return LineCost::default();
        }
        self.list
            .joint(joint)
            .map_or_else(LineCost::default, |joint| LineCost {
                emergency: u32::from(joint.cost.emergency),
                ladder: u32::from(self.ladder.is_some() && joint.cost.hyphen != LineHyphen::None),
                keeps: joint.cost.column,
                ..LineCost::default()
            })
    }

    /// The length of a line as far as it is elastic
    fn extent(&self, a: usize, b: usize) -> Elastic {
        self.limited(self.list.extent(a, b))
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

    /// Whether a line is too long, and all longer ones are as well
    fn is_too_long(&self, a: usize, b: usize, width: Mpt) -> bool {
        let start = self.list.joint(a).map_or(Elastic::ZERO, |j| j.after);
        let inner = start + self.list.inner(a, b);
        self.limited(inner).min > width + TOLERANCE
    }

    /// The cost of the line from one joint to another and its class, or `None` if it
    /// is too long
    fn line(&self, a: usize, b: usize, width: Mpt) -> Option<(LineCost, usize)> {
        let end = End {
            rank: self.rank(b),
            forced: self.is_forced(b),
        };
        self.cost(self.extent(a, b), end, b == a + 1, width)
    }

    /// The cost of a line of this length and its class, or `None` if it is too long.
    /// `single` tells whether it has only one box.
    fn cost(&self, len: Elastic, end: End, single: bool, width: Mpt) -> Option<(LineCost, usize)> {
        let mut cost = end.rank;
        if len.min > width + TOLERANCE {
            // A line takes one box, whether it fits or not.
            cost.overflow = len.min - width;
            return single.then_some((cost, 0));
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
        } else if slack <= 0.0 || end.forced {
            0.0
        } else {
            slack / room.max(width as f64 / 200.0)
        };
        let size = ratio.abs();
        let badness = 10.0 + (100.0 * size * size * size).min(1_000_000.0);
        cost.demerits = (badness * badness) as u64;
        let fitness = match ratio {
            r if r < -0.5 => 0,
            r if r <= 0.5 => 1,
            r if r <= 1.0 => 2,
            _ => 3,
        };
        Some((cost, fitness))
    }

    /// Finds out which short lines may begin at a joint. Lines that are less
    /// than half full are of use only if a longer one costs more; so few lines
    /// are open, however wide they are.
    fn short_lines(&self, a: usize, line: usize) -> ShortLines {
        if line < self.widths.first.len() || a == self.list.len() {
            return ShortLines::All;
        }
        let width = self.widths.rest;
        // The last joint that is not too far: in growing steps beyond it, so that the
        // length of the paragraph does not matter, and then between the last two
        let (mut fits, end) = (a + 1, self.forced[a - self.from] + 1);
        let mut step = 1;
        let mut over = loop {
            let next = fits + step;
            if next >= end {
                break end;
            }
            if self.is_too_long(a, next, width) {
                break next;
            }
            fits = next;
            step *= 2;
        };
        while over - fits > 1 {
            let middle = fits + (over - fits) / 2;
            if self.is_too_long(a, middle, width) {
                over = middle;
            } else {
                fits = middle;
            }
        }
        // From there back to one that costs nothing
        let mut least: Option<(LineCost, usize)> = None;
        let mut b = fits;
        while b > a {
            if let Some((cost, _)) = self.line(a, b, width) {
                let cost = LineCost {
                    demerits: 0,
                    ..cost
                };
                if least.is_none_or(|(l, _)| cost < l) {
                    least = Some((cost, b));
                }
                if cost == LineCost::default() || self.is_short(a, b, width) {
                    break;
                }
            }
            b -= 1;
        }
        least.map_or(ShortLines::All, |(cost, at)| ShortLines::Cheaper(cost, at))
    }

    fn is_short(&self, a: usize, b: usize, width: Mpt) -> bool {
        2 * self.list.extent(a, b).opt < width
    }

    fn run(self) -> (Vec<usize>, LineCost) {
        let end = self.list.len();
        let special = self.widths.first.len();
        let short = self.short_lines(self.from, 0);
        let mut nodes = vec![Node {
            joint: self.from,
            line: 0,
            fitness: 1,
            ladder: u32::from(self.rank(self.from).ladder > 0),
            cost: LineCost::default(),
            previous: 0,
            short,
        }];
        let mut active = vec![self.open(&nodes, 0)];
        // For each class there is one break, or few if first lines are different.
        let mut best: Vec<Node> = Vec::new();
        for b in self.from + 1..=end {
            let end = End {
                rank: self.rank(b),
                forced: self.is_forced(b),
            };
            // In a text without spaces nearly every joint is open for a whole line, so
            // everything that does not depend on the start of the line is found out once.
            let reach = self.reach(b);
            let break_before = self.list.joint(b).map_or(Elastic::ZERO, |j| j.before);
            active.retain(|open| {
                let inner = reach - open.origin;
                let len = self.limited(inner + break_before);
                let waits = matches!(open.short, ShortLines::Cheaper(_, last) if b < last);
                // Most lines are less than half full and of no use.
                let useful = match open.short {
                    ShortLines::All => true,
                    ShortLines::Cheaper(least, _) => {
                        !waits || end.forced || 2 * len.opt >= open.width || end.rank < least
                    }
                };
                if useful {
                    let single = b == open.joint + 1;
                    if let Some((cost, fitness)) = self.cost(len, end, single, open.width) {
                        let node = &nodes[open.at];
                        let uneven = u64::from(fitness.abs_diff(node.fitness) > 1) * UNEVEN;
                        let mut cost = node.cost + cost;
                        let hyphens = [node.joint, b].map(|at| self.hyphen(at));
                        let (mut ladder, mut beyond) = (0, false);
                        if !end.forced && hyphens[1] != LineHyphen::None {
                            if let Some(limit) = self.ladder {
                                beyond = node.ladder >= limit;
                                ladder = limit.min(node.ladder + 1);
                            }
                            if hyphens[1] == LineHyphen::Costly {
                                let two = hyphens[0] == LineHyphen::Costly;
                                cost.demerits += HYPHEN + u64::from(two) * TWO_HYPHENS;
                            }
                        }
                        cost.ladder = node.cost.ladder + u32::from(beyond);
                        cost.demerits = cost.demerits.saturating_add(uneven);
                        offer(
                            &mut best,
                            Node {
                                joint: b,
                                line: (node.line + 1).min(special),
                                fitness,
                                ladder,
                                cost,
                                previous: open.at,
                                short: ShortLines::All,
                            },
                        );
                    }
                }
                // With negative spaces a line can be too long at first and fit
                // later. Every open joint has to lead on.
                !end.forced && (waits || self.limited(inner).min <= open.width + TOLERANCE)
            });
            for mut node in best.drain(..) {
                if self.crowded(&nodes, &mut active, &node) {
                    continue;
                }
                node.short = self.short_lines(b, node.line);
                nodes.push(node);
                active.push(self.open(&nodes, nodes.len() - 1));
            }
        }
        let last = active.iter().map(|open| open.at);
        let last = last.min_by_key(|&at| nodes[at].cost);
        let mut at = last.unwrap_or(0);
        let cost = nodes[at].cost;
        let mut ends = Vec::new();
        while at != 0 {
            ends.push(nodes[at].joint);
            at = nodes[at].previous;
        }
        ends.reverse();
        (ends, cost)
    }

    fn open(&self, nodes: &[Node], at: usize) -> Open {
        let Node {
            joint, line, short, ..
        } = nodes[at];
        let ends = joint == self.list.len();
        Open {
            at,
            joint,
            origin: if ends {
                Elastic::ZERO
            } else {
                self.list.origin(joint)
            },
            width: self.width(line),
            short,
        }
    }

    /// Where the box in front of a joint ends if there are no breaks. The distance to
    /// the [`origin`](List::origin) of another joint is the length of a line without the
    /// break at its end.
    fn reach(&self, joint: usize) -> Elastic {
        let start = self
            .list
            .joint(self.from)
            .map_or(Elastic::ZERO, |j| j.after);
        self.list.origin(self.from) + start + self.list.inner(self.from, joint)
    }

    /// Breaks closer than 1/256 of the line count as one, so that a very wide
    /// line does not keep thousands of them open.
    ///
    /// Returns whether an open break near `node` is at least as cheap and leads
    /// on beyond it; one that is more expensive is closed.
    fn crowded(&self, nodes: &[Node], active: &mut Vec<Open>, node: &Node) -> bool {
        if node.joint == self.list.len() {
            return false;
        }
        let near = self.width(node.line) / 256;
        let origin = self.list.origin(node.joint).opt;
        let alike = active.iter().rposition(|open| {
            let other = &nodes[open.at];
            origin - open.origin.opt < near
                && open.joint > self.from
                && matches!(open.short, ShortLines::Cheaper(_, last) if last > node.joint)
                && (other.fitness, other.line, other.ladder)
                    == (node.fitness, node.line, node.ladder)
                && self.hyphen(other.joint) == self.hyphen(node.joint)
        });
        let Some(alike) = alike else {
            return false;
        };
        if nodes[active[alike].at].cost <= node.cost {
            return true;
        }
        active.remove(alike);
        false
    }
}

/// Keeps the cheapest state of each class and line number.
fn offer(best: &mut Vec<Node>, node: Node) {
    let same = best
        .iter_mut()
        .find(|n| (n.fitness, n.line, n.ladder) == (node.fitness, node.line, node.ladder));
    match same {
        Some(old) if old.cost <= node.cost => {}
        Some(old) => *old = node,
        None => best.push(node),
    }
}

/// Boxes like letters, words or anything else, with breaks that cost all there is
fn boxes(rng: &mut Rng) -> List<()> {
    let count = 1 + rng.below(120) as usize;
    let (kind, step) = (rng.below(4), 1 + rng.below(9_000) as Mpt);
    let mut list = List::new();
    let mut is_inside = false;
    for _ in 0..count {
        if rng.one_in(9) {
            is_inside = !is_inside;
        }
        let is_letter = kind == 0 || (kind != 3 && is_inside);
        let mut joint = Joint::default();
        let mut len = Elastic::rigid(rng.below(step as u64) as Mpt + 200);
        if is_letter {
            joint.cost.emergency = true;
        } else {
            let space = 1_000 + rng.below(3) as Mpt * 1_500;
            joint.none = Elastic {
                min: space - 700,
                opt: space,
                max: space + 1_600,
            };
            len = Elastic::rigid(len.opt * 4);
        }
        if kind == 2 && rng.one_in(5) {
            joint.before = Elastic::rigid(rng.below(6_000) as Mpt - 1_000);
            joint.after = Elastic::rigid(rng.below(8_000) as Mpt - 4_000);
        }
        if kind == 3 {
            let mut any = || {
                let opt = rng.below(20_000) as Mpt - 9_000;
                Elastic {
                    min: opt - 1_000 * rng.below(2) as Mpt,
                    opt,
                    max: opt + 1_000 * rng.below(2) as Mpt,
                }
            };
            (joint.none, joint.before, joint.after) = (any(), any(), any());
            joint.cost.emergency = rng.one_in(3);
        }
        if rng.one_in(12) {
            let keep = [
                KeepStrength::Always,
                KeepStrength::Integer(rng.below(5) as i32),
            ];
            joint.cost.column = Tally::of(keep[rng.below(2) as usize]);
        }
        if rng.one_in(40) {
            joint.cost.forced = BreakTo::Column;
        }
        let item = Item {
            len,
            notes: 0..0,
            floats: 0..0,
            payload: (),
        };
        list.push(joint, item);
    }
    list.close(Joint::default());
    list
}

#[test]
fn the_lines_are_those_of_the_plain_search() {
    let mut rng = Rng(23);
    let mut lines = 0;
    for n in 0..40_000 {
        let list = boxes(&mut rng);
        let first: Vec<Mpt> = (0..rng.below(4))
            .map(|_| 20_000 + rng.below(60_000) as Mpt)
            .collect();
        let widths = Widths {
            first: if rng.one_in(3) { &first } else { &[] },
            // In some of the wide ones breaks are close enough to count as one.
            rest: [10_000, 60_000, 900_000][rng.below(3) as usize] + rng.below(30_000) as Mpt,
        };
        let from = if rng.one_in(4) {
            rng.below(list.len() as u64) as usize
        } else {
            0
        };
        let spaces = [Spaces::Elastic, Spaces::Rigid, Spaces::Shrinking][rng.below(3) as usize];
        let found = break_lines(&list, from, widths, spaces, None);
        let plain = Search::new(&list, from, widths, spaces).run();
        assert_eq!((found.ends, found.cost), plain, "list {n}");
        lines += plain.0.len();
    }
    assert!(lines > 200_000, "{lines} lines");
}

/// The same with hyphens, and with a limit for the lines in a row that end with one
#[test]
fn lines_with_hyphens_are_those_of_the_plain_search() {
    let mut rng = Rng(41);
    let mut beyond = 0;
    for n in 0..40_000 {
        let mut list = boxes(&mut rng);
        for at in 0..list.len() {
            let hyphen = match rng.below(5) {
                0 => LineHyphen::Free,
                1 | 2 => LineHyphen::Costly,
                _ => LineHyphen::None,
            };
            if let Some(joint) = list.joint_mut(at) {
                joint.cost.hyphen = hyphen;
                if hyphen != LineHyphen::None {
                    joint.before += Elastic::rigid(300);
                    joint.cost.emergency = false;
                }
            }
        }
        let first = [20_000 + rng.below(60_000) as Mpt, 30_000];
        let widths = Widths {
            first: if rng.one_in(3) { &first } else { &[] },
            rest: [10_000, 60_000, 900_000][rng.below(3) as usize] + rng.below(30_000) as Mpt,
        };
        let from = if rng.one_in(4) {
            rng.below(list.len() as u64) as usize
        } else {
            0
        };
        let spaces = [Spaces::Elastic, Spaces::Rigid, Spaces::Shrinking][rng.below(3) as usize];
        let ladder = [None, Some(1), Some(2), Some(5)][rng.below(4) as usize];
        let found = break_lines(&list, from, widths, spaces, ladder);
        let mut plain = Search::new(&list, from, widths, spaces);
        plain.ladder = ladder;
        let plain = plain.run();
        assert_eq!((found.ends, found.cost), plain, "list {n}, {ladder:?}");
        beyond += u32::from(plain.1.ladder > 0);
    }
    assert!(beyond > 1_000, "{beyond} paragraphs beyond the limit");
}

/// Beside a float that is higher than 64 lines, short lines are considered only where they are
/// considered elsewhere, too. In justified words without keeps they are of no use, so that the
/// lines are those of the plain search, which tries all of them.
#[test]
fn many_lines_with_a_width_of_their_own_are_those_of_the_plain_search() {
    let mut rng = Rng(5);
    let mut lines = 0;
    for n in 0..20 {
        let mut list = List::new();
        for _ in 0..200 + rng.below(600) {
            let none = Elastic {
                min: 2_000,
                opt: 2_800,
                max: 4_200,
            };
            let joint = Joint {
                none,
                ..Joint::default()
            };
            list.push(
                joint,
                Item {
                    len: Elastic::rigid(2_000 + rng.below(20_000) as Mpt),
                    notes: 0..0,
                    floats: 0..0,
                    payload: (),
                },
            );
        }
        list.close(Joint::default());
        let first = vec![60_000 + rng.below(40_000) as Mpt; 65 + rng.below(40) as usize];
        let widths = Widths {
            first: &first,
            rest: 140_000,
        };
        let found = break_lines(&list, 0, widths, Spaces::Elastic, None);
        let plain = Search::new(&list, 0, widths, Spaces::Elastic).run();
        assert_eq!((found.ends, found.cost), plain, "list {n}");
        lines += plain.0.len();
    }
    assert!(lines > 1_000, "{lines} lines");
}
