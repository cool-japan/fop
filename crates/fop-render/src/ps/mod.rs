//! PostScript rendering backend
//!
//! Writes PostScript Level 2 (Level 3 if there are images) that follows the
//! document structuring conventions, DSC 3.0. Text is set in the standard fonts
//! that every PostScript printer has; no fonts are embedded. Characters that
//! these fonts lack are replaced with a question mark and reported. The fonts in
//! old printers may lack letters outside of Windows-1252 that newer versions
//! have, which cannot be found out here.

mod document;
mod encoding;
mod image;
mod page;
#[cfg(test)]
mod tests;

pub use document::PsDocument;
pub use page::PsPage;

use crate::paint;
use fop_layout::{AreaId, AreaTree};
use fop_types::{FopError, Result};
use image::PsImage;
use log::warn;
use std::collections::HashMap;
use std::rc::Rc;

/// PostScript renderer
#[derive(Debug, Default)]
pub struct PsRenderer {}

impl PsRenderer {
    /// Create a new PostScript renderer
    pub fn new() -> Self {
        Self::default()
    }

    /// Render an area tree to a PostScript document (returns PS as String)
    ///
    /// # Errors
    /// Returns an error if a page has no width or no height, because printers
    /// refuse the whole document then.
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
        let document = self.render(area_tree);
        let missing = document.missing_characters();
        if !missing.is_empty() {
            warn!(
                "PostScript output uses the standard fonts, which cannot show {missing:?}; \
                 printed as '?'"
            );
        }
        if document.has_transparency() {
            warn!(
                "PostScript has no transparency; translucent colours are mixed with white instead"
            );
        }
        Ok(document.to_string())
    }

    /// Render an area tree without reporting what cannot be shown.
    fn render(&self, area_tree: &AreaTree) -> PsDocument {
        let images = collect_images(area_tree);
        let mut document = PsDocument::new();
        for (id, area) in paint::pages(area_tree) {
            let mut page = PsPage::new(area.width(), area.height());
            page.paint(area_tree, id, &images);
            document.add_page(page);
        }
        document
    }
}

type Images = HashMap<AreaId, Rc<PsImage>>;

/// Images that cannot be decoded are reported and left out.
fn collect_images(area_tree: &AreaTree) -> Images {
    let mut known: HashMap<&[u8], Option<Rc<PsImage>>> = HashMap::new();
    paint::images(area_tree)
        .filter_map(|(id, data)| {
            let image = known.entry(data).or_insert_with(|| {
                PsImage::new(data)
                    .map(Rc::new)
                    .map_err(|e| warn!("An image is left out: {e}"))
                    .ok()
            });
            image.clone().map(|image| (id, image))
        })
        .collect()
}
