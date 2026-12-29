//! The boxes of a paragraph, and the joints between them
//!
//! A box is the text from one place where a line can end to the next one, without
//! the white space that vanishes there. That white space is the length of the
//! joint without a break. All lengths are differences of
//! [`ShapedParagraph::position`], so they add up exactly. Borders, padding and
//! spaces of inline objects come from the frames of the pieces, inside of a box as
//! between two of them.

use super::baseline::LineEdge;
use super::collect::Collected;
use super::graphic::Graphic;
use super::metrics::{self, BlockLines, Reach};
use super::white_space::RemovedCounts;
use crate::area::{LinkTarget, Origins};
use crate::flow::block::viewport::Viewport;
use crate::flow::block::Anchor;
use crate::flow::element::{BreakTo, Elastic, Item, Joint, LineHyphen, List, Payload};
use crate::flow::frame::{between, Frame, SpaceSpec};
use crate::flow::page::inserts::Note;
use crate::flow::Mpt;
use crate::Services;
use fop_core::style::{HyphenationKeep, KeepStrength};
use fop_core::{NodeId, Result};
use fop_fonts::{BreakKind, BreakOpportunity, JustifyRule, LineEnd, ShapedParagraph};
use fop_resources::ImageId;
use fop_types::{NumberMap, NumberSet};
use std::ops::Range;
use std::sync::Arc;

/// A paragraph at one width
#[derive(Clone, Debug)]
pub struct Paragraph {
    /// What does not depend on the width
    pub text: Arc<ParagraphText>,
    /// The boxes. The list is closed.
    pub items: List<Pieces>,
    /// The joints around each word that has places for breaks inside, in their order
    pub(super) broken_words: Vec<Range<usize>>,
    /// The lines, when they are known
    pub lines: Vec<Line>,
    /// The joint at which the first line begins. A paragraph that
    /// [goes on](Paragraph::rest) has a box in front of it for the text before.
    pub first: usize,
    /// How many lines of the paragraph are before the first one
    pub lines_before: u32,
    /// The frame that stands for the paragraph, of kind
    /// [`FrameKind::Inline`](crate::flow::frame::FrameKind::Inline)
    pub frame: Arc<Frame>,
}

impl Paragraph {
    /// The boxes of a paragraph, still without lines
    ///
    /// A word that is wider than `width` can be broken at any character, unless
    /// `wrap-option` forbids it.
    ///
    /// # Errors
    ///
    /// If the job has to stop, or if the font has no hyphen that can be used
    pub fn new(collected: &Collected, services: Services<'_>, width: Mpt) -> Result<Self> {
        let items = items(&collected.text, services, width)?;
        Ok(Self {
            text: Arc::clone(&collected.text),
            broken_words: broken_words(&items),
            items,
            lines: Vec::new(),
            first: 0,
            lines_before: 0,
            frame: Arc::clone(&collected.frame),
        })
    }

    /// The byte of `other` with which the second line begins, if there is one. `other` is the
    /// same text in the styles of that line.
    #[must_use]
    pub fn after_first_line(&self, other: &ParagraphText) -> Option<u32> {
        let next = self.line_offset(1);
        next.map(|next| self.text.offset_in(other, next))
    }

    /// The boxes from the byte `from` on, where a line begins after a page break
    ///
    /// `from` is not 0, and `lines_before` is the number of lines before it. The boxes
    /// end when they are as long as `most`; the second value tells whether they reach
    /// the end of the paragraph.
    ///
    /// # Errors
    ///
    /// Those of [`Paragraph::new`]
    pub fn rest(
        collected: &Collected,
        services: Services<'_>,
        width: Mpt,
        (from, lines_before): (u32, u32),
        most: Mpt,
    ) -> Result<(Self, bool)> {
        let (items, complete) = rest(&collected.text, services, width, (from, most))?;
        let paragraph = Self {
            text: Arc::clone(&collected.text),
            broken_words: broken_words(&items),
            items,
            lines: Vec::new(),
            first: 1,
            lines_before,
            frame: Arc::clone(&collected.frame),
        };
        Ok((paragraph, complete))
    }

