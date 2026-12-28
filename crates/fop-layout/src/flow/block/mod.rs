//! Blocks: the boxes of a flow, and where they come from

pub mod float;
pub mod list;
pub mod side_by_side;
pub mod source;
pub mod table;
pub mod viewport;

use super::element::{Elastic, Item, Joint, List, Payload};
use super::frame::{between, Between, Frame, SpaceSpec};
use super::inline::items::Paragraph;
use super::{LayoutContext, Mpt};
use fop_core::{NodeId, Result};
use side_by_side::SideBySide;
use std::sync::Arc;

/// Something without a size that is bound to a place in the content
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Anchor {
    /// The first area of a formatting object with an id
    Id(NodeId),
    /// Its last area
    IdEnd(NodeId),
    /// The first area of the parent of an `fo:marker`
    Marker(NodeId),
    /// Its last area
    MarkerEnd(NodeId),
    /// An area of the parent of an `fo:marker` that is neither its first nor its last one,
    /// because the parent goes on around blocks on both sides
    MarkerWithin(NodeId),
    /// The citation of a footnote or float, by number
    Insert(u32),
    /// A container with an absolute position
    Placed(NodeId),
}

impl Anchor {
    /// Whether it is for the first area of its object, not for the last one
    #[must_use]
    pub const fn is_start(&self) -> bool {
        matches!(self, Self::Id(_) | Self::Marker(_))
    }

    /// The marker, if it is for one
    #[must_use]
    pub const fn marker(&self) -> Option<NodeId> {
        match self {
            Self::Marker(node) | Self::MarkerEnd(node) | Self::MarkerWithin(node) => Some(*node),
            _ => None,
        }
    }
}

/// An [`Anchor`] between two boxes
///
/// If a page ends there, the empty blocks between the boxes stay with one side or the
/// other, and so do the anchors. `at` counts the steps: the empty block with the number `n`
/// is `2 * n + 1`, what ends before it `2 * n`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Bound {
    /// What is bound to the place
    pub anchor: Anchor,
    /// The place among the empty blocks
    pub at: u32,
}

impl Bound {
    /// The place after the last box of a list
    pub const AT_END: u32 = u32::MAX;

    /// Whether it is after a break that the empty block with this number follows
    #[must_use]
    pub const fn is_after(&self, empty: usize) -> bool {
        self.at as usize > 2 * empty
    }
}

/// A box of a flow
#[derive(Clone, Debug)]
pub struct BlockItem {
    /// The innermost frame around it
    pub frame: Arc<Frame>,
    /// What it is
    pub content: BoxContent,
    /// The empty blocks in front of it, as [`between`] takes them; their anchors
    /// are among those of this box.
    pub empty: Vec<Arc<Frame>>,
    /// The empty blocks after it. Only the last box of a list has any; those
    /// between two boxes belong to the second one.
    pub trailing: Vec<Arc<Frame>>,
    /// Ids and markers of what has no box between this one and the one before. After
    /// the last box of a list there are more, at [`Bound::AT_END`].
    pub anchors: Vec<Bound>,
}

impl BlockItem {
    /// A box without empty blocks and anchors
    #[must_use]
    pub const fn new(frame: Arc<Frame>, content: BoxContent) -> Self {
        Self {
            frame,
            content,
            empty: Vec::new(),
            trailing: Vec::new(),
            anchors: Vec::new(),
        }
    }
}

/// The content of a box
#[derive(Clone, Debug)]
pub enum BoxContent {
    /// A line of text and inline objects
    Line {
        /// The paragraph that it belongs to
        paragraph: Arc<Paragraph>,
        /// Its number in [`Paragraph::lines`]
        line: u32,
    },
    /// The part of a table row or list item that ends with a cut
    Cut {
        /// The row or list item
        group: Arc<SideBySide>,
        /// The number of the cut, from 1
        cut: u32,
    },
    /// Nothing: a page or a bordered block that holds no content
    Empty,
}

