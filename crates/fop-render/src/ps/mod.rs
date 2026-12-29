//! PostScript rendering backend
//!
//! Writes PostScript Level 2 (Level 3 if there are images) that follows the
//! document structuring conventions, DSC 3.0. Text in one of the standard fonts uses
//! that of the printer; the glyphs of other fonts are in the document. Every glyph is
//! where layout has put it. A box stands in for characters that no font has, and they are
//! reported. The fonts in old printers may lack letters outside of Windows-1252 that
//! newer versions have, which cannot be found out here.

mod document;
mod encoding;
mod fonts;
mod image;
mod page;
mod stream;
#[cfg(test)]
mod tests;
mod vector;

pub use document::PsDocument;
pub use page::PsPage;
pub use stream::PsPageSink;

use crate::engine::Conversion;
use crate::image_pixels::{DocumentImages, LoadedImage};
use crate::paint::{self, Lines, Picture};
use fonts::Fonts;
use fop_core::FoTree;
use fop_layout::{AreaId, AreaTree};
use fop_resources::ImageId;
use fop_types::{FopError, Length, Result};
use image::PsImage;
use log::warn;
use std::collections::HashMap;
use std::io::Write;
use std::rc::Rc;

/// PostScript renderer
#[derive(Debug, Default)]
pub struct PsRenderer {
    /// The one of the layout
    conversion: Option<Conversion>,
}

impl PsRenderer {
    /// Create a new PostScript renderer for text in the standard 14 fonts
    pub fn new() -> Self {
        Self::default()
    }

    /// Create a renderer for the document of this conversion, which must also be the one
    /// of the layout. Its policy has to ask for fonts that may be embedded.
    pub fn for_conversion(conversion: &Conversion) -> Self {
        Self {
            conversion: Some(conversion.clone()),
        }
    }

    /// Lays out a document and writes all of it.
    ///
    /// # Errors
    ///
    /// Those of [`Conversion::lay_out`], and if a page has no width or no height, because
    /// printers refuse the whole document then
    pub fn convert(&self, fo_tree: &FoTree) -> Result<String> {
        let conversion = self.conversion.clone();
        let conversion = conversion.unwrap_or_else(Conversion::standard);
        let mut sink = PsPageSink::new(fo_tree, &conversion, Vec::new())?;
        conversion.lay_out(fo_tree, &mut sink)?;
        let document = String::from_utf8(sink.finish()?);
        document.map_err(|error| FopError::Generic(error.to_string()))
    }

    /// Render an area tree to a PostScript document (returns PS as String)
    ///
    /// # Errors
    /// Returns an error if a page has no width or no height, because printers
    /// refuse the whole document then, or if the job is stopped.
    pub fn render_to_ps(&self, area_tree: &AreaTree) -> Result<String> {
        for (index, (_, area)) in paint::pages(area_tree).enumerate() {
            check_size(index, (area.width(), area.height()))?;
        }
        let document = self.render(area_tree)?;
        if document.has_transparency() {
            warn!(
                "PostScript has no transparency; translucent colours are mixed with white instead"
            );
        }
        Ok(document.to_string())
    }

    /// Writes the pages of the layout engine as they are finished.
    ///
    /// `fo_tree` and the conversion have to be those of the layout. A page with content that
    /// depends on later pages, such as their number, waits for it, and so do those after it.
    /// At the end, [`PsPageSink::finish`] has to be called.
    ///
    /// Every page can be printed alone, so it has the fonts that it needs.
    ///
    /// # Errors
    ///
    /// Fails if the output does.
    pub fn stream<'a, W: Write>(
        &self,
        fo_tree: &'a FoTree,
        output: W,
    ) -> Result<PsPageSink<'a, W>> {
        let conversion = self.conversion.clone();
        let conversion = conversion.unwrap_or_else(Conversion::standard);
        PsPageSink::new(fo_tree, &conversion, output)
    }

    /// Render an area tree without reporting transparency.
    fn render(&self, area_tree: &AreaTree) -> Result<PsDocument> {
        let mut images = Images::collect(area_tree)?;
        let lines = match &self.conversion {
            Some(conversion) => Lines::collect(conversion, area_tree)?,
            None => Lines::collect(&Conversion::standard(), area_tree)?,
        };
        let mut fonts = Fonts::collect(&lines, area_tree)?;
        let mut document = PsDocument::new();
        for (id, area) in paint::pages(area_tree) {
            lines.conversion().context().checkpoint()?;
            let mut page = PsPage::new(area.width(), area.height());
            page.paint(area_tree, id, (&mut images, &lines, &mut fonts));
            document.add_page(page);
        }
        document.embedded = fonts.embedded;
        Ok(document)
    }
}

/// Printers refuse the whole document because of such a page.
fn check_size(index: usize, (width, height): (Length, Length)) -> Result<()> {
    let (width, height) = (width.to_pt(), height.to_pt());
    if width > 0.0 && height > 0.0 {
        return Ok(());
    }
    Err(FopError::Generic(format!(
        "Page {}: a page of {} x {} points cannot be printed",
        index + 1,
        paint::number(width),
        paint::number(height)
    )))
}

/// The images of a document, each converted once
#[derive(Debug, Default)]
struct Images {
    store: DocumentImages,
    of_area: HashMap<AreaId, Rc<PsImage>>,
    known: HashMap<ImageId, Option<Rc<PsImage>>>,
    /// Those that are painted without their invisible pixels
    cut_out: HashMap<ImageId, Option<CutOut>>,
}

impl Images {
    /// Those of an area tree. Images that cannot be decoded are reported and left out.
    fn collect(area_tree: &AreaTree) -> Result<Self> {
        let mut all = Self::default();
        all.of_area = all.store.convert(area_tree, &mut all.known, convert)?;
        Ok(all)
    }

    /// Those that layout has loaded, each converted when it is used first
    fn of(conversion: &Conversion) -> Self {
        Self {
            store: DocumentImages::of(conversion),
            ..Self::default()
        }
    }

    /// `None` if the image cannot be shown.
    fn find(&mut self, image: Picture) -> Result<Option<Rc<PsImage>>> {
        match image {
            Picture::Area(area) => Ok(self.of_area.get(&area).cloned()),
            Picture::Id(id) => self.store.converted(id, &mut self.known, convert),
        }
    }
}

impl Images {
    /// An image of which only the visible pixels are painted. The outer value is `None` if it
    /// cannot be shown, and the inner one if all of its pixels are visible.
    fn find_cut_out(&mut self, image: ImageId) -> Result<Option<CutOut>> {
        self.store
            .converted(image, &mut self.cut_out, |images, image| {
                Ok(PsImage::cut_out(images, image)?.map(Rc::new))
            })
    }
}

type CutOut = Option<Rc<PsImage>>;

fn convert(images: &DocumentImages, image: &LoadedImage) -> Result<Rc<PsImage>> {
    PsImage::new(images, image).map(Rc::new)
}