    /// Which breaks after a line `hyphenation-keep` forbids, if the line ends with a hyphen
    #[must_use]
    pub fn hyphenation_keep(&self, line: usize) -> HyphenationKeep {
        let keep = self.frame.style.language.hyphenation_keep;
        let is_hyphenated = |line: &Line| self.line_end(line.items.end as usize) == LineEnd::Hyphen;
        if keep != HyphenationKeep::Auto && self.lines.get(line).is_some_and(is_hyphenated) {
            keep
        } else {
            HyphenationKeep::Auto
        }
    }

    /// The byte of the text at which a line begins
    #[must_use]
    pub fn line_offset(&self, line: usize) -> Option<u32> {
        let item = self.items.get(self.lines.get(line)?.items.start as usize)?;
        Some(item.payload.text.start)
    }

    /// The footnotes that are cited in a line and the before-floats in it
    pub(in crate::flow) fn line_notes(&self, line: usize) -> impl Iterator<Item = &Arc<Note>> {
        let is_first = self.lines_before == 0 && line == 0;
        let from = self.line_offset(line).filter(|_| !is_first);
        let to = self.lines.get(line).and_then(|line| {
            let next = self.items.get(line.items.end as usize)?;
            Some(next.payload.text.start)
        });
        // One that is between two lines belongs to the first of them.
        let notes = &self.text.notes;
        let start = from.map_or(0, |from| notes.partition_point(|(at, _)| *at <= from));
        let end = to.map_or(notes.len(), |to| notes.partition_point(|(at, _)| *at <= to));
        let notes = notes.get(start..end).unwrap_or_default();
        notes.iter().map(|(_, note)| note)
    }

    /// The edges of a line from joint `from` to joint `to`, as far as something in it is
    /// aligned with them
    pub(super) fn edges(&self, from: usize, to: usize) -> Reach {
        let lines = self.text.edged.as_ref();
        lines.map_or_else(Reach::default, |lines| {
            lines.reach(self.line_pieces(from, to))[0]
        })
    }

    /// The text of a line from joint `from` to joint `to`, without what vanishes at
    /// its ends
    #[must_use]
    pub fn line_text(&self, from: usize, to: usize) -> Range<u32> {
        let text = |at| self.items.get(at).map(|item| item.payload.text.clone());
        let last = to.checked_sub(1).filter(|&last| last >= from);
        let (Some(first), Some(last)) = (text(from), last.and_then(text)) else {
            return 0..0;
        };
        let start = self.text.start_after(first.start).min(last.end);
        start..self.text.end_before(last.end).max(start)
    }

    /// Whether the line that ends at joint `to` has a hyphen there. The text does
    /// not tell: after a soft hyphen before a space there is none.
    #[must_use]
    pub fn line_end(&self, to: usize) -> LineEnd {
        let last = to.checked_sub(1).and_then(|last| self.items.get(last));
        let Some(offset) = last.map(|item| item.payload.text.end) else {
            return LineEnd::Plain;
        };
        let breaks = self.text.shaped.breaks();
        let found = breaks.binary_search_by_key(&offset, |at| at.offset);
        match found.ok().and_then(|at| breaks.get(at)) {
            Some(at) if at.kind == BreakKind::Hyphen => LineEnd::Hyphen,
            _ => LineEnd::Plain,
        }
    }
}

