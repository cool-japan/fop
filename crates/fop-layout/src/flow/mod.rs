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

use crate::area::page::{PageArea, PageSink};
use crate::Services;
use block::source::{report_lines, FlowSource};
use block::{BlockItem, Measure};
use element::{BreakCost, List};
use fop_context::{Event, EventId, Severity};
use fop_core::style::{AutoLength, PageSize};
use fop_core::{FoNode, FoNodeData, FoTree, NodeId};
pub use fop_types::Mpt;
use fop_types::{DiagnosticCode, Length, Resource, Result};
use inline::collect::Sources;
use inline::place::Reference;
use inline::slot::Numbers;
use page::breaker::{Fault, PageBreaker, Place};
use page::inserts::Inserts;
use page::parts::{Pages, Run, LAST_PAGE_TOO_SMALL, NO_MASTER_LEFT, TOO_FEW_LINES, UNKNOWN_MASTER};
use std::collections::HashMap;
use style::{CONTENT_OVERFLOW, HEADER_NOT_REPEATED, KEEP_BROKEN};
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
/// So far only blocks, lists and tables with their text, borders and backgrounds are laid
/// out, in one column. Other formatting objects are reported.
#[derive(Debug)]
pub struct DocumentLayout<'d> {
    tree: &'d FoTree,
    services: Services<'d>,
    /// Every `fo:simple-page-master`, by name
    masters: HashMap<&'d str, Master>,
    /// What every `fo:page-sequence-master` consists of, by name
    runs: HashMap<&'d str, Vec<Run<'d>>>,
    /// Number of the next page in the document, from 0
    index: u32,
}

impl<'d> DocumentLayout<'d> {
    /// The layout of `tree` with the services of one job
    #[must_use]
    pub fn new(tree: &'d FoTree, services: Services<'d>) -> Self {
        let mut masters = HashMap::new();
        for (id, node) in tree.iter() {
            if let FoNodeData::SimplePageMaster { master_name } = &node.data {
                let master = || Master::new(tree, id, node);
                masters.entry(master_name.as_str()).or_insert_with(master);
            }
        }
        let runs = page::parts::sequence_masters(tree);
        Self {
            tree,
            services,
            masters,
            runs,
            index: 0,
        }
    }

    /// Makes all pages and gives each of them to `sink` as soon as it is finished.
    ///
    /// # Errors
    ///
    /// Fails if the job is stopped or beyond its limits, and with the errors of
    /// `sink`.
    pub fn run(mut self, sink: &mut dyn PageSink) -> Result<()> {
        // Sequences are never inside of each other, so this is their order.
        for (sequence, node) in self.tree.iter() {
            if let FoNodeData::PageSequence { master_reference } = &node.data {
                self.sequence(sequence, master_reference, sink)?;
            }
        }
        Ok(())
    }

    fn sequence(
        &mut self,
        sequence: NodeId,
        master_reference: &str,
        sink: &mut dyn PageSink,
    ) -> Result<()> {
        let tree = self.tree;
        let mut flow = None;
        for child in tree.children(sequence) {
            let Some(node) = tree.get(child).filter(|node| node.has_children()) else {
                continue;
            };
            if flow.is_none() && matches!(node.data, FoNodeData::Flow { .. }) {
                flow = Some(child);
            } else {
                self.unsupported(node)?;
            }
        }
        let parts = Pages::new(&self.masters, &self.runs, master_reference, self.index);
        if parts.is_unknown() {
            let message =
                format!("there is no page master \"{master_reference}\"; the pages are A4");
            let id = DiagnosticCode::UnsupportedElement.event_id();
            self.warn(id, message, ("element", "page-sequence-master"), sequence)?;
        }
        for name in parts.missing().iter().filter(|_| !parts.is_unknown()) {
            let message = format!(
                "there is no page master \"{name}\"; the references to it in \
                 \"{master_reference}\" are left out"
            );
            self.warn(UNKNOWN_MASTER, message, ("master", name), sequence)?;
        }
        for (region, property) in parts.ignored() {
            let message = format!("{property} of the region body has no effect yet");
            let id = DiagnosticCode::UnsupportedPropertyValue.event_id();
            self.warn(id, message, ("property", property), region)?;
        }
        let Some(flow) = flow else {
            let master = parts.master(0, true, false).0;
            return self.finish(self.page(master), sink);
        };
        self.report_unpainted(flow)?;

        let (mut inserts, mut ids, markers) = Default::default();
        let mut cx = LayoutContext {
            tree,
            services: self.services,
            inserts: &mut inserts,
            ids: &mut ids,
            markers: &markers,
        };
        let first = self.index;
        let width = parts.master(0, false, false).0.body.size.i;
        let measure = Measure {
            column: width,
            span: width,
        };
        let mut source = FlowSource::new(tree, flow, measure, &mut cx);
        let mut list = List::new();
        let mut breaker = PageBreaker::new(Place::default());
        // The first page without a master of its own is reported.
        let mut has_masters = true;
        loop {
            let chosen = breaker.next(&mut list, &mut source, &parts, &mut cx)?;
            for fault in breaker.take_faults() {
                self.report_fault(fault, &list)?;
            }
            let Some(last) = chosen.last() else {
                return Ok(());
            };
            for part in &chosen {
                // Pages that a break to an odd or even page leaves out
                while self.index - first < part.place.page {
                    let (master, _) = parts.master(self.index - first, false, true);
                    let mut blank = self.page(master);
                    blank.blank = true;
                    self.finish(blank, sink)?;
                }
                let (master, fits) = parts.master(part.place.page, part.last, false);
                if has_masters && !fits {
                    has_masters = false;
                    let page = u64::from(self.index) + 1;
                    let message = format!(
                        "\"{master_reference}\" has no page master for page {page}; \
                         the last one of it is used"
                    );
                    let page = page.to_string();
                    self.warn(NO_MASTER_LEFT, message, ("page", &page), sequence)?;
                }
                let mut page = self.page(master);
                let reference = Reference {
                    bound_at_end: is_bound_at_end(self.index),
                    ..master.body
                };
                let numbers = Numbers { page: &page.label };
                let nodes = &mut page.nodes;
                build::build_part(nodes, &list, part, &reference, numbers, self.services)?;
                report_lines(&list, part.from..part.to, tree, self.services)?;
                self.finish(page, sink)?;
            }
            list.drop_before(last.to);
        }
    }

