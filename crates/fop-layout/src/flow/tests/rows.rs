//! Table rows and list items across pages

use super::support::*;
use crate::flow::axes::{Axes, LogicalPoint};
use crate::flow::block::side_by_side::{Cell, Row, SideBySide};
use crate::flow::block::{BlockItem, BoxContent};
use crate::flow::element::{BreakTo, List, Tally};
use crate::flow::frame::{Frame, FrameKind};
use crate::flow::page::breaker::Fault;
use crate::flow::Mpt;
use fop_core::style::{Keep, KeepStrength};
use std::sync::Arc;

fn cell(b: Mpt, fill: impl FnOnce(&mut List<BlockItem>, &Arc<Frame>)) -> Cell {
    let kind = FrameKind::Reference(Axes::default());
    let frame = frame_of(kind, None, 500, Keep::default(), |_| {});
    let mut list = List::new();
    fill(&mut list, &frame);
    list.finish(Vec::new());
    Cell {
        at: LogicalPoint { i: 0, b },
        ..Cell::new(frame, 0, 0, list)
    }
}

/// A cell with one block for each number of lines
fn text(paragraphs: &[u32], height: Mpt, few: (u32, u32)) -> Cell {
    cell(0, |list, frame| {
        for (id, &count) in paragraphs.iter().enumerate() {
            lines(
                list,
                &block(Some(frame), id as u32, |_| {}),
                count,
                height,
                few,
            );
        }
    })
}

fn one_row(cells: Vec<Cell>, limit: Mpt) -> SideBySide {
    SideBySide::with_rows(cells, vec![Row::default()], (0, false), limit)
}

fn row(cells: Vec<Cell>, limit: Mpt, frame: &Arc<Frame>) -> (Arc<SideBySide>, List<BlockItem>) {
    let group = Arc::new(one_row(cells, limit));
    let mut list = List::new();
    let first = BlockItem::new(Arc::clone(frame), BoxContent::Empty);
    Arc::clone(&group).append_up_to(group.last_cut(), &mut list, first);
    list.finish(Vec::new());
    (group, list)
}

fn plain() -> Arc<Frame> {
    block(None, 800, |_| {})
}

/// Body 160, a header of 12, cells of 3 and 20 lines of 12 and of 6 blocks of 30
#[test]
fn a_row_across_pages_with_a_repeated_header() {
    let mut table = Frame::clone(&super::frames::table(None, 1, [12, 0], true));
    table.edge = Default::default();
    let frame = block(Some(&table.seal(Keep::default())), 2, |_| {});
    let cells = vec![
        text(&[3], 12, (1, 1)),
        text(&[20], 12, (1, 1)),
        text(&[1; 6], 30, (1, 1)),
    ];
    let (group, list) = row(cells, 148, &frame);
    let solved = solve(&list, &Bodies::of(&[160]));
    let ends = solved.ends();
    assert_eq!(ends.len(), 2);
    assert_eq!(group.boxes_above(ends[0] as u32), [3, 12, 4]);
    assert_eq!(list.extent(0, ends[0]).opt, 12 + 144);
    // 96 for the long cell, 60 for the last one
    assert_eq!(list.extent(ends[0], ends[1]).opt, 12 + 96);
}

