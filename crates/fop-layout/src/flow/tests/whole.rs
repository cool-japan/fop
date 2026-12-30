//! The heights of parts, computed from the tree of blocks in one go
//!
//! This model knows neither joints nor the sums stored in frames. It writes
//! down everything that stands in a part in the order of 4.2.5, one thing after
//! the other, and then resolves the spaces between two solid things.

use super::support::*;
use super::text::Job;
use crate::area::PageNodeKind;
use crate::flow::axes::Axes;
use crate::flow::block::{BlockItem, BoxContent};
use crate::flow::build::{build_part, height};
use crate::flow::element::{BreakTo, Elastic, List};
use crate::flow::frame::{Edge, Frame, FrameKind, Repeat, SpaceSpec};
use crate::flow::inline::place::Reference;
use crate::flow::page::breaker::{Chosen, Place};
use crate::flow::page::inserts::InsertRange;
use crate::flow::reference::References;
use crate::flow::Mpt;
use fop_core::style::Keep;
use std::collections::HashMap;
use std::sync::Arc;

/// What begins, ends or stands somewhere in the content
#[derive(Clone)]
pub(super) enum Event {
    Open(Arc<Frame>),
    Close(Arc<Frame>),
    Box(Mpt),
}

/// What stands in a part
#[derive(Clone, Copy, PartialEq)]
enum Thing {
    Space(SpaceSpec),
    Solid(Mpt),
    /// The start or the end of a reference-area
    Start,
    End,
    /// The top (0) or bottom (1) of a frame, which may be broken there
    Mark {
        id: u32,
        side: usize,
        broken: bool,
    },
}

/// A flow with what is needed to compute it in both ways
pub(super) struct Flow {
    list: List<BlockItem>,
    pub(super) events: Vec<Event>,
    empty: Vec<Arc<Frame>>,
    /// Whether one of these asks for a break. Two breaks would have a box between them.
    has_break: bool,
    id: u32,
}

impl Flow {
    fn frame(
        &mut self,
        rng: &mut Rng,
        parent: Option<&Arc<Frame>>,
        [leaf, plain]: [bool; 2],
    ) -> Arc<Frame> {
        self.id += 1;
        let break_at = (plain && leaf && !self.has_break && rng.one_in(3)).then(|| rng.below(2));
        self.has_break |= break_at.is_some();
        let kind = match rng.below(6) {
            _ if plain => FrameKind::Block,
            0 => FrameKind::Reference(Axes::default()),
            1 | 2 => FrameKind::Table,
            _ => FrameKind::Block,
        };
        frame_of(kind, parent, self.id, Keep::default(), |f| {
            f.space = [0; 2].map(|_| {
                let opt = rng.below(12) as Mpt;
                SpaceSpec {
                    len: Elastic {
                        min: opt - (rng.below(4) as Mpt).min(opt),
                        opt,
                        max: opt + rng.below(4) as Mpt,
                    },
                    precedence: (!rng.one_in(6)).then_some(rng.one_in(4).into()),
                    retain: rng.one_in(3),
                }
            });
            match break_at {
                Some(0) => f.break_before = BreakTo::Page,
                Some(_) => f.break_after = BreakTo::Page,
                None => {}
            }
            if plain {
                return;
            }
            f.edge = [0; 2].map(|_| Edge {
                border: rng.below(3) as Mpt,
                padding: rng.below(2) as Mpt,
                retain_border: rng.one_in(2),
                retain_padding: rng.one_in(2),
            });
            if kind == FrameKind::Table {
                f.repeat = [0; 2].map(|_| {
                    rng.one_in(2).then(|| {
                        Arc::new(Repeat {
                            changes: None,
                            content: List::new(),
                            len: 1 + rng.below(9) as Mpt,
                            at_breaks: rng.one_in(2),
                            gap: 0,
                        })
                    })
                });
            }
        })
    }

    fn add_box(&mut self, frame: &Arc<Frame>, height: Mpt) {
        let mut item = BlockItem::new(Arc::clone(frame), BoxContent::Empty);
        item.empty = std::mem::take(&mut self.empty);
        self.list.append(Elastic::rigid(height), 0..0, false, item);
        self.events.push(Event::Box(height));
        self.has_break = false;
    }