/// The text of a paragraph and what it consists of, shared by all widths
#[derive(Debug)]
pub struct ParagraphText {
    /// The glyphs
    pub shaped: ShapedParagraph,
    /// The objects that the text comes from
    pub origins: Arc<Origins>,
    /// The pieces in the order of the text, without gaps. The number of a piece is
    /// that of its span in the text of the fonts.
    pub pieces: Vec<Piece>,
    /// The room for justification. The breaker and
    /// [`ShapedLine::justify`](fop_fonts::ShapedLine::justify) have to use the same.
    pub rule: JustifyRule,
    /// How many characters of the document are not in the text, by rule
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "tests check that no character is lost unnoticed")
    )]
    pub removed: RemovedCounts,
    /// Bytes that have no length at the start of a line
    pub(super) at_start: Vec<Range<u32>>,
    /// Bytes that have no length at the end of a line
    pub(super) at_end: Vec<Range<u32>>,
    /// Where the borders and links of inline objects are around the baseline
    pub(super) boxes: metrics::Boxes,
    /// What its lines have in common, if something in them is aligned with their edges
    pub(super) edged: Option<BlockLines>,
    /// The links among these objects
    pub(super) links: NumberMap<NodeId, LinkTarget>,
    /// Whether a leader in it can be shorter than its best length
    pub(super) has_elastic_leader: bool,
    /// Where the link around the block leads
    pub(super) link: Option<LinkTarget>,
    /// The ends of objects around the block before the text that have nothing after that
    /// block. They belong to what is before the first line.
    pub(in crate::flow) ended: NumberSet<Anchor>,
    /// The starts of objects around the block after the text that have nothing before that
    /// block. They belong to what follows the last line.
    pub(in crate::flow) begun: Vec<Anchor>,
    /// The footnotes that are cited in the text and the before-floats in it, with the byte
    /// that follows each of them
    pub(super) notes: Vec<(u32, Arc<Note>)>,
    /// The bytes with characters that belong to the same character of the document as those
    /// before them. No line begins there. They are only known in a paragraph whose first line
    /// has a style of its own.
    pub(super) continues: Vec<u32>,
}

impl ParagraphText {
    /// Whether there is nothing to see, only ids and markers
    ///
    /// Such a paragraph has a box, but should not become a line.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        let empty = |piece: &Piece| {
            let mut frames = std::iter::successors(Some(&piece.frame), |frame| frame.around());
            frames.all(|frame| frame.edge.iter().all(|edge| edge.is_empty()))
        };
        self.shaped.text().is_empty() && self.pieces.iter().all(empty)
    }

    /// How far a line with these pieces reaches: without those that are aligned with its
    /// edges, and with them. `None` if there are no pieces.
    pub(super) fn reach<'p>(
        &self,
        pieces: impl IntoIterator<Item = &'p Piece>,
    ) -> Option<[Reach; 2]> {
        if let Some(lines) = &self.edged {
            return Some(lines.reach(pieces));
        }
        let reaches = pieces.into_iter().map(|piece| Reach {
            above: piece.above,
            below: piece.below,
        });
        reaches.reduce(Reach::enclose).map(|reach| [reach; 2])
    }

    /// The footnotes that are cited in the text and the before-floats in it
    pub(in crate::flow) fn all_notes(&self) -> impl Iterator<Item = &Arc<Note>> {
        self.notes.iter().map(|(_, note)| note)
    }

    /// The piece with the character at a byte of the text
    #[must_use]
    pub fn piece_at(&self, offset: u32) -> Option<&Piece> {
        let at = self
            .pieces
            .partition_point(|piece| piece.range.end <= offset);
        self.pieces.get(at)
    }

    /// The byte of `other`, the same text in other styles, with the character that is at
    /// `offset` in this one
    fn offset_in(&self, other: &Self, offset: u32) -> u32 {
        let starts = |text: &'_ Self, at: u32| text.continues.binary_search(&at).is_err();
        let before = self
            .shaped
            .text()
            .get(..offset as usize)
            .unwrap_or_default();
        let before = before
            .char_indices()
            .filter(|(at, _)| starts(self, *at as u32));
        let text = other.shaped.text();
        let mut others = text.char_indices().map(|(at, _)| at as u32);
        let mut others = others.by_ref().filter(|&at| starts(other, at));
        others.nth(before.count()).unwrap_or(text.len() as u32)
    }

    /// Where the text of a line begins that starts at `offset`
    pub(super) fn start_after(&self, offset: u32) -> u32 {
        let next = self.at_start.partition_point(|range| range.end <= offset);
        let inside = self
            .at_start
            .get(next)
            .filter(|range| range.start <= offset);
        inside.map_or(offset, |range| range.end)
    }

    /// Where the text of a line ends that has the text up to `offset`
    fn end_before(&self, offset: u32) -> u32 {
        let next = self.at_end.partition_point(|range| range.end < offset);
        let inside = self.at_end.get(next).filter(|range| range.start < offset);
        inside.map_or(offset, |range| range.start)
    }

    /// The length of a part of the text, with the room for justification
    pub(super) fn length(&self, range: Range<u32>) -> Elastic {
        let len = if range.is_empty() {
            0
        } else {
            self.shaped.position(range.end) - self.shaped.position(range.start)
        };
        let gaps = self.shaped.gaps(range);
        let room = Mpt::from(gaps.spaces) * self.rule.space.to_mpt()
            + Mpt::from(gaps.ideographs) * self.rule.ideograph.to_mpt();
        Elastic {
            min: len,
            opt: len,
            max: len + room,
        }
    }

    /// Whether a line may end at a place between two characters: not in a number,
    /// and not where `wrap-option` is `no-wrap`
    fn wraps(&self, offset: u32) -> bool {
        self.lets_break(offset, |frame| frame.style.text.wrap)
    }

    /// Whether a word that is too long may be broken at a place that [wraps](Self::wraps).
    /// `keep-together.within-line="always"` forbids it (7.20.3). `keep-together="always"`
    /// does not: it sets that component too, but is meant for pages.
    fn breaks_words(&self, offset: u32) -> bool {
        self.lets_break(offset, |frame| {
            let keep = frame.style.stacking.keep_together;
            let is_for_pages = keep.within_column == KeepStrength::Always
                && keep.within_page == KeepStrength::Always;
            frame.style.text.wrap && (keep.within_line != KeepStrength::Always || is_for_pages)
        })
    }

    /// Whether the object that a break at a place would divide allows it.
    ///
    /// Between two inline objects the one around both decides.
    fn lets_break(&self, offset: u32, allows: impl Fn(&Frame) -> bool) -> bool {
        if self.continues.binary_search(&offset).is_ok() {
            return false;
        }
        let before = offset.checked_sub(1).and_then(|last| self.piece_at(last));
        let (Some(before), Some(after)) = (before, self.piece_at(offset)) else {
            return true;
        };
        if std::ptr::eq(before, after) {
            return !matches!(before.kind, InlineKind::Slot(_)) && allows(&before.frame);
        }
        let common = between(Some(&before.frame), &[], Some(&after.frame)).common();
        common.is_none_or(|frame| allows(frame))
    }
}

