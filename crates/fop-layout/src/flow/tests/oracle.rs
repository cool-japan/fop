//! Exhaustive search for the best pages
//!
//! It tries every break of the text and every place to interrupt the footnotes.
//! Of the breaker it knows the costs only, which it computes in its own way.

use super::support::Bodies;
use crate::flow::block::BlockItem;
use crate::flow::element::{BreakTo, Elastic, List, Tally};
use crate::flow::page::breaker::Chosen;
use crate::flow::page::inserts::{InsertAt, Inserts};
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
    best: HashMap<(usize, InsertAt, u32), (Cost, usize, InsertAt)>,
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
        let mut height = self.inserts.separator;
        let mut at = from;
        while at < to {
            let list = &self.inserts.get(at.0).expect("test: a note").list;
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

    /// What one page costs, or `None` if this content does not fit
    pub fn page(
        &self,
        page: u32,
        (a, b): (usize, usize),
        (from, to): (InsertAt, InsertAt),
    ) -> Option<Cost> {
        let end = b == self.list.len();
        // The page with the end of the text is not the last one if a footnote
        // goes on.
        let last = end && to.0 >= self.list.cited(b);
        let len = self.bodies.len(page, last);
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
        let mut cost = Hard::default();
        let mut room = 0;
        let over = body.opt + notes - len;
        let give = body.opt - body.min;
        if over > give {
            let one_box = b == a + 1 && from == to;
            let one_line = a == b
                && (to == (from.0, from.1 + 1)
                    || to == (from.0 + 1, 0) && {
                        let note = self.inserts.get(from.0).expect("test: a note");
                        note.list.len() == from.1 as usize + 1
                    });
            if !one_box && !one_line {
                return None;
            }
            cost.overflow = over - give;
        }
        if over > 0 && give > 0 {
            let shrunk = over.min(give) as f64 / give as f64;
            room += (len as f64 / 10.0 * shrunk * shrunk * shrunk) as Mpt;
        }
        if over < 0 && !last {
            room -= over;
        }
        if !end {
            let joint = self.list.joint(b).expect("test: joint").cost;
            if joint.forced == BreakTo::None {
                cost.always += u32::from(joint.page.always);
                cost.lines += u32::from(joint.lines);
                cost.keeps = keeps(joint.page);
            }
        }
        let cited = self.list.cited(b);
        if to.1 > 0 {
            room += len / 10 * 3;
        }
        if to.1 > 0 && to != from {
            let note = &self.inserts.get(to.0).expect("test: a note").list;
            cost.lines += u32::from(note.joint(to.1 as usize).expect("test: joint").cost.lines);
        }
        cost.late = u32::from((to.0..cited).any(|note| (note, 0) >= to));
        Some((cost, room))
    }

    /// The least cost of everything after a place
    pub fn rest(&mut self, a: usize, from: InsertAt, page: u32) -> Cost {
        let end = self.list.len();
        if a == end && from.0 >= self.list.cited(end) {
            return Cost::default();
        }
        if let Some(best) = self.best.get(&(a, from, page)) {
            return best.0.clone();
        }
        let mut best: Option<(Cost, usize, InsertAt)> = None;
        let ends = if a == end { end..=end } else { a + 1..=end };
        for b in ends {
            let mut to = from;
            loop {
                if a < b || to != from {
                    if let Some(cost) = self.page(page, (a, b), (from, to)) {
                        let cost = add(&cost, &self.rest(b, to, page + 1));
                        if best.as_ref().is_none_or(|best| cost < best.0) {
                            best = Some((cost, b, to));
                        }
                    }
                }
                if to.0 >= self.list.cited(b) {
                    break;
                }
                let note = self.inserts.get(to.0).expect("test: a note");
                to = if to.1 as usize + 1 < note.list.len() {
                    (to.0, to.1 + 1)
                } else {
                    (to.0 + 1, 0)
                };
            }
            if b < end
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
    pub fn ends(&self) -> Vec<(usize, InsertAt)> {
        let mut ends = Vec::new();
        let mut at = (0, (0, 0), 0);
        while let Some((_, joint, notes)) = self.best.get(&at) {
            ends.push((*joint, *notes));
            at = (*joint, *notes, at.2 + 1);
        }
        ends
    }

    /// What the pages of the breaker cost
    pub fn of(&self, parts: &[Chosen]) -> Cost {
        parts.iter().fold(Cost::default(), |sum, part| {
            let (body, notes) = ((part.from, part.to), (part.inserts.from, part.inserts.to));
            let page = self.page(part.place.page, body, notes);
            add(&sum, &page.expect("test: the page holds its content"))
        })
    }
}