    /// Blocks inside of blocks, some of them empty
    fn fill(&mut self, rng: &mut Rng, parent: Option<&Arc<Frame>>, depth: u32) {
        for _ in 0..1 + rng.below(3) {
            let leaf = depth == 0 || rng.one_in(2);
            let plain = rng.one_in(if leaf { 2 } else { 3 });
            let frame = self.frame(rng, parent, [leaf, plain]);
            self.events.push(Event::Open(Arc::clone(&frame)));
            let before = self.list.len();
            if !leaf {
                self.fill(rng, Some(&frame), depth - 1);
            } else if !rng.one_in(3) {
                for _ in 0..1 + rng.below(2) {
                    self.add_box(&frame, rng.below(20) as Mpt);
                }
            }
            if self.list.len() == before {
                let bare = frame.edge.iter().all(|e| e.is_empty())
                    && matches!(frame.kind, FrameKind::Block);
                if !bare {
                    // What has an edge of its own, but holds nothing
                    self.add_box(&frame, 0);
                } else if leaf {
                    self.empty.push(Arc::clone(&frame));
                }
            }
            self.events.push(Event::Close(frame));
        }
    }

    pub(super) fn new(events: Vec<Event>) -> Self {
        Self {
            list: List::new(),
            events,
            empty: Vec::new(),
            has_break: false,
            id: 0,
        }
    }

    fn random(rng: &mut Rng) -> Self {
        let mut flow = Self::new(Vec::new());
        while flow.list.len() < 6 {
            flow.fill(rng, None, 3);
        }
        flow.list.finish(std::mem::take(&mut flow.empty));
        flow
    }

    /// The place of every joint among the events. Between two boxes it is where the
    /// blocks that end with the first one have ended. If a block without a box asks for
    /// a break, it is there instead.
    fn joints(&self) -> Vec<usize> {
        let boxes = self.events.iter().enumerate();
        let boxes = boxes.filter(|(_, e)| matches!(e, Event::Box(_)));
        let boxes: Vec<usize> = boxes.map(|(at, _)| at).collect();
        let mut joints = vec![0];
        for two in boxes.windows(2) {
            joints.push(self.break_between(two[0], two[1]));
        }
        joints.push(self.events.len());
        joints
    }

    fn break_between(&self, from: usize, to: usize) -> usize {
        // Behind everything that ends together with what is at `at`
        let behind = |at: usize| {
            let after = self.events[at + 1..].iter();
            at + 1 + after.take_while(|e| matches!(e, Event::Close(_))).count()
        };
        // The box and the blocks without content after it
        let mut last = from;
        for at in from + 1..=to {
            let is_forced = match &self.events[at] {
                Event::Open(frame) => frame.break_before != BreakTo::None,
                Event::Close(frame) => frame.break_after != BreakTo::None,
                Event::Box(_) => false,
            };
            if is_forced {
                return behind(last);
            }
            if let [Event::Open(open), Event::Close(close), ..] = &self.events[at..] {
                if open.id == close.id {
                    last = at;
                }
            }
        }
        behind(from)
    }

    /// The height of what stands between two places
    fn height(&self, from: usize, to: usize) -> Elastic {
        add_up(&self.things(from, to, true))
    }

    /// Everything that stands between two places. `again` tells whether headers and
    /// footers are repeated.
    fn things(&self, from: usize, to: usize, again: bool) -> Vec<Thing> {
        let mark = |frame: &Frame, side, broken| Thing::Mark {
            id: frame.id.0,
            side,
            broken,
        };
        let edge = |out: &mut Vec<Thing>, len: Mpt| {
            out.extend((len != 0).then_some(Thing::Solid(len)));
        };
        let mut open: Vec<&Arc<Frame>> = Vec::new();
        for event in &self.events[..from] {
            match event {
                Event::Open(frame) => open.push(frame),
                Event::Close(_) => drop(open.pop()),
                Event::Box(_) => {}
            }
        }
        let retained = |e: Edge| {
            i64::from(e.retain_border) * e.border + i64::from(e.retain_padding) * e.padding
        };
        let is_reference = |f: &Frame| matches!(f.kind, FrameKind::Reference(_));
        let repeat = |f: &Frame, side: usize, broken: bool| {
            let repeat = f.repeat[side].as_ref();
            let repeat = repeat.filter(|r| r.at_breaks && again || !broken);
            repeat.map(|r| r.len)
        };
        // The region is a reference-area too.
        let mut out = vec![Thing::Start];
        for frame in &open {
            out.push(mark(frame, 0, true));
            edge(&mut out, retained(frame.edge[0]));
            out.extend(is_reference(frame).then_some(Thing::Start));
            out.extend(repeat(frame, 0, true).map(Thing::Solid));
        }
        for event in &self.events[from..to] {
            match event {
                Event::Open(frame) => {
                    open.push(frame);
                    out.push(Thing::Space(frame.space[0]));
                    out.push(mark(frame, 0, false));
                    edge(&mut out, frame.edge[0].border + frame.edge[0].padding);
                    out.extend(is_reference(frame).then_some(Thing::Start));
                    out.extend(repeat(frame, 0, false).map(Thing::Solid));
                }
                Event::Close(frame) => {
                    open.pop();
                    out.extend(repeat(frame, 1, false).map(Thing::Solid));
                    out.extend(is_reference(frame).then_some(Thing::End));
                    edge(&mut out, frame.edge[1].border + frame.edge[1].padding);
                    out.push(mark(frame, 1, false));
                    out.push(Thing::Space(frame.space[1]));
                }
                Event::Box(height) => out.push(Thing::Solid(*height)),
            }
        }
        for frame in open.iter().rev() {
            out.extend(repeat(frame, 1, true).map(Thing::Solid));
            out.extend(is_reference(frame).then_some(Thing::End));
            edge(&mut out, retained(frame.edge[1]));
            out.push(mark(frame, 1, true));
        }
        out.push(Thing::End);
        out
    }

