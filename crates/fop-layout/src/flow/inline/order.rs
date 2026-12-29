//! The order of a line on the page
//!
//! The bidi algorithm puts the text into order. This module puts the edges of the inline
//! objects to it. A line knows them by the joints between its pieces, which follow the
//! text. On the page the first edge of an object is beside the outermost part of it on the
//! side where its direction begins, and the last one on the other side, whatever text it
//! has. If text of the other direction parts an object, there is no edge in between.

use super::boxes::EdgeMark;
use crate::flow::element::Elastic;
use crate::flow::few::Few;
use crate::flow::frame::{Between, Case, FrameId, Mark};
use crate::flow::hash::NumberSet;
use crate::flow::style::base_direction;
use crate::flow::Mpt;
use fop_fonts::BaseDirection;

/// An edge of an inline object with the space around it
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Edge {
    frame: FrameId,
    /// Whether the object begins with it
    first: bool,
    /// Whether it is at the left of the object
    left: bool,
    /// Border and padding
    len: Mpt,
    /// The space outside of it
    space: Mpt,
    /// Whether the border is there. It is not if the object is broken, unless it is
    /// retained.
    border: bool,
}

impl Edge {
    pub fn width(&self) -> Mpt {
        self.len + self.space
    }

    /// The mark for the edge if its left end is at `x`
    pub fn mark(&self, x: Mpt) -> EdgeMark {
        EdgeMark {
            frame: self.frame,
            x: x + if self.left { self.space } else { self.len },
            border: self.border,
        }
    }
}

/// Adds the edges of one joint, in the order of the text. They are as long as the joint;
/// `ratio` tells how far its spaces are stretched or shrunk.
pub(super) fn joint_edges(around: &Between<'_>, case: Case, ratio: f64, edges: &mut Vec<Edge>) {
    let mut marks: Few<Mark<'_>, 4> = Few::default();
    let set = |space: Elastic| space.at(ratio);
    let whole = around.place(case, true, set, |mark| marks.push(mark));
    if marks.is_empty() {
        return;
    }
    let broken: NumberSet<FrameId> = match case {
        Case::None => NumberSet::default(),
        _ => around.broken_frames().map(|frame| frame.id).collect(),
    };
    let start = edges.len();
    let mut at = 0;
    for mark in &*marks {
        let edge = &mark.frame.edge[mark.side];
        let is_broken = broken.contains(&mark.frame.id);
        let len = if is_broken {
            edge.retained()
        } else {
            edge.len()
        };
        let first = mark.side == 0;
        let mut own = Edge {
            frame: mark.frame.id,
            first,
            left: first == (base_direction(&mark.frame.style) == BaseDirection::LeftToRight),
            len,
            space: 0,
            border: edge.border != 0 && (edge.retain_border || !is_broken),
        };
        // The mark of a first edge is before it, that of a last one behind it.
        let begins = if first { mark.at } else { mark.at - len };
        let space = begins - at;
        match edges[start..].last_mut() {
            // Between two objects that end, the space belongs to the inner one.
            Some(inner) if !first => inner.space += space,
            _ => own.space = space,
        }
        at = begins + len;
        edges.push(own);
    }
    if let Some(last) = edges.last_mut() {
        last.space += whole - at;
    }
}

/// Something in a line that is no edge
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Part {
    /// A run of the shaped line
    Run(usize),
    /// A piece without a run
    Empty(usize),
}

/// What stands on the page from left to right
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Visual {
    Part(Part),
    /// The number of an edge
    Edge(usize),
}

/// What stands in the text one after the other
#[derive(Clone, Copy, Debug)]
pub(super) enum Logical {
    Part(Part),
    /// The number of an edge
    Edge(usize),
}

/// Puts a line into the order of the page.
///
/// `levels` are the bidi levels of the runs from left to right, and `base` is that of the
/// paragraph.
pub(super) fn visual(text: &[Logical], edges: &[Edge], levels: &[u8], base: u8) -> Vec<Visual> {
    if keeps_order(text, edges, levels, base) {
        // The usual line
        let part = |item: &Logical| match *item {
            Logical::Part(part) => Visual::Part(part),
            Logical::Edge(edge) => Visual::Edge(edge),
        };
        return text.iter().map(part).collect();
    }
    rearranged(text, edges, levels, base)
}

/// Whether it is plain that nothing changes its place: all text goes from left to right, and
/// every object that begins or ends has text
fn keeps_order(text: &[Logical], edges: &[Edge], levels: &[u8], base: u8) -> bool {
    if base != 0 || levels.iter().any(|&level| level != 0) {
        return false;
    }
    if edges.is_empty() {
        return true;
    }
    // Whether an object has begun without any text yet
    let mut is_open = false;
    let mut runs = 0;
    for item in text {
        match *item {
            Logical::Part(Part::Run(run)) if run == runs => {
                runs += 1;
                is_open = false;
            }
            Logical::Part(_) => return false,
            Logical::Edge(edge) => {
                let edge = &edges[edge];
                if edge.left != edge.first || !edge.first && (is_open || runs == 0) {
                    return false;
                }
                is_open |= edge.first;
            }
        }
    }
    !is_open && runs == levels.len()
}

