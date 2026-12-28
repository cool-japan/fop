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
use fop_context::{Event, Severity};
use fop_core::style::PageSize;
use fop_core::{FoNodeData, FoTree, NodeId};
pub use fop_types::Mpt;
use fop_types::{DiagnosticCode, Length, Resource, Result};
use inline::collect::Sources;
use page::inserts::Inserts;
use std::collections::HashMap;
use tree::FrameIds;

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
/// So far every page sequence gives one empty page, and its content is reported as
/// not supported.
#[derive(Debug)]
pub struct DocumentLayout<'d> {
    tree: &'d FoTree,
    services: Services<'d>,
    /// The size of every `fo:simple-page-master`, by name
    sizes: HashMap<&'d str, (i32, i32)>,
    /// Number of the next page in the document, from 0
    index: u32,
}

impl<'d> DocumentLayout<'d> {
    /// The layout of `tree` with the services of one job
    #[must_use]
    pub fn new(tree: &'d FoTree, services: Services<'d>) -> Self {
        let mut sizes = HashMap::new();
        for (_, node) in tree.iter() {
            if let FoNodeData::SimplePageMaster { master_name } = &node.data {
                let page = &node.style.page;
                let size = page_size(Some(page.width), Some(page.height));
                sizes.entry(master_name.as_str()).or_insert(size);
            }
        }
        Self {
            tree,
            services,
            sizes,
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
        for child in self.tree.children(sequence) {
            let node = self.tree.get(child);
            let Some(node) = node.filter(|node| node.has_children()) else {
                continue;
            };
            let name = node.data.element_name();
            let message = format!("the content of fo:{name} is not laid out yet");
            let id = DiagnosticCode::UnsupportedElement.event_id();
            let event = Event::new(id, Severity::Warning, message).with_param("element", name);
            self.services.ctx.report(event.at(node.location))?;
        }
        let page = PageArea {
            index: self.index,
            label: (u64::from(self.index) + 1).to_string().into(),
            // Until there are page masters, A4 stands for everything else.
            size: match self.sizes.get(master_reference) {
                Some(size) => *size,
                None => page_size(None, None),
            },
            ..PageArea::default()
        };
        self.finish(page, sink)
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
