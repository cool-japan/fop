//! PDF renderer - converts area tree to PDF

use super::compliance::extract_dc_fields;
use super::document::{PdfDocument, PdfPage};
use super::image::{ImageCollection, ImageUse, ImageXObject};
use crate::engine::Conversion;
use fop_layout::{AreaId, AreaTree, AreaType};
use fop_types::{Length, Result};
use std::collections::HashMap;
use std::io::Write;

pub use fonts::TextFonts;
pub(super) use links::{encode_uri, uri_function};
pub use page::PdfPageSink;
pub(super) use paint::PagePainter;

mod fonts;
mod links;
mod page;
mod paint;
mod text;
mod vector;

/// PDF renderer
pub struct PdfRenderer {
    /// Default page width (A4)
    #[allow(dead_code)]
    page_width: Length,

    /// Default page height (A4)
    #[allow(dead_code)]
    page_height: Length,

    /// The one of the layout; without it, each document gets its own
    conversion: Option<Conversion>,
}

impl PdfRenderer {
    /// Create a new PDF renderer for text in the standard 14
    /// fonts.
    ///
    /// Problems with fonts and images go to the log. For other fonts, see
    /// [`PdfRenderer::for_conversion`].
    pub fn new() -> Self {
        Self {
            page_width: Length::from_mm(210.0),
            page_height: Length::from_mm(297.0),
            conversion: None,
        }
    }

    /// Create a PDF renderer for the document of a conversion, with whose
    /// [`services`](Conversion::services) it is laid out.
    ///
    /// The fonts of the lines are embedded, and each problem is reported once for
    /// layout and renderer together.
    pub fn for_conversion(conversion: &Conversion) -> Self {
        Self {
            conversion: Some(conversion.clone()),
            ..Self::new()
        }
    }

    fn conversion(&self) -> Conversion {
        let given = self.conversion.clone();
        given.unwrap_or_else(Conversion::standard)
    }

    /// Lays out a document and writes all of it.
    ///
    /// [`Self::stream`] needs less memory for a long one.
    ///
    /// ```
    /// use fop_core::FoTreeBuilder;
    /// use fop_render::PdfRenderer;
    ///
    /// # fn main() -> fop_types::Result<()> {
    /// # let document = r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    /// #   <fo:layout-master-set>
    /// #     <fo:simple-page-master master-name="page"><fo:region-body/></fo:simple-page-master>
    /// #   </fo:layout-master-set>
    /// #   <fo:page-sequence master-reference="page">
    /// #     <fo:flow flow-name="xsl-region-body"><fo:block>Hello</fo:block></fo:flow>
    /// #   </fo:page-sequence>
    /// # </fo:root>"#;
    /// let fo = FoTreeBuilder::new().parse_str(document)?;
    /// let pdf = PdfRenderer::new().convert(&fo)?;
    /// assert!(pdf.starts_with(b"%PDF-"));
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Those of [`Conversion::lay_out`] and of [`PdfPageSink::finish`]
    pub fn convert(&self, fo_tree: &fop_core::FoTree) -> Result<Vec<u8>> {
        self.convert_with(self.document(fo_tree), fo_tree)
    }

    /// Like [`Self::convert`], with the settings of [`Self::stream`]
    ///
    /// # Errors
    ///
    /// Those of [`Self::convert`], and if the settings are not possible
    pub fn convert_with(
        &self,
        settings: PdfDocument,
        fo_tree: &fop_core::FoTree,
    ) -> Result<Vec<u8>> {
        let conversion = self.conversion();
        let mut sink = PdfPageSink::new(settings, fo_tree, &conversion, Vec::new())?;
        conversion.lay_out(fo_tree, &mut sink)?;
        sink.finish()
    }

    /// Render an area tree and FO tree to a PDF document (with bookmark support)
    pub fn render_with_fo(
        &self,
        area_tree: &AreaTree,
        fo_tree: &fop_core::FoTree,
    ) -> Result<PdfDocument> {
        let mut doc = self.render(area_tree)?;
        describe(&mut doc, fo_tree);
        Ok(doc)
    }

    /// An empty document with the metadata, the language and the bookmarks of `fo_tree`,
    /// for [`PdfRenderer::stream`]
    pub fn document(&self, fo_tree: &fop_core::FoTree) -> PdfDocument {
        let mut doc = PdfDocument::new();
        describe(&mut doc, fo_tree);
        doc
    }