    /// The frames that have a box in them, on whatever page
    fn frames_with_boxes(&self) -> HashMap<u32, Arc<Frame>> {
        let mut frames = HashMap::new();
        let mut open: Vec<&Arc<Frame>> = Vec::new();
        for event in &self.events {
            match event {
                Event::Open(frame) => open.push(frame),
                Event::Close(_) => drop(open.pop()),
                Event::Box(_) => frames.extend(open.iter().map(|f| (f.id.0, Arc::clone(f)))),
            }
        }
        frames
    }

    /// The top and the bottom of the area of every frame between two places, and
    /// whether its border is missing there. A frame begins and ends at its border or,
    /// without one, at its content: the spaces are outside. If it is broken, they are
    /// inside of what is broken.
    ///
    /// Frames around empty blocks only have no areas.
    pub(super) fn areas(&self, from: usize, to: usize, again: bool) -> Vec<Area> {
        let frames = self.frames_with_boxes();
        let things = self.things(from, to, again);
        let mut areas: Vec<Area> = Vec::new();
        let (mut at, mut last) = (0, 0);
        for (number, thing) in things.iter().enumerate().skip(1) {
            if matches!(thing, Thing::Space(_) | Thing::Mark { .. }) {
                continue;
            }
            let next = at + resolved(&things, last, number).opt;
            for thing in &things[last..number] {
                let &Thing::Mark { id, side, broken } = thing else {
                    continue;
                };
                let Some(frame) = frames.get(&id) else {
                    continue;
                };
                let place = if (side == 0) == broken { at } else { next };
                let open = broken && !frame.edge[side].retain_border;
                if side == 0 {
                    areas.push((id, [place, place], [open, false]));
                } else {
                    let area = areas.iter_mut().rfind(|area| area.0 == id);
                    let area = area.expect("test: it has begun");
                    area.1[1] = place;
                    area.2[1] = open;
                }
            }
            at = next
                + if let Thing::Solid(len) = thing {
                    *len
                } else {
                    0
                };
            last = number;
        }
        areas
    }
}

/// The number of a frame, its top and bottom, and whether the border is missing there
pub(super) type Area = (u32, [Mpt; 2], [bool; 2]);

fn add_up(things: &[Thing]) -> Elastic {
    let mut sum = Elastic::ZERO;
    let mut last = 0;
    for (at, thing) in things.iter().enumerate() {
        if let Thing::Solid(len) = thing {
            sum += Elastic::rigid(*len);
        }
        if !matches!(thing, Thing::Space(_) | Thing::Mark { .. }) {
            sum += resolved(things, last, at);
            last = at;
        }
    }
    sum
}

/// What is left of the spaces between two other things
fn resolved(things: &[Thing], from: usize, to: usize) -> Elastic {
    let run = things[from..to].iter().filter_map(|t| match t {
        Thing::Space(space) => Some(*space),
        _ => None,
    });
    let start = things[from] == Thing::Start;
    resolve(run.collect(), start, things[to] == Thing::End)
}

/// 4.3.1, written apart from the engine
fn resolve(mut run: Vec<SpaceSpec>, start: bool, end: bool) -> Elastic {
    let goes = |s: Option<&SpaceSpec>| s.is_some_and(|s| !s.retain || s.len == Elastic::ZERO);
    while start && goes(run.first()) {
        run.remove(0);
    }
    while end && goes(run.last()) {
        run.pop();
    }
    if run.iter().any(|s| s.precedence.is_none()) {
        run.retain(|s| s.precedence.is_none());
        return run.iter().fold(Elastic::ZERO, |sum, s| sum + s.len);
    }
    let highest = run.iter().filter_map(|s| s.precedence).max();
    run.retain(|s| s.precedence == highest);
    let Some(opt) = run.iter().map(|s| s.len.opt).max() else {
        return Elastic::ZERO;
    };
    run.retain(|s| s.len.opt == opt);
    let min = run.iter().map(|s| s.len.min).max();
    let max = run.iter().map(|s| s.len.max).min();
    Elastic {
        min: min.unwrap_or(opt),
        opt,
        max: max.unwrap_or(opt),
    }
}

