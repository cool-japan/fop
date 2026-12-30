//! Pages without footnotes

use super::frames::table;
use super::oracle::{Hard, Oracle};
use super::support::*;
use crate::flow::block::BlockItem;
use crate::flow::element::{BreakTo, Elastic, List};
use crate::flow::frame::{Frame, SpaceSpec};
use crate::flow::page::breaker::{Fault, Part};
use crate::flow::page::inserts::Inserts;
use crate::flow::Mpt;
use fop_core::style::{Keep, KeepStrength};
use std::sync::Arc;

/// Blocks of one line of a height
fn blocks(height: Mpt, set: &[&dyn Fn(&mut Frame)]) -> List<BlockItem> {
    let mut list = List::new();
    for (id, set) in set.iter().enumerate() {
        push(&mut list, &block(None, id as u32, set), height, 0, false);
    }
    list.finish(Vec::new());
    list
}

fn next(strength: KeepStrength) -> impl Fn(&mut Frame) {
    move |f| f.keep_next = keep(strength)
}

fn plain(_: &mut Frame) {}

/// 4.8: the keep of strength 1 is the one to give up.
#[test]
fn the_weakest_keep_is_broken() {
    let always = next(KeepStrength::Always);
    let one = next(KeepStrength::Integer(1));
    let list = blocks(40, &[&always, &one, &always, &always, &always, &plain]);
    let solved = solve(&list, &Bodies::of(&[200]));
    assert_eq!(solved.ends(), [2, 6]);
    assert_eq!(solved.faults, []);
}

/// Both joints break an `always`; the second one breaks a 5 in addition.
#[test]
fn a_weaker_keep_beside_a_stronger_one_counts() {
    let always = next(KeepStrength::Always);
    let previous = |f: &mut Frame| f.keep_previous = keep(KeepStrength::Integer(5));
    let list = blocks(20, &[&always, &always, &previous]);
    let solved = solve(&list, &Bodies::of(&[40]));
    assert_eq!(solved.ends(), [1, 3]);
    assert_eq!(solved.faults, [Fault::KeepBroken(1)]);
}

/// A, A2, eight lines in a wrapper that stay with LIST: eleven lines, ten fit.
#[test]
fn a_keep_on_a_nested_heading_splits_the_paragraph() {
    let mut list = List::new();
    lines(&mut list, &block(None, 1, |_| {}), 1, 20, (2, 2));
    lines(&mut list, &block(None, 2, |_| {}), 1, 20, (2, 2));
    let wrapper = block(None, 3, |_| {});
    let heading = block(Some(&wrapper), 4, |f| f.keep_next = ALWAYS);
    lines(&mut list, &heading, 8, 20, (2, 2));
    lines(&mut list, &block(None, 5, |_| {}), 1, 20, (2, 2));
    list.finish(Vec::new());
    assert_eq!(solve(&list, &Bodies::of(&[200])).ends(), [8, 11]);
}

/// `orphans="2" widows="3"`: three lines, a nested block of five, three lines
#[test]
fn widows_and_orphans_in_nested_blocks() {
    let outer = block(None, 1, |_| {});
    let nested = block(Some(&outer), 2, |_| {});
    let mut list = List::new();
    for (frame, count) in [(&outer, 3), (&nested, 5), (&outer, 3)] {
        lines(&mut list, frame, count, 10, (2, 3));
    }
    list.finish(Vec::new());
    let few = |j: &usize| list.joint(*j).is_some_and(|j| j.cost.lines);
    let free: Vec<_> = (1..11).filter(|j| !few(j)).collect();
    assert_eq!(free, [3, 5, 8]);
    let ends = |body| solve(&list, &Bodies::of(&[body])).ends();
    assert_eq!(ends(60), [5, 11]);
    assert_eq!(ends(90), [8, 11]);
    assert_eq!(ends(40), [3, 5, 8, 11]);
}

