//! Footnotes and before-floats of a flow
//!
//! A box has only a [`Note`] for each of them. They are laid out and numbered when the box is
//! in the list of the flow itself: then every one of them is there once, however often the
//! cells of a table have been made, and the numbers are in the order in which the boxes are.
//! Every insert has a source of its own, so that what is left of it can be laid out again for
//! a page of another width.

use super::{BlockSource, FlowSource, Surroundings};
use crate::events::BREAK_IGNORED;
use crate::flow::block::{BlockItem, Measure};
use crate::flow::element::{BreakTo, List};
use crate::flow::inline::collect::Collector;
use crate::flow::page::inserts::{Insert, InsertAt, InsertKind, Inserts, Note};
use crate::flow::page::regions::separator;
use crate::flow::{LayoutContext, Mpt};
use fop_context::{Event, Severity};
use fop_core::{FoTree, NodeId, Result};
use std::collections::VecDeque;

/// The two kinds, in the order of the places given to [`FlowSource::fit_notes`]
const KINDS: [InsertKind; 2] = [InsertKind::Footnote, InsertKind::BeforeFloat];

/// The content of the footnotes and before-floats of a page sequence
#[derive(Debug)]
pub(super) struct Away<'t> {
    /// The width of the region body
    width: Mpt,
    /// Both kinds in the order of [`KINDS`]
    parts: [Series<'t>; 2],
}

/// The inserts of one kind
#[derive(Debug, Default)]
struct Series<'t> {
    /// The static content between them and the text
    separator: Option<NodeId>,
    /// That content for the present width
    above: List<BlockItem>,
    /// The number of the first insert in `sources`
    first: u32,
    sources: VecDeque<Box<FlowSource<'t>>>,
}

impl Series<'_> {
    /// Forgets the sources of inserts that are finished or have been removed.
    fn follow(&mut self, kind: InsertKind, inserts: &Inserts) {
        let inserts = inserts.of(kind);
        while self.first < inserts.start() {
            self.sources.pop_front();
            self.first += 1;
        }
        let count = inserts.end().saturating_sub(self.first);
        self.sources.truncate(count as usize);
    }

    /// Lays the separator out for a width.
    fn fit_separator(
        &mut self,
        kind: InsertKind,
        (width, page): (Mpt, [Mpt; 2]),
        cx: &mut LayoutContext<'_>,
    ) -> Result<()> {
        if let Some(node) = self.separator {
            let (list, height) = separator(node, width, page, cx)?;
            self.above = list;
            cx.inserts.of_mut(kind).separator = height;
        }
        Ok(())
    }

    /// The space around an insert next to the one before it and to the separator
    fn space(&self, kind: InsertKind, before: Option<&Insert>, list: &List<BlockItem>) -> [Mpt; 2] {
        let before = before.map_or(0, |before| distance(before.list(), list));
        let around = match kind {
            InsertKind::Footnote => distance(&self.above, list),
            InsertKind::BeforeFloat => distance(list, &self.above),
        };
        [before, around]
    }
}

/// How much the spaces of two lists take where one follows the other, beyond what each of
/// them has at that end
pub(in crate::flow) fn distance(above: &List<BlockItem>, below: &List<BlockItem>) -> Mpt {
    let last = above.len().checked_sub(1).and_then(|last| above.get(last));
    let (Some(last), Some(first)) = (last, below.get(0)) else {
        return 0;
    };
    let (Some(end), Some(start)) = (above.joint(above.len()), below.joint(0)) else {
        return 0;
    };
    let empty = last.payload.trailing.iter().chain(&first.payload.empty);
    let first = BlockItem {
        empty: empty.cloned().collect(),
        ..BlockItem::new(first.payload.frame.clone(), first.payload.content.clone())
    };
    above.joint_before(&first, false).none.opt - end.before.opt - start.after.opt
}

const fn measure(width: Mpt) -> Measure {
    Measure {
        column: width,
        span: width,
    }
}

