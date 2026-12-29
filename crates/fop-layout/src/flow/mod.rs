//! The layout engine
//!
//! Generators turn formatting objects into boxes. What is between two boxes is a joint, which
//! follows from the frames, the formatting objects with their borders, spaces and keeps, that
//! close and open there. The breakers for lines and pages work on the same kind of list: both
//! look for the divisions that cost the least.
//!
//! [`DocumentLayout`] hands every finished [page](crate::area::PageArea) to a [`PageSink`].
//! The functions say how a renderer reads the [style](fop_core::ComputedStyle) of what is on
//! a page.

mod axes;
mod block;
mod build;
mod element;
mod few;
mod frame;
mod inline;
mod page;
mod reference;
mod style;
mod table_markers;
#[cfg(test)]
mod tests;
mod tree;
mod unsupported;

use crate::area::{append, close, PageArea, PageSink};
use crate::events::{
    CONTENT_OVERFLOW, HEADER_NOT_REPEATED, KEEP_BROKEN, LAST_PAGE_TOO_SMALL, LATE_FOOTNOTE,
    MANY_COLUMNS, NO_MASTER_LEFT, REPEATED_MASTER, TOO_FEW_LINES, UNKNOWN_MASTER,
};
use crate::Services;
use block::source::{FlowSource, Surroundings};
use block::BlockItem;
use element::{BreakCost, List};
use fop_context::{Event, EventId, Severity};
use fop_core::style::{InitialPageNumber, Overflow};
use fop_core::{FoNode, FoNodeData, FoTree, NodeId};
use fop_types::{DiagnosticCode, FopError, Length, Location, Mpt, Resource, Result};
use inline::collect::Sources;
use inline::slot::Numbers;
use page::breaker::{Chosen, Fault, PageBreaker, Place};
use page::columns::{Columns, Tried};
use page::content::Content;
use page::inserts::{InsertKind, Inserts};
use page::master::{PageGeometry, PageMaster, PageMasters};
use page::number::{more_than_text, NumberFormat, Numbering};
use page::parts::Pages;
use page::regions::Statics;
use reference::References;
use std::collections::{HashMap, HashSet};
use std::iter::successors;
use std::sync::Arc;
use tree::FrameIds;

pub use style::{font_request, is_turned, text_style};

/// What the generators and breakers of one page sequence share
#[derive(Debug)]
pub(crate) struct LayoutContext<'d> {
    /// The document
    pub tree: &'d FoTree,
    /// Limits and events, fonts and images
    pub services: Services<'d>,
    /// Footnotes and floats of the page sequence
    pub inserts: &'d mut Inserts,
    /// The numbers of the frames. The flow and the static content of a page sequence
    /// share them.
    pub ids: &'d mut FrameIds,
    /// Which `fo:marker` each `fo:retrieve-marker` shows. In static content this
    /// depends on the page, and in the flow there is none.
    pub markers: &'d HashMap<NodeId, NodeId>,
    /// The page numbers that are known when lines are broken
    pub numbers: Numbers<'d>,
}

impl LayoutContext<'_> {
    /// The same with other markers
    pub fn with_markers<'a>(
        &'a mut self,
        markers: &'a HashMap<NodeId, NodeId>,
    ) -> LayoutContext<'a> {
        LayoutContext {
            inserts: &mut *self.inserts,
            ids: &mut *self.ids,
            markers,
            ..*self
        }
    }

    /// What a [`Collector`](inline::collect::Collector) needs
    pub fn sources(&mut self) -> Sources<'_> {
        Sources {
            services: self.services,
            ids: self.ids,
            markers: self.markers,
            numbers: self.numbers,
        }
    }
}

/// Lays out a document, one page sequence after the other
///
/// Blocks, lists, tables, containers, floats and footnotes are laid out, in columns, with static
/// content around them. What has no effect on the pages is reported.
#[derive(Debug)]
pub struct DocumentLayout<'d> {
    tree: &'d FoTree,
    services: Services<'d>,
    masters: PageMasters<'d>,
    /// Number of the next page in the document, from 0
    index: u32,
    references: References<'d>,
    /// The page number of the last page
    last_number: Option<u64>,
    /// How many ways to divide text among columns have been tried out
    tried: Tried,
}

