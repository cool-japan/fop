//! Joints that follow from frames: spaces, borders, headers, keeps and breaks

use super::support::*;
use crate::flow::axes::Axes;
use crate::flow::block::{BlockItem, BoxContent};
use crate::flow::element::{BreakTo, Elastic, List, Tally};
use crate::flow::frame::{
    between, resolve_spaces, too_few_lines, Case, Edge, Frame, FrameKind, MarkKind, Repeat,
    SpaceSpec,
};
use crate::flow::Mpt;
use fop_core::style::{Keep, KeepStrength};
use std::sync::Arc;

const REFERENCE: FrameKind = FrameKind::Reference(Axes {
    mode: fop_core::style::WritingMode::LrTb,
    turns: 0,
});

/// The optimum of the three lengths of the joint between two frames
fn lens(
    previous: Option<&Arc<Frame>>,
    empty: &[Arc<Frame>],
    next: Option<&Arc<Frame>>,
) -> [Mpt; 3] {
    let joint = between(previous.map(|f| &**f), empty, next.map(|f| &**f)).joint(false);
    [joint.none, joint.before, joint.after].map(|len| len.opt)
}

/// `block/space-conditionality` of the corpus: 12pt lines, first with 40pt
/// before it, then 10 on a parent and 15 on its child, then a forced break and
/// 40 that are retained.
#[test]
fn space_conditionality() {
    let first = block(None, 1, |f| f.space[0] = space(40));
    let parent = block(None, 2, |f| f.space[0] = space(10));
    let nested = block(Some(&parent), 3, |f| f.space[0] = space(15));
    let third = block(None, 4, |f| {
        f.break_before = BreakTo::Page;
        f.space[0] = retained(40);
    });
    let mut list = List::new();
    for frame in [&first, &nested, &third] {
        push(&mut list, frame, 12, 0, false);
    }
    list.finish(Vec::new());

    let joint = |j: usize| list.joint(j).copied().expect("test: joint");
    assert_eq!(joint(0).after.opt, 0);
    assert_eq!(lens(Some(&first), &[], Some(&nested)), [15, 0, 0]);
    assert_eq!((joint(2).before.opt, joint(2).after.opt), (0, 40));

    let solved = solve(&list, &Bodies::of(&[160]));
    assert_eq!(solved.ends(), [2, 3]);
    // FIRST at 0, NESTED at 12 + 15, THIRD at 40 on its page
    assert_eq!(list.extent(0, 1).opt + joint(1).none.opt, 27);
    assert_eq!(list.extent(2, 3).opt, 40 + 12);
}

#[test]
fn spaces_are_resolved_by_precedence_then_optimum() {
    let spec = |min, opt, max, precedence| SpaceSpec {
        len: Elastic { min, opt, max },
        precedence,
        retain: false,
    };
    let elastic = |min, opt, max| Elastic { min, opt, max };
    let inside = |run: &[SpaceSpec]| resolve_spaces(run, false, false);
    // The highest precedence wins, however short its space is.
    assert_eq!(
        inside(&[spec(9, 9, 9, Some(1)), spec(2, 3, 4, Some(5))]),
        elastic(2, 3, 4)
    );
    // Then the largest optimum
    assert_eq!(
        inside(&[spec(1, 6, 7, Some(0)), spec(2, 5, 9, Some(0))]),
        elastic(1, 6, 7)
    );
    // Then the greatest minimum and the least maximum
    assert_eq!(
        inside(&[spec(1, 6, 7, Some(0)), spec(4, 6, 9, Some(0))]),
        elastic(4, 6, 7)
    );
    // Forced spaces suppress the others and add up.
    assert_eq!(
        inside(&[
            spec(1, 2, 3, None),
            spec(50, 50, 50, Some(9)),
            spec(4, 5, 6, None)
        ]),
        elastic(5, 7, 9)
    );
    assert_eq!(inside(&[]), Elastic::ZERO);
}

