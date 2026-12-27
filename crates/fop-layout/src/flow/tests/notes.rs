//! Footnotes: body 200, lines of 20, separator 10, note lines of 20

use super::oracle::Oracle;
use super::support::*;
use crate::flow::element::{Elastic, List};
use crate::flow::frame::SpaceSpec;
use crate::flow::page::breaker::Fault;
use crate::flow::page::inserts::{InsertAt, Inserts};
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
    let faults = [
        Fault::InsertOverflow((0, 0), 60),
        Fault::InsertOverflow((0, 1), 60),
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
    (list, notes(3, &all, (2, 2)))
}

/// The oracle also interrupts the notes at every line.
#[test]
fn no_constraint_is_broken_needlessly_with_notes() {
    for (seed, elastic) in [(21, false), (22, true)] {
        let mut rng = Rng(seed);
        let mut looser = 0;
        for n in 0..600 {
            let (list, mut inserts) = random(&mut rng, 9, elastic);
            let bodies = Bodies::of(&[60]);
            let solved = solve_in(&list, &mut inserts, &bodies, 4);
            let mut oracle = Oracle::new(&list, &inserts, &bodies);
            let (cost, best) = (oracle.of(&solved.parts), oracle.rest(0, (0, 0), 0));
            let (found, ends) = (&solved.parts, oracle.ends());
            assert_eq!(
                cost.0, best.0,
                "seed {seed}, list {n}: {found:?}, not {ends:?}"
            );
            assert!(cost.1 >= best.1, "the oracle missed something");
            looser += u32::from(cost.1 > best.1);
        }
        assert!(looser < 600 / 50, "{looser} lists leave more room over");
    }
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
