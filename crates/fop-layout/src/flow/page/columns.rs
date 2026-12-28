//! Sections of equal `span`, and columns of equal height
//!
//! A page holds sections, one below the other: blocks with `span="all"` in one column, and what
//! is between them in as many as the region body has. `Search` finds all joints at which the
//! text of a page can end, with the least height that each of them needs. So a section that
//! another one follows is balanced: its columns are as low as they can be. `arrange` tells
//! which column has which boxes when the end of the page is known. The columns of the last
//! section of a page are filled one after the other.

use super::breaker::{is_too_long, Cost};
use crate::flow::block::{BlockItem, Measure};
use crate::flow::build::work;
use crate::flow::element::{BreakTo, Elastic, List};
use crate::flow::Mpt;
use fop_context::Context;
use fop_core::{FopError, Result};
use std::collections::BTreeMap;

/// The columns of a region body, all of the same width
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Columns {
    /// How many there are
    pub count: u16,
    /// The width of each of them
    pub width: Mpt,
    /// What is between two of them
    pub gap: Mpt,
    /// The width of the region
    pub span: Mpt,
}

impl Columns {
    /// `None` if they would have no width.
    ///
    /// 6.4.14 has the formula for it.
    #[must_use]
    pub fn new(span: Mpt, count: u32, gap: Mpt) -> Option<Self> {
        let all = Mpt::from(count.max(1));
        let width = (span - (all - 1).saturating_mul(gap)) / all;
        let count = u16::try_from(count.max(1)).ok()?;
        (count == 1 || width > 0).then_some(Self {
            count,
            width,
            gap,
            span,
        })
    }

    /// The whole region as one column
    #[must_use]
    pub const fn one(span: Mpt) -> Self {
        Self {
            count: 1,
            width: span,
            gap: 0,
            span,
        }
    }

    /// The widths for blocks of either `span`
    #[must_use]
    pub const fn measure(&self) -> Measure {
        Measure {
            column: self.width,
            span: self.span,
        }
    }

    /// Where a column begins after the start-edge of the region
    #[must_use]
    pub fn start(&self, column: u16) -> Mpt {
        Mpt::from(column) * (self.width + self.gap)
    }
}

/// How many ways to one joint are kept, of which each costs less than the lower ones
const MOST: usize = 16;

/// Where the text of a page begins
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Start {
    /// The joint
    pub joint: usize,
    /// The column. If it is not the first one, those before it are final.
    pub column: u16,
    /// The height of the sections above
    pub used: Mpt,
    /// The height of the highest of the columns that are final
    pub tallest: Mpt,
    /// The height of all of them
    pub text: Mpt,
}

impl Start {
    /// At the top of a page
    pub const fn page(joint: usize) -> Self {
        Self {
            joint,
            column: 0,
            used: 0,
            tallest: 0,
            text: 0,
        }
    }
}

/// The room that a page has for text
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Room {
    /// How many columns it has
    pub columns: u16,
    /// How high they are
    pub len: Mpt,
    /// Whether no column may end where what follows is laid out again
    pub is_final: bool,
}

/// A way to place the text of a page up to a joint
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Way {
    pub to: usize,
    /// What the ends of the columns before the last one cost
    pub cost: Cost,
    /// The height that the text needs
    pub height: Elastic,
    /// How much of this the columns leave empty, as if every line was as wide as the page. This
    /// depends only on what is in the sections.
    pub empty: Mpt,
    /// The [`Base`] of the last section
    base: usize,
}

impl Way {
    /// The text of a page with one column
    pub fn whole(to: usize, height: Elastic) -> Self {
        Self {
            to,
            cost: Cost::default(),
            height,
            empty: 0,
            base: 0,
        }
    }
}

/// The sections above another one
#[derive(Clone, Copy, Debug)]
struct Base {
    /// Where the next section begins
    joint: usize,
    cost: Cost,
    height: Elastic,
    empty: Mpt,
    /// An index below its own; the first one refers to itself.
    previous: usize,
}

/// The columns of a section up to one that ends at a joint
#[derive(Clone, Copy, Debug)]
struct Label {
    cost: Cost,
    /// The height of the highest one
    height: Elastic,
}

