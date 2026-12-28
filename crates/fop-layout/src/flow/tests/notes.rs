//! Footnotes: body 200, lines of 20, separator 10, note lines of 20

use super::oracle::Oracle;
use super::support::*;
use crate::flow::element::{Elastic, List};
use crate::flow::frame::{FrameKind, SpaceSpec};
use crate::flow::page::breaker::Fault;
use crate::flow::page::inserts::{Insert, InsertAt, InsertKind, Inserts};
use crate::flow::Mpt;
use fop_core::style::KeepStrength;

/// Ten lines, one of which cites a note of some lines: the ends of the pages in
/// the text and in the note
fn one_note(citing: u32, count: u32) -> (Vec<usize>, Vec<InsertAt>) {
    let mut list = List::new();
    let frame = block(None, 1, |_| {});
    for line in 1..=10 {
        push(&mut list, &frame, 20, u32::from(line == citing), false);
    }
    list.finish(Vec::new());
    let mut inserts = notes(10, &[(count, 20)], (2, 2));
    let solved = solve_in(&list, &mut inserts, &Bodies::of(&[200]), 3);
    assert_eq!(solved.faults, []);
    let notes = solved.parts.iter().map(|p| p.inserts.to).collect();
    (solved.ends(), notes)
}

#[test]
fn a_note_that_cannot_be_complete_beside_its_line() {
    // Eight lines leave 40 over, which is less than the 60 of a torn note.
    let expected = (vec![8, 10], vec![(0, 0), (1, 0)]);
    assert_eq!(one_note(9, 3), expected);
}

#[test]
fn a_note_longer_than_a_page() {
    // 3 lines and 6 of the note, 1 and 8, then the other 6 lines
    let expected = (vec![3, 4, 10], vec![(0, 6), (1, 0), (1, 0)]);
    assert_eq!(one_note(3, 14), expected);
    // 8 lines, 2 and 7 of the note, then the rest of the note alone
    let expected = (vec![8, 10, 10], vec![(0, 0), (0, 7), (1, 0)]);
    assert_eq!(one_note(9, 14), expected);
}

#[test]
fn a_note_line_that_fits_no_page_sticks_out() {
    let mut list = List::new();
    push(&mut list, &block(None, 1, |_| {}), 20, 1, false);
    list.finish(Vec::new());
    let mut inserts = notes(10, &[(2, 250)], (1, 1));
    let solved = solve_in(&list, &mut inserts, &Bodies::of(&[200]), 1);
    assert_eq!(solved.ends(), [1, 1, 1]);
    // The first page has only the line that cites it, so that the note is late.
    let faults = [
        Fault::LateNote(0),
        Fault::InsertOverflow(InsertKind::Footnote, (0, 0), 60),
        Fault::InsertOverflow(InsertKind::Footnote, (0, 1), 60),
    ];
    assert_eq!(solved.faults, faults);
}

/// The space of 30 in the text shrinks to 10, so that the note stays with its
/// line: 40 + 10 + 40 + 10 = 100.
#[test]
fn spaces_shrink_for_a_note() {
    let mut list = List::new();
    push(&mut list, &block(None, 1, |_| {}), 40, 0, false);
    let spaced = block(None, 2, |f| {
        f.space[0].len = Elastic {
            min: 10,
            opt: 30,
            max: 30,
        };
    });
    push(&mut list, &spaced, 20, 1, false);
    list.finish(Vec::new());
    let mut inserts = notes(10, &[(1, 20)], (1, 1));
    let solved = solve_in(&list, &mut inserts, &Bodies::of(&[100]), 1);
    assert_eq!(solved.ends(), [2]);
    assert_eq!(solved.parts[0].ratio, -1.0);
}

fn random(
    rng: &mut Rng,
    boxes: usize,
    elastic: bool,
) -> (List<crate::flow::block::BlockItem>, Inserts) {
    let (list, all) = random_list(rng, boxes, elastic);
    (list, notes(3, &all, (2, 2)))
}

/// Boxes that cite footnotes, and how many lines these have and how high they are
pub(super) fn random_list(
    rng: &mut Rng,
    boxes: usize,
    elastic: bool,
) -> (List<crate::flow::block::BlockItem>, Vec<(u32, Mpt)>) {
    let mut list = List::new();
    let mut all = Vec::new();
    let mut id = 0;
    while list.len() < boxes {
        id += 1;
        let mut strength = |n| {
            keep(match rng.below(n) {
                0 => KeepStrength::Always,
                1 => KeepStrength::Integer(1),
                2 => KeepStrength::Integer(5),
                _ => KeepStrength::Auto,
            })
        };
        let (next, together) = (strength(9), strength(14));
        let opt = rng.below(8) as Mpt;
        let give = if elastic { rng.below(4) as Mpt } else { 0 };
        let kind = crate::flow::frame::FrameKind::Block;
        let frame = frame_of(kind, None, id, together, |f| {
            f.keep_next = next;
            f.space[0] = SpaceSpec {
                len: Elastic {
                    min: opt - give.min(opt),
                    opt,
                    max: opt,
                },
                ..SpaceSpec::NONE
            };
        });
        let (count, height) = (1 + rng.below(5) as u32, 6 + rng.below(12) as Mpt);
        for line in 0..count {
            let few = crate::flow::frame::too_few_lines(line, count - line, 2, 2);
            let cites = u32::from(rng.one_in(5)) * (1 + u32::from(rng.one_in(4)));
            for _ in 0..cites {
                all.push((1 + rng.below(5) as u32, 5 + rng.below(4) as Mpt));
            }
            push(&mut list, &frame, height, cites, few);
        }
    }
    list.finish(Vec::new());
    (list, all)
}