/// The part of a paragraph that a box stands for
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pieces {
    /// Numbers of the pieces. The first and the last one may reach into the boxes
    /// next to this one.
    pub pieces: Range<u32>,
    /// Bytes of the text up to the next box, with the white space between them
    pub text: Range<u32>,
}

impl Payload for Pieces {}

/// A part of a paragraph in one frame and one text style, or an object
#[derive(Clone, Debug)]
pub struct Piece {
    /// The innermost frame around it, of kind
    /// [`FrameKind::Inline`](crate::flow::frame::FrameKind::Inline)
    pub frame: Arc<Frame>,
    /// Bytes of the text
    pub range: Range<u32>,
    /// What it is
    pub kind: InlineKind,
    /// The width of an object, which the fonts do not know; 0 for text
    pub len: Elastic,
    /// How far it and the inlines around it reach above the baseline of the line;
    /// with their half-leading if the block has
    /// `line-stacking-strategy="line-height"`
    pub above: Mpt,
    /// How far it reaches below the baseline of the line
    pub below: Mpt,
    /// How far it and the inlines around it reach from the before-edge and from the
    /// after-edge of the line, as far as they are aligned with these
    pub hung: [Option<Reach>; 2],
    /// The edge of the line that its own place counts from, unless it is the baseline
    pub edge: Option<LineEdge>,
    /// How far its own baseline is above that of the line, or above `edge`
    pub shift: Mpt,
    /// What an object looks like, unless its style says all of it
    pub object: Option<Arc<Object>>,
}

/// An object that stands in the text as one character
#[derive(Clone, Debug)]
pub enum Object {
    /// An image, or only its room
    Graphic(Graphic),
    /// A leader that is a rule of this thickness
    Rule(Mpt),
    /// A leader of dots with this distance from one to the next, if it is given
    Dots(Option<Mpt>),
    /// An `fo:inline-container`
    Container(Container),
    /// What a leader repeats, as one line, and the distance of it
    Content(Paragraph, Option<Mpt>),
}

