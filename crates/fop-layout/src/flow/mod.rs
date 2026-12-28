//! The layout engine that will replace [`layout`](crate::layout)
//!
//! Generators turn formatting objects into boxes. What is between two boxes is
//! a [`Joint`](element::Joint), which follows from the [frames](frame::Frame)
//! that close and open there. The breakers for [lines](inline::breaker) and
//! [pages](page::breaker) work on the same [`List`](element::List).
//!
//! [`DocumentLayout`] hands every finished [page](crate::area::page::PageArea) to a
//! [`PageSink`]. The front ends do not use this module yet.

pub mod axes;
pub mod block;
pub mod build;
pub mod compat;
pub mod element;
pub mod frame;
pub mod inline;
pub mod page;
pub mod reference;
pub mod style;
#[cfg(test)]
mod tests;
pub mod tree;

use crate::area::page::{close, PageArea, PageSink};
use crate::Services;
use block::source::{report_lines, FlowSource};
use block::{BlockItem, Measure};
use element::List;
use fop_context::{Event, EventId, Severity};
use fop_core::style::{InitialPageNumber, Overflow};
use fop_core::{FoNode, FoNodeData, FoTree, NodeId};
pub use fop_types::Mpt;
use fop_types::{DiagnosticCode, FopError, Length, Location, Resource, Result};
use inline::collect::Sources;
use inline::slot::Numbers;
use page::breaker::{Chosen, Fault, PageBreaker, Place};
use page::inserts::Inserts;
use page::master::{
    PageGeometry, PageMaster, PageMasters, NO_MASTER_LEFT, REPEATED_MASTER, UNKNOWN_MASTER,
};
use page::number::{more_than_text, NumberFormat, Numbering};
use page::parts::{Pages, LAST_PAGE_TOO_SMALL, TOO_FEW_LINES};
use std::collections::HashMap;
use std::sync::Arc;
use style::{CONTENT_OVERFLOW, KEEP_BROKEN};
use tree::{FrameIds, Visit, Walk};

/// What the generators and breakers of one page sequence share
#[derive(Debug)]
pub struct LayoutContext<'d> {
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
}

impl LayoutContext<'_> {
    /// What a [`Collector`](inline::collect::Collector) needs
    pub fn sources(&mut self) -> Sources<'_> {
        Sources {
            services: self.services,
            ids: self.ids,
            markers: self.markers,
        }
    }
}

/// Lays out a document, one page sequence after the other
///
/// So far only blocks with their text, borders and backgrounds are laid out, in one
/// column. Other formatting objects are reported.
#[derive(Debug)]
pub struct DocumentLayout<'d> {
    tree: &'d FoTree,
    services: Services<'d>,
    masters: PageMasters<'d>,
    /// Number of the next page in the document, from 0
    index: u32,
    /// The page number of the last page
    last_number: Option<u64>,
}

