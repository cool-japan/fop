//! Side floats: where they are, and what they leave for lines and blocks beside them
//!
//! A float stands at the start or the end of the nearest reference-area around it (7.19.2),
//! as high as possible and as far to its side as possible (CSS2 9.5.1). Places along the
//! lines count from the start edge of that area. Those of floats with `float="inside"` or
//! `outside` depend on the page, so that there are two of them: for a page that is bound at
//! its start edge or at none, and for one that is bound at its end edge.

use super::viewport::{Viewport, Within};
use super::Anchor;
use crate::flow::frame::FrameId;
use crate::flow::inline::breaker::Inset;
use crate::flow::Mpt;
use fop_core::style::{Clear, Float, IntrusionDisplace};
use std::sync::Arc;

/// A float with its place at the box that it is painted with
#[derive(Clone, Debug)]
pub struct Floated {
    /// Its content; its size is that of the float
    pub viewport: Arc<Viewport>,
    /// Where it begins, from the start edge of its reference-area: on a page that is bound at
    /// its start edge, and on one that is bound at its end edge
    pub start: [Mpt; 2],
    /// How far its top is below that of the box
    pub down: Mpt,
    /// Its ids
    pub anchors: Vec<Anchor>,
    /// The reference-area; `None` is the outermost one of the list
    pub within: Option<Within>,
    /// The container that has to be high enough for it, if there is one
    pub container: Option<FrameId>,
}

/// What floats do with a box
#[derive(Clone, Debug, Default)]
pub struct Beside {
    /// The room that is added in front of the box. If a part begins there, it comes from
    /// floats of the box itself: beside others, the box would have been made again.
    pub extra: Mpt,
    /// How much of this room is in front of the blocks that begin with the box, the outermost
    /// one first. Those that are not here have none.
    pub pushed: Vec<(FrameId, Mpt)>,
    /// The floats that are painted with it
    pub floats: Vec<Floated>,
}

/// A side float in its reference-area
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Active {
    pub float: Float,
    /// See [`Floated::start`].
    pub start: [Mpt; 2],
    pub width: Mpt,
    pub top: Mpt,
    pub bottom: Mpt,
    /// Whether it has no box yet
    pub is_laid: bool,
    /// The blocks that have lines beside it
    pub blocks: Vec<FrameId>,
}

/// The page is bound at its start edge or at no edge, or at its end edge.
const BOUND: [bool; 2] = [false, true];

/// Whether a float is at the start edge
fn is_at_start(float: Float, bound_at_end: bool) -> bool {
    match float {
        Float::End | Float::Right => false,
        Float::Inside => !bound_at_end,
        Float::Outside => bound_at_end,
        _ => true,
    }
}

impl Active {
    /// Whether its place depends on the page: it changes its side, or is beside one that does.
    pub fn is_turning(&self) -> bool {
        self.start[0] != self.start[1] || matches!(self.float, Float::Inside | Float::Outside)
    }

    fn reaches(&self, top: Mpt, bottom: Mpt) -> bool {
        self.top < bottom && self.bottom > top
    }

    /// Whether an object with this `clear` has to be below it (7.19.1)
    pub fn is_cleared_by(&self, clear: Clear) -> bool {
        match clear {
            Clear::None => false,
            Clear::Both => true,
            Clear::Start | Clear::Left => matches!(self.float, Float::Start | Float::Left),
            Clear::End | Clear::Right => matches!(self.float, Float::End | Float::Right),
            Clear::Inside => self.float == Float::Inside,
            Clear::Outside => self.float == Float::Outside,
        }
    }
}

/// A block with the places where its content begins and ends
#[derive(Clone, Debug)]
pub(super) struct Column {
    pub block: FrameId,
    pub start: Mpt,
    pub end: Mpt,
}

/// The lowest end of some floats
pub(super) fn bottom(floats: &[Active]) -> Option<Mpt> {
    floats.iter().map(|float| float.bottom).max()
}

