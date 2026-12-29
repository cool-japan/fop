//! Footnotes and before-floats: content that leaves the flow where it is cited

use crate::area::page::LinkTarget;
use crate::flow::block::BlockItem;
use crate::flow::element::List;
use crate::flow::Mpt;
use fop_context::EventId;
use fop_core::NodeId;
use std::collections::VecDeque;

/// A footnote or before-float is where the page has no place for one. It is laid out in the
/// flow.
pub const MISPLACED_NOTE: EventId = EventId::new("layout.misplaced-note");
/// A footnote begins on a page after that of its citation.
pub const LATE_FOOTNOTE: EventId = EventId::new("layout.late-footnote");

/// A page break is asked for inside of a footnote or before-float.
pub const BREAK_IGNORED: EventId = EventId::new("layout.break-ignored");

/// Where the content of an [`Insert`] goes
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InsertKind {
    /// `fo:footnote`: to the end of the page
    Footnote,
    /// `fo:float` with `float="before"`: to the start of the page
    BeforeFloat,
}

/// Where a footnote or a before-float is cited
///
/// The box that it is in has only this. Its content is laid out when that box is in the list
/// of the flow, since the cells of a table are made several times.
#[derive(Clone, Debug)]
pub struct Note {
    /// Where it goes
    pub kind: InsertKind,
    /// The `fo:footnote-body` or the `fo:float`
    pub node: NodeId,
    /// Where the link around it leads
    pub link: Option<LinkTarget>,
}

/// The body of a footnote or float
#[derive(Clone, Debug)]
pub struct Insert {
    /// Where it goes
    pub kind: InsertKind,
    /// The object whose content it is, and which tells its place in the document
    pub node: Option<NodeId>,
    /// Its content, complete
    list: List<BlockItem>,
    /// The height of all of it, which is asked for by every page that it could be on
    height: Mpt,
    /// The space after the insert before it, and the one next to the separator if nothing is
    /// between them: in front of a footnote, but after a before-float
    pub space: [Mpt; 2],
}

impl Insert {
    /// One without a space in front of it
    #[must_use]
    pub fn new(kind: InsertKind, node: Option<NodeId>, list: List<BlockItem>) -> Self {
        Self {
            kind,
            node,
            height: list.extent(0, list.len()).opt,
            list,
            space: [0; 2],
        }
    }

    /// Its content
    #[must_use]
    pub const fn list(&self) -> &List<BlockItem> {
        &self.list
    }

    /// Takes the content out to make it again. It has to be given back with [`Self::put`].
    pub fn take(&mut self) -> List<BlockItem> {
        self.height = 0;
        std::mem::take(&mut self.list)
    }

    /// Gives it other content.
    pub fn put(&mut self, list: List<BlockItem>) {
        self.height = list.extent(0, list.len()).opt;
        self.list = list;
    }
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

/// The inserts of a page sequence
#[derive(Clone, Debug, Default)]
pub struct Inserts {
    /// Those that go to the end of a page
    pub notes: Series,
    /// Those that go to the start of a page
    pub floats: Series,
}

impl Inserts {
    /// Those of one kind
    #[must_use]
    pub const fn of(&self, kind: InsertKind) -> &Series {
        match kind {
            InsertKind::Footnote => &self.notes,
            InsertKind::BeforeFloat => &self.floats,
        }
    }

    /// The same to change them
    pub const fn of_mut(&mut self, kind: InsertKind) -> &mut Series {
        match kind {
            InsertKind::Footnote => &mut self.notes,
            InsertKind::BeforeFloat => &mut self.floats,
        }
    }
}

/// The inserts of one kind by number
///
/// Finished ones are dropped; the numbers of the others stay valid.
#[derive(Clone, Debug, Default)]
pub struct Series {
    list: VecDeque<Insert>,
    dropped: u32,
    /// The height of the static content that stands between them and the text of every page
    /// that has some: `xsl-footnote-separator` or `xsl-before-float-separator`
    pub separator: Mpt,
}

impl Series {
    /// Adds an insert and returns its number.
    pub fn push(&mut self, insert: Insert) -> u32 {
        self.list.push_back(insert);
        self.end() - 1
    }

    /// The number of the first one that is there
    #[must_use]
    pub const fn start(&self) -> u32 {
        self.dropped
    }

    /// The number that the next insert will get
    #[must_use]
    pub fn end(&self) -> u32 {
        self.dropped + u32::try_from(self.list.len()).unwrap_or(u32::MAX - self.dropped)
    }

    fn index(&self, number: u32) -> Option<usize> {
        usize::try_from(number.checked_sub(self.dropped)?).ok()
    }

    /// The insert with a number, unless it is dropped or not there yet
    #[must_use]
    pub fn get(&self, number: u32) -> Option<&Insert> {
        self.list.get(self.index(number)?)
    }

    /// The same to change it
    pub fn get_mut(&mut self, number: u32) -> Option<&mut Insert> {
        let index = self.index(number)?;
        self.list.get_mut(index)
    }

    /// The height of the content of an insert from one joint to another one
    #[must_use]
    pub fn extent(&self, number: u32, from: usize, to: usize) -> Mpt {
        let insert = self.get(number);
        insert.map_or(0, |insert| insert.list.extent(from, to).opt)
    }

    /// The height of an insert from a joint to its end
    #[must_use]
    pub fn rest(&self, number: u32, from: usize) -> Mpt {
        let insert = self.get(number);
        insert.map_or(0, |insert| match from {
            0 => insert.height,
            _ => insert.list.extent(from, insert.list.len()).opt,
        })
    }

    /// The number of boxes of an insert
    #[must_use]
    pub fn len(&self, number: u32) -> usize {
        self.get(number).map_or(0, |insert| insert.list.len())
    }

    /// The space in front of a place in an insert. `is_first` tells whether no other insert is
    /// before it on its page.
    #[must_use]
    pub fn space(&self, (number, joint): InsertAt, is_first: bool) -> Mpt {
        let insert = self.get(number).filter(|_| joint == 0);
        insert.map_or(0, |insert| insert.space[usize::from(is_first)])
    }

    /// The space between a before-float and the separator below it
    #[must_use]
    pub fn space_after(&self, number: u32) -> Mpt {
        self.get(number).map_or(0, |insert| insert.space[1])
    }

    /// Drops all inserts before the one with a number.
    pub fn drop_before(&mut self, number: u32) {
        while self.dropped < number && self.list.pop_front().is_some() {
            self.dropped += 1;
        }
    }

    /// Removes the insert with a number and all after it, because what cites them is made
    /// again.
    pub fn truncate(&mut self, number: u32) {
        self.list.truncate(self.index(number).unwrap_or(0));
    }
}