#[test]
fn spaces_vanish_at_the_ends_of_a_reference_area() {
    let run = [space(8), retained(0), space(7), retained(5), space(6)];
    let len = |leading, trailing| resolve_spaces(&run, leading, trailing).opt;
    assert_eq!(len(false, false), 8);
    // The retained space of length zero does not protect the 7 after it.
    assert_eq!(len(true, false), 6);
    assert_eq!(len(false, true), 8);
    assert_eq!(len(true, true), 5);
    assert_eq!(
        resolve_spaces(&[space(8), space(7)], true, false),
        Elastic::ZERO
    );
}

/// 4.2.5, rule 3d
#[test]
fn the_spaces_of_an_empty_block_meet_those_around_it() {
    let ten = |id| block(None, id, |f| f.space = [space(10); 2]);
    let (a, b) = (ten(1), ten(3));
    assert_eq!(lens(Some(&a), &[ten(2)], Some(&b)), [10, 0, 0]);
    // Several of them, one inside of another
    let outer = block(None, 4, |f| f.space = [space(12), space(3)]);
    let inner = block(Some(&outer), 5, |f| f.space = [space(4), space(14)]);
    assert_eq!(lens(Some(&a), &[ten(2), inner], Some(&b)), [14, 0, 0]);
    // A forced space of the empty block suppresses the others.
    let forced = block(None, 6, |f| {
        f.space[0] = SpaceSpec {
            precedence: None,
            ..space(4)
        };
    });
    assert_eq!(lens(Some(&a), &[forced], Some(&b)), [4, 0, 0]);
    // Inside of a border they do not meet those outside.
    let boxed = block(None, 7, |f| {
        f.space[0] = space(10);
        f.edge[0] = border(2, false);
    });
    let empty = block(Some(&boxed), 8, |f| f.space[0] = space(9));
    let child = block(Some(&boxed), 9, |f| f.space[0] = space(5));
    assert_eq!(
        lens(Some(&a), &[empty], Some(&child)),
        [10 + 2 + 9, 0, 2 + 9]
    );
}

#[test]
fn an_empty_block_can_be_on_either_side_of_a_break() {
    let keep_next = |id, strength| block(None, id, |f| f.keep_next = keep(strength));
    let plain = |id| block(None, id, |_| {});
    let always = Tally::of(KeepStrength::Always);
    let page = |a: &Arc<Frame>, e: &Arc<Frame>, b: &Arc<Frame>| {
        let empty = [Arc::clone(e)];
        between(Some(a), &empty, Some(b)).joint(false).cost.page
    };
    // The heading stays with the empty block, which may leave the next one.
    let heading = keep_next(1, KeepStrength::Always);
    assert_eq!(page(&heading, &plain(2), &plain(3)), Tally::FREE);
    // Both places cost something: the cheaper one counts.
    let weak = keep_next(2, KeepStrength::Integer(3));
    let three = Tally::of(KeepStrength::Integer(3));
    assert_eq!(page(&heading, &weak, &plain(3)), three);
    assert_eq!(
        page(&heading, &keep_next(2, KeepStrength::Always), &plain(3)),
        always
    );

    // The space goes with the side on which its block is: before the empty
    // block at equal cost, after it if the block before has to stay with it.
    let spaced = [block(None, 2, |f| f.space = [retained(4), retained(5)])];
    assert_eq!(lens(Some(&plain(1)), &spaced, Some(&plain(3))), [5, 0, 5]);
    assert_eq!(lens(Some(&heading), &spaced, Some(&plain(3))), [5, 5, 0]);
}

