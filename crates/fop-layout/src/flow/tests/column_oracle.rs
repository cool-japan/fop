//! Pages with several columns against the exhaustive search

use super::oracle::Oracle;
use super::support::{in_parallel, keep, notes, push, solve_in, space, Bodies, Rng, ALWAYS};
use crate::flow::block::BlockItem;
use crate::flow::element::{BreakTo, List};
use crate::flow::frame::{too_few_lines, Frame, FrameKind};
use crate::flow::page::breaker::Chosen;
use crate::flow::page::inserts::{Insert, InsertKind, Inserts};
use crate::flow::tests::support::frame_of;
use crate::flow::Mpt;
use fop_core::style::{Keep, KeepStrength};
use std::sync::Arc;

/// The frames of the flow for blocks of either `span`
fn roots() -> [Arc<Frame>; 2] {
    [false, true].map(|spans| {
        frame_of(FrameKind::Flow, None, 0, Keep::default(), |frame| {
            frame.spans = spans;
        })
    })
}

/// Blocks of one to four lines, some of which span all columns
fn random_list(rng: &mut Rng, boxes: usize, away: bool) -> (List<BlockItem>, Inserts) {
    let roots = roots();
    let mut list = List::new();
    let (mut cited, mut floats) = (Vec::new(), Vec::new());
    let mut id = 1;
    let mut spans = rng.one_in(4);
    while list.len() < boxes {
        if rng.one_in(3) {
            spans = !spans;
        }
        let strength = |rng: &mut Rng| match rng.below(12) {
            0 => ALWAYS,
            1 | 2 => keep(KeepStrength::Integer(rng.below(3) as i32)),
            _ => Keep::default(),
        };
        let together = strength(rng);
        let frame = frame_of(
            FrameKind::Block,
            Some(&roots[usize::from(spans)]),
            id,
            together,
            |frame| {
                for side in 0..2 {
                    if rng.one_in(3) {
                        frame.space[side] = space(rng.below(4) as Mpt * 1_000);
                        frame.space[side].len.min -= frame.space[side].len.opt / 2;
                    }
                }
                frame.keep_next = strength(rng);
                frame.break_before = match rng.below(14) {
                    0 => BreakTo::Column,
                    1 => BreakTo::Page,
                    _ => BreakTo::None,
                };
            },
        );
        id += 1;
        let count = 1 + rng.below(4) as u32;
        let limits = (1 + rng.below(2) as u32, 1 + rng.below(2) as u32);
        let height = 6_000 + 1_000 * rng.below(4) as Mpt;
        for line in 0..count {
            let few = too_few_lines(line, count - line, limits.0, limits.1);
            let has_note = u32::from(away && rng.one_in(6));
            push(&mut list, &frame, height, has_note, few);
            for _ in 0..has_note {
                cited.push((1 + rng.below(3) as u32, 5_000));
            }
            if away && rng.one_in(12) {
                let last = list.len() - 1;
                let number = floats.len() as u32;
                let notes = list.get(last).expect("test: box").notes.clone();
                list.cite(last, notes, number..number + 1);
                floats.push((1 + rng.below(2) as u32, 6_000));
            }
        }
    }
    list.finish(Vec::new());
    // A box without citations counts those before it.
    let mut before = 0;
    for number in 0..list.len() {
        let item = list.get(number).expect("test: box");
        let (notes, range) = (item.notes.clone(), item.floats.clone());
        let range = if range.is_empty() {
            before..before
        } else {
            range
        };
        before = range.end;
        list.cite(number, notes, range);
    }
    let mut inserts = notes(2_000, &cited, (1, 1));
    inserts.floats.separator = 1_000;
    for (count, height) in floats {
        let list = super::support::paragraph(count, height, (1, 1));
        inserts
            .floats
            .push(Insert::new(InsertKind::BeforeFloat, None, list));
    }
    (list, inserts)
}

/// The columns of each page as one part, as the oracle counts them
fn pages(parts: &[Chosen]) -> Vec<Chosen> {
    let mut pages: Vec<Chosen> = Vec::new();
    let mut from = None;
    for part in parts {
        let start = *from.get_or_insert(part.from);
        if part.ends_page {
            pages.push(Chosen {
                from: start,
                ..*part
            });
            from = None;
        }
    }
    assert_eq!(from, None, "the last page is not complete");
    pages
}

/// Compares the breaker with the search, and gives how many lists it breaks worse and how much
/// was seen.
fn compare(seeds: std::ops::RangeInclusive<u64>, (away, has_last): (bool, bool)) -> [usize; 4] {
    let found = in_parallel(seeds, |seed| {
        let mut rng = Rng(seed * 7_919);
        rng.below(2);
        let boxes = 3 + rng.below(if away { 6 } else { 9 }) as usize;
        let (list, mut inserts) = random_list(&mut rng, boxes, away);
        let bodies = Bodies {
            columns: 2 + rng.below(2) as u16,
            last: (rng.one_in(4) && has_last).then_some(24_000),
            ..Bodies::of(&[30_000 + 1_000 * rng.below(12) as Mpt, 32_000])
        };
        let solved = solve_in(&list, &mut inserts, &bodies, 1 + rng.below(9) as usize);
        let pages = pages(&solved.parts);
        let mut oracle = Oracle::new(&list, &inserts, &bodies);
        let best = oracle.rest(0, [(0, 0); 2], 0);
        let cost = oracle.of(&pages);
        assert!(best <= cost, "seed {seed}: {best:?} {cost:?}");
        // The height of the text is divided by the number of columns, which rounds off less than
        // one unit of each page.
        let is_worse = cost.0 != best.0 || cost.1 > best.1 + pages.len() as Mpt;
        if is_worse {
            println!("seed {seed}: {cost:?} and not {best:?}");
        }
        let sections = (1..list.len()).any(|j| list.joint(j).is_some_and(|j| j.cost.section));
        [
            usize::from(is_worse),
            solved.parts.len(),
            pages.len(),
            usize::from(sections),
        ]
    });
    found
        .into_iter()
        .fold([0; 4], |sum, one| std::array::from_fn(|n| sum[n] + one[n]))
}

#[test]
fn columns_cost_as_little_as_they_can() {
    let [worse, columns, pages, sections] = compare(1..=1_500, (false, true));
    assert_eq!(worse, 0);
    let is_varied = columns > pages + 1_500 && pages > 3_000 && sections > 700;
    assert!(is_varied, "{columns} {pages} {sections}");
}

#[test]
fn columns_with_footnotes_and_floats_cost_as_little_as_they_can() {
    let [worse, columns, pages, sections] = compare(1..=1_000, (true, false));
    assert_eq!(worse, 0);
    let is_varied = columns > pages + 500 && pages > 2_000 && sections > 400;
    assert!(is_varied, "{columns} {pages} {sections}");
    // A footnote takes the room that it finds. That less of it would be better for a last page
    // of another height is not looked for.
    let [worse, ..] = compare(1_001..=2_000, (true, true));
    assert!(worse <= 3, "{worse}");
}