/// Lines without a line feed between them
#[derive(Default)]
struct Run {
    count: Mpt,
    height: Mpt,
    /// The width of what is in them
    text: Mpt,
    /// The width of the widest one
    width: Mpt,
}

impl Run {
    fn add(&mut self, text: Mpt, width: Mpt, height: Mpt) {
        self.count += 1;
        self.height += height;
        self.text = self.text.saturating_add(text.max(0));
        self.width = self.width.max(width);
    }

    fn growth(&self, wider: Mpt) -> Mpt {
        if self.count == 0 {
            return 0;
        }
        let width = (self.width + wider).max(1);
        // `Mpt` has no stable division that rounds up.
        let lines = (self.text / width + Mpt::from(self.text % width > 0)).max(1);
        (self.height / self.count).saturating_mul(lines - self.count)
    }
}

impl BoxContent {
    /// The width of the text in a line, with its spaces as narrow as they can be
    fn natural_width(&self) -> Mpt {
        let Self::Line { paragraph, line } = self else {
            return 0;
        };
        let line = paragraph.lines.get(*line as usize);
        line.map_or(0, |line| {
            let items = &line.items;
            let len = paragraph
                .items
                .extent(items.start as usize, items.end as usize);
            len.min
        })
    }

    /// The half-leading of a line that is no part of its height
    #[must_use]
    pub fn leading(&self) -> Option<[SpaceSpec; 2]> {
        match self {
            Self::Line { paragraph, line } => {
                let line = paragraph.lines.get(*line as usize)?;
                Some(line.leading)
            }
            Self::Cut { .. } | Self::Empty => None,
        }
    }
}

impl Payload for BlockItem {
    fn within(first: &Self, last: &Self) -> Option<Elastic> {
        let (
            BoxContent::Cut { group, cut: from },
            BoxContent::Cut {
                group: same,
                cut: to,
            },
        ) = (&first.content, &last.content)
        else {
            return None;
        };
        // The box `from` begins at the cut before it.
        let from = from.checked_sub(1)?;
        let inside = Arc::ptr_eq(group, same) && from > 0 && *to < group.last_cut();
        inside.then(|| {
            let frame = &first.frame;
            Elastic::rigid(frame.broken_len(0) + group.extent(from, *to).opt + frame.broken_len(1))
        })
    }
}

impl List<BlockItem> {
    /// Adds a box with the joint that follows from the frames.
    ///
    /// `inserts` are the numbers of the footnotes and floats cited in the box,
    /// `lines` tells whether a break in front of it leaves
    /// [too few lines](super::frame::too_few_lines). The box before must not be
    /// dropped.
    pub fn append(
        &mut self,
        len: Elastic,
        inserts: std::ops::Range<u32>,
        lines: bool,
        payload: BlockItem,
    ) {
        let previous = self.len().checked_sub(1).and_then(|i| self.get(i));
        let previous = previous.map(|item| &*item.payload.frame);
        let joint = between(previous, &payload.empty, Some(&payload.frame)).joint(lines);
        self.push(
            joint,
            Item {
                len,
                inserts,
                payload,
            },
        );
    }

    /// Ends the list; `trailing` are the empty blocks after the last box.
    pub fn finish(&mut self, trailing: Vec<Arc<Frame>>) {
        if let Some(last) = self.last_payload_mut() {
            last.trailing = trailing;
        }
        let joint = self
            .between(self.len())
            .map_or_else(Joint::default, |between| between.joint(false));
        self.close(joint);
    }

    /// How much higher the boxes from `a` to `b` are at least if every line is `wider`;
    /// negative if they are lower
    ///
    /// Lines are filled without any room left over, and percentages do not change.
    #[must_use]
    pub fn least_growth(&self, a: usize, b: usize, wider: Mpt) -> Elastic {
        let mut growth = 0;
        // The lines up to the end of a paragraph or a line feed in it
        let mut run = Run::default();
        let mut paragraph_before = None;
        for number in a..b {
            let Some(item) = self.get(number) else {
                continue;
            };
            let BoxContent::Line { paragraph, line } = &item.payload.content else {
                continue;
            };
            let Some(line) = paragraph.lines.get(*line as usize) else {
                continue;
            };
            let paragraph = Arc::as_ptr(&paragraph.text);
            if paragraph_before.replace(paragraph) != Some(paragraph) {
                growth += std::mem::take(&mut run).growth(wider);
            }
            run.add(
                item.payload.content.natural_width(),
                line.width,
                item.len.opt,
            );
            if line.last {
                growth += std::mem::take(&mut run).growth(wider);
            }
        }
        Elastic::rigid(growth + run.growth(wider))
    }

