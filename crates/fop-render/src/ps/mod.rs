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
#[cfg(test)]
mod tests;

pub use document::PsDocument;
pub use page::PsPage;

use crate::engine::Conversion;
use crate::image_pixels::DocumentImages;
use crate::paint::{self, Lines};
use fonts::Fonts;
use fop_layout::{AreaId, AreaTree};
use fop_types::{FopError, Result};
use image::PsImage;
use log::warn;
use std::collections::HashMap;
use std::rc::Rc;

/// PostScript renderer
#[derive(Debug, Default)]
pub struct PsRenderer {
    /// The one of the layout
    conversion: Option<Conversion>,
}

impl PsRenderer {
    /// Create a new PostScript renderer for documents that were laid out with the
    /// standard fonts, as by `LayoutEngine::new`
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

    /// Render an area tree to a PostScript document (returns PS as String)
    ///
    /// # Errors
    /// Returns an error if a page has no width or no height, because printers
    /// refuse the whole document then, or if the job is stopped.
    pub fn render_to_ps(&self, area_tree: &AreaTree) -> Result<String> {
        for (index, (_, area)) in paint::pages(area_tree).enumerate() {
            let (width, height) = (area.width().to_pt(), area.height().to_pt());
            if width <= 0.0 || height <= 0.0 {
                return Err(FopError::Generic(format!(
                    "Page {}: a page of {} x {} points cannot be printed",
                    index + 1,
                    paint::number(width),
                    paint::number(height)
                )));
            }
        }
        let document = self.render(area_tree)?;
        if document.has_transparency() {
            warn!(
                "PostScript has no transparency; translucent colours are mixed with white instead"
            );
        }
        Ok(document.to_string())
    }

    /// Render an area tree without reporting transparency.
    fn render(&self, area_tree: &AreaTree) -> Result<PsDocument> {
        let images = collect_images(area_tree)?;
        let lines = match &self.conversion {
            Some(conversion) => Lines::collect(conversion, area_tree)?,
            None => Lines::collect(&Conversion::standard(), area_tree)?,
        };
        let fonts = Fonts::collect(&lines, area_tree)?;
        let mut document = PsDocument::new();
        for (id, area) in paint::pages(area_tree) {
            lines.conversion().context().checkpoint()?;
            let mut page = PsPage::new(area.width(), area.height());
            page.paint(area_tree, id, (&images, &lines, &fonts));
            document.add_page(page);
        }
        document.embedded = fonts.embedded;
        Ok(document)
    }
}

type Images = HashMap<AreaId, Rc<PsImage>>;

/// Images that cannot be decoded are reported and left out.
fn collect_images(area_tree: &AreaTree) -> Result<Images> {
    DocumentImages::default().convert(area_tree, &mut HashMap::new(), |images, image| {
        PsImage::new(images, image).map(Rc::new)
    })
}