impl Label {
    fn is_as_good(&self, other: &Self) -> bool {
        self.cost <= other.cost
            && self.height.opt <= other.height.opt
            && self.height.min <= other.height.min
    }
}

/// The section that a [`Search`] looks at next
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Section {
    /// Where it begins
    pub joint: usize,
    /// How many columns it has, or how many are left of them
    pub columns: u16,
    /// How high they can be
    pub len: Mpt,
}

/// Finds the ways to end one page.
#[derive(Debug)]
pub(super) struct Search {
    start: Start,
    room: Room,
    bases: Vec<Base>,
    /// The first of the bases of the section that is looked at next
    first: usize,
    pub ways: Vec<Way>,
}

impl Search {
    pub fn new(start: Start, room: Room) -> Self {
        let mut search = Self {
            start,
            room,
            bases: vec![Base {
                joint: start.joint,
                cost: Cost::default(),
                height: Elastic::rigid(start.used),
                empty: 0,
                previous: 0,
            }],
            first: 0,
            ways: Vec::new(),
        };
        if start.column > 0 {
            // Nothing else may fit this page.
            search.ways.push(Way {
                to: start.joint,
                cost: Cost::default(),
                height: Elastic::rigid(start.used + start.tallest),
                empty: empty(start.tallest, start.text, room.columns),
                base: 0,
            });
        }
        search
    }

    /// The next section on the page, if there is room for one. The box after its first joint
    /// has to be known.
    pub fn section(&self, list: &List<BlockItem>) -> Option<Section> {
        let bases = self.bases.get(self.first..)?;
        let used = bases.iter().map(|base| base.height.min).min()?;
        let joint = bases.first()?.joint;
        let begun = if self.first == 0 {
            self.start.column
        } else {
            0
        };
        Some(Section {
            joint,
            columns: columns_at(list, joint, self.room.columns).saturating_sub(begun),
            len: self.room.len - used,
        })
    }

    /// Adds the ways to end the page in the section, of which the boxes up to the joint `reach`
    /// can be used.
    ///
    /// # Errors
    ///
    /// The job is cancelled or has no time left. Many columns with many lines are much work.
    pub fn look(
        &mut self,
        list: &List<BlockItem>,
        section: Section,
        reach: usize,
        ctx: &Context,
    ) -> Result<()> {
        let is_first = self.first == 0;
        let is_top = is_first && self.start.column == 0 && self.start.used == 0;
        let (height, text) = if is_first {
            (self.start.tallest, self.start.text)
        } else {
            (0, 0)
        };
        let all = columns_at(list, section.joint, self.room.columns);
        let pieces = Pieces {
            list,
            page: self.room.len,
            len: section.len,
            is_top,
        };
        let begin = Label {
            cost: Cost::default(),
            height: Elastic::rigid(height),
        };
        // The best columns up to each joint, however many they are
        let mut found: BTreeMap<usize, Vec<Label>> = BTreeMap::new();
        let mut starts = BTreeMap::from([(section.joint, vec![begin])]);
        for _ in 0..section.columns {
            let mut ends: BTreeMap<usize, Vec<Label>> = BTreeMap::new();
            for (&from, labels) in &starts {
                ctx.checkpoint()?;
                let left = if from == section.joint {
                    Cost::default()
                } else {
                    column_break(list, from)
                };
                for to in from + 1..=reach {
                    work(1);
                    if let Some(piece) = pieces.get(from, to) {
                        let ends = ends.entry(to).or_default();
                        for label in labels {
                            let height = Elastic {
                                min: label.height.min.max(piece.len.min),
                                opt: label.height.opt.max(piece.len.opt),
                                max: label.height.max.max(piece.len.max),
                            };
                            let mut cost = label.cost + left;
                            cost.overflow += piece.overflow;
                            add(ends, Label { cost, height });
                        }
                    }
                    if stops(list, to) != Stop::No || is_too_long(list, from, to, section.len) {
                        break;
                    }
                }
            }
            starts.clear();
            for (to, labels) in ends {
                let known = found.entry(to).or_default();
                let mut new = labels;
                // More columns for the same boxes are of no use.
                new.retain(|label| !known.iter().any(|known| known.is_as_good(label)));
                if new.is_empty() {
                    continue;
                }
                new.iter().for_each(|&label| add(known, label));
                let goes_on = matches!(stops(list, to), Stop::No | Stop::Column);
                if goes_on && !(self.room.is_final && is_remade(list, to)) {
                    starts.insert(to, new);
                }
            }
        }
        let mut bases: Vec<Base> = Vec::new();
        let above = self.first..self.bases.len();
        for (to, labels) in found {
            let mut ways: Vec<Way> = Vec::new();
            let text = text + list.inner(section.joint, to).opt;
            for (number, label) in above
                .clone()
                .flat_map(|n| labels.iter().map(move |l| (n, l)))
            {
                let base = self.bases[number];
                let way = Way {
                    to,
                    cost: base.cost + label.cost,
                    height: base.height + label.height,
                    empty: base.empty + empty(label.height.opt, text, all),
                    base: number,
                };
                let is_as_good = |a: &Way, b: &Way| {
                    a.cost <= b.cost && a.height.opt <= b.height.opt && a.height.min <= b.height.min
                };
                if way.height.min > self.room.len || ways.iter().any(|w| is_as_good(w, &way)) {
                    continue;
                }
                ways.retain(|w| !is_as_good(&way, w));
                ways.push(way);
            }
            if stops(list, to) == Stop::Section {
                bases.extend(ways.iter().map(|way| Base {
                    joint: to,
                    cost: way.cost,
                    height: way.height,
                    empty: way.empty,
                    previous: way.base,
                }));
            }
            self.ways.append(&mut ways);
        }
        self.first = self.bases.len();
        self.bases.append(&mut bases);
        Ok(())
    }