/// The boxes of a row add up to the exact heights, also between two cuts.
#[test]
fn heights_between_cuts_are_exact() {
    let mut rng = Rng(31);
    let mut inside = 0;
    for _ in 0..2_000 {
        let mut table = Frame::clone(&super::frames::table(None, 1, [7, 3], true));
        table.space = Default::default();
        let frame = block(Some(&table.seal(Keep::default())), 2, |_| {});
        let cells: Vec<_> = (0..2 + rng.below(3))
            .map(|_| {
                let (count, height) = (1 + rng.below(8) as usize, 5 + rng.below(20) as Mpt);
                let at = if rng.one_in(4) {
                    rng.below(30) as Mpt
                } else {
                    0
                };
                let spaced = rng.one_in(2);
                cell(at, |list, frame| {
                    for id in 0..count {
                        let frame = block(Some(frame), id as u32, |f| {
                            if spaced {
                                f.space[0] = retained(4);
                            }
                        });
                        push(list, &frame, height, 0, false);
                    }
                })
            })
            .collect();
        let at: Vec<_> = cells.iter().map(|c| c.at.b).collect();
        let (group, list) = row(cells, 1_000, &frame);
        let last = group.last_cut() as usize;
        assert_eq!(list.len(), last);
        // How far a cut is from the top: the highest content above it
        let above = |cut: usize| {
            let cells = group.cells.iter().zip(group.boxes_above(cut as u32));
            let ends = cells.filter(|(_, n)| *n > 0);
            ends.map(|(c, n)| c.at.b + c.list.extent(0, n as usize).opt)
                .max()
        };
        for a in 0..last {
            for b in a + 1..=last {
                let height = |cell: usize| {
                    let [from, to] = [a, b].map(|cut| group.boxes_above(cut as u32)[cell] as usize);
                    let gap = if from > 0 {
                        0
                    } else {
                        (at[cell] - above(a).unwrap_or(0)).max(0)
                    };
                    let list = &group.cells[cell].list;
                    if from < to {
                        gap + list.extent(from, to).opt
                    } else {
                        0
                    }
                };
                let exact = (0..at.len()).map(height).max().expect("test: cells");
                // Borders of 1, header and footer on every page
                assert_eq!(list.extent(a, b).opt, exact + 1 + 7 + 3 + 1, "{a} to {b}");
                inside += u32::from(a > 0 && b < last);
            }
        }
    }
    assert!(inside > 1_000);
}

/// A cell with three lines beside one with paragraphs of two: the first line of
/// the second paragraph would fit too, but would be an orphan.
#[test]
fn a_cell_ends_where_it_costs_least() {
    let cells = vec![text(&[3, 3], 10, (2, 2)), text(&[2, 2, 2], 10, (2, 2))];
    let (group, list) = row(cells, 1_000, &plain());
    let cuts = 0..=group.last_cut();
    let cuts: Vec<_> = cuts.map(|cut| group.boxes_above(cut)).collect();
    assert_eq!(
        cuts,
        [[0, 0], [1, 1], [2, 2], [3, 2], [3, 4], [5, 5], [6, 6]]
    );
    let few = |j: &usize| list.joint(*j).expect("test: joint").cost.lines;
    assert_eq!((1..6).filter(|j| !few(j)).collect::<Vec<_>>(), [3, 4]);
    assert_eq!(solve(&list, &Bodies::of(&[40])).ends(), [4, 6]);
    assert_eq!(solve(&list, &Bodies::of(&[35])).ends(), [3, 4, 6]);
}

/// Lines that have to stay together, but fit no page: they are broken like
/// those of a block, and do not stick out.
#[test]
fn a_cell_without_good_joints_is_broken_all_the_same() {
    let kept = cell(0, |list, frame| {
        push(list, &block(Some(frame), 1, |_| {}), 10, 0, false);
        let kept = frame_of(FrameKind::Block, Some(frame), 2, ALWAYS, |_| {});
        lines(list, &kept, 12, 10, (1, 1));
    });
    let (group, list) = row(vec![kept, text(&[1], 10, (1, 1))], 50, &plain());
    // One line, twelve kept ones, and the end
    assert_eq!(group.last_cut(), 13);
    let solved = solve(&list, &Bodies::of(&[50]));
    assert_eq!(solved.ends(), [5, 10, 13]);
    assert_eq!(solved.faults, [Fault::KeepBroken(5), Fault::KeepBroken(10)]);
}

/// Every joint is weaker than the one after it, so that each cut leaves one long
/// stretch. Looking through it for every cut would take 450 million looks.
#[test]
fn keeps_of_rising_strength_take_linear_work() {
    const COUNT: u32 = 30_000;
    let kept = cell(0, |list, frame| {
        for id in 0..COUNT {
            let strength = keep(KeepStrength::Integer(id as i32));
            let frame = block(Some(frame), id, |f| f.keep_next = strength);
            push(list, &frame, 10, 0, false);
        }
    });
    let group = one_row(vec![kept], 50);
    // The last five fit the limit and are not divided, except at the weakest
    // joint for the sake of a stronger keep elsewhere.
    let boxes = (0..=group.last_cut()).map(|cut| group.boxes_above(cut)[0]);
    assert!(boxes.eq((0..=COUNT - 4).chain([COUNT])));
}