    /// The next page, still empty
    fn page(&self, master: &Master) -> PageArea {
        PageArea {
            index: self.index,
            label: (u64::from(self.index) + 1).to_string().into(),
            size: master.size,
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

    fn report_fault(&self, fault: Fault, list: &List<BlockItem>) -> Result<()> {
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
            Fault::HeaderNotRepeated(joint) => {
                let message = "the header and footer of a table leave no room for its rows \
                               on a page and are left out there";
                (HEADER_NOT_REPEATED, joint, message.into())
            }
            // There are no footnotes yet.
            Fault::InsertOverflow(..) | Fault::InsertKeepBroken(_) => return Ok(()),
        };
        let mut event = Event::new(id, Severity::Warning, message);
        let is_cause: fn(&BreakCost) -> bool = match fault {
            Fault::KeepBroken(_) => |cost| cost.page.always > 0,
            Fault::TooFewLines(_) => |cost| cost.lines,
            _ => |_| false,
        };
        let frame = list.broken_at(joint, is_cause);
        if let Some(node) = frame.and_then(|frame| self.tree.get(frame.node)) {
            event = event.at(node.location);
        }
        Ok(self.services.ctx.report(event)?)
    }

    /// Counts a page against the limits and hands it over.
    fn finish(&mut self, page: PageArea, sink: &mut dyn PageSink) -> Result<()> {
        let ctx = self.services.ctx;
        ctx.checkpoint()?;
        ctx.charge(Resource::Pages, 1)?;
        ctx.charge(Resource::Areas, page.nodes.len() as u64)?;
        self.index += 1;
        sink.page(page)
    }
}

/// The size of a page, A4 where it is not given
fn page_size(width: Option<PageSize>, height: Option<PageSize>) -> (i32, i32) {
    let side = |size: Option<PageSize>, default: f64| match size {
        Some(PageSize::Length(length)) => length.millipoints(),
        _ => Length::from_mm(default).millipoints(),
    };
    (side(width, 210.0), side(height, 297.0))
}

/// The parts of an `fo:simple-page-master` that the flow needs
#[derive(Clone, Copy, Debug)]
struct Master {
    /// Width and height of the page
    size: (i32, i32),
    /// The content of the region body
    body: Reference,
    /// The region body and a property of it that is not taken into account
    ignored: Option<(NodeId, &'static str)>,
}

impl Default for Master {
    /// A4 with a margin of an inch, for sequences without a simple page master
    fn default() -> Self {
        let size = page_size(None, None);
        let inch = Length::from_inch(1.0).to_mpt();
        let mut body = Reference {
            origin: [inch; 2],
            ..Reference::default()
        };
        body.size.i = Mpt::from(size.0) - 2 * inch;
        body.size.b = Mpt::from(size.1) - 2 * inch;
        Self {
            size,
            body,
            ignored: None,
        }
    }
}

impl Master {
    /// Vertical writing modes and `reference-orientation` are not taken into
    /// account yet, see [`Master::ignored`].
    fn new(tree: &FoTree, id: NodeId, node: &FoNode) -> Self {
        let page = &node.style.page;
        let size = page_size(Some(page.width), Some(page.height));
        let given = |margin: AutoLength, base: Mpt| {
            let margin = margin.given().unwrap_or_default();
            margin.resolve(Length::from_mpt(base)).to_mpt()
        };
        // Percentages refer to the width of what the margins are in.
        let inside = |[x, y, width, height]: [Mpt; 4], node: &FoNode| {
            let margin = &node.style.margin;
            let sides = [margin.left, margin.top, margin.right, margin.bottom];
            let [left, top, right, bottom] = sides.map(|side| given(side, width));
            let (width, height) = (width - left - right, height - top - bottom);
            [x + left, y + top, width, height]
        };
        let whole = inside([0, 0, size.0.into(), size.1.into()], node);
        let mut body = Reference::default();
        let mut rect = whole;
        let mut ignored = None;
        let mut regions = tree.children(id).filter_map(|c| Some((c, tree.get(c)?)));
        let region = regions.find(|(_, n)| matches!(n.data, FoNodeData::RegionBody { .. }));
        if let Some((id, region)) = region {
            rect = inside(whole, region);
            let mode = region.style.language.writing_mode;
            if mode.is_horizontal() {
                body.axes.mode = mode;
            } else {
                ignored = Some((id, "writing-mode"));
            }
            if region.style.dimensions.reference_orientation != 0 {
                ignored = Some((id, "reference-orientation"));
            }
        }
        body.origin = [rect[0], rect[1]];
        body.size.i = rect[2].max(0);
        body.size.b = rect[3].max(0);
        Self {
            size,
            body,
            ignored,
        }
    }
}

/// Whether the edge at which a page is bound is its end-edge. The first page of a
/// document is bound at its start-edge, whether that is the left or the right one, and
/// from there on it changes.
fn is_bound_at_end(index: u32) -> bool {
    index % 2 == 1
}