    /// Looks at all sections up to a joint. The boxes have to be there.
    fn look_up_to(&mut self, list: &List<BlockItem>, to: usize, ctx: &Context) -> Result<()> {
        while let Some(section) = self.section(list).filter(|s| s.joint < to) {
            self.look(list, section, to, ctx)?;
        }
        Ok(())
    }

    /// The sections on the way to the end of a page: where they begin and the height of each
    fn sections(&self, way: &Way) -> Vec<(usize, Elastic)> {
        let mut sections = Vec::new();
        let (mut at, mut end) = (way.base, way.height);
        loop {
            let base = self.bases[at];
            sections.push((base.joint, end - base.height));
            if at == 0 {
                break;
            }
            (at, end) = (base.previous, base.height);
        }
        sections.reverse();
        sections
    }
}

/// How much of a section with columns of this height is empty, spread over all columns. `text` is
/// the height that its content would have in one of them. It can be a little higher than all
/// columns together, because a break drops the space around it.
fn empty(height: Mpt, text: Mpt, columns: u16) -> Mpt {
    height - text / Mpt::from(columns.max(1))
}

/// Adds a label unless another one is as good.
fn add(labels: &mut Vec<Label>, new: Label) {
    if labels.iter().any(|label| label.is_as_good(&new)) {
        return;
    }
    labels.retain(|label| !new.is_as_good(label));
    labels.push(new);
    if labels.len() > MOST {
        let worst = (0..labels.len()).max_by_key(|&at| labels[at].cost);
        worst.map(|worst| labels.swap_remove(worst));
    }
}

/// What ends at a joint in any case
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stop {
    No,
    Column,
    Section,
    Page,
}

fn stops(list: &List<BlockItem>, joint: usize) -> Stop {
    let is_end = list.is_closed() && joint == list.len();
    match list.joint(joint).map(|joint| joint.cost) {
        _ if is_end => Stop::Page,
        Some(cost) if cost.forced > BreakTo::Column => Stop::Page,
        Some(cost) if cost.section => Stop::Section,
        Some(cost) if cost.forced == BreakTo::Column => Stop::Column,
        _ => Stop::No,
    }
}

/// Whether the content after a joint is another one after a break there
fn is_remade(list: &List<BlockItem>, joint: usize) -> bool {
    list.joint(joint).is_some_and(|joint| joint.cost.remake)
}

/// Whether what begins at a joint has a break before it in any case: another section begins
/// there, or a break is asked for
pub(super) fn is_stop(list: &List<BlockItem>, joint: usize) -> bool {
    stops(list, joint) != Stop::No
}

/// Whether no other column of the same section can begin at a joint
pub(super) fn is_last_column(list: &List<BlockItem>, joint: usize) -> bool {
    matches!(stops(list, joint), Stop::Section | Stop::Page)
}