#[test]
fn breaks_come_from_the_frames_that_end_and_begin() {
    let after = block(None, 1, |f| f.break_after = BreakTo::OddPage);
    let before = |to| block(None, 2, |f| f.break_before = to);
    let forced = |a: Option<&Arc<Frame>>, e: &[Arc<Frame>], b: Option<&Arc<Frame>>| {
        let between = between(a.map(|f| &**f), e, b.map(|f| &**f));
        (between.joint(false).cost.forced, between.forced_breaks())
    };
    let page = before(BreakTo::Page);
    assert_eq!(forced(None, &[], Some(&page)), (BreakTo::Page, 1));
    assert_eq!(
        forced(Some(&after), &[], Some(&page)),
        (BreakTo::OddPage, 1)
    );
    let even = before(BreakTo::EvenPage);
    assert_eq!(
        forced(Some(&after), &[], Some(&even)),
        (BreakTo::EvenPage, 1)
    );
    // Nothing follows at the end of the flow.
    assert_eq!(forced(Some(&after), &[], None).0, BreakTo::None);
    // An empty block between two breaks needs a page.
    let plain = block(None, 3, |_| {});
    assert_eq!(forced(Some(&after), &[plain], Some(&page)).1, 2);
}

/// 4.3.1: spaces at the edges of a reference-area are dropped although the part
/// goes on; 4.2.5: they do not meet those outside of it.
#[test]
fn a_container_is_a_fence() {
    let before = block(None, 1, |f| f.space[1] = space(6));
    let container = |edge: Mpt, retain| {
        frame_of(REFERENCE, None, 2, Keep::default(), |f| {
            f.space = [space(10), space(11)];
            f.edge = [border(edge, retain); 2];
        })
    };
    let child = |parent: &Arc<Frame>| block(Some(parent), 3, |f| f.space = [space(30); 2]);
    let after = block(None, 4, |f| f.space[0] = space(12));
    for (edge, retain, at_break) in [(0, false, 0), (2, false, 0), (2, true, 2)] {
        let child = child(&container(edge, retain));
        // max(6, 10), the border; the 30 of the first child are dropped.
        assert_eq!(lens(Some(&before), &[], Some(&child)), [10 + edge, 0, edge]);
        // The 30 of the last child are dropped, then the border, max(11, 12).
        assert_eq!(lens(Some(&child), &[], Some(&after)), [edge + 12, edge, 0]);
        // Broken inside: its border is outside of the area whose start drops
        // the space.
        let second = block(child.parent.as_ref(), 5, |f| f.space[0] = space(30));
        assert_eq!(
            lens(Some(&child), &[], Some(&second)),
            [30, at_break, at_break]
        );
    }
    // The border of a block does not start a reference-area.
    let parent = block(None, 2, |f| f.edge = [border(2, true); 2]);
    let (a, b) = (
        child(&parent),
        block(Some(&parent), 5, |f| f.space[0] = space(20)),
    );
    assert_eq!(lens(Some(&a), &[], Some(&b)), [30, 30 + 2, 2 + 20]);
}

fn rows(count: u32, height: Mpt) -> List<BlockItem> {
    let mut list = List::new();
    for row in 0..count {
        push(&mut list, &block(None, 900 + row, |_| {}), height, 0, false);
    }
    list.finish(Vec::new());
    list
}

pub fn table(parent: Option<&Arc<Frame>>, id: u32, lens: [Mpt; 2], at_breaks: bool) -> Arc<Frame> {
    frame_of(FrameKind::Table, parent, id, Keep::default(), |f| {
        f.repeat = lens.map(|len| {
            (len > 0).then(|| {
                Arc::new(Repeat {
                    changes: None,
                    content: rows(1, len),
                    len,
                    at_breaks,
                    gap: 0,
                })
            })
        });
        f.edge = [border(1, true); 2];
        f.space = [space(8); 2];
    })
}