/// Text of 60, a heading of 20 that stays with the next block, a table with a
/// header of 15 and rows of 20. Heading and header would fit on the first page.
#[test]
fn a_header_stays_with_its_first_row_and_the_heading() {
    let mut list = List::new();
    lines(&mut list, &block(None, 1, |_| {}), 3, 20, (1, 1));
    let section = block(None, 2, |f| f.keep_next = ALWAYS);
    lines(&mut list, &block(Some(&section), 3, |_| {}), 1, 20, (1, 1));
    let table = table(None, 4, [15, 0], true);
    for row in 0..4 {
        push(
            &mut list,
            &block(Some(&table), 5 + row, |_| {}),
            20,
            0,
            false,
        );
    }
    list.finish(Vec::new());
    let solved = solve(&list, &Bodies::of(&[110]));
    // Page 2: heading 20, space 8, border 1, header 15, three rows; the fourth
    // row has to go to the next page, where the header stands again.
    assert_eq!(list.extent(3, 7).opt, 20 + 8 + 1 + 15 + 3 * 20 + 1);
    assert_eq!(list.extent(7, 8).opt, 1 + 15 + 20 + 1);
    assert_eq!(solved.ends(), [3, 7, 8]);
    assert_eq!(solved.faults, []);
    assert!(solved.parts.iter().all(|p| p.repeat));
}

/// A repeated header of 50 leaves no room for a row of 60 on a page of 100.
#[test]
fn a_header_that_leaves_no_room_is_not_repeated() {
    let table = table(None, 1, [50, 0], true);
    let mut list = List::new();
    for (row, height) in [40, 60, 30, 10].into_iter().enumerate() {
        push(
            &mut list,
            &block(Some(&table), 2 + row as u32, |_| {}),
            height,
            0,
            false,
        );
    }
    list.finish(Vec::new());
    let solved = solve(&list, &Bodies::of(&[100]));
    // Border 1, header 50, row 40, border 1. Then rows of 60 and 30 without the
    // header, 92 with the borders. Then the header again.
    assert_eq!(solved.ends(), [1, 3, 4]);
    let repeat: Vec<_> = solved.parts.iter().map(|p| p.repeat).collect();
    assert_eq!(repeat, [true, false, true]);
    assert_eq!(solved.faults, [Fault::HeaderNotRepeated(1)]);
}

/// Nine lines of 20 with 4 between them, which may shrink to 1: 212 on a page of
/// 200 leaves out half of the 24 that they can give.
#[test]
fn spaces_shrink_to_fill_a_page() {
    let spaced = |f: &mut Frame| {
        f.space[0].len = Elastic {
            min: 1_000,
            opt: 4_000,
            max: 6_000,
        };
    };
    let list = blocks(20_000, &[&spaced as &dyn Fn(&mut Frame); 9]);
    let solved = solve(&list, &Bodies::of(&[200_000]));
    assert_eq!(solved.ends(), [9]);
    assert_eq!(solved.parts[0].ratio, -0.5);
    let gap = list.joint(1).expect("test: joint").none;
    assert_eq!(gap.at(-0.5), 2_500);
    assert_eq!(9 * 20_000 + 8 * gap.at(-0.5), 200_000);
}

#[test]
fn bodies_of_different_height() {
    let list = paragraph(30, 20, (2, 2));
    let ends = |heights: &[Mpt], last| {
        let bodies = Bodies {
            columns: 1,
            last,
            ..Bodies::of(heights)
        };
        solve(&list, &bodies).ends()
    };
    assert_eq!(ends(&[200], None), [10, 20, 30]);
    assert_eq!(ends(&[200, 100], None), [10, 15, 20, 25, 30]);
    assert_eq!(ends(&[100, 200], None), [5, 15, 25, 30]);
    // Ten lines are left for a last page that holds five: two of them do.
    assert_eq!(ends(&[200], Some(100)), [10, 20, 28, 30]);
    // A page that is as high as its content
    assert_eq!(ends(&[Part::UNLIMITED], None), [30]);
}

#[test]
fn a_box_that_fits_no_page_sticks_out() {
    let mut list = List::new();
    for (id, height) in [30, 250, 30].into_iter().enumerate() {
        push(&mut list, &block(None, id as u32, |_| {}), height, 0, false);
    }
    list.finish(Vec::new());
    let solved = solve(&list, &Bodies::of(&[200]));
    assert_eq!(solved.ends(), [1, 2, 3]);
    assert_eq!(solved.faults, [Fault::Overflow(1, 50)]);
}