/// Every part of a flow is as high as the model says, wherever it begins and
/// ends.
#[test]
fn every_part_has_the_height_of_what_stands_in_it() {
    let mut rng = Rng(1);
    let (mut parts, mut empties) = (0, 0);
    for n in 0..3_000 {
        let flow = Flow::random(&mut rng);
        let joints = flow.joints();
        assert_eq!(joints.len(), flow.list.len() + 1);
        for (a, &from) in joints.iter().enumerate() {
            for (b, &to) in joints.iter().enumerate().skip(a + 1) {
                assert_eq!(
                    flow.list.extent(a, b),
                    flow.height(from, to),
                    "flow {n}, {a} to {b}"
                );
                parts += 1;
            }
        }
        let boxes = (0..flow.list.len()).filter_map(|b| flow.list.get(b));
        empties += boxes.map(|b| b.payload.empty.len()).sum::<usize>();
    }
    assert!(parts > 60_000 && empties > 3_000, "{parts}, {empties}");
}

/// The areas of a page are where the spaces, borders and headers put them, wherever it
/// begins and ends.
#[test]
fn every_area_is_where_the_model_has_it() {
    let mut rng = Rng(2);
    let job = Job::new();
    let tree = fop_core::FoTree::default();
    let mut references = References::new(&tree);
    let (mut areas, mut broken) = (0, 0);
    for n in 0..600 {
        let flow = Flow::random(&mut rng);
        let joints = flow.joints();
        for (a, &from) in joints.iter().enumerate() {
            for (b, &to) in joints.iter().enumerate().skip(a + 1) {
                let repeat = rng.one_in(2);
                let chosen = Chosen {
                    from: a,
                    to: b,
                    place: Place::default(),
                    columns: 1,
                    ends_page: true,
                    height: 0,
                    ratio: 0.0,
                    inserts: InsertRange::default(),
                    floats: InsertRange::default(),
                    repeat,
                    last: false,
                };
                let model = add_up(&flow.things(from, to, repeat));
                assert_eq!(
                    height(&flow.list, &chosen),
                    model.opt,
                    "flow {n}, {a} to {b}"
                );
                let mut nodes = Vec::new();
                let reference = Reference::default();
                build_part(
                    &mut nodes,
                    &flow.list,
                    &chosen,
                    &reference,
                    &mut references,
                    job.services(),
                )
                .expect("test: built");
                let found = nodes.iter().map(|node| {
                    let PageNodeKind::Block(decoration) = &node.kind else {
                        panic!("test: only blocks");
                    };
                    let [_, top, _, height] = node.rect.map(Mpt::from);
                    let [before, _, after, _] = decoration.open;
                    let id = node.node.expect("test: a node").index();
                    (id as u32, [top, top + height], [before, after])
                });
                let found: Vec<Area> = found.collect();
                assert_eq!(found, flow.areas(from, to, repeat), "flow {n}, {a} to {b}");
                areas += found.len();
                broken += found.iter().filter(|area| area.2 != [false; 2]).count();
            }
        }
    }
    assert!(areas > 50_000 && broken > 10_000, "{areas} {broken}");
}

/// Without headers and footers only their height is missing, and with it the
/// spaces that they keep from the ends of the page.
#[test]
fn what_is_repeated_can_be_left_out() {
    let elastic = SpaceSpec {
        len: Elastic {
            min: 2,
            opt: 8,
            max: 9,
        },
        ..SpaceSpec::NONE
    };
    let table = frame_of(FrameKind::Table, None, 1, Keep::default(), |f| {
        f.repeat = [30, 20].map(|len| {
            Some(Arc::new(Repeat {
                changes: None,
                content: List::new(),
                len,
                at_breaks: true,
                gap: 0,
            }))
        });
    });
    let mut list = List::new();
    for id in 2..5 {
        let row = block(Some(&table), id, |f| f.space = [elastic; 2]);
        push(&mut list, &row, 10, 0, false);
    }
    list.finish(Vec::new());
    // Space 8 (at least 2), header 30; footer 20, space 8 before it
    let [footer, header] = list.joint(1).expect("test: joint").repeated;
    let (min, max) = (2, 9);
    assert_eq!(
        (header.min, header.opt, header.max),
        (30 + min, 38, 30 + max)
    );
    assert_eq!(
        (footer.min, footer.opt, footer.max),
        (20 + min, 28, 20 + max)
    );
}