/// The same for any line
fn rearranged(text: &[Logical], edges: &[Edge], levels: &[u8], base: u8) -> Vec<Visual> {
    let parts = place_parts(text, levels, base);
    let mut places = vec![0; text.len()];
    for (place, &(number, _)) in parts.iter().enumerate() {
        places[number] = place;
    }

    let mut sides: Vec<[Vec<usize>; 2]> = vec![[Vec::new(), Vec::new()]; parts.len().max(1)];
    let mut put = |edge: usize, extent: Option<Extent>| {
        let (from, to) = extent.unwrap_or_default();
        let [left, right] = [from, to].map(|at| at.min(sides.len() - 1));
        if edges[edge].left {
            sides[left][0].push(edge);
        } else {
            sides[right][1].push(edge);
        }
    };
    // The objects that have begun here, and where on the page they are. The first entry is
    // for those that go on from another line.
    let mut open: Vec<(Option<usize>, Option<Extent>)> = vec![(None, None)];
    for (number, item) in text.iter().enumerate() {
        super::collect::work(1);
        match *item {
            Logical::Part(_) => {
                let place = places[number];
                add(&mut open, Some((place, place)));
            }
            Logical::Edge(edge) if edges[edge].first => open.push((Some(edge), None)),
            Logical::Edge(edge) => {
                let is_own = |(first, _): &(Option<usize>, _)| {
                    first.is_some_and(|first| edges[first].frame == edges[edge].frame)
                };
                if open.last().is_some_and(is_own) {
                    if let Some((Some(first), extent)) = open.pop() {
                        put(first, extent);
                        put(edge, extent);
                        add(&mut open, extent);
                    }
                } else {
                    put(edge, open.last().and_then(|(_, extent)| *extent));
                }
            }
        }
    }
    while let Some((first, extent)) = open.pop() {
        if let Some(first) = first {
            put(first, extent);
        }
        add(&mut open, extent);
    }

    // The edges of inner objects have come first.
    let mut order = Vec::with_capacity(text.len());
    for (place, [mut left, right]) in sides.into_iter().enumerate() {
        left.reverse();
        order.extend(left.into_iter().map(Visual::Edge));
        order.extend(parts.get(place).map(|&(_, part)| Visual::Part(part)));
        order.extend(right.into_iter().map(Visual::Edge));
    }
    order
}

/// The first and the last place of an object
type Extent = (usize, usize);

/// Makes the innermost object larger.
fn add(open: &mut [(Option<usize>, Option<Extent>)], extent: Option<Extent>) {
    if let (Some((_, all)), Some((from, to))) = (open.last_mut(), extent) {
        *all = Some(all.map_or((from, to), |(a, b)| (a.min(from), b.max(to))));
    }
}

/// The parts from left to right, with their numbers in the text
///
/// A part without a run stands beside the text around it that is nested less deep.
fn place_parts(text: &[Logical], levels: &[u8], base: u8) -> Vec<(usize, Part)> {
    let mut beside: Vec<[Vec<(usize, Part)>; 2]> = vec![[Vec::new(), Vec::new()]; levels.len()];
    let mut runs = vec![None; levels.len()];
    // What is before the first run and behind the last one
    let mut ends = [Vec::new(), Vec::new()];
    let mut waiting: Vec<(usize, Part)> = Vec::new();
    let mut last: Option<usize> = None;
    let mut settle = |waiting: &mut Vec<_>, last: Option<usize>, next: Option<usize>| {
        if waiting.is_empty() {
            return;
        }
        let level = |run: Option<usize>| run.map_or(base, |run| levels[run]);
        let after_last = level(last) <= level(next);
        let (run, level) = if after_last {
            (last, level(last))
        } else {
            (next, level(next))
        };
        let backwards = level % 2 == 1;
        let mut found = std::mem::take(waiting);
        if backwards {
            found.reverse();
        }
        let right = after_last != backwards;
        match run {
            Some(run) => beside[run][usize::from(right)] = found,
            // At the start of the line, which is on the right in text from right to left
            None => ends[usize::from(after_last == backwards)] = found,
        }
    };
    for (number, item) in text.iter().enumerate() {
        match *item {
            Logical::Part(part @ Part::Empty(_)) => waiting.push((number, part)),
            Logical::Part(part @ Part::Run(run)) => {
                settle(&mut waiting, last, Some(run));
                runs[run] = Some((number, part));
                last = Some(run);
            }
            Logical::Edge(_) => {}
        }
    }
    settle(&mut waiting, last, None);

    let [mut parts, end] = ends;
    for (run, [left, right]) in runs.into_iter().zip(beside) {
        parts.extend(left);
        parts.extend(run);
        parts.extend(right);
    }
    parts.extend(end);
    parts
}

#[cfg(test)]
mod tests;