#[test]
fn forced_breaks_choose_the_side() {
    let to = |to| move |f: &mut Frame| f.break_before = to;
    let (even, odd, page) = (
        to(BreakTo::EvenPage),
        to(BreakTo::OddPage),
        to(BreakTo::Page),
    );
    let pages = |list: &List<BlockItem>, number| {
        let bodies = Bodies {
            columns: 1,
            number,
            ..Bodies::of(&[100])
        };
        let parts = solve(list, &bodies).parts;
        parts.iter().map(|p| p.place.page).collect::<Vec<_>>()
    };
    // Page 1, then 2, a blank page 3, 4, 5
    let list = blocks(10, &[&plain, &even, &even, &odd]);
    assert_eq!(pages(&list, 1), [0, 1, 3, 4]);
    // The first block decides about a blank page as well.
    assert_eq!(pages(&blocks(10, &[&even]), 1), [1]);
    assert_eq!(pages(&blocks(10, &[&even]), 2), [0]);
    assert_eq!(pages(&blocks(10, &[&odd]), 1), [0]);
    assert_eq!(pages(&blocks(10, &[&page, &page]), 1), [0, 1]);
}

/// A paragraph of ten lines of 10, a figure of 60, and a figure of 100 with a space of 20
/// before it, on pages of 200
fn figures_after_a_paragraph() -> List<BlockItem> {
    let mut list = List::new();
    lines(&mut list, &block(None, 1, |_| {}), 10, 10, (2, 2));
    push(&mut list, &block(None, 2, |_| {}), 60, 0, false);
    let spaced = block(None, 3, |f| f.space[0].len = Elastic::rigid(20));
    push(&mut list, &spaced, 100, 0, false);
    list
}

/// Whether a chapter or the end of the flow follows, the first page has all that fits it: it
/// does not end after eight lines, with 120 left over, for the only reason that the second
/// page is full then.
#[test]
fn a_page_before_a_chapter_is_as_full_as_one_before_the_end() {
    let ends = |is_chapter: bool| {
        let mut list = figures_after_a_paragraph();
        if is_chapter {
            let chapter = block(None, 4, |f| f.break_before = BreakTo::Page);
            lines(&mut list, &chapter, 3, 10, (2, 2));
        }
        list.finish(Vec::new());
        // Pages that are not alike: all ways are compared.
        solve(&list, &Bodies::of(&[200, 200, 210])).ends()
    };
    assert_eq!(ends(false), [11, 12]);
    assert_eq!(ends(true), [11, 12, 15]);
}

/// The third page begins with a figure of 190 in any case, so 120 are left over on the first
/// two. That a break after eight lines drops no space is no reason to leave them all on the
/// first one; at equal cost the earlier page is fuller.
#[test]
fn a_dropped_space_is_no_room_left_over() {
    let mut list = figures_after_a_paragraph();
    for (id, height) in [(4, 190), (5, 190)] {
        push(&mut list, &block(None, id, |_| {}), height, 0, false);
    }
    list.finish(Vec::new());
    let solved = solve(&list, &Bodies::of(&[200, 200, 210]));
    assert_eq!(solved.ends(), [11, 12, 13, 14]);
}

#[test]
fn a_flow_without_boxes_has_no_parts() {
    let mut list = List::new();
    list.finish(Vec::new());
    assert!(solve(&list, &Bodies::of(&[100])).parts.is_empty());
}

/// Keeps that are broken early do not hide weaker ones further on: pages 1 to 3
/// break 9, 8 and 7, and then there is a choice between 2 and nothing.
#[test]
fn old_faults_do_not_hide_new_ones() {
    let keeps = [9, 8, 7].map(|n| next(KeepStrength::Integer(n)));
    let two = next(KeepStrength::Integer(2));
    let set: Vec<&dyn Fn(&mut Frame)> = vec![&keeps[0], &keeps[1], &keeps[2], &plain, &two, &plain];
    let mut list = List::new();
    for (id, (set, height)) in set.iter().zip([90, 90, 90, 90, 40, 80]).enumerate() {
        push(&mut list, &block(None, id as u32, set), height, 0, false);
    }
    // 4 fills a page; 5 and 6 are 120 together; then many pages follow.
    for id in 0..40 {
        push(&mut list, &block(None, 10 + id, |_| {}), 90, 0, false);
    }
    list.finish(Vec::new());
    let solved = solve(&list, &Bodies::of(&[100, 100, 100, 100, 130, 100]));
    assert_eq!(solved.ends()[..5], [1, 2, 3, 4, 6]);
}