/// A page sequence while its pages are made
struct Sequence<'d> {
    node: NodeId,
    master_reference: &'d str,
    pages: Pages<'d>,
    format: NumberFormat,
    statics: Statics<'d>,
    /// The numbers of the frames
    ids: FrameIds,
    /// The numbers of the last page and of the last one that is not blank
    labels: [Arc<str>; 2],
    /// How many of its pages there are already
    made: u32,
    /// Whether a page without a master of its own has been reported
    lacks_master: bool,
}

impl<'d> DocumentLayout<'d> {
    /// The layout of `tree` with the services of one job
    #[must_use]
    pub fn new(tree: &'d FoTree, services: Services<'d>) -> Self {
        Self {
            tree,
            services,
            masters: PageMasters::compile(tree),
            index: 0,
            references: References::new(tree),
            last_number: None,
            tried: Tried::default(),
        }
    }

    /// Makes all pages and gives each of them to `sink` as soon as it is finished.
    ///
    /// # Errors
    ///
    /// Fails if the job is stopped or beyond its limits, if a page has no room for its
    /// content, and with the errors of `sink`.
    pub fn run(mut self, sink: &mut dyn PageSink) -> Result<()> {
        for (id, name) in self.masters.repeated() {
            let message =
                format!("there is more than one page master \"{name}\"; the first one is used");
            self.warn(REPEATED_MASTER, message, ("master", name), *id)?;
        }
        unsupported::report(self.tree, self.services)?;
        // Sequences are never inside of each other, so this is their order.
        let sequences = self.tree.iter().filter_map(|(id, node)| match &node.data {
            FoNodeData::PageSequence { master_reference } => {
                let first = node.style.page.initial_page_number;
                Some((id, master_reference.as_str(), first))
            }
            _ => None,
        });
        let mut sequences = sequences.peekable();
        while let Some((id, master_reference, _)) = sequences.next() {
            let following = sequences.peek().map(|(_, _, first)| *first);
            let next = sequences.peek().map(|(id, ..)| *id);
            self.references.begin_sequence();
            let [last, filled] = self.sequence(id, master_reference, following, sink)?;
            // What is around the pages ends with the last page sequence in it.
            let goes_on: HashSet<NodeId> = next
                .map(|id| self.around(id))
                .into_iter()
                .flatten()
                .collect();
            for node in self.around(id) {
                if !goes_on.contains(&node) {
                    self.references.end_pages(node, &last, &filled);
                }
            }
            self.deliver(sink)?;
        }
        self.references.complete(self.services)?;
        self.deliver(sink)
    }