    /// The place of a joint in the content, unless the box after it is dropped or not
    /// there yet
    #[must_use]
    pub fn resume(&self, joint: usize) -> Option<Resume> {
        let item = &self.get(joint)?.payload;
        let (offset, lines_before) = match &item.content {
            BoxContent::Line { paragraph, line } => (
                paragraph.line_offset(*line as usize)?,
                paragraph.lines_before + line,
            ),
            // No source makes cuts so far.
            BoxContent::Cut { .. } | BoxContent::Empty => (0, 0),
        };
        Some(Resume {
            joint,
            node: item.frame.node,
            offset,
            cells: Vec::new(),
            lines_before,
        })
    }

    /// The frames that end and begin at a joint, unless the boxes around it are
    /// dropped or not there yet
    #[must_use]
    pub fn between(&self, joint: usize) -> Option<Between<'_>> {
        let next = self.get(joint).map(|item| &item.payload);
        if joint == 0 {
            return next.map(|n| between(None, &n.empty, Some(&n.frame)));
        }
        let previous = &self.get(joint - 1)?.payload;
        let empty = next.map_or(&previous.trailing, |n| &n.empty);
        Some(between(
            Some(&previous.frame),
            empty,
            next.map(|n| &*n.frame),
        ))
    }
}

/// What a [`BlockSource`] has done
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Progress {
    /// It has added boxes, and more follow.
    More,
    /// The next box has another `span`.
    SectionEnd,
    /// It has added the last box and closed the list.
    Finished,
}

/// The widths of the region body
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Measure {
    /// For `span="none"`: the width of a column
    pub column: Mpt,
    /// For `span="all"`: the width of all columns
    pub span: Mpt,
}

/// A place in the content where a [`BlockSource`] can go on
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Resume {
    /// The joint in the list of the source. It has been truncated there, so that this
    /// is the number of the next box.
    pub joint: usize,
    /// The formatting object
    pub node: NodeId,
    /// The byte in the text of the paragraph where the next line begins
    ///
    /// Boxes have no fixed numbers, because another width has other breaks.
    pub offset: u32,
    /// The places in the cells of a table row or list item
    pub cells: Vec<Resume>,
    /// The number of lines of the paragraph before the place
    pub lines_before: u32,
}

/// Turns formatting objects into boxes
pub trait BlockSource {
    /// Adds boxes of about the given length to the list, and closes it after
    /// the last one.
    ///
    /// # Errors
    ///
    /// If a limit is reached or the content cannot be laid out
    fn more(
        &mut self,
        len: Mpt,
        out: &mut List<BlockItem>,
        cx: &mut LayoutContext<'_>,
    ) -> Result<Progress>;

    /// Goes on from a place, usually at another width. The list to which boxes are
    /// added from then on ends there.
    ///
    /// Frames that are open there are made again with the same
    /// [`FrameId`](super::frame::FrameId).
    ///
    /// # Errors
    ///
    /// If the source does not know how the box after the joint was made. The content
    /// from there on would be lost.
    fn resume(&mut self, at: &Resume, measure: Measure) -> Result<()>;

    /// The number of lines that a paragraph still has after a place inside of it if
    /// it goes on at a width; counts up to `most`.
    ///
    /// # Errors
    ///
    /// Those of [`BlockSource::more`]
    fn lines_after(
        &self,
        at: &Resume,
        measure: Measure,
        most: u32,
        cx: &LayoutContext<'_>,
    ) -> Result<u32>;
}