/// How far floats between two heights reach into an area of a width: from its start and
/// from its end
fn taken(floats: &[Active], [top, bottom]: [Mpt; 2], width: Mpt, bound_at_end: bool) -> [Mpt; 2] {
    let mut taken = [0; 2];
    for float in floats.iter().filter(|float| float.reaches(top, bottom)) {
        let start = float.start[usize::from(bound_at_end)];
        if is_at_start(float.float, bound_at_end) {
            taken[0] = taken[0].max(start + float.width);
        } else {
            taken[1] = taken[1].max(width - start);
        }
    }
    taken
}

/// Finds the place of another float in an area of this width: the highest one from `top` on
/// where it has room between those that are there, or no other is beside it.
pub(super) fn place(
    floats: &[Active],
    (float, clear): (Float, Clear),
    [width, height]: [Mpt; 2],
    top: Mpt,
    area: Mpt,
) -> Active {
    // It is not above an earlier one (rule 5).
    let before = floats.iter().map(|float| float.top);
    let cleared = floats.iter().filter(|other| other.is_cleared_by(clear));
    let top = before
        .chain(cleared.map(|other| other.bottom))
        .fold(top, Mpt::max);
    let mut tops: Vec<Mpt> = floats.iter().map(|float| float.bottom).collect();
    tops.retain(|&bottom| bottom > top);
    tops.push(top);
    tops.sort_unstable();
    let sides = |top: Mpt| {
        // One without a height has a place as well.
        let ends = [top, top + height.max(1)];
        BOUND.map(|bound_at_end| taken(floats, ends, area, bound_at_end))
    };
    let fits = |top: &Mpt| {
        let is_alone = |[start, end]: [Mpt; 2]| start == 0 && end == 0;
        let has_room = |[start, end]: [Mpt; 2]| start + width + end <= area;
        sides(*top)
            .into_iter()
            .all(|taken| is_alone(taken) || has_room(taken))
    };
    let lowest = tops.last().copied().unwrap_or(top);
    let top = tops.into_iter().find(fits).unwrap_or(lowest);
    let [first, second] = sides(top);
    let start = |[start, end]: [Mpt; 2], bound_at_end: bool| {
        if is_at_start(float, bound_at_end) {
            start
        } else {
            area - end - width
        }
    };
    Active {
        float,
        start: [start(first, false), start(second, true)],
        width,
        top,
        bottom: top + height,
        is_laid: true,
        blocks: Vec::new(),
    }
}

/// How far floats between two heights push the edges of what the last of `columns` holds.
/// The others are the blocks around it in the same reference-area, whose width is `area`.
pub(super) fn displacement(
    floats: &[Active],
    ends: [Mpt; 2],
    columns: &[Column],
    keeps_offsets: bool,
    (area, bound_at_end): (Mpt, bool),
) -> [Mpt; 2] {
    let Some((own, around)) = columns.split_last() else {
        return [0; 2];
    };
    let mut found = [0; 2];
    for float in floats.iter().filter(|f| f.reaches(ends[0], ends[1])) {
        let one = std::slice::from_ref(float);
        let taken = taken(one, ends, area, bound_at_end);
        let mut push = |column: &Column| {
            found[0] = found[0].max(taken[0] - column.start);
            found[1] = found[1].max(taken[1] - (area - column.end));
        };
        push(own);
        if keeps_offsets {
            let others = around.iter().filter(|c| float.blocks.contains(&c.block));
            others.for_each(&mut push);
        }
    }
    found
}

/// The same for a line, for both kinds of pages
pub(super) fn inset(
    floats: &[Active],
    ends: [Mpt; 2],
    columns: &[Column],
    displace: IntrusionDisplace,
    area: Mpt,
) -> Inset {
    if displace == IntrusionDisplace::None {
        return Inset::default();
    }
    let keeps_offsets = displace == IntrusionDisplace::Indent;
    let [first, second] =
        BOUND.map(|bound| displacement(floats, ends, columns, keeps_offsets, (area, bound)));
    Inset {
        start: [first[0], second[0]],
        // The line has the same text on both kinds of pages.
        both: (first[0] + first[1]).max(second[0] + second[1]),
    }
}

