//! The ways to end one page: how far its text goes, and which footnotes and before-floats are
//! on it

use super::{Cost, Node, Part, Step, Text};
use crate::flow::block::BlockItem;
use crate::flow::build::work;
use crate::flow::element::{BreakTo, Elastic, List};
use crate::flow::page::columns::{Trace, Way};
use crate::flow::page::inserts::{InsertAt, Inserts, Series};
use crate::flow::Mpt;
use std::ops::Range;
use std::rc::Rc;

/// The ways to end one part, as they are found
pub(super) struct Open<'a> {
    list: &'a List<BlockItem>,
    inserts: &'a Inserts,
    node: &'a Node,
    /// The width of a column for which the boxes are made
    pub width: Mpt,
    /// Whether they are made for other widths than the last part has: those of its columns or
    /// that of blocks and footnotes over all of them
    pub is_last_other: bool,
    /// The number of columns of the page
    pub columns: u16,
    /// Whether table headers and footers are repeated in this part
    repeat: bool,
    /// For each footnote from the first unfinished one on: the height of the
    /// footnotes up to its end, and the greatest height up to there. It ends at the first one
    /// that no part has room for, since thousands can wait.
    wholes: Vec<(Mpt, Mpt)>,
    /// For each before-float from the first unfinished one on: the height of what is above
    /// the text if it is the last one there. It ends like `wholes`.
    tops: Vec<Mpt>,
    /// If some columns of the page are final, the number of the first footnote that was not
    /// cited before the page
    pub begun: Option<u32>,
    pub steps: Vec<Step>,
    /// The ways of the floats and of the footnotes at one end, to be used again
    found: [Vec<Taken>; 2],
    /// Where the ways of a page with several columns come from
    pub trace: Option<Rc<Trace>>,
}

/// What comes after a part
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Follows {
    /// More text
    Text,
    /// Only the rest of the footnotes and before-floats
    Notes,
    /// Nothing
    Nothing,
}

/// How far the footnotes or before-floats of a part go
#[derive(Clone, Copy, PartialEq)]
struct Taken {
    to: InsertAt,
    used: Mpt,
    cost: Cost,
}

/// The part that is to end at a joint
#[derive(Clone, Copy)]
struct End {
    to: usize,
    part: Part,
    follows: Follows,
    /// The length of its text
    body: Elastic,
    /// What the joint costs
    cost: Cost,
    /// The break there
    place: BreakTo,
    unsure: bool,
    /// The first footnote and the first before-float after it
    due: [u32; 2],
    /// What the ends of its columns cost, but for the last one
    inside: Cost,
    /// The height that its columns leave empty
    empty: Mpt,
    /// The space that the break after it drops
    dropped: Mpt,
    /// The height of its text, also if that is higher than the part
    height: Elastic,
}

impl<'a> Open<'a> {
    pub fn new(list: &'a List<BlockItem>, inserts: &'a Inserts, node: &'a Node) -> Self {
        Self {
            list,
            inserts,
            node,
            width: 0,
            is_last_other: false,
            columns: 1,
            repeat: true,
            wholes: Vec::new(),
            tops: Vec::new(),
            begun: None,
            steps: Vec::with_capacity(32),
            found: Default::default(),
            trace: None,
        }
    }

    /// Adds the ways in which the part can end at a joint. At the joint where it begins it
    /// has only footnotes and before-floats.
    pub fn end_at(&mut self, to: usize, part: Part, follows: Follows) {
        let from = self.node.joint;
        // Every part takes one box, whether it fits or not.
        let first = to <= from + 1;
        let mut body = self.list.extent(from, to);
        if to > from {
            let repeated = |joint, side: usize| {
                let joint = self.list.joint(joint);
                joint.map_or(Elastic::ZERO, |j| j.repeated[side])
            };
            let repeated = repeated(from, 1) + repeated(to, 0);
            if first {
                self.repeat = body.min <= part.len || repeated == Elastic::ZERO;
            }
            if !self.repeat {
                body = body - repeated;
            }
        }
        let unsure = follows == Follows::Nothing && self.is_last_other;
        if unsure {
            // Whether they fit is tried out later.
            body += self.list.least_growth(from, to, part.width - self.width);
        }
        if body.min > part.len && !first {
            return;
        }
        let whole = Way::whole(to, body);
        self.end((to, part, follows), body, &whole, unsure);
    }