/// Blocks of one to five lines with keeps, spaces of all kinds, breaks, tables
/// and empty blocks
fn random(rng: &mut Rng, boxes: usize) -> List<BlockItem> {
    random_with(rng, boxes, 9)
}

/// `header` is above the greatest height of a table header.
fn random_with(rng: &mut Rng, boxes: usize, header: u64) -> List<BlockItem> {
    fn strength(rng: &mut Rng, n: u64) -> Keep {
        keep(match rng.below(n) {
            0 => KeepStrength::Always,
            1 => KeepStrength::Integer(1),
            2 => KeepStrength::Integer(5),
            _ => KeepStrength::Auto,
        })
    }
    fn spec(rng: &mut Rng) -> SpaceSpec {
        let opt = rng.below(8) as Mpt;
        SpaceSpec {
            len: Elastic {
                min: opt - (rng.below(4) as Mpt).min(opt),
                opt,
                max: opt + 3,
            },
            precedence: (!rng.one_in(6)).then_some(rng.one_in(5).into()),
            retain: rng.one_in(4),
        }
    }
    let mut list = List::new();
    let mut id = 0;
    let mut parent: Option<Arc<Frame>> = None;
    let mut empty = Vec::new();
    while list.len() < boxes {
        id += 10;
        if rng.one_in(4) {
            parent = match rng.below(3) {
                0 => None,
                1 => Some(table(
                    None,
                    id,
                    [rng.below(header) as Mpt, rng.below(5) as Mpt],
                    true,
                )),
                _ => Some(block(None, id, |f| {
                    f.space = [spec(rng), spec(rng)];
                    f.edge = [border(rng.below(3) as Mpt, rng.one_in(2)); 2];
                    f.keep_next = strength(rng, 9);
                })),
            };
        }
        let together = strength(rng, 14);
        let kind = crate::flow::frame::FrameKind::Block;
        let frame = frame_of(kind, parent.as_ref(), id + 1, together, |f| {
            f.space = [spec(rng), spec(rng)];
            f.keep_next = strength(rng, 9);
            f.keep_previous = strength(rng, 12);
            if rng.one_in(25) {
                f.break_before = BreakTo::Page;
            }
        });
        if rng.one_in(8) {
            empty.push(frame);
            continue;
        }
        let height = 6 + rng.below(12) as Mpt;
        let count = 1 + rng.below(5) as u32;
        let first = list.len();
        lines(&mut list, &frame, count, height, (2, 2));
        if !empty.is_empty() {
            // The first line again, now with the empty blocks in front of it
            list.truncate(first);
            for line in 0..count {
                let few = crate::flow::frame::too_few_lines(line, count - line, 2, 2);
                let mut item =
                    BlockItem::new(Arc::clone(&frame), crate::flow::block::BoxContent::Empty);
                item.empty = std::mem::take(&mut empty);
                list.append(Elastic::rigid(height), 0..0, few, item);
            }
        }
    }
    list.finish(empty);
    list
}

/// Compares the breaker with exhaustive search. Returns how often it leaves
/// more room over than necessary.
fn compare(seed: u64, count: u32, header: u64, bodies: impl Fn(&mut Rng) -> Bodies) -> u32 {
    let mut rng = Rng(seed);
    let mut looser = 0;
    let none = Inserts::default();
    for n in 0..count {
        let list = random_with(&mut rng, 10, header);
        let bodies = bodies(&mut rng);
        let mut oracle = Oracle::new(&list, &none, &bodies);
        let solved = solve(&list, &bodies);
        let (cost, best) = (oracle.of(&solved.parts), oracle.rest(0, [(0, 0); 2], 0));
        let (found, ends) = (solved.ends(), oracle.ends());
        assert_eq!(
            cost.0, best.0,
            "seed {seed}, list {n}: {found:?}, not {ends:?}"
        );
        assert!(cost.1 >= best.1, "the oracle missed something");
        looser += u32::from(cost.1 > best.1);
    }
    looser
}

#[test]
fn no_constraint_is_broken_needlessly_on_equal_pages() {
    let looser = compare(42, 4_000, 9, |_| Bodies::of(&[60]));
    // The search looks at the last break of each kind only.
    assert!(looser < 4_000 / 20, "{looser} lists leave more room over");
}

