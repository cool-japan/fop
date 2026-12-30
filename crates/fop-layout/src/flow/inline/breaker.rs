//! Where the lines of a paragraph end
//!
//! This is the total fit of Knuth and Plass (1981) with a result for every
//! paragraph: nothing is impossible, only expensive. A loose line costs
//! demerits; a violated keep, a hyphen in too many lines in a row, a break inside of a word
//! that is too long and a word that sticks out are ranks above them.

mod search;

use self::search::Search;
use super::items::{InlineKind, Line, Object, Paragraph, Piece};
use super::metrics::BlockLines;
use crate::events::{CONTENT_OVERFLOW, HYPHENATION_LADDER, KEEP_BROKEN, WORD_BROKEN};
use crate::flow::element::{BreakTo, Elastic, List, Payload, Tally};
use crate::flow::Mpt;
use crate::Services;
use fop_context::{Event, EventId, Severity};
use fop_core::style::TextAlign;
use fop_core::{FoTree, Result};
use fop_fonts::LineEnd;
use fop_types::Length;
use std::ops::{Add, Range};

/// A line may be this much too long, which nobody can see. It absorbs rounded
/// widths of the glyph runs.
pub(super) const TOLERANCE: Mpt = 50;

/// What the lines of a paragraph cost
///
/// The order is that of the fields: nothing makes up for a field above it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LineCost {
    /// How far boxes that are wider than their line stick out
    pub overflow: Mpt,
    /// Breaks inside of words
    pub emergency: u32,
    /// Lines with a hyphen beyond `hyphenation-ladder-count`
    pub ladder: u32,
    /// Violated conditions of `keep-together.within-line` and its neighbours
    pub keeps: Tally,
    /// Loose and tight lines, neighbours that are uneven, and hyphens
    pub demerits: u64,
}

impl Add for LineCost {
    type Output = Self;
    fn add(self, other: Self) -> Self {
        Self {
            overflow: self.overflow.saturating_add(other.overflow),
            emergency: self.emergency + other.emergency,
            ladder: self.ladder + other.ladder,
            keeps: self.keeps + other.keeps,
            demerits: self.demerits.saturating_add(other.demerits),
        }
    }
}

/// The widths of the lines
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Widths<'a> {
    /// Of the first lines, if they differ: for `text-indent` and beside floats
    pub first: &'a [Mpt],
    /// Of all others
    pub rest: Mpt,
}

impl Widths<'_> {
    fn get(&self, line: usize) -> Mpt {
        self.first.get(line).copied().unwrap_or(self.rest)
    }
}

/// The lines of a paragraph
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Broken {
    /// The joints at which the lines end; the last one is the end of the list.
    pub ends: Vec<usize>,
    /// What the lines cost
    pub cost: LineCost,
    /// How many lines have been considered, a measure for the work
    pub looks: u64,
}

/// How the block around a paragraph limits its lines
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LineFormat {
    /// The width of the block's content
    pub width: Mpt,
    /// `text-indent`, if the first line of the paragraph is the first one of the
    /// block (7.16.11)
    pub indent: Mpt,
    /// `last-line-end-indent` (7.16.3)
    pub end_indent: Mpt,
    /// How far floats push the start edge of the whole block. That is a part of the
    /// place of the lines, not of their width.
    pub displaced: Mpt,
    /// How far a word may stick out before it is broken at any letter
    pub overhang: Mpt,
}

/// What floats take of the room for a line
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Inset {
    /// At its start edge, and the same on a page that is bound at its end edge
    pub start: [Mpt; 2],
    /// At both edges together
    pub both: Mpt,
}

impl LineFormat {
    /// The width of the narrowest line and what a word has beyond it, for which
    /// [`Paragraph::new`] has to offer breaks inside of words
    #[must_use]
    pub fn narrowest(&self) -> Mpt {
        let width = self.width.min(self.width - self.indent);
        width.min(self.width - self.end_indent) + self.overhang
    }
}

impl Paragraph {
    /// Divides the paragraph into lines, with their heights and baselines. The rest of a
    /// paragraph has no indent.
    pub fn break_lines(&mut self, block: &BlockLines, format: &LineFormat) {
        self.break_lines_beside(block, format, &[]);
    }

