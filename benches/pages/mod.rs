//! Layout without output

use fop_context::Context;
use fop_core::FoTree;
use fop_fonts::{FontPolicy, FontSession, FontSet, StandardFonts};
use fop_layout::area::{PageArea, PageNode, PageSink};
use fop_layout::flow::DocumentLayout;
use fop_layout::hyphenation::Hyphenator;
use fop_layout::Services;
use fop_resources::{DenyAll, ImageStore, ImageStoreOptions};
use fop_types::Result;
use std::sync::Arc;

/// Counts the pages and forgets them, so that only the layout is measured.
#[derive(Default)]
struct Count(usize);

impl PageSink for Count {
    fn page(&mut self, _: PageArea) -> Result<()> {
        self.0 += 1;
        Ok(())
    }

    fn late(&mut self, _: u32, _: u32, _: Vec<PageNode>) -> Result<()> {
        Ok(())
    }
}

/// Lays out a document and gives the number of its pages.
pub fn laid_out(tree: &FoTree) -> usize {
    let ctx = Context::default();
    let policy = FontPolicy {
        need_embedding: false,
        standard_fonts: StandardFonts::ByName,
    };
    let services = Services {
        ctx: &ctx,
        fonts: &FontSession::new(FontSet::standard_only(), policy),
        images: &ImageStore::new(Arc::new(DenyAll), ImageStoreOptions::default()),
        base: None,
        hyphenation: Hyphenator::built_in(),
    };
    let mut pages = Count::default();
    let done = DocumentLayout::new(tree, services).run(&mut pages);
    done.expect("bench: laid out");
    pages.0
}