    /// Writes the pages of the layout engine as they are finished.
    ///
    /// `settings` is a document without pages, such as that of [`PdfRenderer::document`]:
    /// its metadata, bookmarks, encryption and conformance become those of the file.
    /// `fo_tree` and the conversion have to be those of the layout. The result is a
    /// [`PageSink`](fop_layout::area::page::PageSink); at the end,
    /// [`PdfPageSink::finish`] has to be called.
    ///
    /// ```
    /// use fop_core::FoTreeBuilder;
    /// use fop_fonts::{FontPolicy, StandardFonts};
    /// use fop_render::{Engine, PdfRenderer};
    ///
    /// # fn main() -> fop_types::Result<()> {
    /// # let document = r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    /// #   <fo:layout-master-set>
    /// #     <fo:simple-page-master master-name="page"><fo:region-body/></fo:simple-page-master>
    /// #   </fo:layout-master-set>
    /// #   <fo:page-sequence master-reference="page">
    /// #     <fo:flow flow-name="xsl-region-body"><fo:block>Hello</fo:block></fo:flow>
    /// #   </fo:page-sequence>
    /// # </fo:root>"#;
    /// let policy = FontPolicy {
    ///     need_embedding: true,
    ///     standard_fonts: StandardFonts::ByName,
    /// };
    /// let conversion = Engine::default().conversion(Default::default(), policy);
    /// let fo = FoTreeBuilder::new().parse_str(document)?;
    /// let renderer = PdfRenderer::for_conversion(&conversion);
    /// // Any `std::io::Write`, such as a file
    /// let mut sink = renderer.stream(renderer.document(&fo), &fo, Vec::new())?;
    /// conversion.lay_out(&fo, &mut sink)?;
    /// let file = sink.finish()?;
    /// assert!(file.starts_with(b"%PDF-"));
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Fails if the settings are not possible, and if the output does.
    pub fn stream<'a, W: Write>(
        &self,
        settings: PdfDocument,
        fo_tree: &'a fop_core::FoTree,
        output: W,
    ) -> Result<PdfPageSink<'a, W>> {
        PdfPageSink::new(settings, fo_tree, &self.conversion(), output)
    }

    /// Render an area tree to a PDF document
    pub fn render(&self, area_tree: &AreaTree) -> Result<PdfDocument> {
        let mut doc = PdfDocument::new();

        // First pass: collect all images and add them to the document
        let mut image_map = HashMap::new();
        self.collect_images(area_tree, &mut doc, &mut image_map)?;

        // Second pass: collect all opacity values and create ExtGStates
        let mut opacity_map = HashMap::new();
        self.collect_opacity_states(area_tree, &mut doc, &mut opacity_map);

        // Third pass: collect the glyphs of every text.
        let font_cache = self.build_font_cache(area_tree, &mut doc)?;

        // Fourth pass: render pages with image, opacity, and font references
        for (id, node) in area_tree.iter() {
            if matches!(node.area.area_type, AreaType::Page) {
                let page =
                    self.render_page(area_tree, id, &image_map, &opacity_map, &font_cache)?;
                doc.add_page(page);
            }
        }

        Ok(doc)
    }

    /// Add the glyphs for all texts of the area tree to `doc`.
    fn build_font_cache(&self, area_tree: &AreaTree, doc: &mut PdfDocument) -> Result<TextFonts> {
        doc.destinations = links::destinations(area_tree);
        let mut fonts = TextFonts::default();
        fonts.collect(&self.conversion(), area_tree, doc)?;
        Ok(fonts)
    }

    /// Collect all images from the area tree and add them to the document, equal ones
    /// once. An image that cannot be shown is reported and left out.
    fn collect_images(
        &self,
        area_tree: &AreaTree,
        doc: &mut PdfDocument,
        image_map: &mut HashMap<AreaId, ImageUse>,
    ) -> Result<()> {
        let context = self.conversion().context().clone();
        image_map.extend(ImageCollection::new(context).collect(area_tree, doc)?);
        Ok(())
    }

    /// Add an image to the document from raw image data
    ///
    /// Every call adds one. The images of an area tree are stored once, however often
    /// they occur.
    ///
    /// # Errors
    ///
    /// Like [`ImageXObject::from_bytes`]
    pub fn add_image_from_data(&self, doc: &mut PdfDocument, image_data: &[u8]) -> Result<usize> {
        Ok(doc.add_image_xobject(ImageXObject::from_bytes(image_data)?))
    }

    /// Public wrapper for collect_images (for parallel rendering)
    pub fn collect_images_public(
        &self,
        area_tree: &AreaTree,
        doc: &mut PdfDocument,
        image_map: &mut HashMap<AreaId, ImageUse>,
    ) -> Result<()> {
        self.collect_images(area_tree, doc, image_map)
    }

    /// Public wrapper for collect_opacity_states (for parallel rendering)
    pub fn collect_opacity_states_public(
        &self,
        area_tree: &AreaTree,
        doc: &mut PdfDocument,
        opacity_map: &mut HashMap<AreaId, usize>,
    ) {
        self.collect_opacity_states(area_tree, doc, opacity_map)
    }

    /// Public wrapper for render_page (for parallel rendering)
    pub fn render_page_public(
        &self,
        area_tree: &AreaTree,
        page_id: AreaId,
        image_map: &HashMap<AreaId, ImageUse>,
        opacity_map: &HashMap<AreaId, usize>,
        font_cache: &TextFonts,
    ) -> Result<PdfPage> {
        self.render_page(area_tree, page_id, image_map, opacity_map, font_cache)
    }

    /// Public wrapper for build_font_cache (for parallel rendering)
    ///
    /// Adds the glyphs for all texts of `area_tree` to `doc`.
    ///
    /// Font embedding mutates `doc` and therefore cannot be performed
    /// concurrently; call this once sequentially before the parallel page loop.
    pub fn build_font_cache_public(
        &self,
        area_tree: &AreaTree,
        doc: &mut PdfDocument,
    ) -> Result<TextFonts> {
        self.build_font_cache(area_tree, doc)
    }

    /// Collect all opacity values from the area tree and create ExtGStates
    fn collect_opacity_states(
        &self,
        area_tree: &AreaTree,
        doc: &mut PdfDocument,
        opacity_map: &mut HashMap<AreaId, usize>,
    ) {
        for (id, node) in area_tree.iter() {
            // Check if this area has opacity set
            if let Some(opacity) = node.area.traits.opacity {
                if (opacity - 1.0).abs() > f64::EPSILON {
                    // Add ExtGState for this opacity (both fill and stroke)
                    let gs_index = doc.add_ext_g_state(opacity, opacity);
                    opacity_map.insert(id, gs_index);
                }
            }
        }
    }

    /// Render a single page
    fn render_page(
        &self,
        area_tree: &AreaTree,
        page_id: AreaId,
        image_map: &HashMap<AreaId, ImageUse>,
        opacity_map: &HashMap<AreaId, usize>,
        font_cache: &TextFonts,
    ) -> Result<PdfPage> {
        PagePainter {
            area_tree,
            images: image_map,
            opacities: opacity_map,
            fonts: font_cache,
        }
        .page(page_id)
    }
}

/// Takes over what a document says about itself.
fn describe(doc: &mut PdfDocument, fo_tree: &fop_core::FoTree) {
    // Extract bookmarks from the FO tree and add to document
    if let Ok(Some(outline)) = super::outline::extract_outline_from_fo_tree(fo_tree) {
        doc.set_outline(outline);
    }
    // Set document language from fo:root xml:lang attribute
    if let Some(ref lang) = fo_tree.document_lang {
        doc.info.lang = Some(lang.clone());
    }
    // Bridge XMP metadata from fo:declarations <x:xmpmeta> blocks.
    // The first packet wins; additional packets are ignored for now.
    if let Some(xmp_packet) = fo_tree.xmp_packets.first() {
        // Extract Dublin Core fields and sync them to the /Info dictionary
        // so that both sources stay consistent.
        let dc = extract_dc_fields(xmp_packet);
        if let Some(title) = dc.title {
            doc.info.title = Some(title);
        }
        if let Some(creator) = dc.creator {
            doc.info.author = Some(creator);
        }
        if let Some(description) = dc.description {
            doc.info.subject = Some(description);
        }
        doc.set_xmp_metadata(xmp_packet.clone());
    }
}

impl Default for PdfRenderer {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests;
