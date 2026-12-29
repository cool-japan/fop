//! Blocks: the boxes of a flow, and where they come from

pub mod float;
pub mod list;
pub mod side_by_side;
pub mod source;
pub mod table;
pub mod viewport;

use super::element::{BreakCost, BreakTo, Elastic, Item, Joint, List, Payload, Tally};
use super::frame::{between, Between, Case, Frame, SpaceSpec};
use super::inline::items::Paragraph;
use super::page::inserts::{InsertAt, Note};
use super::{LayoutContext, Mpt};
use float::Beside;
use fop_core::style::{HyphenationKeep, KeepStrength, LengthPercent};
use fop_core::{ComputedStyle, NodeId, Result};
use fop_types::Length;
use side_by_side::SideBySide;
use std::ops::Range;
use std::sync::Arc;
use viewport::{Placed, Viewport};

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
    /// The containers that are at [`Anchor::Placed`] among these
    pub placed: Vec<Arc<Placed>>,
    /// What the side floats around it do
    pub beside: Option<Box<Beside>>,
    /// The footnotes that are cited in it and the before-floats in it, in the order of the
    /// text, also those in the cells and containers that it holds
    pub notes: Vec<Arc<Note>>,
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
            placed: Vec::new(),
            beside: None,
            notes: Vec::new(),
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
    /// A container that is one box
    Viewport(Arc<Viewport>),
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
    /// How much wider they become
    wider: Mpt,
}

impl Run {
    fn add(&mut self, text: Mpt, width: Mpt, height: Mpt) {
        self.count += 1;
        self.height += height;
        self.text = self.text.saturating_add(text.max(0));
        self.width = self.width.max(width);
    }

    fn growth(&self) -> Mpt {
        if self.count == 0 {
            return 0;
        }
        let width = (self.width + self.wider).max(1);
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
            Self::Cut { .. } | Self::Viewport(_) | Self::Empty => None,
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
    /// `notes` are the numbers of the footnotes cited in the box, if they are known, `lines` tells whether a break in front of it leaves
    /// [too few lines](super::frame::too_few_lines). The box before must not be
    /// dropped.
    pub fn append(
        &mut self,
        len: Elastic,
        notes: std::ops::Range<u32>,
        lines: bool,
        payload: BlockItem,
    ) {
        let joint = self.joint_before(&payload, lines);
        self.push(
            joint,
            Item {
                len,
                notes,
                floats: 0..0,
                payload,
            },
        );
    }

    /// The joint between the last box and `next`: what follows from the frames, the
    /// half-leading of lines, and what the content of rows asks for at their edges
    fn joint_before(&self, next: &BlockItem, lines: bool) -> Joint {
        let previous = self.last_payload();
        let around = between(previous.map(|p| &*p.frame), &next.empty, Some(&next.frame));
        let mut joint = around.joint(lines);
        let leading = [
            previous.and_then(|p| p.content.leading()),
            next.content.leading(),
        ];
        add_leading(&mut joint, &around, leading);
        if let Some(BoxContent::Line { paragraph, line }) = previous.map(|p| &p.content) {
            let kept = Tally::of(KeepStrength::Always);
            match paragraph.hyphenation_keep(*line as usize) {
                HyphenationKeep::Auto => {}
                HyphenationKeep::Column => {
                    joint.cost.column += kept;
                    joint.cost.page += kept;
                }
                HyphenationKeep::Page => joint.cost.page += kept,
            }
        }
        if let Some(beside) = &next.beside {
            // Lines beside floats stay where they are.
            joint.none = Elastic::rigid(joint.none.opt + beside.extra);
            joint.after += Elastic::rigid(beside.extra);
        }
        if let BoxContent::Cut { group, cut: 1 } = &next.content {
            let mut cost = *group.outside(0);
            cost.join(&joint.cost);
            joint.cost = cost;
        }
        if let Some(BoxContent::Cut { group, cut }) = previous.map(|p| &p.content) {
            // The rest of a row can follow a part of it.
            if *cut == group.last_cut() {
                joint.cost.join(group.outside(1));
            }
        }
        if around.is_section() {
            joint.divide();
        }
        joint
    }

    /// Ends the list; `trailing` are the empty blocks after the last box.
    pub fn finish(&mut self, trailing: Vec<Arc<Frame>>) {
        if let Some(last) = self.last_payload_mut() {
            last.trailing = trailing;
        }
        let joint = self.between(self.len()).map(|around| {
            let mut joint = around.joint(false);
            let content = self.last_payload().map(|last| &last.content);
            add_leading(
                &mut joint,
                &around,
                [content.and_then(BoxContent::leading), None],
            );
            if let Some(BoxContent::Cut { group, .. }) = content {
                joint.cost.join(&BreakCost {
                    forced: BreakTo::None,
                    ..*group.outside(1)
                });
            }
            joint
        });
        self.close(joint.unwrap_or_default());
    }

    fn last_payload(&self) -> Option<&BlockItem> {
        let last = self.len().checked_sub(1)?;
        self.get(last).map(|item| &item.payload)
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
        let mut next = a;
        while next < b {
            let number = next;
            next += 1;
            if let Some(row) = self.row(number, b) {
                growth += std::mem::take(&mut run).growth();
                growth += row.group.least_growth(row.from, row.to, wider);
                paragraph_before = None;
                next = row.end;
                continue;
            }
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
                growth += std::mem::take(&mut run).growth();
                // Indents with a percentage change as well, such as `label-end()`.
                run.wider = wider_in(&item.payload.frame, wider);
            }
            run.add(
                item.payload.content.natural_width(),
                line.width,
                item.len.opt,
            );
            if line.last {
                let wider = run.wider;
                growth += std::mem::take(&mut run).growth();
                run.wider = wider;
            }
        }
        Elastic::rigid(growth + run.growth())
    }