    /// Adds the ways in which a page can end whose text is divided among columns.
    pub fn end_way(&mut self, way: &Way, part: Part, follows: Follows) {
        let unsure = follows == Follows::Nothing && self.is_last_other;
        // Columns that are final, and those of another width, can seem to be too high.
        let body = if way.height.min > part.len {
            Elastic::rigid(part.len)
        } else {
            way.height
        };
        self.end((way.to, part, follows), body, way, unsure);
    }

    /// Adds the ways in which a part can end with a text of this height.
    fn end(
        &mut self,
        (to, part, follows): (usize, Part, Follows),
        body: Elastic,
        way: &Way,
        unsure: bool,
    ) {
        let has_text = self.has_text(to);
        let mut cost = Cost::default();
        let mut place = BreakTo::None;
        let mut dropped = 0;
        if let Some(joint) = self.list.joint(to).filter(|_| follows == Follows::Text) {
            place = joint.cost.forced;
            if has_text {
                dropped = joint.dropped() / Mpt::from(self.columns.max(1));
            }
            // The break before a part without text has been counted.
            if place == BreakTo::None && has_text {
                let keeps = if part.ends_page {
                    joint.cost.page
                } else {
                    joint.cost.column
                };
                cost.always = u32::from(keeps.always);
                cost.keeps = keeps.integers;
                cost.lines = u32::from(joint.cost.lines);
            }
        }
        let end = End {
            to,
            part,
            follows,
            body,
            cost,
            place,
            unsure,
            due: [self.list.cited(to), self.list.floated(to)],
            inside: way.cost,
            empty: way.empty,
            dropped,
            height: way.height,
        };
        self.measure_notes(end.due[0], part.len);
        self.measure_floats(end.due[1], part.len);
        let [mut floats, mut notes] = std::mem::take(&mut self.found);
        floats.clear();
        self.above(&end, &mut floats);
        for &above in &floats {
            notes.clear();
            let is_best = self.end_below(&end, above, &mut notes);
            // With fewer floats above it, the same text leaves more room, and all that is
            // left for the next parts is the same but for these floats.
            if is_best {
                break;
            }
        }
        self.found = [floats, notes];
    }

    /// Whether a part that ends at a joint has text
    fn has_text(&self, to: usize) -> bool {
        to > self.node.joint || self.begun.is_some()
    }