/// The page with the end of the text is not the last one while a note goes on.
///
/// Body 200, last body 100: one line and 8 lines of the note, 5 of them, and the
/// last one with the other 4 needs 90 of the 100.
#[test]
fn the_last_page_is_that_with_the_end_of_the_notes() {
    let mut list = List::new();
    push(&mut list, &block(None, 1, |_| {}), 20, 1, false);
    list.finish(Vec::new());
    let mut inserts = notes(10, &[(12, 20)], (1, 1));
    let bodies = Bodies {
        columns: 1,
        last: Some(100),
        ..Bodies::of(&[200])
    };
    let parts = solve_in(&list, &mut inserts, &bodies, 1).parts;
    let ends: Vec<_> = parts.iter().map(|p| (p.to, p.inserts.to, p.last)).collect();
    assert_eq!(ends, [(1, (0, 8), false), (1, (1, 0), true)]);

    // All 10 lines fit a normal page, but not the last one. Some have to be
    // left for it.
    let mut inserts = notes(10, &[(8, 20)], (2, 2));
    let parts = solve_in(&list, &mut inserts, &bodies, 1).parts;
    let ends: Vec<_> = parts.iter().map(|p| (p.to, p.inserts.to, p.last)).collect();
    assert_eq!(ends, [(1, (0, 6), false), (1, (1, 0), true)]);
}

/// An `always` that a note longer than a page breaks is reported like one in the
/// text.
#[test]
fn keeps_broken_in_notes_are_reported() {
    let mut list = List::new();
    push(&mut list, &block(None, 1, |_| {}), 20, 1, false);
    list.finish(Vec::new());
    let kept = frame_of(FrameKind::Block, None, 2, ALWAYS, |_| {});
    let mut note = List::new();
    lines(&mut note, &kept, 14, 20, (1, 1));
    note.finish(Vec::new());
    let mut inserts = notes(10, &[], (1, 1));
    let note = Insert::new(InsertKind::Footnote, None, note);
    inserts.notes.push(note);
    let solved = solve_in(&list, &mut inserts, &Bodies::of(&[200]), 1);
    assert_eq!(solved.parts.len(), 2);
    let broken = solved.parts[0].inserts.to;
    assert_eq!(
        broken,
        (0, 8),
        "the line, the separator and 8 lines are 190"
    );
    assert_eq!(
        solved.faults,
        [Fault::InsertKeepBroken(InsertKind::Footnote, broken)]
    );
}

/// Compares the breaker with exhaustive search, which also interrupts the notes
/// at every line. Returns how many lists break a constraint without need, and
/// how many only leave more room over.
fn compare(seed: u64, elastic: bool, bodies: impl Fn(&mut Rng) -> Bodies) -> (u32, u32) {
    let mut rng = Rng(seed);
    let (mut worse, mut looser) = (0, 0);
    for _ in 0..LISTS {
        let (list, mut inserts) = random(&mut rng, 9, elastic);
        let bodies = bodies(&mut rng);
        let solved = solve_in(&list, &mut inserts, &bodies, 4);
        let mut oracle = Oracle::new(&list, &inserts, &bodies);
        let (cost, best) = (oracle.of(&solved.parts), oracle.rest(0, [(0, 0); 2], 0));
        assert!(cost >= best, "the oracle missed something");
        if cost.0 > best.0 {
            worse += 1;
        } else if cost.1 > best.1 {
            looser += 1;
        }
    }
    (worse, looser)
}

const LISTS: u32 = 600;

fn height(rng: &mut Rng) -> Mpt {
    40 + rng.below(50) as Mpt
}

#[test]
fn no_constraint_is_broken_needlessly_with_notes() {
    for (seed, elastic) in [(21, false), (22, true)] {
        let (worse, looser) = compare(seed, elastic, |_| Bodies::of(&[60]));
        assert_eq!(worse, 0, "seed {seed}");
        assert!(looser < LISTS / 30, "{looser} lists leave more room over");
    }
    let (worse, looser) = compare(23, true, |rng| {
        Bodies::of(&[0; 14].map(|_: Mpt| height(rng)))
    });
    assert_eq!(worse, 0, "pages of different height");
    assert!(looser < LISTS / 30, "{looser} lists leave more room over");
}

/// A note takes the room that it finds. The search would do better at times if
/// it held a note back for some pages, only to keep the end of the text off a
/// last page of another height. The breaker does not.
#[test]
fn a_last_page_of_another_height_does_not_hold_notes_back() {
    let (worse, _) = compare(24, true, |rng| Bodies {
        columns: 1,
        last: Some(height(rng)),
        ..Bodies::of(&[60])
    });
    assert!(worse <= LISTS / 100, "{worse} lists");
}

#[test]
fn notes_take_linear_work() {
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