    /// The same with floats beside the first lines
    pub fn break_lines_beside(
        &mut self,
        block: &BlockLines,
        format: &LineFormat,
        insets: &[Inset],
    ) {
        let end = self.items.len();
        self.lines.clear();
        if end <= self.first {
            return;
        }
        let closing = self.items.joint(end).copied().unwrap_or_default();
        // Room at the end of the last line is as good as a longer line.
        let mut indented = closing;
        indented.before += Elastic::rigid(format.end_indent);
        self.items.close(indented);
        let inset = |line: usize| insets.get(line).copied().unwrap_or_default();
        let indent = |line: usize| if line == 0 { format.indent } else { 0 };
        let special = insets.len().max(usize::from(format.indent != 0));
        let first: Vec<Mpt> = (0..special)
            .map(|line| (format.width - indent(line) - inset(line).both).max(0))
            .collect();
        let widths = Widths {
            first: &first,
            rest: format.width.max(0),
        };
        let ladder = self.ladder();
        let broken = break_lines(&self.items, self.first, widths, self.spaces(), ladder);
        super::collect::work(broken.looks);
        self.items.close(closing);
        let mut from = self.first;
        for (number, to) in broken.ends.into_iter().enumerate() {
            let size = block.line(self.line_pieces(from, to));
            let indent = indent(number);
            let Inset {
                start: [start, bound_at_end],
                both,
            } = inset(number);
            let end_indent = if to == end { format.end_indent } else { 0 };
            let forced = self.items.joint(to).map(|joint| joint.cost.forced);
            self.lines.push(Line {
                items: from as u32..to as u32,
                height: size.height,
                leading: size.leading,
                baseline: size.baseline,
                width: format.width - indent - both - end_indent,
                start: format.displaced + indent + start,
                flipped: bound_at_end - start,
                last: to == end || forced.is_some_and(|forced| forced != BreakTo::None),
            });
            from = to;
        }
    }