/// An `fo:inline-container` that has been laid out
#[derive(Clone, Debug)]
pub struct Container {
    /// Its content-rectangle and what is in it
    pub viewport: Arc<Viewport>,
    /// How far its border-rectangle reaches above and below its baseline
    pub reach: [Mpt; 2],
    /// Its border and padding above the content-rectangle
    pub edge: Mpt,
}

/// What a [`Piece`] is
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InlineKind {
    /// Text
    Text,
    /// Reserved text in the place of a page number
    Slot(Slot),
    /// `fo:leader`, U+FFFC in the text
    Leader(NodeId),
    /// An image, U+FFFC in the text
    Image(ImageId),
    /// `fo:inline-container`, U+FFFC in the text
    Container,
    /// The room of a graphic that cannot be shown, U+FFFC in the text
    Blank,
    /// Nothing, in an empty inline with an id, a border or a space
    Nothing,
}

/// Which page number
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Slot {
    /// `fo:page-number`
    PageNumber,
    /// This `fo:page-number-citation`, whose `ref-id` may still be unknown
    Citation(NodeId),
    /// This `fo:page-number-citation-last`
    CitationLast(NodeId),
}

/// A line of a paragraph
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    /// Its boxes
    pub items: Range<u32>,
    /// Its height, which is the length of its box in the flow
    pub height: Elastic,
    /// The half-leading before and after it, without length if it is a part of its
    /// height; see [`Between::leading`](crate::flow::frame::Between::leading)
    pub leading: [SpaceSpec; 2],
    /// The distance from its top to the baseline, if it has its best height
    pub baseline: Mpt,
    /// The width that is there for it
    pub width: Mpt,
    /// The distance from the start edge of the block, as for `text-indent`
    pub start: Mpt,
    /// How much more that is on a page that is bound at its end edge: a float with
    /// `float="inside"` or `outside` is on the other side of it there.
    pub flipped: Mpt,
    /// Whether it is the last one of the paragraph, or ends at a line feed
    pub last: bool,
}

// Other threads can lay out the same paragraph at other widths.
const _: () = {
    const fn shared<T: Send + Sync>() {}
    shared::<Paragraph>();
};

/// The boxes of a paragraph for lines of about this width
fn items(text: &ParagraphText, services: Services<'_>, width: Mpt) -> Result<List<Pieces>> {
    let mut boxes = Boxes {
        text,
        services,
        list: List::new(),
        state: State::default(),
        inside: None,
    };
    let breaks = text.shaped.breaks();
    boxes.fill(breaks, width, None)?;
    if breaks.is_empty() && !text.pieces.is_empty() {
        boxes.push(0..0, text.pieces.len());
    }
    Ok(boxes.close())
}

/// The boxes from a byte on until they are as long as `most`, after one for the
/// character before that byte. Tells whether they reach the end.
fn rest(
    text: &ParagraphText,
    services: Services<'_>,
    width: Mpt,
    (from, most): (u32, Mpt),
) -> Result<(List<Pieces>, bool)> {
    let before = text.shaped.text().get(..from as usize);
    let last = before.and_then(|text| text.char_indices().next_back());
    let start = last.map_or(0, |(at, _)| at as u32);
    let next = text.pieces.partition_point(|p| p.range.end <= start);
    let mut boxes = Boxes {
        text,
        services,
        list: List::new(),
        state: State {
            start,
            line_start: start,
            next,
            previous: next.checked_sub(1),
            gap: Joint::default(),
        },
        inside: None,
    };
    let breaks = text.shaped.breaks();
    let known = breaks.partition_point(|at| at.offset < from);
    let after = breaks.partition_point(|at| at.offset <= from);
    let inside = BreakOpportunity {
        offset: from,
        content_end: from,
        kind: BreakKind::Emergency,
    };
    boxes.add(breaks[known..after].first().unwrap_or(&inside))?;
    boxes.state.line_start = from;
    let complete = boxes.fill(&breaks[after..], width, Some(most))?;
    Ok((boxes.close(), complete))
}