    /// What is cited in some of the boxes
    pub fn notes_in(&self, boxes: Range<usize>) -> impl Iterator<Item = &Arc<Note>> {
        let boxes = boxes.filter_map(|number| self.get(number));
        boxes.flat_map(|item| &item.payload.notes)
    }

    /// The place of a joint in the content, unless the box after it is dropped or not
    /// there yet
    #[must_use]
    pub fn resume(&self, joint: usize) -> Option<Resume> {
        let item = &self.get(joint)?.payload;
        let (mut offset, mut lines_before, mut cells) = (0, 0, Vec::new());
        match &item.content {
            BoxContent::Line { paragraph, line } => {
                offset = paragraph.line_offset(*line as usize)?;
                lines_before = paragraph.lines_before + line;
            }
            BoxContent::Cut { group, cut } => cells = group.places(cut - 1),
            BoxContent::Viewport(_) | BoxContent::Empty => {}
        }
        Some(Resume {
            joint,
            node: item.frame.node,
            offset,
            cells,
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

/// How much wider the lines of a block become if the reference-area of its list is `wider`
fn wider_in(frame: &Frame, wider: Mpt) -> Mpt {
    let inside = |style: &ComputedStyle, wider: Mpt| {
        let change = |indent: LengthPercent| {
            (indent.resolve(Length::from_mpt(wider)) - indent.length).to_mpt()
        };
        let stacking = &style.stacking;
        wider - change(stacking.start_indent) - change(stacking.end_indent)
    };
    let mut containers = Vec::new();
    let mut within = frame.within;
    let mut around = frame.parent.as_ref();
    while let Some(frame) = around.filter(|_| within.is_some()) {
        around = frame.parent.as_ref();
        if frame.is_reference() && frame.within != within {
            within = frame.within;
            containers.push(frame);
        }
    }
    let wider = containers.into_iter().rev().fold(wider, |wider, frame| {
        let width = frame.style.dimensions.inline_progression.optimum;
        match width.given() {
            Some(width) => (width.resolve(Length::from_mpt(wider)) - width.length).to_mpt(),
            None => inside(&frame.style, wider),
        }
    });
    inside(&frame.style, wider)
}

/// What a [`BlockSource`] has done
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Progress {
    /// It has added boxes, and more follow.
    More,
    /// It has added nothing, because the last boxes are from a row that is only made up to
    /// the [limit](BlockSource::limit). The rest can be had after another
    /// [`BlockSource::resume`].
    CutOff,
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
    /// Adds boxes to the list, and closes it after the last one. `len` is the height of
    /// the lowest part that they may have to be broken for.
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

    /// How high the rows are made that go on after the next [`BlockSource::resume`],
    /// about. If the content is to be made again after a part or two, the work for
    /// everything behind them would be in vain. A source need not take any notice.
    fn limit(&mut self, _height: Mpt) {}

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

    /// Lays the footnotes and before-floats of the page sequence out for another width, from
    /// these two places on. A source whose inserts do not come from it does nothing. The first
    /// length is that of [`BlockSource::more`]. Those that are farther ahead than the second
    /// one may stay as they are: they are made again for the next width.
    ///
    /// # Errors
    ///
    /// Those of [`BlockSource::more`]
    fn fit_inserts(
        &mut self,
        _from: [InsertAt; 2],
        _width: Mpt,
        _lens: [Mpt; 2],
        _cx: &mut LayoutContext<'_>,
    ) -> Result<()> {
        Ok(())
    }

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

    /// Whether a break at a place inside of a row leaves fewer lines than `orphans` or
    /// `widows` in one of the cells, if the row goes on at a width.
    ///
    /// # Errors
    ///
    /// Those of [`BlockSource::more`]
    fn has_few_lines(
        &self,
        _at: &Resume,
        _measure: Measure,
        _cx: &LayoutContext<'_>,
    ) -> Result<bool> {
        Ok(false)
    }
}

/// Adds the half-leading of the lines before and after a joint that is no part of them.
fn add_leading(
    joint: &mut Joint,
    around: &Between<'_>,
    [before, after]: [Option<[SpaceSpec; 2]>; 2],
) {
    let spaces = before.iter().chain(&after).flatten();
    if spaces.into_iter().all(|space| space.len == Elastic::ZERO) {
        return;
    }
    let add = |len: &mut Elastic, case| {
        let spaces = around.leading(case, before.map(|b| b[1]), after.map(|a| a[0]));
        spaces.into_iter().for_each(|space| *len += space);
    };
    add(&mut joint.none, Case::None);
    add(&mut joint.before, Case::Before);
    add(&mut joint.after, Case::After);
}
