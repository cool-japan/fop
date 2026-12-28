//! Exhaustive search for the best pages
//!
//! It tries every break of the text, every place to interrupt the footnotes and every number
//! of before-floats above the text.
//! Of the breaker it knows the costs only, which it computes in its own way.

use super::support::Bodies;
use crate::flow::block::BlockItem;
use crate::flow::element::{BreakTo, Elastic, List, Tally};
use crate::flow::page::breaker::Chosen;
use crate::flow::page::inserts::{InsertAt, Inserts, Series};
use crate::flow::Mpt;
use std::collections::{BTreeMap, HashMap};

/// Everything but the room that is left over
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Hard {
    pub overflow: Mpt,
    pub always: u32,
    pub lines: u32,
    pub late: u32,
    /// Strength and number of violated integer keeps, the strongest first
    pub keeps: Vec<(i64, u32)>,
}

pub type Cost = (Hard, Mpt);

/// A place among the footnotes and one among the before-floats
pub type Away = [InsertAt; 2];

fn keeps(tally: Tally) -> Vec<(i64, u32)> {
    let used = tally.integers.into_iter().filter(|k| k.1 > 0);
    used.map(|(strength, count)| (strength, u32::from(count)))
        .collect()
}

pub fn add(a: &Cost, b: &Cost) -> Cost {
    let mut sum: BTreeMap<i64, u32> = BTreeMap::new();
    for &(strength, count) in a.0.keeps.iter().chain(&b.0.keeps) {
        *sum.entry(strength).or_default() += count;
    }
    let hard = Hard {
        overflow: a.0.overflow + b.0.overflow,
        always: a.0.always + b.0.always,
        lines: a.0.lines + b.0.lines,
        late: a.0.late + b.0.late,
        keeps: sum.into_iter().rev().collect(),
    };
    (hard, a.1 + b.1)
}

pub struct Oracle<'a> {
    pub list: &'a List<BlockItem>,
    pub inserts: &'a Inserts,
    pub bodies: &'a Bodies,
    /// The least cost after a place, and where the page there ends
    best: HashMap<(usize, Away, u32), (Cost, usize, Away)>,
}

impl<'a> Oracle<'a> {
    pub fn new(list: &'a List<BlockItem>, inserts: &'a Inserts, bodies: &'a Bodies) -> Self {
        Self {
            list,
            inserts,
            bodies,
            best: HashMap::new(),
        }
    }

    /// The height of the footnotes between two places
    fn notes(&self, from: InsertAt, to: InsertAt) -> Mpt {
        if from == to {
            return 0;
        }
        let mut height = self.inserts.notes.separator;
        let mut at = from;
        while at < to {
            let list = &self.inserts.notes.get(at.0).expect("test: a note").list;
            let end = if at.0 == to.0 {
                to.1 as usize
            } else {
                list.len()
            };
            height += list.extent(at.1 as usize, end).opt;
            at = (at.0 + 1, 0);
        }
        height
    }

    /// The height of a float from a place on, or up to another one in it
    fn float(&self, from: InsertAt, to: Option<usize>) -> Mpt {
        let list = &self.inserts.floats.get(from.0).expect("test: a float").list;
        list.extent(from.1 as usize, to.unwrap_or(list.len())).opt
    }

    /// The height of the floats between two places on a page with this height, or `None` if
    /// they cannot be there. A float is broken only if it is higher than a page or the last of
    /// everything, and then it is alone on its page. The rest of it comes before any text.
    fn floats(
        &self,
        (from, to): (InsertAt, InsertAt),
        (len, has_text, is_last): (Mpt, bool, bool),
    ) -> Option<Mpt> {
        if from == to {
            return (from.1 == 0).then_some(0);
        }
        let separator = self.inserts.floats.separator;
        if to.1 > 0 {
            let is_high = separator + self.float(from, None) > len;
            let may_break = !has_text && to.0 == from.0 && (is_high || is_last);
            return may_break.then(|| separator + self.float(from, Some(to.1 as usize)));
        }
        let first = self.float(from, None);
        let others = (from.0 + 1..to.0).map(|float| self.float((float, 0), None));
        Some(separator + first + others.sum::<Mpt>())
    }

