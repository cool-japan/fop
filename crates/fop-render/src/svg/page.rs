//! Finished pages as SVG

use super::{Images, LostLink, PagePainter, SvgPage};
use crate::engine::Conversion;
use crate::paint::{CompletePage, HeldPages, PageWalker, Surroundings, LINK_LEFT_OUT};
use crate::pdf::is_language_tag;
use fop_context::{Event, Severity};
use fop_core::FoTree;
use fop_layout::area::{PageArea, PageNode, PageSink};
use fop_types::{Length, Result};
use std::collections::{BTreeSet, HashMap, HashSet};

/// Paints pages as they are finished; see [`SvgRenderer::stream`](super::SvgRenderer::stream)
pub struct SvgPageSink<'a, F> {
    walker: PageWalker<'a>,
    held: HeldPages,
    images: Images,
    /// What was reported already
    lost: HashSet<LostLink>,
    count: usize,
    each: F,
}

impl<'a, F: FnMut(usize, SvgPage) -> Result<()>> SvgPageSink<'a, F> {
    pub(super) fn new(fo_tree: &'a FoTree, conversion: &Conversion, each: F) -> Self {
        Self {
            walker: PageWalker::new(fo_tree, conversion),
            held: HeldPages::default(),
            images: Images::of(conversion),
            lost: HashSet::new(),
            count: 0,
            each,
        }
    }

    /// Ends the document.
    ///
    /// # Errors
    ///
    /// Fails if a page never got all of its content.
    pub fn finish(self) -> Result<()> {
        self.held.finish()
    }

    fn paint(&mut self, pages: Vec<CompletePage>) -> Result<()> {
        for CompletePage { page, late } in pages {
            let points = |length| Length::from_millipoints(length);
            let mut graphics = SvgPage::new(points(page.size.0), points(page.size.1));
            // Identifiers must be unique when pages are put into one document.
            graphics.id_prefix = format!("p{}-", self.count + 1);
            let fo = self.walker.fo();
            let language = fo.document_lang.as_deref().map(str::trim);
            graphics.language = language
                .filter(|tag| is_language_tag(tag))
                .map(str::to_string);
            let mut ids = HashMap::new();
            for (id, point) in &page.ids {
                let at = (points(point.at.0).to_pt(), points(point.at.1).to_pt());
                ids.entry(&**id).or_insert(at);
            }
            let conversion = self.walker.conversion().clone();
            let mut painter = PagePainter {
                graphics: &mut graphics,
                images: &mut self.images,
                conversion: &conversion,
                links: Vec::new(),
                ids: &ids,
                targets: BTreeSet::new(),
                lost: Vec::new(),
                error: None,
                fo,
                language: None,
                named: Vec::new(),
            };
            let around = Surroundings::page(page.size);
            self.walker
                .paint(&page.nodes, &late, around, &mut painter)?;
            if let Some(error) = painter.error {
                return Err(error);
            }
            let (targets, lost) = (painter.targets, painter.lost);
            for id in targets {
                graphics.add_target(&id, ids.get(&*id).copied().unwrap_or_default());
            }
            for link in lost {
                self.report(link)?;
            }
            (self.each)(self.count, graphics)?;
            self.count += 1;
        }
        Ok(())
    }

    fn report(&mut self, link: LostLink) -> Result<()> {
        if self.lost.contains(&link) {
            return Ok(());
        }
        let event = |message: String| Event::new(LINK_LEFT_OUT, Severity::Warning, message);
        let event = match &link {
            LostLink::Id => event(
                "links to other pages are left out, because every page is an SVG image of its own"
                    .to_string(),
            ),
            LostLink::Uri(uri) => event(format!(
                "the link to {uri:?} is left out, because SVG images have only links to absolute \
                 URIs of the schemes http, https, mailto, ftp and tel"
            ))
            .with_param("uri", uri.as_str()),
        };
        self.walker.conversion().context().report(event)?;
        self.lost.insert(link);
        Ok(())
    }
}

impl<F: FnMut(usize, SvgPage) -> Result<()>> PageSink for SvgPageSink<'_, F> {
    fn page(&mut self, page: PageArea) -> Result<()> {
        let pages = self.held.page(page)?;
        self.paint(pages)
    }

    fn late(&mut self, page: u32, place: u32, nodes: Vec<PageNode>) -> Result<()> {
        let pages = self.held.late(page, place, nodes)?;
        self.paint(pages)
    }
}

#[cfg(test)]
mod tests;