/// The first header stands after the border of the table, the footer before it;
/// both come again at breaks inside of the table.
#[test]
fn headers_and_footers_belong_to_the_joints() {
    let (before, after) = (block(None, 1, |_| {}), block(None, 9, |_| {}));
    for (at_breaks, again) in [(true, [12, 5]), (false, [0, 0])] {
        let table = table(None, 2, [12, 5], at_breaks);
        let row = |id| {
            frame_of(
                FrameKind::RowGroup,
                Some(&table),
                id,
                Keep::default(),
                |_| {},
            )
        };
        let (one, two) = (row(3), row(4));
        assert_eq!(
            lens(Some(&before), &[], Some(&one)),
            [8 + 1 + 12, 0, 1 + 12],
            "the space before the table is dropped at the start of a page"
        );
        assert_eq!(
            lens(Some(&one), &[], Some(&two)),
            [0, again[1] + 1, 1 + again[0]]
        );
        assert_eq!(lens(Some(&two), &[], Some(&after)), [5 + 1 + 8, 5 + 1, 0]);
        let joint = between(Some(&one), &[], Some(&two)).joint(false);
        assert_eq!(joint.repeated, [again[1], again[0]].map(Elastic::rigid));
        // Header and footer at the ends of the table are not repeated ones.
        let first = between(Some(&before), &[], Some(&one)).joint(false);
        assert_eq!(first.repeated, [Elastic::ZERO; 2]);
    }
}

#[test]
fn keeps_of_all_frames_at_a_joint_count() {
    let integer = |n| keep(KeepStrength::Integer(n));
    let outer = frame_of(FrameKind::Block, None, 1, integer(2), |_| {});
    let heading = block(Some(&outer), 2, |f| f.keep_next = ALWAYS);
    let inner = block(Some(&heading), 3, |f| f.keep_next = integer(7));
    let next = block(Some(&outer), 4, |f| {
        f.keep_previous = Keep {
            within_page: KeepStrength::Integer(7),
            ..Keep::default()
        };
    });
    let cost = between(Some(&inner), &[], Some(&next)).joint(false).cost;
    let sum = |keeps: &[KeepStrength]| {
        let tallies = keeps.iter().map(|&k| Tally::of(k));
        tallies.fold(Tally::FREE, |a, b| a + b)
    };
    use KeepStrength::{Always, Integer};
    assert_eq!(cost.column, sum(&[Always, Integer(7), Integer(2)]));
    assert_eq!(
        cost.page,
        sum(&[Always, Integer(7), Integer(7), Integer(2)])
    );
}

/// Blocks do not keep the lines of their paragraphs together, inlines do.
#[test]
fn lines_see_the_keeps_of_inlines_only() {
    let paragraph = frame_of(FrameKind::Block, None, 1, ALWAYS, |_| {});
    let within_line = Keep {
        within_line: KeepStrength::Integer(4),
        within_column: KeepStrength::Always,
        within_page: KeepStrength::Always,
    };
    let inline = |parent, id| frame_of(FrameKind::Inline, Some(parent), id, within_line, |_| {});
    let outer = inline(&paragraph, 2);
    let inner = inline(&outer, 3);
    let four = Tally::of(KeepStrength::Integer(4));
    assert_eq!(outer.keep_together, [four; 2]);
    assert_eq!(inner.keep_together, [four + four; 2]);
}

/// The border, the spaces and the keeps of a block act in the
/// block-progression-direction. The lines in it know nothing of them.
#[test]
fn lines_do_not_see_the_block_around_them() {
    let paragraph = frame_of(FrameKind::Block, None, 1, ALWAYS, |f| {
        f.edge = [border(7, true); 2];
        f.space = [retained(30); 2];
    });
    let inline = |parent, id, edge| {
        frame_of(FrameKind::Inline, Some(parent), id, Keep::default(), |f| {
            f.edge = [border(edge, true); 2];
        })
    };
    let text = inline(&paragraph, 2, 0);
    let link = inline(&text, 3, 4);
    assert_eq!((text.depth, link.depth), (0, 1));
    assert_eq!(lens(None, &[], Some(&text)), [0; 3]);
    assert_eq!(lens(Some(&text), &[], Some(&link)), [4, 0, 4]);
    assert_eq!(lens(Some(&link), &[], Some(&link)), [0, 4, 4]);
    assert_eq!(lens(Some(&link), &[], None), [4, 4, 0]);
    let joint = between(Some(&link), &[], Some(&link)).joint(false);
    assert!(joint.cost.column.is_free());
    let mut marks = 0;
    let len = between(Some(&link), &[], Some(&link)).place(
        Case::After,
        true,
        |s| s.opt,
        |mark| marks += mark.frame.id.0,
    );
    assert_eq!((len, marks), (4, 3), "the border of the link only");

    // A block in an inline belongs to the block around them.
    let inner = block(Some(&link), 4, |f| f.space[0] = space(5));
    assert_eq!((inner.depth, inner.broken_len(0)), (1, 7));
    assert_eq!(inner.keep_together, paragraph.keep_together);
    assert_eq!(
        lens(Some(&paragraph), &[], Some(&inner)),
        [5, 7, 7 + 5],
        "after the border the space is not at the start of the page"
    );
}

