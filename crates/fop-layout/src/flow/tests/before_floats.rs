//! Before-floats on pages, alone and with footnotes

use super::notes::random_list;
use super::oracle::Oracle;
use super::support::{block, notes, paragraph, push, solve_in, Bodies, Rng, Solved};
use crate::flow::element::List;
use crate::flow::page::breaker::Fault;
use crate::flow::page::inserts::{Insert, InsertAt, InsertKind, Inserts};
use crate::flow::Mpt;

/// Before-floats of one block each: how many lines, and their height
fn add_floats(inserts: &mut Inserts, separator: Mpt, floats: &[(u32, Mpt)], few: (u32, u32)) {
    inserts.floats.separator = separator;
    for &(count, height) in floats {
        let list = paragraph(count, height, few);
        let float = Insert::new(InsertKind::BeforeFloat, None, list);
        inserts.floats.push(float);
    }
}

/// Ten lines of 20, some of which have a float in them, on pages of 100. For every page: the
/// line before which it ends, and the first float that is not on it.
fn pages(floats: &[(u32, Mpt)], at: &[usize]) -> (Vec<(usize, InsertAt)>, Solved) {
    let mut list = List::new();
    let frame = block(None, 1, |_| {});
    let mut done = 0;
    for line in 0..10 {
        push(&mut list, &frame, 20, 0, false);
        let count = at.iter().filter(|at| **at == line).count() as u32;
        list.cite(line, 0..0, done..done + count);
        done += count;
    }
    list.finish(Vec::new());
    let mut inserts = Inserts::default();
    add_floats(&mut inserts, 10, floats, (1, 1));
    let solved = solve_in(&list, &mut inserts, &Bodies::of(&[100]), 3);
    let ends = solved.parts.iter().map(|p| (p.to, p.floats.to)).collect();
    (ends, solved)
}

/// 30 and the separator of 10 leave room for three lines.
#[test]
fn a_float_is_above_the_text_that_it_is_in() {
    let (ends, _) = pages(&[(1, 30)], &[1]);
    assert_eq!(ends, [(3, (1, 0)), (8, (1, 0)), (10, (1, 0))]);
}

/// With the float, the page would end after three lines and lose its own line. The next page
/// has room for it.
#[test]
fn a_float_that_does_not_fit_goes_to_the_next_page() {
    let (ends, _) = pages(&[(1, 30)], &[4]);
    assert_eq!(ends, [(5, (0, 0)), (8, (1, 0)), (10, (1, 0))]);
}

/// Two of 45 do not fit a page with their separator: the second one waits, and no later one
/// overtakes it.
#[test]
fn floats_stay_in_order() {
    let (ends, _) = pages(&[(1, 45), (1, 45), (1, 5)], &[0, 0, 0]);
    // 45 + 10 + 2 x 20, 45 + 5 + 10 + 2 x 20
    assert_eq!(ends[..2], [(2, (1, 0)), (4, (3, 0))]);
}

/// 85 and the separator leave no room for a line of 20.
#[test]
fn a_float_as_high_as_a_page_has_one_of_its_own() {
    let (ends, solved) = pages(&[(1, 85)], &[0]);
    let mut with = solved.parts.iter().filter(|p| p.floats.to != p.floats.from);
    let float = with.next().expect("test: a page with the float");
    assert_eq!((float.from, float.to), (float.from, float.from));
    assert!(with.next().is_none());
    assert_eq!(ends.last(), Some(&(10, (1, 0))));
    assert!(solved.faults.is_empty());
}

/// Eight lines of 20: four of them and the separator leave no room for a line of the text, on
/// both of the pages that they need. A line that is too high sticks out.
#[test]
fn a_float_that_is_higher_than_a_page_goes_on() {
    let (_, solved) = pages(&[(8, 20)], &[0]);
    let parts = solved.parts.iter().filter(|p| p.floats.to != p.floats.from);
    let parts: Vec<_> = parts.map(|p| (p.to - p.from, p.floats.to)).collect();
    assert_eq!(parts, [(0, (0, 4)), (0, (1, 0))]);
    let (_, solved) = pages(&[(1, 120)], &[0]);
    let fault = Fault::InsertOverflow(InsertKind::BeforeFloat, (0, 0), 30);
    assert_eq!(solved.faults, [fault]);
}

/// The last line and one of the floats, 20 + 60 + 10, share a page. That leaves less room
/// than five lines on the second page and both floats without any text. The other float gets
/// a page after the end of the text.
#[test]
fn no_float_is_lost_at_the_end() {
    let (ends, _) = pages(&[(1, 60), (1, 60)], &[9, 9]);
    assert_eq!(
        ends,
        [(5, (0, 0)), (9, (0, 0)), (10, (1, 0)), (10, (2, 0)),]
    );
}