    /// Adds the ways to end the part with these floats above it. Tells whether one of them
    /// has all footnotes and leaves the spaces as they are.
    fn end_below(&mut self, end: &End, above: Taken, found: &mut Vec<Taken>) -> bool {
        let (has_text, part) = (self.has_text(end.to), end.part);
        let (body, last) = (end.body, end.follows == Follows::Nothing);
        let has_floats = above.to != self.node.floats;
        let has_all = above.to.0 >= end.due[1];
        if last && !has_all || has_floats && has_text && above.used + body.min > part.len {
            return false;
        }
        // If a float is left over, all of the footnotes can be on this part.
        let follows = if has_all { end.follows } else { Follows::Text };
        let only = !has_text && !has_floats;
        // Footnotes may use the room that shrunk spaces give, but the less the
        // better.
        let room = part.len - above.used;
        self.notes(end.due[0], room - body.opt, part, (only, follows), found);
        if body.min < body.opt {
            self.notes(end.due[0], room - body.min, part, (only, follows), found);
        }
        let text = self.trace.as_ref().map(|trace| {
            Rc::new(Text {
                cost: end.inside,
                height: end.height,
                trace: Rc::clone(trace),
            })
        });
        let mut is_best = false;
        for (index, notes) in found.iter().enumerate() {
            let complete = has_all && notes.to.0 >= end.due[0];
            if end.follows != Follows::Text && complete != last || found[..index].contains(notes) {
                continue;
            }
            if only && notes.to == self.node.inserts {
                // There would be nothing on the part.
                continue;
            }
            // A float is not held back if it fits above the same text and footnotes. This
            // would only serve to get a page without text for late footnotes later. But if it
            // is all that is left for the last page, it may fit only this one.
            let is_for_last = end.follows == Follows::Notes
                && above.to.0 + 1 == end.due[1]
                && notes.to.0 >= end.due[0];
            let is_free = !has_all && !is_for_last && above.to.1 == 0;
            let next = (above.to.0 - self.node.floats.0) as usize;
            let next = self.tops.get(next).filter(|_| is_free);
            if next.is_some_and(|&next| next + body.opt + notes.used <= part.len) {
                continue;
            }
            let mut cost = end.cost + end.inside + notes.cost + above.cost;
            let give = body.opt - body.min;
            let over = above.used + body.opt + notes.used - part.len;
            let mut ratio = 0.0;
            if over > 0 {
                if over > give {
                    // Only a first box or a first line of a footnote or float
                    cost.overflow += over - give;
                }
                if give > 0 {
                    ratio = -(over.min(give) as f64) / give as f64;
                    let shrunk = part.len as f64 / 10.0 * -ratio.powi(3);
                    cost.demerits += shrunk as Mpt;
                }
            }
            // Nor does the room before a forced break count: no text can come there. If it did,
            // it would make no difference on which of the pages before the break the room is.
            // After a break to the next column it can, if there are several.
            let within = [BreakTo::None, BreakTo::Column][usize::from(self.columns > 1)];
            let is_final = last || complete && end.place > within;
            if !is_final && part.len < Part::UNLIMITED {
                // The other columns can have room although one of them is full.
                let left = end.empty - over;
                cost.demerits += if over > 0 { left.max(0) } else { left };
                // If dropped spaces were room that is left over, a break inside of a paragraph
                // would cost less than one after it, however much more room it leaves.
                cost.demerits -= end.dropped;
            }
            is_best |= over <= 0 && above.to.1 == 0 && notes.to.0 >= end.due[0];
            // Those that are cited before the part have been late before.
            let begun = notes.to.0 + u32::from(notes.to.1 > 0);
            let cited = self.begun.unwrap_or(self.list.cited(self.node.joint));
            let late = begun.max(cited)..end.due[0].max(begun);
            self.steps.push(Step {
                joint: end.to,
                inserts: notes.to,
                floats: above.to,
                cost,
                ratio,
                repeat: self.repeat,
                broken: end.cost.always > 0,
                broken_away: [notes.cost.always > 0, above.cost.always > 0],
                few: end.cost.lines > 0,
                few_away: [notes.cost.lines > 0, above.cost.lines > 0],
                late: Range {
                    start: late.start.min(late.end),
                    end: late.end,
                },
                to: end.place,
                last,
                unsure: end.unsure,
                room: part.len - above.used - notes.used,
                text: text.clone(),
            });
        }
        is_best
    }

    /// Finds the heights of the before-floats that are due up to a joint, as far as they fit a
    /// part of this length.
    fn measure_floats(&mut self, due: u32, len: Mpt) {
        let (from, start) = self.node.floats;
        let floats = &self.inserts.floats;
        for float in from.saturating_add(self.tops.len() as u32)..due {
            work(1);
            if self.tops.last().is_some_and(|&top| top > len) {
                return;
            }
            let start = if float == from { start as usize } else { 0 };
            let len = floats.rest(float, start);
            let above = match (float.checked_sub(1), self.tops.last()) {
                (Some(before), Some(above)) => above - floats.space_after(before),
                _ => floats.separator,
            };
            // Nothing is above the first one.
            let is_first = self.tops.is_empty();
            let space = if is_first {
                0
            } else {
                floats.space((float, start as u32), false)
            };
            self.tops
                .push(above + space + len + floats.space_after(float));
        }
    }