/// A chain of frames of random kinds; `width` tells the copies apart.
fn chain(rng: &mut Rng, depth: u32, width: Mpt) -> Vec<Arc<Frame>> {
    let mut frames: Vec<Arc<Frame>> = Vec::new();
    for id in 0..depth {
        let kind = match rng.below(4) {
            0 => REFERENCE,
            1 => FrameKind::Table,
            _ => FrameKind::Block,
        };
        let mut edge = || Edge {
            border: rng.below(3) as Mpt,
            padding: rng.below(3) as Mpt,
            retain_border: rng.one_in(2),
            retain_padding: rng.one_in(2),
        };
        let edge = [edge(), edge()];
        let mut space = || SpaceSpec {
            len: Elastic::rigid(rng.below(20) as Mpt),
            precedence: (!rng.one_in(5)).then_some(0),
            retain: rng.one_in(3),
        };
        let space = [space(), space()];
        let mut repeat = || {
            let is_table = kind == FrameKind::Table && rng.one_in(2);
            is_table.then(|| {
                Arc::new(Repeat {
                    changes: None,
                    content: List::new(),
                    len: 1 + rng.below(9) as Mpt,
                    at_breaks: rng.one_in(2),
                    gap: 0,
                })
            })
        };
        let repeat = [repeat(), repeat()];
        let frame = frame_of(kind, frames.last(), id, Keep::default(), |f| {
            f.edge = edge;
            f.space = space;
            f.repeat = repeat;
            f.inline = 0..width;
        });
        frames.push(frame);
    }
    frames
}

/// What the joint says and what the areas are placed by is the same, although
/// the joint uses sums that are stored in the frames.
#[test]
fn places_agree_with_joints() {
    let mut rng = Rng(11);
    for _ in 0..3_000 {
        let depth = 1 + rng.below(6) as u32;
        let chain = chain(&mut rng, depth, 100);
        let common = &chain[rng.below(u64::from(depth)) as usize];
        let sibling = |id, rng: &mut Rng| {
            let len = rng.below(20) as Mpt;
            block(Some(common), id, |f| f.space = [retained(len), space(len)])
        };
        let next = sibling(80, &mut rng);
        let empty: Vec<_> = (0..rng.below(3) as u32)
            .map(|n| sibling(81 + n, &mut rng))
            .collect();
        let between = between(chain.last().map(|f| &**f), &empty, Some(&next));
        let joint = between.joint(false);
        for (case, len) in [
            (Case::None, joint.none),
            (Case::Before, joint.before),
            (Case::After, joint.after),
        ] {
            let place = |repeat| between.place(case, repeat, |space| space.opt, |_| {});
            assert_eq!(place(true), len.opt, "{case:?}");
            let repeated = match case {
                Case::None => 0,
                Case::Before => joint.repeated[0].opt,
                Case::After => joint.repeated[1].opt,
            };
            assert_eq!(place(false), len.opt - repeated, "{case:?}");
        }
    }
}