/// A list of boxes with footnotes and floats
fn random(
    rng: &mut Rng,
    boxes: usize,
    elastic: bool,
) -> (List<crate::flow::block::BlockItem>, Inserts) {
    let (mut list, all) = random_list(rng, boxes, elastic);
    let mut floats = Vec::new();
    for number in 0..list.len() {
        let from = floats.len() as u32;
        if rng.one_in(5) {
            floats.push((1 + rng.below(3) as u32, 6 + rng.below(14) as Mpt));
            if rng.one_in(20) {
                floats.push((9, 10));
            }
        }
        let notes = list.get(number).map_or(0..0, |item| item.notes.clone());
        list.cite(number, notes, from..floats.len() as u32);
    }
    let mut inserts = notes(3, &all, (2, 2));
    add_floats(&mut inserts, 2, &floats, (2, 2));
    (list, inserts)
}

const LISTS: u32 = 500;

/// How many lists break a constraint without need, and how many only leave more room over
fn compare(seed: u64, elastic: bool, bodies: impl Fn(&mut Rng) -> Bodies) -> [u32; 2] {
    let mut rng = Rng(seed);
    let mut found = [0; 2];
    for number in 0..LISTS {
        let (list, mut inserts) = random(&mut rng, 7, elastic);
        let bodies = bodies(&mut rng);
        let solved = solve_in(&list, &mut inserts, &bodies, 4);
        let last = solved.parts.last().expect("test: a page");
        assert_eq!(
            last.floats.to,
            (list.floated(list.len()), 0),
            "list {number}"
        );
        assert_eq!(
            last.inserts.to,
            (list.cited(list.len()), 0),
            "list {number}"
        );
        let mut oracle = Oracle::new(&list, &inserts, &bodies);
        let (cost, best) = (oracle.of(&solved.parts), oracle.rest(0, [(0, 0); 2], 0));
        assert!(cost >= best, "list {number}: the oracle missed something");
        found[0] += u32::from(cost.0 > best.0);
        found[1] += u32::from(cost.0 == best.0 && cost.1 > best.1);
    }
    found
}

/// The pages cost no more than the best ones of all that are possible.
#[test]
fn no_constraint_is_broken_needlessly_with_floats() {
    for (seed, elastic) in [(31, false), (32, true)] {
        let [worse, looser] = compare(seed, elastic, |_| Bodies::of(&[60]));
        assert_eq!(worse, 0, "seed {seed}");
        assert!(looser < LISTS / 30, "{looser} lists leave more room over");
    }
}

/// On pages of different height, less of a footnote than fits, or a float that is held back, can
/// be of use only to have something for a page that suits nothing else. The breaker does not do
/// this.
#[test]
fn pages_of_different_height_do_not_hold_notes_back() {
    let [worse, looser] = compare(33, true, |rng| {
        Bodies::of(&[0; 14].map(|_: Mpt| 40 + rng.below(50) as Mpt))
    });
    assert!(worse <= LISTS / 100, "{worse} lists");
    assert!(looser < LISTS / 30, "{looser} lists leave more room over");
}

#[test]
fn floats_take_linear_work() {
    let looks = |boxes| {
        let (list, mut inserts) = random(&mut Rng(9), boxes, true);
        solve_in(&list, &mut inserts, &Bodies::of(&[90]), 16).looks
    };
    let (one, four) = (looks(1_000), looks(4_000));
    assert!(
        four < 5 * one,
        "{one} looks, {four} for four times the boxes"
    );
}

/// Only footnotes and floats are left. The first pages have two heights in turn and the others
/// are all the same. The ways over them lead to the same states, and these are looked at once:
/// it takes little more than on pages that are the same from the beginning.
#[test]
fn footnotes_and_floats_at_the_end_are_looked_at_once() {
    let looks = |heights: &[Mpt]| {
        let mut rng = Rng(3);
        let mut list = List::new();
        push(&mut list, &block(None, 1, |_| {}), 20, 25, false);
        list.cite(0, 0..25, 0..25);
        list.finish(Vec::new());
        let mut some = |most: u64| -> Vec<(u32, Mpt)> {
            let one = |_| (1 + rng.below(most) as u32, 6 + rng.below(14) as Mpt);
            (0..25).map(one).collect()
        };
        let (of_notes, of_floats) = (some(9), some(3));
        let mut inserts = notes(3, &of_notes, (2, 2));
        add_floats(&mut inserts, 2, &of_floats, (2, 2));
        solve_in(&list, &mut inserts, &Bodies::of(heights), 1).looks
    };
    let (same, turns) = (looks(&[100]), looks(&[60, 100].repeat(8)));
    assert!(
        turns < 3 * same,
        "{same} looks, {turns} with other pages first"
    );
}