/// The end of the float that ends first below a height, among those between two heights
pub(super) fn next_end(floats: &[Active], [top, bottom]: [Mpt; 2]) -> Option<Mpt> {
    let beside = floats.iter().filter(|float| float.reaches(top, bottom));
    beside.map(|float| float.bottom).min()
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: (Float, Clear) = (Float::Start, Clear::None);
    const END: (Float, Clear) = (Float::End, Clear::None);

    /// Places floats of these sizes from the top on in an area that is 100 wide. Gives
    /// where they begin and their tops.
    fn placed(given: &[((Float, Clear), [Mpt; 2])]) -> Vec<([Mpt; 2], Mpt)> {
        let mut floats = Vec::new();
        for &(kind, size) in given {
            let float = place(&floats, kind, size, 0, 100);
            floats.push(float);
        }
        let places = floats.iter().map(|float| (float.start, float.top));
        places.collect()
    }

    #[test]
    fn floats_stand_side_by_side_as_long_as_there_is_room() {
        let floats = placed(&[
            (START, [40, 30]),
            (START, [40, 10]),
            // 20 are left up to the height 10, and 60 below.
            (END, [30, 5]),
            // It is not above the one before.
            (END, [20, 5]),
            // Wider than the area: below all others
            (START, [120, 5]),
        ]);
        let expected = [
            ([0, 0], 0),
            ([40, 40], 0),
            ([70, 70], 10),
            ([50, 50], 10),
            ([0, 0], 30),
        ];
        assert_eq!(floats, expected);
    }

    #[test]
    fn a_float_can_clear_others() {
        let clear = |clear| (Float::Start, clear);
        let floats = placed(&[
            (START, [20, 30]),
            (END, [20, 50]),
            (clear(Clear::End), [10, 5]),
            (clear(Clear::Start), [10, 5]),
            (clear(Clear::Inside), [10, 5]),
        ]);
        let tops: Vec<Mpt> = floats.iter().map(|float| float.1).collect();
        assert_eq!(tops, [0, 0, 50, 55, 55]);
    }

    /// On a page that is bound at its end edge, `inside` is there and `outside` at the start.
    #[test]
    fn floats_inside_and_outside() {
        let inside = (Float::Inside, Clear::None);
        let outside = (Float::Outside, Clear::None);
        let floats = placed(&[(inside, [30, 10]), (outside, [20, 10]), (START, [5, 5])]);
        assert_eq!(floats, [([0, 70], 0), ([80, 0], 0), ([30, 20], 0)]);
        let float = place(&[], inside, [30, 10], 0, 100);
        let column = Column {
            block: FrameId(1),
            start: 10,
            end: 95,
        };
        let inset = inset(&[float], [0, 5], &[column], IntrusionDisplace::Line, 100);
        // 20 from 10 to 30, or 25 from 70 to 95
        let expected = Inset {
            start: [20, 0],
            both: 25,
        };
        assert_eq!(inset, expected);
    }

    /// A line in a block that is indented by 20 is pushed by 10 only by a float of 30, or
    /// by 30 with `indent` if lines at 0 are beside the float as well.
    #[test]
    fn offsets_can_be_kept() {
        let mut float = place(&[], START, [30, 10], 0, 100);
        float.blocks.push(FrameId(1));
        let column = |id, start| Column {
            block: FrameId(id),
            start,
            end: 100,
        };
        let columns = [column(1, 0), column(2, 20)];
        let of = |displace, ends| {
            let floats = std::slice::from_ref(&float);
            inset(floats, ends, &columns, displace, 100).both
        };
        assert_eq!(of(IntrusionDisplace::Line, [5, 15]), 10);
        assert_eq!(of(IntrusionDisplace::Indent, [5, 15]), 30);
        assert_eq!(of(IntrusionDisplace::None, [5, 15]), 0);
        assert_eq!(of(IntrusionDisplace::Indent, [10, 15]), 0);
    }
}