/// Table headers up to the height of a page. Where one is not repeated, the part
/// can hold more than one that begins further on, but with the header.
#[test]
fn no_constraint_is_broken_needlessly_with_high_headers() {
    let looser = compare(60, 4_000, 60, |_| Bodies::of(&[60]));
    assert!(looser < 4_000 / 20, "{looser} lists leave more room over");
}

#[test]
fn pages_of_different_height_are_optimal() {
    let bodies = |rng: &mut Rng| {
        let heights: Vec<_> = (0..12).map(|_| 40 + rng.below(50) as Mpt).collect();
        Bodies {
            columns: 1,
            last: rng.one_in(3).then(|| 40 + rng.below(50) as Mpt),
            ..Bodies::of(&heights)
        }
    };
    let looser = compare(43, 4_000, 9, bodies);
    assert_eq!(looser, 0);
}

/// Breaks do not depend on how many boxes the source hands out at a time.
#[test]
fn breaks_do_not_depend_on_loading() {
    let mut rng = Rng(77);
    for _ in 0..100 {
        let list = random(&mut rng, 150);
        let bodies = Bodies::of(&[90, 60, 75]);
        let whole = solve(&list, &bodies);
        for chunk in [1, 7] {
            let parts = solve_in(&list, &mut Inserts::default(), &bodies, chunk);
            assert_eq!(parts.parts, whole.parts);
            assert_eq!(parts.faults, whole.faults);
        }
    }
}

/// With 150 boxes more than eight parts are open at times, and the breaker
/// settles for the best way so far. In these lists that costs no constraint.
#[test]
fn the_window_breaks_no_constraint() {
    let mut rng = Rng(7);
    let none = Inserts::default();
    for n in 0..60 {
        let list = random(&mut rng, 150);
        let bodies = Bodies::of(if n % 2 == 0 {
            &[90]
        } else {
            &[90, 70, 110, 90]
        });
        let solved = solve(&list, &bodies);
        let mut oracle = Oracle::new(&list, &none, &bodies);
        let (cost, best) = (oracle.of(&solved.parts), oracle.rest(0, [(0, 0); 2], 0));
        let hard: (&Hard, &Hard) = (&cost.0, &best.0);
        assert_eq!(hard.0, hard.1, "list {n}");
    }
}

/// The work grows with the number of boxes, not faster.
#[test]
fn breaking_takes_linear_work() {
    let looks = |boxes| {
        let list = random(&mut Rng(3), boxes);
        [Bodies::of(&[90]), Bodies::of(&[90, 60, 75, 90])]
            .map(|bodies| solve_in(&list, &mut Inserts::default(), &bodies, 16).looks)
    };
    let (one, four) = (looks(2_000), looks(8_000));
    for (one, four) in one.into_iter().zip(four) {
        assert!(
            four < 5 * one,
            "{one} looks, {four} for four times the boxes"
        );
    }
}

/// 1 and 2 fit one page if the space between them shrinks, which is better than
/// a break after 1. From then on every page holds one box, whether it is one
/// page further on or not. The two ways are one again after 2; if both stayed
/// open because one is on an odd page, every box would be looked at twice.
#[test]
fn ways_that_differ_by_a_page_meet_again() {
    let one = keep(KeepStrength::Integer(1));
    let solved = |min, count| {
        let mut list = List::new();
        let spaced = block(None, 2, |f| {
            f.space[0].len = Elastic {
                min,
                opt: 9,
                max: 9,
            };
        });
        let first = block(None, 1, |f| f.keep_next = one);
        push(&mut list, &first, 30, 0, false);
        push(&mut list, &spaced, 30, 0, false);
        for id in 3..=count {
            let next = block(None, id, |f| f.keep_next = one);
            push(&mut list, &next, 60, 0, false);
        }
        list.finish(Vec::new());
        // The pages of this test have two classes, odd and even.
        solve(&list, &Bodies::of(&[60]))
    };
    assert!(solved(0, 30).ends().into_iter().eq(2..=30));
    assert!(solved(9, 30).ends().into_iter().eq(1..=30));
    let more = |count| solved(0, count).looks.abs_diff(solved(9, count).looks);
    // Fewer than eight parts, so that the window does not end one of the ways
    assert_eq!(more(5), more(8));
}
