//! Lines of a paragraph

use super::support::Rng;
use crate::flow::element::{BreakCost, BreakTo, Elastic, Item, Joint, LineHyphen, List, Tally};
use crate::flow::inline::breaker::{break_lines, LineCost, Widths};
use crate::flow::Mpt;
use fop_core::style::KeepStrength;

const SPACE: Elastic = Elastic {
    min: 2_000,
    opt: 3_000,
    max: 4_500,
};

/// Words with a joint in front of each of them
fn text(words: &[Mpt], joint: impl Fn(usize) -> Joint) -> List<()> {
    let mut list = List::new();
    for (n, &len) in words.iter().enumerate() {
        let item = Item {
            len: Elastic::rigid(len),
            notes: 0..0,
            floats: 0..0,
            payload: (),
        };
        list.push(joint(n), item);
    }
    list.close(Joint::default());
    list
}

fn spaces(_: usize) -> Joint {
    Joint {
        none: SPACE,
        ..Joint::default()
    }
}

const fn all(rest: Mpt) -> Widths<'static> {
    Widths { first: &[], rest }
}

/// Greedy lines would be three words, one word, two words, and the second one
/// has no space that could stretch. Total fit moves a word down.
#[test]
fn loose_lines_are_avoided_ahead() {
    // Three words fill the width of 60 exactly; 20 and 50 do not fit together.
    let list = text(&[18_000, 18_000, 18_000, 20_000, 50_000, 5_000], spaces);
    let broken = break_lines(&list, 0, all(60_000), true, None);
    assert_eq!(broken.ends, [2, 4, 6]);
    // By hand: 21 and 19 are left over for a stretch of 1.5, so the ratios are
    // 14 and 38 / 3. The last line costs 100, and both changes from a normal
    // line to a very loose one and back 10,000.
    let first = (10 + 100 * 14_u64.pow(3)).pow(2);
    let second = (10 * 27 + 100 * 38_u64.pow(3)).pow(2) / 27_u64.pow(2);
    assert_eq!(broken.cost.demerits, first + second + 100 + 2 * 10_000);
}

#[test]
fn spaces_shrink_before_a_word_goes_down() {
    // 3 x 19 + 2 x 3 = 63, at least 61: the line is 61.5 wide.
    let list = text(&[19_000; 6], spaces);
    let broken = break_lines(&list, 0, all(61_500), true, None);
    assert_eq!(broken.ends, [3, 6]);
    // Ragged lines keep their spaces.
    let broken = break_lines(&list, 0, all(61_500), false, None);
    assert_eq!(broken.ends, [2, 4, 6]);
    // 50 millipoints too much cannot be seen, 51 are too much.
    assert_eq!(break_lines(&list, 0, all(62_950), false, None).ends, [3, 6]);
    assert_eq!(
        break_lines(&list, 0, all(62_949), false, None).ends,
        [2, 4, 6]
    );
}

#[test]
fn a_word_wider_than_the_line_sticks_out() {
    let list = text(&[10_000, 90_000, 10_000], spaces);
    let broken = break_lines(&list, 0, all(60_000), true, None);
    assert_eq!(broken.ends, [1, 2, 3]);
    assert_eq!(broken.cost.overflow, 30_000);
}

/// A hyphen takes room only where it is painted.
#[test]
fn a_hyphen_takes_room_at_the_break_only() {
    let hyphen = |n: usize| Joint {
        before: Elastic::rigid(if n == 2 { 4_000 } else { 0 }),
        ..if n == 2 { Joint::default() } else { spaces(n) }
    };
    let words = [20_000, 20_000, 20_000];
    let list = text(&words, hyphen);
    // 20 + 3 + 20 = 43, with the hyphen 47
    assert_eq!(break_lines(&list, 0, all(47_000), false, None).ends, [2, 3]);
    assert_eq!(break_lines(&list, 0, all(46_000), false, None).ends, [1, 3]);
}

#[test]
fn forced_breaks_end_lines() {
    let forced = |n: usize| {
        let mut joint = spaces(n);
        if n == 2 || n == 3 {
            joint.cost.forced = BreakTo::Column;
        }
        joint
    };
    let list = text(&[10_000; 5], forced);
    let broken = break_lines(&list, 0, all(100_000), true, None);
    assert_eq!(broken.ends, [2, 3, 5]);
    assert_eq!(broken.cost.demerits, 300);
}

/// `keep-together.within-line` is stronger than the look of a line, also if the
/// line before the kept words is nearly empty.
#[test]
fn a_kept_group_goes_to_the_next_line() {
    let kept = |n: usize| {
        let mut joint = spaces(n);
        if n >= 2 {
            joint.cost.column = Tally::of(KeepStrength::Integer(1));
        }
        joint
    };
    // The first word is less than half of the line; 2 to 4 fill the next one.
    let list = text(&[10_000, 18_000, 18_000, 18_000], kept);
    let broken = break_lines(&list, 0, all(60_000), true, None);
    assert_eq!(broken.ends, [1, 4]);
    assert!(broken.cost.keeps.is_free());
}