/// See [`Paragraph::broken_words`].
fn broken_words(items: &List<Pieces>) -> Vec<Range<usize>> {
    let mut words: Vec<Range<usize>> = Vec::new();
    for at in 1..items.len() {
        if items.joint(at).is_some_and(|joint| joint.cost.emergency) {
            match words.last_mut() {
                Some(word) if word.end == at => word.end = at + 1,
                _ => words.push(at - 1..at + 1),
            }
        }
    }
    words
}

struct Boxes<'t> {
    text: &'t ParagraphText,
    services: Services<'t>,
    list: List<Pieces>,
    state: State,
    /// The joint inside of a piece, and the number of that piece. Text without spaces
    /// has a joint at nearly every character.
    inside: Option<(usize, Joint)>,
}

/// Where the next box begins, and what is known of its joint
#[derive(Clone, Debug, Default)]
struct State {
    /// Where it begins in the text
    start: u32,
    /// The last place where a line has to begin
    line_start: u32,
    /// The first piece that is not wholly in a box
    next: usize,
    /// The last piece of the last box
    previous: Option<usize>,
    /// What the text has at the joint after the last box, and what a break costs
    gap: Joint,
}

impl Boxes<'_> {
    /// Adds the boxes that end at `breaks`. If there is a limit, no more are added when
    /// all of them are longer. Tells whether the last break has been reached.
    fn fill(&mut self, breaks: &[BreakOpportunity], width: Mpt, most: Option<Mpt>) -> Result<bool> {
        let text = self.text;
        for at in breaks {
            self.services.ctx.checkpoint()?;
            let is_last = at.offset as usize == text.shaped.text().len();
            if !is_last && at.kind != BreakKind::Mandatory && !text.wraps(at.offset) {
                continue;
            }
            if self.is_longer(most) {
                return Ok(false);
            }
            let before = self.state.clone();
            self.add(at)?;
            if self.last_extent() > width {
                // The same again, with places inside of the word
                // behind the first character that can be seen
                let start = text.start_after(before.start);
                let content = start..text.end_before(at.offset).max(start);
                let inside = text.shaped.emergency_breaks(content);
                let mut inside = inside.filter(|&at| text.breaks_words(at)).peekable();
                if inside.peek().is_some() {
                    self.list.truncate(self.list.len() - 1);
                    self.state = before;
                    for offset in inside {
                        self.add(&BreakOpportunity {
                            offset,
                            content_end: offset,
                            kind: BreakKind::Emergency,
                        })?;
                        if self.is_longer(most) {
                            return Ok(false);
                        }
                    }
                    self.add(at)?;
                }
            }
        }
        Ok(true)
    }

    fn is_longer(&self, most: Option<Mpt>) -> bool {
        most.is_some_and(|most| self.list.inner(0, self.list.len()).opt > most)
    }

    /// Ends the list with the joint after its last box.
    fn close(mut self) -> List<Pieces> {
        let last = self.state.previous;
        let last = last.map(|last| &*self.text.pieces[last].frame);
        let mut joint = between(last, &[], None).joint(false);
        joint.before += self.state.gap.before;
        self.list.close(joint);
        self.list
    }

    /// What the frames have between the last box and one that begins with a piece
    fn frames_joint(&mut self, next: usize) -> Joint {
        let previous = self.state.previous;
        if let Some((piece, joint)) = self.inside.as_ref() {
            if *piece == next && previous == Some(next) {
                return *joint;
            }
        }
        let frame = |number: usize| self.text.pieces.get(number).map(|piece| &*piece.frame);
        let joint = between(previous.and_then(frame), &[], frame(next)).joint(false);
        if previous == Some(next) {
            self.inside = Some((next, joint));
        }
        joint
    }

    /// The length of a line with the last box alone
    fn last_extent(&mut self) -> Mpt {
        let end = self.frames_joint(self.state.next);
        let Some(last) = self.list.len().checked_sub(1) else {
            return 0;
        };
        let (joint, item) = (self.list.joint(last), self.list.get(last));
        let (Some(joint), Some(item)) = (joint, item) else {
            return 0;
        };
        joint.after.opt + item.len.opt + end.before.opt + self.state.gap.before.opt
    }

    /// Adds the box that ends at a place, and finds out what the text has there.
    fn add(&mut self, at: &BreakOpportunity) -> Result<()> {
        let (text, session) = (self.text, self.services.fonts);
        let start = self.state.start;
        // Where the text ends that is left if the line ends here. It can be before
        // the box.
        let line_end = text.end_before(at.offset).max(self.state.line_start);
        let content_end = line_end.max(start);
        let is_last = at.offset as usize == text.shaped.text().len();

        let pieces = &text.pieces;
        let mut end = self.state.next;
        while pieces
            .get(end)
            .is_some_and(|piece| is_last || piece.range.start < at.offset)
        {
            end += 1;
        }
        self.push(start..at.offset, end);
        let reaches_on = pieces[..end]
            .last()
            .is_some_and(|p| p.range.end > at.offset);
        self.state.next = if reaches_on { end - 1 } else { end };

        let position = |offset| text.shaped.position(offset);
        let edges = |at: BreakOpportunity| text.shaped.edges(session, &at);
        let before = edges(BreakOpportunity {
            content_end: line_end,
            ..*at
        })?;
        let begin = text.start_after(at.offset);
        // Inside of a word nothing vanishes, and there are many such places.
        let after = if begin == at.offset {
            before
        } else {
            edges(BreakOpportunity {
                offset: begin,
                content_end: begin,
                kind: BreakKind::Allowed,
            })?
        };
        let distance = |from, to| {
            if from == to {
                0
            } else {
                position(to) - position(from)
            }
        };
        let mut gap = Joint {
            none: text.length(content_end..at.offset),
            before: Elastic::rigid(distance(content_end, line_end) + before.before),
            after: Elastic::rigid(distance(begin, at.offset) + after.after),
            ..Joint::default()
        };
        gap.cost.emergency = at.kind == BreakKind::Emergency;
        if at.kind == BreakKind::Hyphen {
            let before = at
                .offset
                .checked_sub(1)
                .and_then(|last| text.piece_at(last));
            let divides = |piece: &Piece| piece.frame.style.language.hyphenate;
            gap.cost.hyphen = if before.is_some_and(divides) {
                LineHyphen::Costly
            } else {
                LineHyphen::Free
            };
        }
        if at.kind == BreakKind::Mandatory {
            gap.cost.forced = BreakTo::Column;
            self.state.line_start = at.offset;
        }
        self.state.start = at.offset;
        self.state.gap = gap;
        Ok(())
    }

    /// Adds a box with the pieces up to number `end`.
    fn push(&mut self, range: Range<u32>, end: usize) {
        let text = self.text;
        let pieces = self.state.next..end;
        let content_end = text.end_before(range.end).max(range.start);
        // An empty range would count as a gap between two ideographs.
        let mut len = if content_end == range.start {
            Elastic::ZERO
        } else {
            text.length(range.start..content_end)
        };
        for number in pieces.clone() {
            super::collect::work(1);
            let piece = &text.pieces[number];
            // A piece of an object has one character, so no other box has it.
            len += piece.len;
            if number > pieces.start {
                let before = &text.pieces[number - 1].frame;
                len += between(Some(before), &[], Some(&piece.frame))
                    .joint(false)
                    .none;
            }
        }
        let mut joint = self.frames_joint(pieces.start);
        joint.none += self.state.gap.none;
        joint.before += self.state.gap.before;
        joint.after += self.state.gap.after;
        joint.cost.emergency = self.state.gap.cost.emergency;
        joint.cost.hyphen = self.state.gap.cost.hyphen;
        joint.cost.forced = self.state.gap.cost.forced;
        self.state.previous = end.checked_sub(1);
        self.list.push(
            joint,
            Item {
                len,
                notes: 0..0,
                floats: 0..0,
                payload: Pieces {
                    pieces: pieces.start as u32..pieces.end as u32,
                    text: range,
                },
            },
        );
    }
}

#[cfg(test)]
mod tests;
