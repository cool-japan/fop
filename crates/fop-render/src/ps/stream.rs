//! Finished pages as PostScript

use super::document::{StreamHeader, StreamPage, StreamTrailer};
use super::fonts::Fonts;
use super::page::PagePainter;
use super::{check_size, Images, PsPage};
use crate::engine::Conversion;
use crate::paint::{is_visible, report_cmyk, CompletePage, HeldPages, PageWalker, Surroundings};
use fop_context::{Event, EventId, Severity};
use fop_core::FoTree;
use fop_fonts::ShapedLine;
use fop_layout::area::{PageArea, PageNode, PageNodeKind, PageSink};
use fop_types::{Length, Result};
use std::io::Write;

/// Transparency becomes a colour that covers what is below.
const TRANSPARENCY_FLATTENED: EventId = EventId::new("render.transparency-flattened");

/// Writes pages as they are finished; see [`PsRenderer::stream`](super::PsRenderer::stream)
pub struct PsPageSink<'a, W: Write> {
    walker: PageWalker<'a>,
    held: HeldPages,
    images: Images,
    fonts: Fonts,
    trailer: StreamTrailer,
    count: usize,
    has_transparency: bool,
    output: W,
}

impl<'a, W: Write> PsPageSink<'a, W> {
    pub(super) fn new(fo_tree: &'a FoTree, conversion: &Conversion, mut output: W) -> Result<Self> {
        write!(output, "{StreamHeader}")?;
        report_cmyk(fo_tree, conversion.context())?;
        Ok(Self {
            walker: PageWalker::new(fo_tree, conversion),
            held: HeldPages::default(),
            images: Images::of(conversion),
            fonts: Fonts::default(),
            trailer: StreamTrailer::default(),
            count: 0,
            has_transparency: false,
            output,
        })
    }

    /// Writes the end of the document and returns the output.
    ///
    /// # Errors
    ///
    /// Fails if a page never got all of its content, or if the output fails.
    pub fn finish(mut self) -> Result<W> {
        self.held.finish()?;
        write!(self.output, "{}", self.trailer)?;
        self.output.flush()?;
        Ok(self.output)
    }

    fn write(&mut self, pages: Vec<CompletePage>) -> Result<()> {
        for CompletePage { page, late } in pages {
            let size = (page.size.0, page.size.1);
            let size = (
                Length::from_millipoints(size.0),
                Length::from_millipoints(size.1),
            );
            check_size(self.count, size)?;
            self.count += 1;
            // In an order that is the same each time
            let mut contents: Vec<_> = late.iter().collect();
            contents.sort_unstable_by_key(|(place, _)| **place);
            let contents = contents.into_iter().flat_map(|(_, nodes)| nodes);
            let nodes = page.nodes.iter().chain(contents);
            let conversion = self.walker.conversion().clone();
            self.fonts
                .collect_page(&conversion, visible_lines(nodes), self.count)?;
            let mut painted = PsPage::new(size.0, size.1);
            let mut painter = PagePainter {
                page: &mut painted,
                images: &mut self.images,
                fonts: &mut self.fonts,
                number: self.count,
                open: Vec::new(),
                cell: None,
                error: None,
            };
            let around = Surroundings::page(page.size);
            self.walker
                .paint(&page.nodes, &late, around, &mut painter)?;
            if let Some(error) = painter.error {
                return Err(error);
            }
            let written = StreamPage {
                number: self.count,
                page: &painted,
                embedded: &self.fonts.embedded,
            };
            write!(self.output, "{written}")?;
            self.trailer.add(&written);
            if painted.has_transparency && !self.has_transparency {
                self.has_transparency = true;
                let message = "PostScript has no transparency; translucent colours are mixed \
                               with white instead";
                let event = Event::new(TRANSPARENCY_FLATTENED, Severity::Warning, message);
                conversion.context().report(event)?;
            }
        }
        Ok(())
    }
}

/// The lines that are painted
fn visible_lines<'n>(
    nodes: impl Iterator<Item = &'n PageNode>,
) -> impl Iterator<Item = &'n ShapedLine> {
    nodes.filter_map(|node| match &node.kind {
        PageNodeKind::Text(run) if is_visible(&run.style) => Some(&*run.line),
        _ => None,
    })
}

impl<W: Write> PageSink for PsPageSink<'_, W> {
    fn page(&mut self, page: PageArea) -> Result<()> {
        let pages = self.held.page(page)?;
        self.write(pages)
    }

    fn late(&mut self, page: u32, place: u32, nodes: Vec<PageNode>) -> Result<()> {
        let pages = self.held.late(page, place, nodes)?;
        self.write(pages)
    }
}

#[cfg(test)]
mod tests;