    /// A page sequence and the objects around it
    fn around(&self, sequence: NodeId) -> impl Iterator<Item = NodeId> + 'd {
        let tree = self.tree;
        successors(Some(sequence), |id| tree.get(*id)?.parent())
    }

    /// Hands over the lines that have waited for page numbers that are known now.
    fn deliver(&mut self, sink: &mut dyn PageSink) -> Result<()> {
        let take = |page, number, nodes| sink.late(page, number, nodes);
        self.references.deliver(self.services, take)
    }

    /// Lays out a page sequence. `following` is the `initial-page-number` of the next one.
    /// The results are the numbers of its last page and of the last one that is not blank.
    fn sequence(
        &mut self,
        id: NodeId,
        master_reference: &'d str,
        following: Option<InitialPageNumber>,
        sink: &mut dyn PageSink,
    ) -> Result<[Arc<str>; 2]> {
        let flow = self.children(id)?;
        let Some(node) = self.tree.get(id) else {
            return Ok(Default::default());
        };
        let flow_name = flow.map(|(_, name)| name);
        let masters = self
            .masters
            .select(&node.style, master_reference, flow_name);
        let mut sequence = Sequence {
            node: id,
            master_reference,
            pages: Pages {
                masters,
                numbering: Numbering::new(&node.style.page, self.last_number, following),
            },
            format: NumberFormat::new(self.tree, id),
            statics: Statics::default(),
            ids: FrameIds::default(),
            labels: Default::default(),
            made: 0,
            lacks_master: false,
        };
        self.report_sequence(&sequence)?;
        let masters = &sequence.pages.masters;
        sequence.statics = Statics::new(self.tree, id, flow_name, masters, self.services)?;
        match flow {
            Some((flow, _)) => self.flow(&mut sequence, flow, sink)?,
            None => {
                let master = self.master(&mut sequence, true, false)?;
                let page = self.page(&mut sequence, &master.geometry(0), None)?;
                self.finish(&mut sequence, page, sink)?;
            }
        }
        let numbering = sequence.pages.numbering;
        if let Some(last) = sequence.made.checked_sub(1) {
            if numbering.adds_page_after(last) {
                self.blank_page(&mut sequence, true, sink)?;
            }
            self.last_number = Some(numbering.number(sequence.made - 1));
        }
        Ok(sequence.labels)
    }

    /// The flow of a page sequence with its name. Reports the other children that are not
    /// laid out.
    fn children(&self, sequence: NodeId) -> Result<Option<(NodeId, &'d str)>> {
        let tree = self.tree;
        let mut flow = None;
        for child in tree.children(sequence) {
            let Some(node) = tree.get(child).filter(|node| node.has_children()) else {
                continue;
            };
            match &node.data {
                FoNodeData::Flow { flow_name } if flow.is_none() => {
                    flow = Some((child, flow_name.as_str()));
                }
                // 6.4.21: a title is no part of the pages.
                FoNodeData::Title => {}
                FoNodeData::FolioPrefix | FoNodeData::FolioSuffix => {
                    let lost = more_than_text(tree, sequence, child).and_then(|id| tree.get(id));
                    if let Some(lost) = lost {
                        let name = lost.data.element_name();
                        let message = format!(
                            "in fo:{} only the text is used, in the style of the page number, \
                             and not all of fo:{name}",
                            node.data.element_name()
                        );
                        let id = DiagnosticCode::UnsupportedElement.event_id();
                        let event = Event::new(id, Severity::Warning, message);
                        let event = event.with_param("element", name).at(lost.location);
                        self.services.ctx.report(event)?;
                    }
                }
                FoNodeData::StaticContent { .. } => {}
                _ => self.unsupported(node)?,
            }
        }
        Ok(flow)
    }

    /// Reports what is wrong with the page masters and the number format of a sequence.
    fn report_sequence(&self, sequence: &Sequence<'_>) -> Result<()> {
        let (id, masters) = (sequence.node, &sequence.pages.masters);
        let master_reference = sequence.master_reference;
        if masters.is_unknown() {
            let message =
                format!("there is no page master \"{master_reference}\"; the pages are A4");
            let master = ("master", master_reference);
            // No page is as the document wants it.
            self.report(UNKNOWN_MASTER, Severity::Error, message, master, id)?;
        } else {
            for name in masters.missing() {
                let message = format!(
                    "there is no page master \"{name}\"; the references to it in \
                     \"{master_reference}\" are left out"
                );
                self.warn(UNKNOWN_MASTER, message, ("master", name), id)?;
            }
        }
        for problem in masters.problems() {
            let (name, value) = &problem.param;
            let message = problem.message.clone();
            self.warn(problem.id, message, (name, value), problem.node)?;
        }
        if sequence.format.is_replaced() {
            let message = "there is no numbering sequence for this format; the page numbers \
                           are arabic";
            let event = DiagnosticCode::UnsupportedPropertyValue.event_id();
            self.warn(event, message.into(), ("property", "format"), id)?;
        }
        Ok(())
    }

    /// Lays out the flow of a page sequence.
    fn flow(
        &mut self,
        sequence: &mut Sequence<'d>,
        flow: NodeId,
        sink: &mut dyn PageSink,
    ) -> Result<()> {
        let tree = self.tree;
        let first = Arc::clone(sequence.pages.master(0, false, false).0);
        self.check_room(&first, sequence.node)?;

        let measure = first.columns().measure();
        let markers = HashMap::new();
        let mut inserts = Inserts::default();
        let mut source = {
            let mut cx = LayoutContext {
                tree,
                services: self.services,
                inserts: &mut inserts,
                ids: &mut sequence.ids,
                markers: &markers,
                numbers: Numbers {
                    page: None,
                    references: Some(&self.references),
                    closed_only: true,
                },
            };
            let page = first.geometry(0).size;
            let surroundings = Surroundings {
                height: first.has_fixed_height().then(|| first.room().b),
                page: [page.0, page.1].map(|size| Length::from_millipoints(size).to_mpt()),
                area: None,
                has_notes: true,
                has_columns: sequence.pages.masters.has_columns(),
            };
            let source = FlowSource::new(tree, flow, measure, &mut cx);
            let source = source.with_surroundings(surroundings);
            source.with_notes(sequence.statics.separators(), &mut cx)?
        };
        let mut list = List::new();
        let mut breaker = PageBreaker::new(Place::default()).with_tried(self.tried);
        // The columns of a page whose last one is not known yet
        let mut waiting: Vec<Chosen> = Vec::new();
        loop {
            let mut cx = LayoutContext {
                tree,
                services: self.services,
                inserts: &mut inserts,
                ids: &mut sequence.ids,
                markers: &markers,
                numbers: Numbers {
                    page: None,
                    references: Some(&self.references),
                    closed_only: true,
                },
            };
            let chosen = breaker.next(&mut list, &mut source, &sequence.pages, &mut cx)?;
            for fault in breaker.take_faults() {
                let place = FaultPlace::new(fault, &chosen, &sequence.pages);
                self.report_fault(fault, place, &list, &inserts)?;
            }
            let Some(last) = chosen.last() else {
                if waiting.is_empty() {
                    self.tried = breaker.tried().after(list.len());
                    return Ok(());
                }
                // Its columns would be lost without a word.
                let message = "the last page of the flow has no end";
                return Err(FopError::Layout(message.into()));
            };
            for part in &chosen {
                waiting.push(*part);
                if !part.ends_page {
                    continue;
                }
                // Pages that a break to an odd or even page leaves out
                while sequence.made < part.place.page {
                    self.blank_page(sequence, false, sink)?;
                }
                let page = self.body_page(sequence, &waiting, &list, &inserts)?;
                waiting.clear();
                self.finish(sequence, page, sink)?;
            }
            #[cfg(test)]
            tests::window::count(&list, &source, &breaker, &inserts, &self.references);
            if !keeps_all() {
                // The numbers of the boxes and of the footnotes stay valid.
                list.drop_before(waiting.first().map_or(last.to, |part| part.from));
                inserts.notes.drop_before(last.inserts.to.0);
                inserts.floats.drop_before(last.floats.to.0);
            }
        }
    }

    /// The next page, with the parts of the flow in its columns
    fn body_page(
        &mut self,
        sequence: &mut Sequence<'d>,
        parts: &[Chosen],
        list: &List<BlockItem>,
        inserts: &Inserts,
    ) -> Result<PageArea> {
        let is_last = parts.last().is_some_and(|part| part.last);
        let master = self.master(sequence, is_last, false)?;
        self.check_room(&master, sequence.node)?;
        let content = Content::new(list, parts, inserts);
        let geometry = master.geometry(content.height());
        let page = self.page(sequence, &geometry, Some((&content, master.columns())))?;
        let (tree, services) = (self.tree, self.services);
        content.report(tree, services)?;
        Ok(page)
    }

    /// Adds a page without anything of the flow. `ends_text` tells whether it is the last
    /// one.
    fn blank_page(
        &mut self,
        sequence: &mut Sequence<'d>,
        ends_text: bool,
        sink: &mut dyn PageSink,
    ) -> Result<()> {
        let master = self.master(sequence, ends_text, true)?;
        let page = PageArea {
            blank: true,
            ..self.page(sequence, &master.geometry(0), None)?
        };
        self.finish(sequence, page, sink)
    }

    /// The master of the next page. The first page without one of its own is reported.
    fn master(
        &self,
        sequence: &mut Sequence<'d>,
        ends_text: bool,
        blank: bool,
    ) -> Result<Arc<PageMaster>> {
        let (master, fits) = sequence.pages.master(sequence.made, ends_text, blank);
        let master = Arc::clone(master);
        if !fits && !sequence.lacks_master {
            sequence.lacks_master = true;
            let page = sequence.pages.numbering.number(sequence.made).to_string();
            let message = format!(
                "\"{}\" has no page master for page {page}; the last one of it is used",
                sequence.master_reference
            );
            let param = ("page", page.as_str());
            self.warn(NO_MASTER_LEFT, message, param, sequence.node)?;
        }
        Ok(master)
    }

    /// Fails if a region body has no width or no height. Its content would be nowhere.
    fn check_room(&self, master: &PageMaster, sequence: NodeId) -> Result<()> {
        let room = master.room();
        if room.i > 0 && room.b > 0 {
            return Ok(());
        }
        let node = self.tree.get(master.body().node.unwrap_or(sequence));
        let location = node.map_or(Location::unknown(), |node| node.location);
        let [width, height] = [room.i, room.b].map(Length::from_mpt);
        Err(FopError::Layout(format!(
            "the region body of page master \"{}\" at {location} has no room: it is {width} \
             wide and {height} high",
            master.name()
        )))
    }

    /// The next page with its regions: their backgrounds, the static content, and `content`,
    /// a part of the flow
    fn page(
        &mut self,
        sequence: &mut Sequence<'d>,
        geometry: &PageGeometry,
        content: Option<(&Content<'_>, Columns)>,
    ) -> Result<PageArea> {
        // A page over the limit is not made.
        self.services.ctx.charge(Resource::Pages, 1)?;
        let number = sequence.pages.numbering.number(sequence.made);
        let bound_at_end = is_bound_at_end(number);
        let label = sequence.format.label(number);
        let references = &mut self.references;
        references.begin_page(self.index, Arc::clone(&label));
        let (width, height) = geometry.size;
        references.set_sheet([width, height].map(|at| Length::from_millipoints(at).to_mpt()));
        if sequence.made == 0 {
            let tree = self.tree;
            for node in successors(Some(sequence.node), |id| tree.get(*id)?.parent()) {
                references.begin(node, [0; 4]);
            }
        }

        // The markers of the page are known after the body, which is painted last.
        let body = &geometry.body;
        let mut body_nodes = Vec::new();
        body.add_background(&mut body_nodes);
        if let Some((content, columns)) = content {
            let nodes = &mut body_nodes;
            let viewport = body.begin(nodes);
            let transform = body.transform();
            references.turn(transform);
            let place = (body, columns);
            content.build(nodes, place, bound_at_end, references, self.services)?;
            // They can show markers of the page.
            for (kind, down, room) in content.separators(body) {
                let reference = body.reference(down, bound_at_end);
                sequence.statics.add_separator(
                    nodes,
                    kind,
                    (&reference, room, transform),
                    &mut sequence.ids,
                    references,
                    self.services,
                )?;
            }
            references.turn(None);
            if let Some(viewport) = viewport {
                close(nodes, viewport);
            }
            build::paint_fixed(nodes, references, bound_at_end, self.services)?;
        } else {
            // "This page intentionally left blank"
            sequence.statics.add(
                &mut body_nodes,
                body,
                bound_at_end,
                &mut sequence.ids,
                references,
                self.services,
            )?;
        }
        let mut nodes = Vec::new();
        for region in &geometry.sides {
            region.add_background(&mut nodes);
            sequence.statics.add(
                &mut nodes,
                region,
                bound_at_end,
                &mut sequence.ids,
                references,
                self.services,
            )?;
        }
        append(&mut nodes, body_nodes);
        for region in geometry.sides.iter().chain([body]) {
            references.region(region);
        }
        sequence.labels[0] = Arc::clone(&label);
        if content.is_some() || sequence.made == 0 {
            sequence.labels[1] = Arc::clone(&label);
        }
        references.count_others(nodes.len(), self.services.ctx)?;
        let (ids, late) = references.end_page();
        Ok(PageArea {
            index: self.index,
            label,
            size: geometry.size,
            nodes,
            late,
            ids,
            ..PageArea::default()
        })
    }

    /// Reports something about the object `node`.
    fn warn(
        &self,
        id: EventId,
        message: String,
        (name, value): (&'static str, &str),
        node: NodeId,
    ) -> Result<()> {
        self.report(id, Severity::Warning, message, (name, value), node)
    }

    fn report(
        &self,
        id: EventId,
        severity: Severity,
        message: String,
        (name, value): (&'static str, &str),
        node: NodeId,
    ) -> Result<()> {
        let mut event = Event::new(id, severity, message).with_param(name, value);
        if let Some(node) = self.tree.get(node) {
            event = event.at(node.location);
        }
        Ok(self.services.ctx.report(event)?)
    }

    fn unsupported(&self, node: &FoNode) -> Result<()> {
        let name = node.data.element_name();
        let message = format!("the content of fo:{name} is not laid out yet");
        let id = DiagnosticCode::UnsupportedElement.event_id();
        let event = Event::new(id, Severity::Warning, message).with_param("element", name);
        Ok(self.services.ctx.report(event.at(node.location))?)
    }

    fn report_fault(
        &self,
        fault: Fault,
        place: FaultPlace,
        list: &List<BlockItem>,
        inserts: &Inserts,
    ) -> Result<()> {
        // Those in a footnote or float are told like those in the text.
        let away = match fault {
            Fault::InsertOverflow(kind, at, _)
            | Fault::InsertKeepBroken(kind, at)
            | Fault::InsertTooFewLines(kind, at) => Some((kind, at)),
            Fault::LateNote(number) => Some((InsertKind::Footnote, (number, 0))),
            _ => None,
        };
        let insert = away.and_then(|(kind, (number, _))| inserts.of(kind).get(number));
        let list = insert.map_or(list, |insert| insert.list());
        let joint_in = away.map_or(0, |(_, (_, joint))| joint as usize);
        let what = match away {
            Some((InsertKind::Footnote, _)) => "a footnote",
            _ => "a before-float",
        };
        let part = if place.is_column { "column" } else { "page" };
        let (id, joint, message) = match fault {
            Fault::Overflow(joint, over) => {
                let over = Length::from_mpt(over);
                let message = format!("content is {over} higher than its page");
                (CONTENT_OVERFLOW, joint, message)
            }
            Fault::KeepBroken(joint) => {
                let message = format!("a {part} ends where a keep forbids it");
                (KEEP_BROKEN, joint, message)
            }
            Fault::TooFewLines(joint) => {
                let message = format!(
                    "a {part} ends where fewer lines are on one side than orphans or widows \
                     ask for"
                );
                (TOO_FEW_LINES, joint, message)
            }
            Fault::LastPageTooSmall(joint) => {
                let message = "the end of the text does not fit the master of the last page, \
                               and that of the other pages is used";
                (LAST_PAGE_TOO_SMALL, joint, message.into())
            }
            Fault::HeaderNotRepeated(joint) => {
                let message = "the header and footer of a table leave no room for its rows \
                               on a page and are left out there";
                (HEADER_NOT_REPEATED, joint, message.into())
            }
            Fault::ManyColumns(joint) => {
                let message = "there are too many ways to divide the text of a page among its \
                               columns, and only some of them are compared";
                (MANY_COLUMNS, joint, message.into())
            }
            Fault::InsertOverflow(_, _, over) => {
                let over = Length::from_mpt(over);
                let message = format!("the content of {what} is {over} higher than its page");
                (CONTENT_OVERFLOW, joint_in, message)
            }
            Fault::InsertKeepBroken(..) => {
                let message = format!("a page ends where a keep in {what} forbids it");
                (KEEP_BROKEN, joint_in, message)
            }
            Fault::InsertTooFewLines(..) => {
                let message = format!(
                    "a page ends where fewer lines of {what} are on one side than orphans or \
                     widows ask for"
                );
                (TOO_FEW_LINES, joint_in, message)
            }
            Fault::LateNote(_) => {
                let message = "a footnote begins after the page of its citation, which has no \
                               room for it";
                (LATE_FOOTNOTE, joint_in, message.into())
            }
        };
        let mut event = Event::new(id, place.severity, message);
        let is_cause: fn(&BreakCost) -> bool = match fault {
            Fault::KeepBroken(_) | Fault::InsertKeepBroken(..) => |cost| cost.page.always > 0,
            Fault::TooFewLines(_) | Fault::InsertTooFewLines(..) => |cost| cost.lines,
            _ => |_| false,
        };
        let frame = list.broken_at(joint, is_cause);
        if let Some(node) = frame.and_then(|frame| self.tree.get(frame.node)) {
            event = event.at(node.location);
        }
        Ok(self.services.ctx.report(event)?)
    }

    /// Hands a page over.
    fn finish(
        &mut self,
        sequence: &mut Sequence<'_>,
        page: PageArea,
        sink: &mut dyn PageSink,
    ) -> Result<()> {
        self.index += 1;
        sequence.made += 1;
        sink.page(page)?;
        self.deliver(sink)
    }
}

/// Whether nothing is dropped before the end of a page sequence. The tests compare the pages
/// with those of a layout that keeps only what it needs.
#[cfg(not(test))]
const fn keeps_all() -> bool {
    false
}

#[cfg(test)]
fn keeps_all() -> bool {
    tests::window::KEEPS_ALL.with(std::cell::Cell::get)
}

/// Whether a page sequence is loaded at once, also only for tests
#[cfg(not(test))]
const fn loads_all() -> bool {
    false
}

#[cfg(test)]
fn loads_all() -> bool {
    tests::window::LOADS_ALL.with(std::cell::Cell::get)
}

/// What the event about a fault has to know of the page
#[derive(Clone, Copy, Debug)]
struct FaultPlace {
    severity: Severity,
    /// Whether it is at the end of a column that is not the last one of its page
    is_column: bool,
}

impl FaultPlace {
    fn new(fault: Fault, chosen: &[Chosen], pages: &Pages<'_>) -> Self {
        let is_column = match fault {
            Fault::KeepBroken(joint) => chosen.iter().any(|p| p.to == joint && !p.ends_page),
            Fault::TooFewLines(joint) => {
                let mut parts = chosen.iter().filter(|part| part.from == joint);
                parts.any(|part| part.place.column > 0)
            }
            _ => false,
        };
        Self {
            severity: severity(fault, chosen, pages),
            is_column,
        }
    }
}

/// How bad a fault is: with `overflow="error-if-overflow"`, content that is higher than its
/// page is an error (7.21.2).
fn severity(fault: Fault, chosen: &[Chosen], pages: &Pages<'_>) -> Severity {
    let is_there = |part: &&Chosen| match fault {
        Fault::Overflow(joint, _) => part.from == joint && part.to > joint,
        Fault::InsertOverflow(InsertKind::Footnote, at, _) => {
            part.inserts.from == at && part.inserts.to != at
        }
        Fault::InsertOverflow(InsertKind::BeforeFloat, at, _) => {
            part.floats.from == at && part.floats.to != at
        }
        _ => false,
    };
    let is_error = chosen.iter().filter(is_there).any(|part| {
        let master = pages.master(part.place.page, part.last, false).0;
        master.body().style.dimensions.overflow == Overflow::ErrorIfOverflow
    });
    if is_error {
        Severity::Error
    } else {
        Severity::Warning
    }
}

/// Whether the edge at which a page is bound is its end-edge. 6.4.5: pages with odd numbers
/// are bound at the start-edge, whether that is the left or the right one.
fn is_bound_at_end(number: u64) -> bool {
    number.is_multiple_of(2)
}