/// After a change of width the open frames are made again. The block goes on:
/// its space, its first border and its markers do not come a second time.
#[test]
fn frames_made_again_give_the_same_joint() {
    let mut rng = Rng(5);
    for _ in 0..500 {
        let seed = rng.below(1 << 40) + 1;
        let [old, new] = [100, 250].map(|width| chain(&mut Rng(seed), 5, width));
        assert_ne!(old[4].inline, new[4].inline);
        for depth in 0..5 {
            let same = between(Some(&old[4]), &[], Some(&old[depth]));
            let again = between(Some(&old[4]), &[], Some(&new[depth]));
            assert_eq!(same.joint(false), again.joint(false));
            assert_eq!(again.closing().len(), 4 - depth);
            assert!(again.opening().is_empty());
            let common = again.common().expect("test: a common frame");
            assert_eq!(common.inline, 0..250, "that of the new width");
        }
    }
}

#[test]
fn marks_are_at_the_edges_after_resolved_spaces() {
    // P has a border of 2 and 10 before it, its child 15 inside of the border.
    let parent = block(None, 1, |f| {
        f.space[0] = space(10);
        f.edge = [border(2, true); 2];
    });
    let child = block(Some(&parent), 2, |f| f.space[0] = space(15));
    let table = table(Some(&parent), 3, [12, 0], true);
    let row = block(Some(&table), 4, |_| {});
    let before = block(None, 5, |f| f.space[1] = space(11));
    let marks = |between: crate::flow::frame::Between<'_>, case| {
        let mut marks = Vec::new();
        let len = between.place(
            case,
            true,
            |s| s.opt,
            |m| {
                marks.push((m.frame.id.0, m.side, m.kind, m.at));
            },
        );
        (marks, len)
    };
    use MarkKind::{Edge, Repeat};
    // max(11, 10), border 2, 15, and there the child without a border
    assert_eq!(
        marks(between(Some(&before), &[], Some(&child)), Case::None),
        (
            vec![(5, 1, Edge, 0), (1, 0, Edge, 11), (2, 0, Edge, 28)],
            28
        )
    );
    // A break inside of the table: both retained borders, then the header
    assert_eq!(
        marks(between(Some(&row), &[], Some(&row)), Case::After),
        (
            vec![(1, 0, Edge, 0), (3, 0, Edge, 2), (3, 0, Repeat, 3)],
            15
        )
    );
    // The after edge is the outer side of the border.
    assert_eq!(
        marks(between(Some(&row), &[], Some(&row)), Case::Before),
        (vec![(3, 1, Edge, 1), (1, 1, Edge, 3)], 3)
    );
}

/// Empty blocks at the end of a bordered block keep their space inside.
#[test]
fn empty_blocks_at_the_end_count() {
    let parent = block(None, 1, |f| f.edge = [border(2, false); 2]);
    let child = |id, after| block(Some(&parent), id, |f| f.space[1] = space(after));
    let mut list = List::new();
    push(&mut list, &child(2, 4), 20, 0, false);
    list.finish(vec![child(3, 9)]);
    assert_eq!(list.extent(0, 1).opt, 2 + 20 + 9 + 2);
    let again = list.between(1).expect("test: the end").joint(false);
    assert_eq!(Some(&again), list.joint(1));
}

#[test]
fn too_few_lines_on_either_side() {
    // 5 lines, orphans 2, widows 3
    let few: Vec<_> = (0..=5).filter(|&n| too_few_lines(n, 5 - n, 2, 3)).collect();
    assert_eq!(few, [1, 3, 4]);
}

#[test]
fn an_item_without_content_is_a_box() {
    let frame = block(None, 1, |f| f.edge = [border(3, false); 2]);
    let mut list = List::new();
    let item = BlockItem::new(frame, BoxContent::Empty);
    list.append(Elastic::ZERO, 0..0, false, item);
    list.finish(Vec::new());
    assert_eq!(list.extent(0, 1).opt, 6);
}