    /// The before-floats that can be above the text: as many as fit, or fewer
    ///
    /// They are not broken. Only one that is higher than the part goes on, on the next one,
    /// and has no text below it.
    fn above(&self, end: &End, found: &mut Vec<Taken>) {
        let (from, due) = (self.node.floats, end.due[1]);
        let nothing = Taken {
            to: from,
            used: 0,
            cost: left_over(from, due, end.part),
        };
        if from.0 >= due {
            found.push(nothing);
            return;
        }
        let tops = &self.tops[..self.tops.len().min((due - from.0) as usize)];
        for (&used, number) in tops.iter().zip(from.0..) {
            if used <= end.part.len {
                let to = (number + 1, 0);
                found.push(Taken {
                    to,
                    used,
                    cost: left_over(to, due, end.part),
                });
            }
        }
        found.reverse();
        let is_high = tops[0] > end.part.len;
        let is_last = end.follows == Follows::Notes && due - from.0 == 1;
        if !self.has_text(end.to) && (is_high || is_last) {
            self.tear_float(end, found);
        }
        // One that has begun goes on on the next part, before any text.
        if from.1 == 0 {
            found.push(nothing);
        }
    }

    /// Adds the ways to end a part that has nothing else inside of the first float.
    fn tear_float(&self, end: &End, found: &mut Vec<Taken>) {
        let (from, due, part) = (self.node.floats, end.due[1], end.part);
        let floats = &self.inserts.floats;
        let used = floats.separator;
        let count = found.len();
        // That it is broken cannot be helped, and so costs nothing. Otherwise one that needs
        // many parts would wait for the end of the flow.
        let left = |to: InsertAt| left_over(to, due, part);
        tear(floats, from, (used, part.len), left, found);
        if found.len() == count {
            // Not even the first box fits, or it is the only one.
            let start = from.1 as usize;
            let is_all = start + 1 >= floats.len(from.0);
            let to = if is_all {
                (from.0 + 1, 0)
            } else {
                (from.0, from.1 + 1)
            };
            found.push(Taken {
                to,
                used: used + floats.extent(from.0, start, start + 1),
                cost: left_over(to, due, part),
            });
        }
    }

    /// Finds the heights of the footnotes that are due up to a joint, as far as they fit a part
    /// of this length.
    fn measure_notes(&mut self, cited: u32, len: Mpt) {
        let (from, start) = self.node.inserts;
        let notes = &self.inserts.notes;
        for note in from.saturating_add(self.wholes.len() as u32)..cited {
            work(1);
            if self.wholes.last().is_some_and(|&(_, most)| most > len) {
                return;
            }
            let start = if note == from { start as usize } else { 0 };
            // If there is no insert with this number, there is nothing to place.
            let len = notes.rest(note, start);
            let last = self.wholes.last().copied();
            let space = notes.space((note, start as u32), last.is_none());
            let (used, most) = last.unwrap_or((notes.separator, Mpt::MIN));
            let used = used + space + len;
            self.wholes.push((used, most.max(used)));
        }
    }

    /// The ways to fill `room` with the footnotes that are due: all that is
    /// cited before `cited`, or as much as fits.
    ///
    /// `only` is set if the part has nothing else and has to take something.
    /// Before a part with [`Follows::Notes`] something is always left over.
    ///
    /// A footnote takes the room that it finds. That less of it here would spare
    /// a fault on a last page of another height is not considered.
    fn notes(
        &self,
        cited: u32,
        room: Mpt,
        part: Part,
        (only, follows): (bool, Follows),
        out: &mut Vec<Taken>,
    ) {
        let from = self.node.inserts;
        if from.0 >= cited {
            out.push(Taken {
                to: from,
                used: 0,
                cost: Cost::default(),
            });
            return;
        }
        let notes = &self.inserts.notes;
        let count = (cited - from.0) as usize;
        let due = &self.wholes[..self.wholes.len().min(count)];
        let mut whole = due.partition_point(|&(_, most)| most <= room);
        if whole == count {
            if follows != Follows::Notes {
                out.push(Taken {
                    to: (cited, 0),
                    used: due[whole - 1].0,
                    cost: Cost::default(),
                });
                return;
            }
            whole -= 1;
        }
        let (at, used) = match whole.checked_sub(1) {
            None => (from, notes.separator),
            Some(last) => ((from.0 + whole as u32, 0), due[last].0),
        };
        // Where its content begins
        let begins = used + notes.space(at, whole == 0);
        let left = |to| interrupted(notes, to, cited, part);
        tear(notes, at, (begins, room), left, out);
        // To place nothing of this note is an alternative only if every break in
        // it costs more.
        let nothing = interrupted(notes, at, cited, part);
        let least = out.iter().filter(|n| n.to.0 == at.0 && n.to != at);
        if least.map(|n| n.cost).min().is_some_and(|c| c <= nothing) {
            return;
        }
        let (start, end) = (at.1 as usize, notes.len(at.0));
        if at != from || !only {
            out.push(Taken {
                to: at,
                used: if at == from { 0 } else { used },
                cost: nothing,
            });
        } else if start + 1 >= end {
            // The only line that is left is too high.
            out.push(Taken {
                to: (at.0 + 1, 0),
                used: due[0].0,
                cost: Cost::default(),
            });
        } else if !out.iter().any(|n| n.to != from) {
            out.push(Taken {
                to: (at.0, at.1 + 1),
                used: begins + notes.extent(at.0, start, start + 1),
                cost: Cost::default(),
            });
        }
    }
}