/// The number of columns of the section with the box after a joint
fn columns_at(list: &List<BlockItem>, joint: usize, columns: u16) -> u16 {
    let spans = list.get(joint).is_some_and(|box_| box_.payload.frame.spans);
    if spans {
        1
    } else {
        columns.max(1)
    }
}

/// What it costs that a column ends at a joint and the next one begins there
fn column_break(list: &List<BlockItem>, joint: usize) -> Cost {
    let cost = list.joint(joint).map(|joint| joint.cost);
    let cost = cost.filter(|cost| cost.forced == BreakTo::None);
    cost.map_or_else(Cost::default, |cost| Cost {
        always: u32::from(cost.column.always),
        keeps: cost.column.integers,
        lines: u32::from(cost.lines),
        ..Cost::default()
    })
}

/// The boxes of one column
struct Pieces<'a> {
    list: &'a List<BlockItem>,
    /// The height of the page
    page: Mpt,
    /// The height of the column
    len: Mpt,
    /// Whether nothing is above the columns
    is_top: bool,
}

#[derive(Clone, Copy)]
struct Fitting {
    len: Elastic,
    overflow: Mpt,
    repeat: bool,
}

impl Pieces<'_> {
    /// The boxes between two joints, unless they are too high for a column. One box that is
    /// higher than the page is in a column at the top of a page.
    fn get(&self, from: usize, to: usize) -> Option<Fitting> {
        let list = self.list;
        let repeated = |joint, side: usize| {
            let joint = list.joint(joint);
            joint.map_or(Elastic::ZERO, |joint| joint.repeated[side])
        };
        let mut len = list.extent(from, to);
        let first = if to == from + 1 {
            len
        } else {
            list.extent(from, from + 1)
        };
        let is_free = |to| repeated(from, 1) + repeated(to, 0) == Elastic::ZERO;
        let repeat = first.min <= self.page || is_free(from + 1);
        if !repeat {
            len = len - repeated(from, 1) - repeated(to, 0);
        }
        let is_high = self.is_top && to == from + 1 && len.min > self.page;
        if len.min > self.len && !is_high {
            return None;
        }
        Some(if is_high {
            Fitting {
                len: Elastic::rigid(self.page),
                overflow: len.min - self.page,
                repeat,
            }
        } else {
            Fitting {
                len,
                overflow: 0,
                repeat,
            }
        })
    }
}

/// The boxes in one column of a page
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Piece {
    pub from: usize,
    pub to: usize,
    pub column: u16,
    /// The number of columns of its section
    pub columns: u16,
    /// The height of the sections above
    pub used: Mpt,
    /// How far spaces are shrunk
    pub ratio: f64,
    pub repeat: bool,
    pub overflow: Mpt,
}

/// Divides the text of a page among its columns. The page ends at `to`, where the
/// [way](Search::ways) there has this cost and height. The text can be as high as `len`.
pub(super) fn arrange(
    list: &List<BlockItem>,
    (start, room): (Start, Room),
    (to, cost, height): (usize, Cost, Elastic),
    len: Mpt,
    ctx: &Context,
) -> Result<Vec<Piece>> {
    let mut search = Search::new(start, room);
    search.look_up_to(list, to, ctx)?;
    let is_it = |way: &&Way| way.to == to && way.cost == cost && way.height == height;
    let ways = search.ways.iter();
    let Some(way) = ways.rev().find(is_it) else {
        // Its text would be lost without a word.
        let message = format!("the columns of a page do not hold the boxes up to {to}");
        return Err(FopError::Layout(message));
    };
    let sections = search.sections(way);
    let give = height.opt - height.min;
    let over = (height.opt - len).clamp(0, give);
    let mut pieces = Vec::new();
    let mut used = start.used;
    for (number, &(from, height)) in sections.iter().enumerate() {
        let next = sections.get(number + 1).map(|next| next.0);
        let end = next.unwrap_or(to);
        let less = height.opt - height.min;
        let less = if over == 0 {
            0
        } else {
            (less as f64 * (over as f64 / give as f64)) as Mpt
        };
        let mut len_here = height.opt - less;
        if next.is_none() {
            len_here = len_here.max(len - used);
        }
        let is_first = number == 0;
        let begun = if is_first { start.column } else { 0 };
        let is_top = is_first && start.column == 0 && start.used == 0;
        let fill = Fill {
            pieces: Pieces {
                list,
                page: room.len,
                len: len_here.max(height.min),
                is_top,
            },
            is_final: room.is_final,
            columns: columns_at(list, from, room.columns),
            begun,
            used,
        };
        pieces.extend(fill.fill(from, end, ctx)?);
        used += len_here;
    }
    Ok(pieces)
}

