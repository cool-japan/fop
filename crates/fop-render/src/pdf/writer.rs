//! Writes documents as PDF

use super::document::xmp::{authors, first_value, Packet};
use super::document::PdfDocument;
use crate::engine::Conversion;
use fop_types::Result;
use std::io::Write;

pub(super) use links::{encode_uri, uri_function};
pub use page::PdfPageSink;

mod extensions;
mod fonts;
mod links;
mod page;
mod tagging;
mod text;
mod vector;

/// PDF renderer
#[derive(Debug, Default)]
pub struct PdfRenderer {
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
        Self::default()
    }

    /// Create a PDF renderer for the document of a conversion, with whose
    /// [`services`](Conversion::services) it is laid out.
    ///
    /// The fonts of the lines are embedded, and each problem is reported once for
    /// layout and renderer together.
    pub fn for_conversion(conversion: &Conversion) -> Self {
        Self {
            conversion: Some(conversion.clone()),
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
    /// [`PageSink`](fop_layout::area::PageSink); at the end,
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
    // The first packet wins; `extensions` reports the others.
    if let Some(source) = fo_tree.xmp_packets.first() {
        // `/Info` says the same as the packet. A broken one makes the conversion fail later.
        if let Ok(packet) = Packet::parse(source) {
            doc.info.title = first_value(&packet, "title");
            doc.info.author = authors(&packet);
            doc.info.subject = first_value(&packet, "description");
            let fields = packet.fields();
            doc.info.keywords = fields.keywords;
            if doc.info.lang.is_none() {
                doc.info.lang = fields.language;
            }
        }
        doc.set_xmp_metadata(source.clone());
    }
    extensions::describe(doc, fo_tree);
}

#[cfg(test)]
mod tests;