/// The ways to end a part inside of an insert, whose content begins at `used`: the last joint
/// that fits `room`, and earlier ones that cost less. `left` tells what it costs that the
/// part ends at a place, apart from the joint there.
fn tear(
    series: &Series,
    at: InsertAt,
    (used, room): (Mpt, Mpt),
    left: impl Fn(InsertAt) -> Cost,
    out: &mut Vec<Taken>,
) {
    let Some(insert) = series.get(at.0) else {
        return;
    };
    let list = insert.list();
    let start = at.1 as usize;
    let fits = |joint| used + list.extent(start, joint).opt <= room;
    // Finds the end of what fits without a look at every line, since a long
    // footnote is measured again for every line of the text beside it.
    let (mut end, mut over) = (start, list.len().max(start + 1));
    while over - end > 1 {
        let middle = end + (over - end) / 2;
        if fits(middle) {
            end = middle;
        } else {
            over = middle;
        }
    }
    let mut least: Option<Cost> = None;
    for joint in (start + 1..=end).rev().filter(|&joint| fits(joint)) {
        let broken = list.joint(joint).map(|j| j.cost).unwrap_or_default();
        let free = left((at.0, joint as u32));
        let cost = Cost {
            always: u32::from(broken.page.always),
            lines: u32::from(broken.lines),
            keeps: broken.page.integers,
            ..free
        };
        if least.is_none_or(|l| cost < l) {
            least = Some(cost);
            out.push(Taken {
                to: (at.0, joint as u32),
                used: used + list.extent(start, joint).opt,
                cost,
            });
        }
        // Nothing before a free break costs less.
        if cost == free {
            break;
        }
    }
}

/// What it costs that the footnotes of a part end before all that are due are
/// complete, apart from the joint there
///
/// Each one that has not begun counts, on every part until it begins. So one late footnote
/// is better than two, and a late one comes as soon as it can.
///
/// What is left of a torn one beyond the height of one more part costs a tenth of its height on
/// top of the tear. The end of a footnote that is longer than all parts that are looked ahead
/// is not in sight, and without this it would be as good to put it off for ever.
fn interrupted(notes: &Series, to: InsertAt, cited: u32, part: Part) -> Cost {
    // A torn note has begun, the others have not.
    let begun = to.0 + u32::from(to.1 > 0);
    let demerits = if to.1 > 0 {
        let left = notes.rest(to.0, to.1 as usize);
        (part.len / 10 * 3).saturating_add((left - part.len).max(0) / 10)
    } else {
        0
    };
    Cost {
        late_notes: cited.saturating_sub(begun),
        demerits,
        ..Cost::default()
    }
}

/// What it costs that before-floats have no place on the part that they are due for: a tenth
/// of its height for each of them, so that they go to a later one if the text would otherwise
/// have to end long before the end of this one
fn left_over(to: InsertAt, due: u32, part: Part) -> Cost {
    let begun = to.0 + u32::from(to.1 > 0);
    let count = Mpt::from(due.saturating_sub(begun));
    Cost {
        demerits: (part.len / 10).saturating_mul(count),
        ..Cost::default()
    }
}