/// Fills the columns of a section one after the other.
struct Fill<'a> {
    pieces: Pieces<'a>,
    is_final: bool,
    columns: u16,
    /// The first column that is not final
    begun: u16,
    used: Mpt,
}

/// What the columns up to the end of a section cost, how much their spaces are shrunk, and
/// where the first of them ends
type Rest = (Cost, Mpt, usize);

impl Fill<'_> {
    /// The columns from `from` to `to` that cost least, and of these the fullest first ones
    fn fill(&self, from: usize, to: usize, ctx: &Context) -> Result<Vec<Piece>> {
        // For the columns after each one, what the boxes from a joint on cost there
        let mut rests: Vec<BTreeMap<usize, Rest>> = Vec::new();
        for column in (self.begun..self.columns).rev() {
            let mut best = BTreeMap::new();
            let is_first = column == self.begun;
            let starts = if is_first {
                from..from + 1
            } else {
                from + 1..to
            };
            for start in starts {
                ctx.checkpoint()?;
                if let Some(rest) = self.rest(start, to, rests.last()) {
                    best.insert(start, rest);
                }
            }
            rests.push(best);
        }
        let mut pieces = Vec::new();
        let mut at = from;
        for column in self.begun..self.columns {
            let rest = rests.pop().and_then(|best| best.get(&at).copied());
            let Some((_, _, end)) = rest else {
                break;
            };
            if let Some(piece) = self.pieces.get(at, end) {
                pieces.push(Piece {
                    from: at,
                    to: end,
                    column,
                    columns: self.columns,
                    used: self.used,
                    ratio: self.ratio(piece.len),
                    repeat: piece.repeat,
                    overflow: piece.overflow,
                });
            }
            at = end;
            if at == to {
                return Ok(pieces);
            }
        }
        debug_assert!(from == to, "no columns for the boxes {from} to {to}");
        let one = Piece {
            from,
            to,
            column: self.begun,
            columns: self.columns,
            used: self.used,
            ratio: 0.0,
            repeat: true,
            overflow: 0,
        };
        // Nothing may be lost.
        Ok((from < to).then_some(one).into_iter().collect())
    }

    fn ratio(&self, len: Elastic) -> f64 {
        let (over, give) = (len.opt - self.pieces.len, len.opt - len.min);
        if over > 0 && give > 0 {
            -(over.min(give) as f64) / give as f64
        } else {
            0.0
        }
    }

    fn rest(&self, from: usize, to: usize, next: Option<&BTreeMap<usize, Rest>>) -> Option<Rest> {
        let list = self.pieces.list;
        let mut best: Option<Rest> = None;
        for end in from + 1..=to {
            work(1);
            if let Some(piece) = self.pieces.get(from, end) {
                let own = (self.pieces.page as f64 / 10.0 * -self.ratio(piece.len).powi(3)) as Mpt;
                let mut cost = Cost {
                    overflow: piece.overflow,
                    ..Cost::default()
                };
                let mut shrunk = own;
                let is_open = end == to || !(self.is_final && is_remade(list, end));
                let after = if end == to {
                    Some((Cost::default(), 0))
                } else {
                    let after = next.and_then(|next| next.get(&end));
                    after.map(|&(cost, shrunk, _)| (column_break(list, end) + cost, shrunk))
                };
                if let Some((later, more)) = after.filter(|_| is_open) {
                    cost = cost + later;
                    shrunk += more;
                    if best.is_none_or(|best| (cost, shrunk) <= (best.0, best.1)) {
                        best = Some((cost, shrunk, end));
                    }
                }
            }
            // With the height of these columns, the look at a joint could end earlier than that
            // of the search, and miss the columns that it has found.
            if end < to && is_stop(list, end) || is_too_long(list, from, end, self.pieces.page) {
                break;
            }
        }
        best
    }
}
