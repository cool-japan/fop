//! Footnotes and before-floats: content that leaves the flow where it is cited

use crate::flow::block::BlockItem;
use crate::flow::element::List;
use crate::flow::Mpt;
use std::collections::VecDeque;

/// Where the content of an [`Insert`] goes
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InsertKind {
    /// `fo:footnote`: to the end of the page
    Footnote,
    /// `fo:float` with `float="before"`: to the start of the page
    BeforeFloat,
}

/// The body of a footnote or float
#[derive(Clone, Debug)]
pub struct Insert {
    /// Where it goes
    pub kind: InsertKind,
    /// Its content, complete
    pub list: List<BlockItem>,
}

/// A place among the inserts: the number of an insert and a joint in its list
///
/// `(n, 0)` is the start of insert `n`. The end of an insert is always given as
/// the start of the next one.
pub type InsertAt = (u32, u32);

/// The inserts that a part takes
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct InsertRange {
    /// The first content that is on this part
    pub from: InsertAt,
    /// The first content that is not
    pub to: InsertAt,
}

/// The inserts of a page sequence by number
///
/// Finished ones are dropped; the numbers of the others stay valid.
#[derive(Clone, Debug, Default)]
pub struct Inserts {
    list: VecDeque<Insert>,
    dropped: u32,
    /// The height of the content of `xsl-footnote-separator`, which stands
    /// before the footnotes of every page
    pub separator: Mpt,
}

impl Inserts {
    /// Adds an insert and returns its number.
    pub fn push(&mut self, insert: Insert) -> u32 {
        self.list.push_back(insert);
        self.end() - 1
    }

    /// The number that the next insert will get
    #[must_use]
    pub fn end(&self) -> u32 {
        self.dropped + u32::try_from(self.list.len()).unwrap_or(u32::MAX - self.dropped)
    }

    /// The insert with a number, unless it is dropped or not there yet
    #[must_use]
    pub fn get(&self, number: u32) -> Option<&Insert> {
        self.list
            .get(usize::try_from(number.checked_sub(self.dropped)?).ok()?)
    }

    /// Drops all inserts before the one with a number.
    pub fn drop_before(&mut self, number: u32) {
        while self.dropped < number && self.list.pop_front().is_some() {
            self.dropped += 1;
        }
    }
}
