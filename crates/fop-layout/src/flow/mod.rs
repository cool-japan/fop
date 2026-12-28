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
use page::inserts::Inserts;

/// What the generators and breakers of one page sequence share
#[derive(Debug)]
pub struct LayoutContext<'d> {
    /// The document
    pub tree: &'d FoTree,
    /// Limits and events, fonts and images
    pub services: Services<'d>,
    /// Footnotes and floats of the page sequence
    pub inserts: &'d mut Inserts,
}

/// Lays out a document, one page sequence after the other
///
/// So far every page sequence gives one empty page, and its content is reported as
/// not supported.
#[derive(Debug)]
pub struct DocumentLayout<'d> {
    tree: &'d FoTree,
    services: Services<'d>,
    /// Number of the next page in the document, from 0
    index: u32,
}

impl<'d> DocumentLayout<'d> {
    /// The layout of `tree` with the services of one job
    #[must_use]
    pub fn new(tree: &'d FoTree, services: Services<'d>) -> Self {
        Self {
            tree,
            services,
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
            size: self.page_size(master_reference),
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

    /// The size of the `fo:simple-page-master` with this name. Until there are page
    /// masters, A4 stands for everything else.
    fn page_size(&self, name: &str) -> (i32, i32) {
        let master = self.tree.iter().find(|(_, node)| {
            matches!(&node.data, FoNodeData::SimplePageMaster { master_name } if master_name == name)
        });
        let page = master.map(|(_, node)| &node.style.page);
        let side = |size: Option<PageSize>, default: f64| match size {
            Some(PageSize::Length(length)) => length.millipoints(),
            _ => Length::from_mm(default).millipoints(),
        };
        (
            side(page.map(|page| page.width), 210.0),
            side(page.map(|page| page.height), 297.0),
        )
    }
}