#[test]
fn keeps_of_cells_and_of_the_row_count() {
    let next = |strength| {
        move |list: &mut List<BlockItem>, frame: &Arc<Frame>| {
            for id in 0..2 {
                let frame = block(Some(frame), id, |f| f.keep_next = keep(strength));
                push(list, &frame, 10, 0, false);
            }
        }
    };
    let integer = KeepStrength::Integer;
    let frame = frame_of(FrameKind::RowGroup, None, 7, keep(integer(1)), |_| {});
    let cells = vec![
        cell(0, next(integer(4))),
        cell(0, next(integer(9))),
        // Finished above the cut: it has no say.
        cell(0, |list, frame| {
            let frame = block(Some(frame), 0, |f| f.keep_next = ALWAYS);
            push(list, &frame, 10, 0, false);
        }),
    ];
    let (_, list) = row(cells, 1_000, &frame);
    let of = |n| Tally::of(integer(n));
    let cost = list.joint(1).expect("test: joint").cost;
    assert_eq!(cost.page, of(1) + of(4) + of(9));
}

/// The break in the second cell is one of the row; the first cell fills up.
#[test]
fn a_forced_break_in_a_cell_breaks_the_row() {
    let forced = cell(0, |list, frame| {
        for (id, to) in [BreakTo::None, BreakTo::Page, BreakTo::None]
            .into_iter()
            .enumerate()
        {
            let frame = block(Some(frame), id as u32, |f| f.break_before = to);
            push(list, &frame, 25, 0, false);
        }
    });
    let (group, list) = row(vec![text(&[1; 6], 10, (1, 1)), forced], 1_000, &plain());
    let solved = solve(&list, &Bodies::of(&[1_000]));
    let ends = solved.ends();
    assert_eq!(ends.len(), 2, "one break only");
    assert_eq!(group.boxes_above(ends[0] as u32), [2, 1]);
    // Four lines, two blocks of 25
    assert_eq!(list.extent(ends[0], ends[1]).opt, 50);
}

/// Paragraphs of 1 to 5 lines in 2 to 4 cells, pages of 60: with `orphans` and
/// `widows` of 2 no break has to leave a single line.
#[test]
fn rows_of_paragraphs_break_without_faults() {
    let mut rng = Rng(99);
    for _ in 0..3_000 {
        let cells = (0..2 + rng.below(3))
            .map(|_| {
                let height = 5 + rng.below(6) as Mpt;
                let count = 1 + rng.below(4);
                let paragraphs: Vec<_> = (0..count).map(|_| 1 + rng.below(5) as u32).collect();
                text(&paragraphs, height, (2, 2))
            })
            .collect();
        let (_, list) = row(cells, 60, &plain());
        let solved = solve(&list, &Bodies::of(&[60]));
        for part in &solved.parts {
            assert!(list.extent(part.from, part.to).opt <= 60);
            let joint = list.joint(part.to).expect("test: joint");
            assert!(!joint.cost.lines);
        }
    }
}

/// A heading of 20 that has to stay with a row of 90: rather than there the page
/// breaks inside of the row, where only a keep of strength 1 is in the way.
#[test]
fn a_row_gives_way_for_a_stronger_keep_before_it() {
    let mut list = List::new();
    push(
        &mut list,
        &block(None, 1, |f| f.keep_next = ALWAYS),
        20,
        0,
        false,
    );
    let kept = cell(0, |list, frame| {
        let kind = FrameKind::Block;
        let kept = frame_of(kind, Some(frame), 1, keep(KeepStrength::Integer(1)), |_| {});
        lines(list, &kept, 9, 10, (1, 1));
    });
    let group = Arc::new(one_row(vec![kept, text(&[1], 10, (1, 1))], 100));
    Arc::clone(&group).append_up_to(
        group.last_cut(),
        &mut list,
        BlockItem::new(plain(), BoxContent::Empty),
    );
    list.finish(Vec::new());
    let solved = solve(&list, &Bodies::of(&[100]));
    // The heading and eight lines
    assert_eq!(solved.ends(), [9, 10]);
    assert_eq!(solved.faults, []);
}
