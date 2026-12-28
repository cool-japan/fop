//! Where the lines of a paragraph end
//!
//! This is the total fit of Knuth and Plass (1981) with a result for every
//! paragraph: nothing is impossible, only expensive. A loose line costs
//! demerits; a violated keep, a break inside of a word and a word that sticks
//! out are ranks above them.

use super::items::{InlineKind, Line, Object, Paragraph, Piece};
use super::metrics::BlockLines;
use crate::flow::element::{BreakTo, Elastic, List, Payload, Tally};
use crate::flow::style::{CONTENT_OVERFLOW, KEEP_BROKEN, WORD_BROKEN};
use crate::flow::Mpt;
use crate::Services;
use fop_context::{Event, EventId, Severity};
use fop_core::style::TextAlign;
use fop_core::{FoTree, Result};
use fop_types::Length;
use std::ops::{Add, Range};

/// A line may be this much too long, which nobody can see. It absorbs rounded
/// widths of the glyph runs.
pub(super) const TOLERANCE: Mpt = 50;

/// The demerits for neighbours whose spaces differ by more than one class
const UNEVEN: u64 = 10_000;

/// What the lines of a paragraph cost
///
/// The order is that of the fields: nothing makes up for a field above it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LineCost {
    /// How far boxes that are wider than their line stick out
    pub overflow: Mpt,
    /// Breaks inside of words
    pub emergency: u32,
    /// Violated conditions of `keep-together.within-line` and its neighbours
    pub keeps: Tally,
    /// Loose and tight lines, and neighbours that are uneven
    pub demerits: u64,
}