/// A page sequence while its pages are made
struct Sequence<'d> {
    node: NodeId,
    master_reference: &'d str,
    pages: Pages<'d>,
    format: NumberFormat,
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
            last_number: None,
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
            self.sequence(id, master_reference, following, sink)?;
        }
        Ok(())
    }

    /// Lays out a page sequence. `following` is the `initial-page-number` of the next one.
    fn sequence(
        &mut self,
        id: NodeId,
        master_reference: &'d str,
        following: Option<InitialPageNumber>,
        sink: &mut dyn PageSink,
    ) -> Result<()> {
        let flow = self.children(id)?;
        let Some(node) = self.tree.get(id) else {
            return Ok(());
        };
        let flow_name = flow.map(|(_, name)| name);
        let mut sequence = Sequence {
            node: id,
            master_reference,
            pages: Pages {
                masters: self
                    .masters
                    .select(&node.style, master_reference, flow_name),
                numbering: Numbering::new(&node.style.page, self.last_number, following),
            },
            format: NumberFormat::new(self.tree, id),
            made: 0,
            lacks_master: false,
        };
        self.report_sequence(&sequence)?;
        match flow {
            Some((flow, _)) => self.flow(&mut sequence, flow, sink)?,
            None => {
                let master = self.master(&mut sequence, true, false)?;
                let page = self.page(&sequence, &master.geometry(0));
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
        Ok(())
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
            let event = DiagnosticCode::UnsupportedElement.event_id();
            self.warn(event, message, ("element", "page-sequence-master"), id)?;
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
        self.report_unpainted(flow)?;
        let first = Arc::clone(sequence.pages.master(0, false, false).0);
        self.check_room(&first, sequence.node)?;

        let (mut inserts, mut ids, markers) = Default::default();
        let mut cx = LayoutContext {
            tree,
            services: self.services,
            inserts: &mut inserts,
            ids: &mut ids,
            markers: &markers,
        };
        let width = first.room().i;
        let measure = Measure {
            column: width,
            span: width,
        };
        let mut source = FlowSource::new(tree, flow, measure, &mut cx);
        let mut list = List::new();
        let mut breaker = PageBreaker::new(Place::default());
        loop {
            let chosen = breaker.next(&mut list, &mut source, &sequence.pages, &mut cx)?;
            for fault in breaker.take_faults() {
                let severity = severity(fault, &chosen, &sequence.pages);
                self.report_fault(fault, severity, &list)?;
            }
            let Some(last) = chosen.last() else {
                return Ok(());
            };
            for part in &chosen {
                // Pages that a break to an odd or even page leaves out
                while sequence.made < part.place.page {
                    self.blank_page(sequence, false, sink)?;
                }
                let page = self.body_page(sequence, part, &list)?;
                self.finish(sequence, page, sink)?;
            }
            list.drop_before(last.to);
        }
    }

    /// The next page, with a part of the flow
    fn body_page(
        &self,
        sequence: &mut Sequence<'d>,
        part: &Chosen,
        list: &List<BlockItem>,
    ) -> Result<PageArea> {
        let master = self.master(sequence, part.last, false)?;
        self.check_room(&master, sequence.node)?;
        let height = build::height(list, part);
        let geometry = master.geometry(height);
        let mut page = self.page(sequence, &geometry);
        let body = &geometry.body;
        let number = sequence.pages.numbering.number(part.place.page);
        let reference = body.reference(body.display_align(height), is_bound_at_end(number));
        let numbers = Numbers { page: &page.label };
        let nodes = &mut page.nodes;
        let viewport = body.begin(nodes);
        build::build_part(nodes, list, part, &reference, numbers, self.services)?;
        if let Some(viewport) = viewport {
            close(nodes, viewport);
        }
        report_lines(list, part.from..part.to, self.tree, self.services)?;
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
            ..self.page(sequence, &master.geometry(0))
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

    /// The next page, with the backgrounds of its regions
    fn page(&self, sequence: &Sequence<'_>, geometry: &PageGeometry) -> PageArea {
        let number = sequence.pages.numbering.number(sequence.made);
        let mut nodes = Vec::new();
        for region in geometry.sides.iter().chain([&geometry.body]) {
            region.add_background(&mut nodes);
        }
        PageArea {
            index: self.index,
            label: sequence.format.label(number),
            size: geometry.size,
            nodes,
            ..PageArea::default()
        }
    }

    /// Reports the objects in a flow that get room but are not painted. Those that
    /// get none are reported where they are left out.
    fn report_unpainted(&self, flow: NodeId) -> Result<()> {
        for step in Walk::inside(self.tree, flow) {
            self.services.ctx.checkpoint()?;
            if let Visit::Enter(_, node) = step {
                if matches!(
                    node.data,
                    FoNodeData::PageNumberCitation { .. }
                        | FoNodeData::PageNumberCitationLast { .. }
                ) {
                    self.unsupported(node)?;
                }
            }
        }
        Ok(())
    }

    /// Reports something about the object `node`.
    fn warn(
        &self,
        id: EventId,
        message: String,
        (name, value): (&'static str, &str),
        node: NodeId,
    ) -> Result<()> {
        let mut event = Event::new(id, Severity::Warning, message).with_param(name, value);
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

    fn report_fault(&self, fault: Fault, severity: Severity, list: &List<BlockItem>) -> Result<()> {
        let (id, joint, message) = match fault {
            Fault::Overflow(joint, over) => {
                let over = Length::from_mpt(over);
                let message = format!("content is {over} higher than its page");
                (CONTENT_OVERFLOW, joint, message)
            }
            Fault::KeepBroken(joint) => {
                let message = "a page ends where a keep forbids it".into();
                (KEEP_BROKEN, joint, message)
            }
            Fault::TooFewLines(joint) => {
                let message = "a page ends where fewer lines are on one side than orphans \
                               or widows ask for";
                (TOO_FEW_LINES, joint, message.into())
            }
            Fault::LastPageTooSmall(joint) => {
                let message = "the end of the text does not fit the master of the last page, \
                               and that of the other pages is used";
                (LAST_PAGE_TOO_SMALL, joint, message.into())
            }
            // There are neither footnotes nor tables yet.
            Fault::InsertOverflow(..)
            | Fault::InsertKeepBroken(_)
            | Fault::HeaderNotRepeated(_) => return Ok(()),
        };
        let mut event = Event::new(id, severity, message);
        let frame = list.get(joint).map(|item| item.payload.frame.node);
        if let Some(node) = frame.and_then(|node| self.tree.get(node)) {
            event = event.at(node.location);
        }
        Ok(self.services.ctx.report(event)?)
    }

    /// Counts a page against the limits and hands it over.
    fn finish(
        &mut self,
        sequence: &mut Sequence<'_>,
        page: PageArea,
        sink: &mut dyn PageSink,
    ) -> Result<()> {
        let ctx = self.services.ctx;
        ctx.checkpoint()?;
        ctx.charge(Resource::Pages, 1)?;
        ctx.charge(Resource::Areas, page.nodes.len() as u64)?;
        self.index += 1;
        sequence.made += 1;
        sink.page(page)
    }
}

/// How bad a fault is: with `overflow="error-if-overflow"`, content that is higher than its
/// page is an error (7.21.2).
fn severity(fault: Fault, chosen: &[Chosen], pages: &Pages<'_>) -> Severity {
    let Fault::Overflow(joint, _) = fault else {
        return Severity::Warning;
    };
    let is_error = chosen.iter().filter(|part| part.from == joint).any(|part| {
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