    /// The pieces that a line has something of. White space that vanishes at its
    /// ends does not count.
    pub(super) fn line_pieces(&self, from: usize, to: usize) -> impl Iterator<Item = &Piece> + '_ {
        let text = self.line_text(from, to);
        let pieces = self.pieces_of(from, to);
        let pieces = pieces.filter_map(|number| self.text.pieces.get(number));
        pieces.filter(move |piece| {
            super::collect::work(1);
            let range = piece.range.start.max(text.start)..piece.range.end.min(text.end);
            piece.kind == InlineKind::Nothing || !range.is_empty()
        })
    }

    /// The numbers of the pieces in the boxes between two joints
    pub(super) fn pieces_of(&self, from: usize, to: usize) -> Range<usize> {
        let pieces = |at: usize| self.items.get(at).map(|item| &item.payload.pieces);
        let last = to.checked_sub(1).filter(|&last| last >= from);
        match (pieces(from), last.and_then(pieces)) {
            (Some(first), Some(last)) => first.start as usize..last.end as usize,
            _ => 0..0,
        }
    }

    /// How much longer a line is than its room, 0 if it fits or can be shrunk to do so
    #[must_use]
    pub fn excess(&self, line: &Line) -> Mpt {
        let (from, to) = (line.items.start as usize, line.items.end as usize);
        let len = self.items.extent(from, to);
        let len = if self.spaces() == Spaces::Rigid {
            len.opt
        } else {
            len.min
        };
        let over = len - line.width;
        if over > TOLERANCE {
            over
        } else {
            0
        }
    }

    /// The byte where the text of a line ends
    #[must_use]
    pub(in crate::flow) fn line_end_offset(&self, line: usize) -> Option<u32> {
        let last = (self.lines.get(line)?.items.end as usize).checked_sub(1)?;
        Some(self.items.get(last)?.payload.text.end)
    }

    /// Whether something that can be seen is in a line before a byte of the text
    #[must_use]
    pub(in crate::flow) fn has_text_before(&self, line: usize, offset: u32) -> bool {
        self.line_offset(line)
            .is_some_and(|start| self.text.start_after(start) < offset)
    }

    /// Reports words that had to be broken in some of the lines, lines that are too long
    /// although nothing in them could be broken, and those that end where a keep of an
    /// inline with the strength `always` forbids it.
    ///
    /// There is no event if the block has the same keep: `keep-together="always"` sets
    /// it as well (5.11), usually for the sake of pages, and all inlines inherit it.
    /// Then it only makes the lines as few as possible.
    ///
    /// # Errors
    ///
    /// If one of the events stops the job
    pub fn report_lines(
        &self,
        lines: Range<usize>,
        tree: &FoTree,
        services: Services<'_>,
    ) -> Result<()> {
        // The word that a line ends inside of
        let word_at = |at: usize| {
            let words = &self.broken_words;
            let next = words.partition_point(|word| word.end <= at);
            words.get(next).filter(|word| word.start < at)
        };
        let numbers = lines.clone();
        let lines = self.lines.get(lines).unwrap_or_default();
        // The end of the last word that has been reported. One that goes on from the
        // line before has been reported with that line.
        let first = lines.first().map(|line| line.items.start as usize);
        let mut reported = first.and_then(word_at).map_or(0, |word| word.end);
        for (number, line) in numbers.zip(lines) {
            let (from, to) = (line.items.start as usize, line.items.end as usize);
            for piece in &self.text.pieces[self.pieces_of(from, to)] {
                if let Some(Object::Container(container)) = piece.object.as_deref() {
                    let viewport = &container.viewport;
                    viewport.report(viewport.size, tree, services)?;
                }
            }
            if let Some(word) = word_at(to).filter(|_| to > reported) {
                let start = word.start;
                reported = word.end;
                let word = self.excerpt(start, reported);
                let message = format!("the word \"{word}\" is wider than its line and is broken");
                self.report(WORD_BROKEN, message, ("word", word), start, tree, services)?;
            }
            let joint = self.items.joint(to).filter(|_| to < self.items.len());
            let broken = joint.is_some_and(|joint| {
                let cost = &joint.cost;
                cost.forced == BreakTo::None
                    && !cost.emergency
                    && cost.column.always > 0
                    && self.frame.keep_together[0].always == 0
            });
            if broken {
                let text = self.excerpt(from, to);
                let message = format!("the line \"{text}\" ends where a keep forbids it");
                self.report(KEEP_BROKEN, message, ("line", text), to - 1, tree, services)?;
            }
            if self.ends_ladder(number) {
                let text = self.excerpt(from, to);
                let message = format!(
                    "the line \"{text}\" ends with a hyphen, as more lines before it than \
                     hyphenation-ladder-count allows"
                );
                let parameter = ("line", text);
                self.report(HYPHENATION_LADDER, message, parameter, from, tree, services)?;
            }
            let over = self.excess(line);
            if over > 0 {
                let text = self.excerpt(from, to);
                let over = Length::from_mpt(over);
                let message = format!("the line \"{text}\" is {over} wider than its area");
                self.report(
                    CONTENT_OVERFLOW,
                    message,
                    ("line", text),
                    from,
                    tree,
                    services,
                )?;
            }
        }
        Ok(())
    }

    /// How many lines in a row may end with a hyphen
    fn ladder(&self) -> Option<u32> {
        self.frame.style.language.hyphenation_ladder_count
    }

    /// Whether this line is the first one of a row that is beyond the limit
    fn ends_ladder(&self, line: usize) -> bool {
        let is_hyphenated = |line: &Line| self.line_end(line.items.end as usize) == LineEnd::Hyphen;
        let before = self.lines.get(..=line).unwrap_or_default().iter().rev();
        self.ladder().is_some_and(|limit| {
            let limit = limit as usize;
            before
                .take(limit + 2)
                .take_while(|line| is_hyphenated(line))
                .count()
                == limit + 1
        })
    }

    /// What of its lines is elastic
    pub(super) fn spaces(&self) -> Spaces {
        if self.frame.style.text.align == TextAlign::Justify {
            return Spaces::Elastic;
        }
        if self.text.has_elastic_leader {
            Spaces::Shrinking
        } else {
            Spaces::Rigid
        }
    }

    /// The beginning of the text between two joints, for a message
    fn excerpt(&self, from: usize, to: usize) -> String {
        const LONGEST: usize = 40;
        let range = self.line_text(from, to);
        let text = self.text.shaped.text();
        let text = text.get(range.start as usize..range.end as usize);
        // An object is one character that says nothing to the reader.
        let text = text.unwrap_or_default().replace('\u{FFFC}', "[object]");
        match text.char_indices().nth(LONGEST) {
            Some((end, _)) => format!("{}…", &text[..end]),
            None => text,
        }
    }

    /// Reports something about the box after a joint, where its object begins.
    fn report(
        &self,
        id: EventId,
        message: String,
        (name, value): (&'static str, String),
        joint: usize,
        tree: &FoTree,
        services: Services<'_>,
    ) -> Result<()> {
        let piece = self.items.get(joint).and_then(|item| {
            let first = item.payload.pieces.start as usize;
            self.text.pieces.get(first)
        });
        let mut event = Event::new(id, Severity::Warning, message).with_param(name, value);
        if let Some(node) = piece.and_then(|piece| tree.get(piece.frame.node)) {
            event = event.at(node.location);
        }
        Ok(services.ctx.report(event)?)
    }
}

/// What of a line can have another length than its best one
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spaces {
    /// In justified text everything
    Elastic,
    /// In ragged text nothing
    Rigid,
    /// In ragged text with leaders, what can be shorter. A line gets shorter as far as it
    /// has to and at no cost, because every length of a leader is as good (7.22.4); it
    /// does not get longer.
    Shrinking,
}

impl From<bool> for Spaces {
    /// For text without leaders, which is justified or not
    fn from(justify: bool) -> Self {
        if justify {
            Self::Elastic
        } else {
            Self::Rigid
        }
    }
}

/// Breaks the content of a closed list into lines.
///
/// `from` is the joint at which the first line begins, so that a paragraph can
/// go on with other widths after a page break. `spaces` can be `true` for justified text,
/// in which spaces take up the room left over in a line, and `false` for other text. The
/// length of a line has to be the [sum](List::inner) of its boxes and joints. No more lines
/// in a row than `ladder` should end with a hyphen.
#[must_use]
pub fn break_lines<P: Payload>(
    list: &List<P>,
    from: usize,
    widths: Widths<'_>,
    spaces: impl Into<Spaces>,
    ladder: Option<u32>,
) -> Broken {
    Search::new(list, from, widths, spaces.into(), ladder).run()
}