/// With a negative `letter-spacing` or indent a longer line can be shorter. The
/// lines still hold every word, whatever the lengths are.
#[test]
fn no_word_is_lost_with_negative_spaces() {
    let mut rng = Rng(5);
    for n in 0..5_000 {
        let count = 1 + rng.below(20) as usize;
        let mut list = List::new();
        for _ in 0..count {
            let mut len = || {
                let opt = 1_000 * rng.below(60) as Mpt - 30_000;
                Elastic {
                    min: opt - 500 * rng.below(3) as Mpt,
                    opt,
                    max: opt + 500 * rng.below(3) as Mpt,
                }
            };
            let mut joint = Joint {
                none: len(),
                before: len(),
                after: len(),
                ..Joint::default()
            };
            joint.cost.emergency = rng.one_in(3);
            if rng.one_in(15) {
                joint.cost.forced = BreakTo::Column;
            }
            let item = Item {
                len: Elastic::rigid(1_000 * rng.below(40) as Mpt),
                notes: 0..0,
                floats: 0..0,
                payload: (),
            };
            list.push(joint, item);
        }
        list.close(Joint::default());
        let broken = break_lines(
            &list,
            0,
            all(1_000 * rng.below(80) as Mpt),
            rng.one_in(2),
            None,
        );
        assert_eq!(broken.ends.last(), Some(&count), "list {n}");
        assert!(broken.ends.is_sorted_by(|a, b| a < b), "list {n}");
    }
}

/// `text-indent`, and going on at another width after a page break
#[test]
fn lines_have_different_widths() {
    let list = text(&[20_000; 9], spaces);
    let widths = Widths {
        first: &[45_000, 25_000],
        rest: 70_000,
    };
    assert_eq!(break_lines(&list, 0, widths, true, None).ends, [2, 3, 6, 9]);
    assert_eq!(
        break_lines(&list, 3, all(45_000), true, None).ends,
        [5, 7, 9]
    );
    assert!(break_lines(&list, 9, all(45_000), true, None)
        .ends
        .is_empty());
}

/// What the lines up to `n` cost, computed apart from the breaker
struct Exhaustive<'a> {
    list: &'a List<()>,
    widths: Widths<'a>,
    justify: bool,
    ladder: Option<u32>,
}

impl Exhaustive<'_> {
    fn line(&self, a: usize, b: usize, line: usize) -> Option<(LineCost, i32)> {
        let width = self
            .widths
            .first
            .get(line)
            .copied()
            .unwrap_or(self.widths.rest);
        let end = b == self.list.len();
        let joint = self.list.joint(b).expect("test: joint");
        let forced = end || joint.cost.forced != BreakTo::None;
        let len = self.list.extent(a, b);
        let min = if self.justify { len.min } else { len.opt };
        let mut cost = LineCost::default();
        if !forced {
            cost.emergency = u32::from(joint.cost.emergency);
            cost.keeps = joint.cost.column;
        }
        if min > width + 50 {
            cost.overflow = min - width;
            return (b == a + 1).then_some((cost, 0));
        }
        let (over, stretch) = (
            (len.opt - width) as f64,
            if self.justify {
                (len.max - len.opt) as f64
            } else {
                width as f64 / 6.0
            },
        );
        let ratio = if over > 0.0 && len.opt > min {
            -(over / (len.opt - min) as f64).min(1.0)
        } else if over >= 0.0 || forced {
            0.0
        } else {
            -over / stretch.max(width as f64 / 200.0)
        };
        let bad = (100.0 * (ratio * ratio * ratio).abs()).min(1e6) + 10.0;
        cost.demerits = (bad * bad) as u64;
        let class = i32::from(ratio >= -0.5) + i32::from(ratio > 0.5) + i32::from(ratio > 1.0);
        Some((cost, class))
    }

    /// `row` is the number of lines with a hyphen before `a`.
    fn best(&self, a: usize, class: i32, line: usize, row: u32) -> LineCost {
        if a == self.list.len() {
            return LineCost::default();
        }
        let mut best: Option<LineCost> = None;
        for b in a + 1..=self.list.len() {
            if let Some((cost, next)) = self.line(a, b, line) {
                let hyphen = |at: usize| match self.list.joint(at) {
                    Some(joint) if at < self.list.len() && joint.cost.forced == BreakTo::None => {
                        joint.cost.hyphen
                    }
                    _ => LineHyphen::None,
                };
                let row = if hyphen(b) == LineHyphen::None {
                    0
                } else {
                    row + 1
                };
                let mut sum = cost + self.best(b, next, line + 1, row);
                sum.ladder += u32::from(self.ladder.is_some_and(|limit| row > limit));
                if hyphen(b) == LineHyphen::Costly {
                    let follows = row > 1 && hyphen(a) == LineHyphen::Costly;
                    sum.demerits += if follows { 12_500 } else { 2_500 };
                }
                sum.demerits += if (next - class).abs() > 1 { 10_000 } else { 0 };
                best = Some(best.map_or(sum, |best| best.min(sum)));
            }
            let joint = self.list.joint(b).expect("test: joint");
            if joint.cost.forced != BreakTo::None {
                break;
            }
        }
        best.expect("test: every line takes a box")
    }
}

