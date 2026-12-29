//! The footnotes or before-floats of one page, one below the other

use super::inserts::{InsertKind, InsertRange, Series};
use crate::flow::block::source::distance;
use crate::flow::Mpt;
use std::ops::Range;

/// A footnote or before-float, or the part of it that is on a page
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stacked {
    /// The number of the insert
    pub number: u32,
    /// The boxes of it that are on the page
    pub joints: Range<usize>,
    /// Where it begins below the top of the stack
    pub at: Mpt,
}

/// All of one kind on a page, with the separator between them and the text
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stack {
    /// From the top to the bottom
    pub parts: Vec<Stacked>,
    /// Where the separator begins below the top
    pub separator: Mpt,
    /// The height of all
    pub height: Mpt,
}

impl Stack {
    /// Puts the inserts of a page below each other.
    ///
    /// They are numbered in the order in which the boxes cite them. This is not that of the
    /// document if cells side by side cite some. On the page they are in the order of the
    /// document, but one that goes on from the page before is always the first one, and one
    /// that goes on on the next page the last one.
    #[must_use]
    pub fn new(kind: InsertKind, series: &Series, range: InsertRange) -> Self {
        let InsertRange { from, to } = range;
        if from == to {
            // Also if one of them goes on on a later page
            return Self::default();
        }
        let mut parts = Vec::new();
        for number in from.0..to.0 + u32::from(to.1 > 0) {
            let start = if number == from.0 { from.1 as usize } else { 0 };
            let end = if number == to.0 {
                to.1 as usize
            } else {
                series.len(number)
            };
            parts.push(Stacked {
                number,
                joints: start..end,
                at: 0,
            });
        }
        if parts.is_empty() {
            return Self::default();
        }
        let numbered = Self::of(kind, series, parts.clone());
        let is_first = from.1 > 0;
        let whole = usize::from(is_first)..parts.len() - usize::from(to.1 > 0);
        let Some(whole) = parts.get_mut(whole) else {
            return numbered;
        };
        let place = |part: &Stacked| series.get(part.number).and_then(|insert| insert.node);
        if whole.is_sorted_by_key(place) {
            return numbered;
        }
        whole.sort_by_key(place);
        let sorted = Self::of(kind, series, parts);
        // The page has room for the height that they have by number.
        if sorted.height <= numbered.height {
            sorted
        } else {
            numbered
        }
    }

    fn of(kind: InsertKind, series: &Series, mut parts: Vec<Stacked>) -> Self {
        let is_above = kind == InsertKind::Footnote;
        let mut at = if is_above { series.separator } else { 0 };
        let mut before: Option<u32> = None;
        for part in &mut parts {
            let place = (part.number, part.joints.start as u32);
            at += match before.and_then(|number| Some((number, series.get(number)?))) {
                Some((number, insert)) if number + 1 != part.number => {
                    let next = series.get(part.number).filter(|_| place.1 == 0);
                    next.map_or(0, |next| distance(insert.list(), next.list()))
                }
                before => {
                    let is_first = before.is_none();
                    if is_first && !is_above {
                        0
                    } else {
                        series.space(place, is_first)
                    }
                }
            };
            part.at = at;
            at += series.extent(part.number, part.joints.start, part.joints.end);
            before = Some(part.number);
        }
        if is_above {
            return Self {
                parts,
                separator: 0,
                height: at,
            };
        }
        // The rest of a float that goes on meets nothing.
        let last = parts.last();
        let last = last.filter(|last| last.joints.end == series.len(last.number));
        at += last.map_or(0, |last| series.space_after(last.number));
        Self {
            parts,
            separator: at,
            height: at + series.separator,
        }
    }
}