impl<'t> FlowSource<'t> {
    /// The same source for the flow of a page sequence, which lays the footnotes and
    /// before-floats out. `separators` is the static content for what stands between the
    /// text and either of them.
    ///
    /// # Errors
    ///
    /// If the static content cannot be laid out or the job has to stop
    pub fn with_notes(
        mut self,
        separators: [Option<NodeId>; 2],
        cx: &mut LayoutContext<'_>,
    ) -> Result<Self> {
        // They stand below all columns.
        let width = self.measure.span;
        let page = self.surroundings.page;
        let mut parts: [Series<'t>; 2] = Default::default();
        for ((part, separator), kind) in parts.iter_mut().zip(separators).zip(KINDS) {
            part.separator = separator;
            part.fit_separator(kind, (width, page), cx)?;
        }
        self.away = Some(Box::new(Away { width, parts }));
        Ok(self)
    }

    /// Lays out what is cited in the boxes from the number `from` on, and in the last one
    /// before them, which can have got more since.
    pub(super) fn number_notes(
        &mut self,
        from: usize,
        len: Mpt,
        out: &mut List<BlockItem>,
        cx: &mut LayoutContext<'_>,
    ) -> Result<()> {
        let Some(away) = &mut self.away else {
            return Ok(());
        };
        let tree = self.walk.tree();
        for (part, kind) in away.parts.iter_mut().zip(KINDS) {
            part.follow(kind, cx.inserts);
        }
        for number in from.saturating_sub(1)..out.len() {
            let Some(item) = out.get(number) else {
                continue;
            };
            let mut ranges = if number < from {
                [item.notes.clone(), item.floats.clone()]
            } else {
                [out.cited(number), out.floated(number)].map(|first| first..first)
            };
            let notes = &item.payload.notes;
            for ((part, kind), range) in away.parts.iter_mut().zip(KINDS).zip(&mut ranges) {
                let known = range.len();
                for note in notes.iter().filter(|note| note.kind == kind).skip(known) {
                    let around = (self.surroundings, away.width);
                    let (mut source, mut list) = begin(tree, note, around, cx);
                    source.make_all(len, &mut list, cx)?;
                    source.rest();
                    report_breaks(note, &list, tree, cx)?;
                    let series = cx.inserts.of_mut(kind);
                    let before = range.end.checked_sub(1).and_then(|last| series.get(last));
                    let space = part.space(kind, before, &list);
                    let mut insert = Insert::new(Some(note.node), list);
                    insert.space = space;
                    series.push(insert);
                    part.sources.push_back(source);
                    range.end += 1;
                }
            }
            let [notes, floats] = ranges;
            out.cite(number, notes, floats);
        }
        Ok(())
    }

    /// Lays the inserts from two places on out for another width: a footnote and a
    /// before-float. Of each kind only so much is made as is higher than `limit`, since
    /// thousands can wait and every page have another width.
    pub(super) fn fit_notes(
        &mut self,
        from: [InsertAt; 2],
        width: Mpt,
        [len, limit]: [Mpt; 2],
        cx: &mut LayoutContext<'_>,
    ) -> Result<()> {
        let Some(away) = &mut self.away else {
            return Ok(());
        };
        away.width = width;
        let page = self.surroundings.page;
        for ((part, kind), from) in away.parts.iter_mut().zip(KINDS).zip(from) {
            part.follow(kind, cx.inserts);
            part.fit_separator(kind, (width, page), cx)?;
            let mut made = 0;
            for number in part.first.max(from.0)..cx.inserts.of(kind).end() {
                if made > limit {
                    break;
                }
                let joint = if number == from.0 { from.1 as usize } else { 0 };
                let source = part.sources.get_mut((number - part.first) as usize);
                let insert = cx.inserts.of_mut(kind).get_mut(number);
                let (Some(source), Some(insert)) = (source, insert) else {
                    continue;
                };
                let mut list = insert.take();
                if let Some(at) = list.resume(joint) {
                    let mut most = limit;
                    loop {
                        list.truncate(joint);
                        source.limit(most);
                        source.resume(&at, measure(width))?;
                        // The rest is lost if a page takes all of this. It takes what fits,
                        // or one box that is higher.
                        let is_all = source.make_all(len, &mut list, cx)?;
                        let behind = (joint + 1).min(list.len());
                        if is_all || list.extent(behind, list.len()).opt > limit {
                            break;
                        }
                        most = most.saturating_mul(2);
                    }
                    source.rest();
                }
                made += list.extent(joint, list.len()).opt;
                let series = cx.inserts.of_mut(kind);
                let before = number.checked_sub(1).and_then(|before| series.get(before));
                let space = part.space(kind, before, &list);
                if let Some(insert) = series.get_mut(number) {
                    insert.put(list);
                    insert.space = space;
                }
            }
        }
        Ok(())
    }
}

/// Reports a break that is asked for in a footnote or before-float. Its place depends on the
/// text that cites it, so that it cannot begin a page by itself.
fn report_breaks(
    note: &Note,
    list: &List<BlockItem>,
    tree: &FoTree,
    cx: &LayoutContext<'_>,
) -> Result<()> {
    let is_forced = |joint: usize| {
        let joint = list.joint(joint);
        joint.is_some_and(|joint| joint.cost.forced != BreakTo::None)
    };
    let Some(node) = tree.get(note.node) else {
        return Ok(());
    };
    if !(0..list.len()).any(is_forced) {
        return Ok(());
    }
    let name = node.data.element_name();
    let message = format!("a break-before or break-after in fo:{name} has no effect there");
    let event = Event::new(BREAK_IGNORED, Severity::Warning, message);
    let event = event.with_param("element", name).at(node.location);
    Ok(cx.services.ctx.report(event)?)
}

/// The source for the content of a footnote or before-float, and its empty list
fn begin<'t>(
    tree: &'t FoTree,
    note: &Note,
    (around, width): (Surroundings, Mpt),
    cx: &mut LayoutContext<'_>,
) -> (Box<FlowSource<'t>>, List<BlockItem>) {
    let mut source = FlowSource::new(tree, note.node, measure(width), cx);
    let collectors = std::mem::take(&mut source.collectors).into_iter();
    let with_link = |collector: Collector| collector.with_link(note.link.clone());
    source.collectors = collectors.map(with_link).collect();
    source.surroundings = Surroundings {
        height: None,
        area: None,
        has_notes: false,
        ..around
    };
    (Box::new(source), List::new())
}