fn words(rng: &mut Rng, count: usize, hard: bool) -> List<()> {
    let lens: Vec<_> = (0..count)
        .map(|_| 5_000 + rng.below(30_000) as Mpt)
        .collect();
    let joints: Vec<_> = (0..count)
        .map(|n| {
            let mut joint = spaces(n);
            if hard {
                joint.cost = BreakCost {
                    emergency: rng.one_in(6),
                    column: Tally::of(match rng.below(8) {
                        0 => KeepStrength::Always,
                        1 | 2 => KeepStrength::Integer(1),
                        _ => KeepStrength::Auto,
                    }),
                    forced: if rng.one_in(20) {
                        BreakTo::Column
                    } else {
                        BreakTo::None
                    },
                    ..BreakCost::default()
                };
            }
            joint
        })
        .collect();
    text(&lens, |n| joints[n])
}

#[test]
fn no_constraint_is_broken_needlessly() {
    let mut rng = Rng(17);
    for justify in [false, true] {
        let mut costlier = 0;
        for n in 0..3_000 {
            let list = words(&mut rng, 11, true);
            let first = [30_000 + rng.below(30_000) as Mpt];
            let widths = Widths {
                first: if rng.one_in(3) { &first } else { &[] },
                rest: 60_000,
            };
            let broken = break_lines(&list, 0, widths, justify, None);
            let oracle = Exhaustive {
                list: &list,
                widths,
                justify,
                ladder: None,
            };
            let best = oracle.best(0, 1, 0, 0);
            let hard = |cost: LineCost| LineCost {
                demerits: 0,
                ..cost
            };
            assert_eq!(hard(broken.cost), hard(best), "list {n}: {:?}", broken.ends);
            assert!(broken.cost >= best, "the oracle missed something");
            costlier += u32::from(broken.cost > best);
        }
        // Lines that are less than half full are a last resort.
        assert!(costlier < 3_000 / 5, "{costlier} paragraphs cost more");
    }
}

/// Every set of lines is compared: the limit for hyphens in a row holds where it can, and the
/// lines are the best ones.
#[test]
fn hyphens_and_their_limit() {
    let mut rng = Rng(29);
    let (mut better, mut beyond) = (0, 0);
    for n in 0..4_000 {
        let mut list = words(&mut rng, 11, false);
        for at in 1..list.len() {
            let is_inside = rng.one_in(2);
            if let Some(joint) = list.joint_mut(at).filter(|_| is_inside) {
                joint.cost.hyphen = LineHyphen::Costly;
                joint.before = Elastic::rigid(3_000);
            }
        }
        let widths = all(60_000);
        let justify = rng.one_in(2);
        let ladder = [None, Some(1), Some(2)][rng.below(3) as usize];
        let broken = break_lines(&list, 0, widths, justify, ladder);
        let oracle = |ladder| Exhaustive {
            list: &list,
            widths,
            justify,
            ladder,
        };
        let best = oracle(ladder).best(0, 1, 0, 0);
        assert_eq!(
            broken.cost.ladder, best.ladder,
            "list {n}: {:?}",
            broken.ends
        );
        assert_eq!(broken.cost.overflow, best.overflow, "list {n}");
        assert!(broken.cost >= best, "the oracle missed something");
        better += u32::from(broken.cost > best);
        beyond += u32::from(best.ladder > 0);
    }
    // Lines that are less than half full are a last resort.
    assert!(better < 4_000 / 10, "{better} paragraphs cost more");
    assert!(beyond > 20, "{beyond} paragraphs beyond the limit");
}

fn looks(count: usize, width: Mpt) -> u64 {
    let list = words(&mut Rng(8), count, false);
    let broken = break_lines(&list, 0, all(width), true, None);
    assert_eq!(broken.ends.last(), Some(&count));
    broken.looks
}

/// The work grows with the number of words, not faster.
#[test]
fn breaking_takes_linear_work() {
    for width in [450_000, 2_000_000] {
        let (one, four) = (looks(4_000, width), looks(16_000, width));
        assert!(
            four < 5 * one,
            "{one} looks, {four} for four times the words"
        );
    }
}

/// About 700 words fit in a line. If every break stayed open, each word would be
/// looked at from most of those before it in the line, and in several classes.
#[test]
fn wide_lines_have_few_open_breaks() {
    let looks = looks(8_000, 15_000_000);
    assert!(looks < 8_000 * 500, "{looks} looks");
}