    /// What one page costs, or `None` if this content does not fit
    pub fn page(
        &self,
        page: u32,
        (a, b): (usize, usize),
        ([from, above], [to, below]): (Away, Away),
    ) -> Option<Cost> {
        let end = b == self.list.len();
        let floated = self.list.floated(b);
        // The page with the end of the text is not the last one if a footnote
        // goes on.
        let last = end && to.0 >= self.list.cited(b) && below.0 >= floated;
        let whole = self.bodies.len(page, last);
        let is_last = end && floated == above.0 + 1;
        let floats = self.floats((above, below), (whole, a < b, is_last))?;
        let len = whole - floats;
        let mut body = self.list.extent(a, b);
        if a < b {
            let repeated = |from, to| {
                let joint = |j| self.list.joint(j).expect("test: joint").repeated;
                joint(from)[1] + joint(to)[0]
            };
            if repeated(a, a + 1) != Elastic::ZERO {
                let first = self.bodies.len(page, last && b == a + 1);
                if self.list.extent(a, a + 1).min > first {
                    body = body - repeated(a, b);
                }
            }
        }
        let notes = self.notes(from, to);
        // A float that is due and fits as well is not held back.
        if below.0 < floated && below.1 == 0 {
            let with = self.floats((above, (below.0 + 1, 0)), (whole, a < b, false));
            if with.is_some_and(|with| body.opt + notes + with <= whole) {
                return None;
            }
        }
        // Neither is a footnote, nor is one torn that fits as a whole: this would only serve
        // to fill a page with the rest of it, so that others come on pages that suit them. At
        // the end of the text something has to be left for the last page, though.
        if !end && to.0 < self.list.cited(b) {
            let with = self.notes(from, (to.0 + 1, 0));
            if body.opt + with <= len {
                return None;
            }
        }
        let mut cost = Hard::default();
        let mut room = 0;
        let over = body.opt + notes - len;
        let give = body.opt - body.min;
        if over > give {
            let has_floats = above != below;
            let one_float = a == b && from == to && has_floats && {
                let float = &self.inserts.floats.get(above.0).expect("test: a float");
                let next = (above.0, above.1 + 1);
                below == next || below == (above.0 + 1, 0) && float.list.len() == next.1 as usize
            };
            let one_box = b == a + 1 && from == to && !has_floats || one_float;
            let one_line = a == b
                && !has_floats
                && (to == (from.0, from.1 + 1)
                    || to == (from.0 + 1, 0) && {
                        let note = self.inserts.notes.get(from.0).expect("test: a note");
                        note.list.len() == from.1 as usize + 1
                    });
            if !one_box && !one_line {
                return None;
            }
            cost.overflow = over - give;
        }
        if over > 0 && give > 0 {
            let shrunk = over.min(give) as f64 / give as f64;
            room += (whole as f64 / 10.0 * shrunk * shrunk * shrunk) as Mpt;
        }
        if over < 0 && !last {
            room -= over;
        }
        if !end && a < b {
            let joint = self.list.joint(b).expect("test: joint").cost;
            if joint.forced == BreakTo::None {
                cost.always += u32::from(joint.page.always);
                cost.lines += u32::from(joint.lines);
                cost.keeps = keeps(joint.page);
            }
        }
        let cited = self.list.cited(b);
        if to.1 > 0 {
            let note = &self.inserts.notes.get(to.0).expect("test: a note").list;
            let left = note.extent(to.1 as usize, note.len()).opt;
            room += whole / 10 * 3 + (left - whole).max(0) / 10;
        }
        if below.1 > 0 {
            let float = &self
                .inserts
                .floats
                .get(below.0)
                .expect("test: a float")
                .list;
            let joint = float.joint(below.1 as usize).expect("test: joint").cost;
            cost.lines += u32::from(joint.lines);
        }
        let left = floated.saturating_sub(below.0 + u32::from(below.1 > 0));
        room += whole / 10 * Mpt::from(left);
        if to.1 > 0 && to != from {
            let note = &self.inserts.notes.get(to.0).expect("test: a note").list;
            cost.lines += u32::from(note.joint(to.1 as usize).expect("test: joint").cost.lines);
        }
        cost.late = (to.0..cited).filter(|&note| (note, 0) >= to).count() as u32;
        Some((cost, room))
    }

    /// The least cost of everything after a place
    pub fn rest(&mut self, a: usize, from: Away, page: u32) -> Cost {
        let end = self.list.len();
        if a == end && from[0].0 >= self.list.cited(end) && from[1].0 >= self.list.floated(end) {
            return Cost::default();
        }
        if let Some(best) = self.best.get(&(a, from, page)) {
            return best.0.clone();
        }
        let mut best: Option<(Cost, usize, Away)> = None;
        let has_float = from[1].0 < self.list.floated(a);
        let ends = if a == end || has_float {
            a..=end
        } else {
            a + 1..=end
        };
        for b in ends {
            let notes = places(&self.inserts.notes, from[0], self.list.cited(b));
            let floats = places(&self.inserts.floats, from[1], self.list.floated(b));
            let all = notes
                .iter()
                .flat_map(|&note| floats.iter().map(move |&f| [note, f]));
            for to in all.filter(|to| a < b || *to != from) {
                if let Some(cost) = self.page(page, (a, b), (from, to)) {
                    let cost = add(&cost, &self.rest(b, to, page + 1));
                    if best.as_ref().is_none_or(|best| cost < best.0) {
                        best = Some((cost, b, to));
                    }
                }
            }
            if a < b
                && b < end
                && self
                    .list
                    .joint(b)
                    .is_some_and(|j| j.cost.forced != BreakTo::None)
            {
                break;
            }
        }
        let best = best.expect("test: every part takes a box");
        self.best.insert((a, from, page), best.clone());
        best.0
    }

    /// The pages found by [`Oracle::rest`] from the start on, for messages
    pub fn ends(&self) -> Vec<(usize, Away)> {
        let mut ends = Vec::new();
        let mut at = (0, [(0, 0); 2], 0);
        while let Some((_, joint, notes)) = self.best.get(&at) {
            ends.push((*joint, *notes));
            at = (*joint, *notes, at.2 + 1);
        }
        ends
    }

    /// What the pages of the breaker cost
    pub fn of(&self, parts: &[Chosen]) -> Cost {
        parts.iter().fold(Cost::default(), |sum, part| {
            let body = (part.from, part.to);
            let notes = (
                [part.inserts.from, part.floats.from],
                [part.inserts.to, part.floats.to],
            );
            let page = self.page(part.place.page, body, notes);
            add(&sum, &page.expect("test: the page holds its content"))
        })
    }
}

/// All places among the inserts from one on up to the number `due`
fn places(series: &Series, from: InsertAt, due: u32) -> Vec<InsertAt> {
    let mut places = vec![from];
    let mut at = from;
    while at.0 < due {
        let insert = series.get(at.0).expect("test: an insert");
        at = if at.1 as usize + 1 < insert.list.len() {
            (at.0, at.1 + 1)
        } else {
            (at.0 + 1, 0)
        };
        places.push(at);
    }
    places
}