impl Add for LineCost {
    type Output = Self;
    fn add(self, other: Self) -> Self {
        Self {
            overflow: self.overflow.saturating_add(other.overflow),
            emergency: self.emergency + other.emergency,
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
    /// The width of the narrowest line, for which
    /// [`Paragraph::new`] has to offer breaks inside of words
    #[must_use]
    pub fn narrowest(&self) -> Mpt {
        let width = self.width.min(self.width - self.indent);
        width.min(self.width - self.end_indent)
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
        let broken = break_lines(&self.items, self.first, widths, self.spaces());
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
    fn line_pieces(&self, from: usize, to: usize) -> impl Iterator<Item = &Piece> + '_ {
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
        let inside = |at: usize| {
            let joint = self.items.joint(at);
            joint.is_some_and(|joint| joint.cost.emergency)
        };
        let word_end = |at: usize| {
            let mut after = at + 1..self.items.len();
            let end = after.find(|&at| !inside(at));
            end.unwrap_or(self.items.len())
        };
        let lines = self.lines.get(lines).unwrap_or_default();
        // The end of the last word that has been reported. One that goes on from the
        // line before has been reported with that line.
        let first = lines.first().map(|line| line.items.start as usize);
        let mut reported = first.filter(|&at| inside(at)).map_or(0, word_end);
        for line in lines {
            let (from, to) = (line.items.start as usize, line.items.end as usize);
            for piece in &self.text.pieces[self.pieces_of(from, to)] {
                if let Some(Object::Container(container)) = piece.object.as_deref() {
                    let viewport = &container.viewport;
                    viewport.report(viewport.size, tree, services)?;
                }
            }
            if to > reported && inside(to) {
                let start = (0..to).rev().find(|&at| !inside(at)).unwrap_or(0);
                reported = word_end(to);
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
        let text = text.unwrap_or_default();
        match text.char_indices().nth(LONGEST) {
            Some((end, _)) => format!("{}…", &text[..end]),
            None => text.into(),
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

/// A state of the search: a joint at which a line may begin
#[derive(Clone, Copy, Debug)]
struct Node {
    joint: usize,
    /// The number of the line that begins there, but no more than there are
    /// special widths
    line: usize,
    /// The class of the line that ends there: 0 is tight, 3 very loose.
    fitness: usize,
    cost: LineCost,
    previous: usize,
    /// The lines from here that are considered although they are short
    short: ShortLines,
}

/// Which lines that are less than half full may begin at a joint
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ShortLines {
    /// All of them
    All,
    /// Those that cost less than this, apart from demerits. This is the cost of
    /// the best line, which is the one to the given joint.
    Cheaper(LineCost, usize),
}

/// A [`Node`] that can still lead on, with what the search needs to know of it at
/// every joint
#[derive(Clone, Copy, Debug)]
struct Open {
    /// The number of the node
    at: usize,
    joint: usize,
    /// Where its line would have begun without a break
    origin: Elastic,
    /// The width of its line
    width: Mpt,
    short: ShortLines,
}

/// The end of a line, wherever it begins
#[derive(Clone, Copy, Debug)]
struct End {
    /// What the break costs
    rank: LineCost,
    /// Whether a line must end there
    forced: bool,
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

/// The search for the lines of one paragraph
struct Search<'a, P> {
    list: &'a List<P>,
    widths: Widths<'a>,
    spaces: Spaces,
    /// For every joint the next one after it at which a line must end
    forced: Vec<usize>,
    from: usize,
    looks: u64,
}

/// Breaks the content of a closed list into lines.
///
/// `from` is the joint at which the first line begins, so that a paragraph can
/// go on with other widths after a page break. `spaces` can be `true` for justified text,
/// in which spaces take up the room left over in a line, and `false` for other text.
#[must_use]
pub fn break_lines<P: Payload>(
    list: &List<P>,
    from: usize,
    widths: Widths<'_>,
    spaces: impl Into<Spaces>,
) -> Broken {
    Search::new(list, from, widths, spaces.into()).run()
}

impl<'a, P: Payload> Search<'a, P> {
    fn new(list: &'a List<P>, from: usize, widths: Widths<'a>, spaces: Spaces) -> Self {
        let end = list.len();
        let mut search = Self {
            list,
            widths,
            spaces,
            forced: vec![end; end.saturating_sub(from) + 1],
            from,
            looks: 0,
        };
        let mut next = end;
        for joint in (from..end).rev() {
            search.forced[joint - from] = next;
            if search.is_forced(joint) {
                next = joint;
            }
        }
        search
    }

    fn is_forced(&self, joint: usize) -> bool {
        let forced = |cost: BreakTo| cost != BreakTo::None;
        joint == self.list.len()
            || self
                .list
                .joint(joint)
                .is_some_and(|j| forced(j.cost.forced))
    }

    /// What a break costs, without the demerits of the line before it
    fn rank(&self, joint: usize) -> LineCost {
        if self.is_forced(joint) {
            return LineCost::default();
        }
        self.list
            .joint(joint)
            .map_or_else(LineCost::default, |joint| LineCost {
                emergency: u32::from(joint.cost.emergency),
                keeps: joint.cost.column,
                ..LineCost::default()
            })
    }

    /// The length of a line as far as it is elastic
    fn extent(&self, a: usize, b: usize) -> Elastic {
        self.limited(self.list.extent(a, b))
    }

    /// What a length in a line can become
    fn limited(&self, len: Elastic) -> Elastic {
        match self.spaces {
            Spaces::Elastic => len,
            Spaces::Rigid => Elastic::rigid(len.opt),
            Spaces::Shrinking => Elastic {
                max: len.opt,
                ..len
            },
        }
    }

    /// Whether a line is too long, and all longer ones are as well
    fn is_too_long(&self, a: usize, b: usize, width: Mpt) -> bool {
        let start = self.list.joint(a).map_or(Elastic::ZERO, |j| j.after);
        let inner = start + self.list.inner(a, b);
        self.limited(inner).min > width + TOLERANCE
    }

    /// The cost of the line from one joint to another and its class, or `None` if it
    /// is too long
    fn line(&self, a: usize, b: usize, width: Mpt) -> Option<(LineCost, usize)> {
        let end = End {
            rank: self.rank(b),
            forced: self.is_forced(b),
        };
        self.cost(self.extent(a, b), end, b == a + 1, width)
    }

    /// The cost of a line of this length and its class, or `None` if it is too long.
    /// `single` tells whether it has only one box.
    fn cost(&self, len: Elastic, end: End, single: bool, width: Mpt) -> Option<(LineCost, usize)> {
        let mut cost = end.rank;
        if len.min > width + TOLERANCE {
            // A line takes one box, whether it fits or not.
            cost.overflow = len.min - width;
            return single.then_some((cost, 0));
        }
        let slack = (width - len.opt) as f64;
        let give = (len.opt - len.min) as f64;
        let room = if self.spaces == Spaces::Elastic {
            (len.max - len.opt) as f64
        } else {
            width as f64 / 6.0
        };
        let ratio = if slack < 0.0 && self.spaces == Spaces::Shrinking {
            0.0
        } else if slack < 0.0 && give > 0.0 {
            (slack / give).max(-1.0)
        } else if slack <= 0.0 || end.forced {
            0.0
        } else {
            slack / room.max(width as f64 / 200.0)
        };
        let size = ratio.abs();
        let badness = 10.0 + (100.0 * size * size * size).min(1_000_000.0);
        cost.demerits = (badness * badness) as u64;
        let fitness = match ratio {
            r if r < -0.5 => 0,
            r if r <= 0.5 => 1,
            r if r <= 1.0 => 2,
            _ => 3,
        };
        Some((cost, fitness))
    }

    /// Finds out which short lines may begin at a joint. Lines that are less
    /// than half full are of use only if a longer one costs more; so few lines
    /// are open, however wide they are.
    fn short_lines(&mut self, a: usize, line: usize) -> ShortLines {
        if line < self.widths.first.len() || a == self.list.len() {
            return ShortLines::All;
        }
        let width = self.widths.rest;
        // The last joint that is not too far: in growing steps beyond it, so that the
        // length of the paragraph does not matter, and then between the last two
        let (mut fits, end) = (a + 1, self.forced[a - self.from] + 1);
        let mut step = 1;
        let mut over = loop {
            let next = fits + step;
            if next >= end {
                break end;
            }
            self.looks += 1;
            if self.is_too_long(a, next, width) {
                break next;
            }
            fits = next;
            step *= 2;
        };
        while over - fits > 1 {
            self.looks += 1;
            let middle = fits + (over - fits) / 2;
            if self.is_too_long(a, middle, width) {
                over = middle;
            } else {
                fits = middle;
            }
        }
        // From there back to one that costs nothing
        let mut least: Option<(LineCost, usize)> = None;
        let mut b = fits;
        while b > a {
            self.looks += 1;
            if let Some((cost, _)) = self.line(a, b, width) {
                let cost = LineCost {
                    demerits: 0,
                    ..cost
                };
                if least.is_none_or(|(l, _)| cost < l) {
                    least = Some((cost, b));
                }
                if cost == LineCost::default() || self.is_short(a, b, width) {
                    break;
                }
            }
            b -= 1;
        }
        least.map_or(ShortLines::All, |(cost, at)| ShortLines::Cheaper(cost, at))
    }

    fn is_short(&self, a: usize, b: usize, width: Mpt) -> bool {
        2 * self.list.extent(a, b).opt < width
    }

    fn run(mut self) -> Broken {
        let end = self.list.len();
        let special = self.widths.first.len();
        let short = self.short_lines(self.from, 0);
        let mut nodes = vec![Node {
            joint: self.from,
            line: 0,
            fitness: 1,
            cost: LineCost::default(),
            previous: 0,
            short,
        }];
        let mut active = vec![self.open(&nodes, 0)];
        // For each class there is one break, or few if first lines are different.
        let mut best: Vec<Node> = Vec::new();
        for b in self.from + 1..=end {
            let end = End {
                rank: self.rank(b),
                forced: self.is_forced(b),
            };
            // In a text without spaces nearly every joint is open for a whole line, so
            // everything that does not depend on the start of the line is found out once.
            let reach = self.reach(b);
            let break_before = self.list.joint(b).map_or(Elastic::ZERO, |j| j.before);
            self.looks += active.len() as u64;
            active.retain(|open| {
                let inner = reach - open.origin;
                let len = self.limited(inner + break_before);
                let waits = matches!(open.short, ShortLines::Cheaper(_, last) if b < last);
                // Most lines are less than half full and of no use.
                let useful = match open.short {
                    ShortLines::All => true,
                    ShortLines::Cheaper(least, _) => {
                        !waits || end.forced || 2 * len.opt >= open.width || end.rank < least
                    }
                };
                if useful {
                    let single = b == open.joint + 1;
                    if let Some((cost, fitness)) = self.cost(len, end, single, open.width) {
                        let node = &nodes[open.at];
                        let uneven = u64::from(fitness.abs_diff(node.fitness) > 1) * UNEVEN;
                        let mut cost = node.cost + cost;
                        cost.demerits = cost.demerits.saturating_add(uneven);
                        offer(
                            &mut best,
                            Node {
                                joint: b,
                                line: (node.line + 1).min(special),
                                fitness,
                                cost,
                                previous: open.at,
                                short: ShortLines::All,
                            },
                        );
                    }
                }
                // With negative spaces a line can be too long at first and fit
                // later. Every open joint has to lead on.
                !end.forced && (waits || self.limited(inner).min <= open.width + TOLERANCE)
            });
            for mut node in best.drain(..) {
                if self.crowded(&nodes, &mut active, &node) {
                    continue;
                }
                node.short = self.short_lines(b, node.line);
                nodes.push(node);
                active.push(self.open(&nodes, nodes.len() - 1));
            }
        }
        let last = active.iter().map(|open| open.at);
        let last = last.min_by_key(|&at| nodes[at].cost);
        let mut at = last.unwrap_or(0);
        let cost = nodes[at].cost;
        let mut ends = Vec::new();
        while at != 0 {
            ends.push(nodes[at].joint);
            at = nodes[at].previous;
        }
        ends.reverse();
        Broken {
            ends,
            cost,
            looks: self.looks,
        }
    }

    fn open(&self, nodes: &[Node], at: usize) -> Open {
        let Node {
            joint, line, short, ..
        } = nodes[at];
        let ends = joint == self.list.len();
        Open {
            at,
            joint,
            origin: if ends {
                Elastic::ZERO
            } else {
                self.list.origin(joint)
            },
            width: self.widths.get(line),
            short,
        }
    }

    /// Where the box in front of a joint ends if there are no breaks. The distance to
    /// the [`origin`](List::origin) of another joint is the length of a line without the
    /// break at its end.
    fn reach(&self, joint: usize) -> Elastic {
        let start = self
            .list
            .joint(self.from)
            .map_or(Elastic::ZERO, |j| j.after);
        self.list.origin(self.from) + start + self.list.inner(self.from, joint)
    }

    /// Breaks closer than 1/256 of the line count as one, so that a very wide
    /// line does not keep thousands of them open.
    ///
    /// Returns whether an open break near `node` is at least as cheap and leads
    /// on beyond it; one that is more expensive is closed.
    fn crowded(&self, nodes: &[Node], active: &mut Vec<Open>, node: &Node) -> bool {
        if node.joint == self.list.len() {
            return false;
        }
        let near = self.widths.get(node.line) / 256;
        let origin = self.list.origin(node.joint).opt;
        let alike = active.iter().rposition(|open| {
            let other = &nodes[open.at];
            origin - open.origin.opt < near
                && open.joint > self.from
                && matches!(open.short, ShortLines::Cheaper(_, last) if last > node.joint)
                && (other.fitness, other.line) == (node.fitness, node.line)
        });
        let Some(alike) = alike else {
            return false;
        };
        if nodes[active[alike].at].cost <= node.cost {
            return true;
        }
        active.remove(alike);
        false
    }
}

/// Keeps the cheapest state of each class and line number.
fn offer(best: &mut Vec<Node>, node: Node) {
    let same = best
        .iter_mut()
        .find(|n| (n.fitness, n.line) == (node.fitness, node.line));
    match same {
        Some(old) if old.cost <= node.cost => {}
        Some(old) => *old = node,
        None => best.push(node),
    }
}
