//! Rendering backends for FOP
//!
//! Each renderer turns the pages of `fop-layout` into one format: PDF, SVG, PostScript, PNG,
//! JPEG or text. `convert` makes the whole output of a document, and `stream` takes the pages
//! one by one and writes them as they are finished; see [`Conversion::lay_out`].
//!
//! With the standard fonts and the default settings, a renderer needs nothing else:
//!
//! ```
//! use fop_core::FoTreeBuilder;
//! use fop_render::PdfRenderer;
//!
//! let fo = FoTreeBuilder::new().parse_str(
//!     r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
//!       <fo:layout-master-set>
//!         <fo:simple-page-master master-name="page"><fo:region-body/></fo:simple-page-master>
//!       </fo:layout-master-set>
//!       <fo:page-sequence master-reference="page">
//!         <fo:flow flow-name="xsl-region-body"><fo:block>Hello</fo:block></fo:flow>
//!       </fo:page-sequence>
//!     </fo:root>"#,
//! )?;
//! let pdf = PdfRenderer::new().convert(&fo)?;
//! assert!(pdf.starts_with(b"%PDF-"));
//! # Ok::<(), fop_render::FopError>(())
//! ```
//!
//! [`Engine`] has fonts, access to files and limits for many documents. The library `fop`
//! goes from the bytes of a document to those of the output in one call.

#[cfg(test)]
#[allow(dead_code)]
#[path = "../../fop-fonts/tests/support/build_font.rs"]
mod build_font;
#[cfg(test)]
#[allow(dead_code)]
#[path = "../../fop-fonts/tests/embedding/build_outlines.rs"]
mod build_outlines;
#[cfg(test)]
#[path = "../../../tests/support/cpu_time.rs"]
mod cpu_time;
mod engine;
mod image_pixels;
#[cfg(test)]
#[path = "../../../tests/support/installed_font.rs"]
mod installed_font;
mod output;
mod paint;
mod parallel;
pub mod pdf;
mod ps;
#[cfg(feature = "raster")]
mod raster;
#[cfg(test)]
mod sheet;
mod svg;
mod text;

pub use engine::{Conversion, Engine};
pub use fop_types::{FopError, Result};
pub use output::{Committed, LimitedOutput, OutputFile, StagedFile};
pub use pdf::{
    EncryptionAlgorithm, EncryptionDict, FileRelationship, PdfALevel, PdfAttachment, PdfCompliance,
    PdfDocument, PdfInfo, PdfOutline, PdfOutlineItem, PdfPageSink, PdfPermissions, PdfRenderer,
    PdfSecurity, PdfValidator, TaggedContent, TaggedElement, TransparentImages, ValidationResult,
    ViewerSettings,
};
pub use ps::{PsPageSink, PsRenderer};
#[cfg(feature = "raster")]
pub use raster::{RasterFormat, RasterPageSink, RasterRenderer};
pub use svg::{SvgDocument, SvgPage, SvgPageSink, SvgRenderer};
pub use text::{TextPageSink, TextRenderer};

/// The examples of the README are tests.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;

#[cfg(test)]
mod tests {
    use fop_core::FoTree;
    use fop_core::FoTreeBuilder;

    /// A document of one page
    fn minimal_document() -> FoTree {
        let fo_xml = r##"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4"
      page-width="210mm" page-height="297mm"
      margin-top="20mm" margin-bottom="20mm"
      margin-left="20mm" margin-right="20mm">
      <fo:region-body/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:block>Hello, world!</fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"##;
        FoTreeBuilder::new()
            .parse_str(fo_xml)
            .expect("test: should succeed")
    }

    // ── PDF rendering ─────────────────────────────────────────────────────────

    #[test]
    fn test_pdf_render_produces_bytes() {
        let fo_tree = minimal_document();
        let renderer = crate::PdfRenderer::new();
        let bytes = renderer.convert(&fo_tree).expect("test: should succeed");
        assert!(!bytes.is_empty(), "PDF output must not be empty");
        assert!(
            bytes.starts_with(b"%PDF-"),
            "PDF must start with %PDF- header"
        );
    }

    #[test]
    fn test_pdf_render_has_one_page() {
        let fo_tree = minimal_document();
        let renderer = crate::PdfRenderer::new();
        let bytes = renderer.convert(&fo_tree).expect("test: should succeed");
        let content = String::from_utf8_lossy(&bytes);
        assert!(
            content.contains("/Count 1"),
            "single page-sequence must produce 1 PDF page"
        );
    }

    #[test]
    fn test_pdf_render_has_eof() {
        let fo_tree = minimal_document();
        let renderer = crate::PdfRenderer::new();
        let bytes = renderer.convert(&fo_tree).expect("test: should succeed");
        let content = String::from_utf8_lossy(&bytes);
        assert!(content.contains("%%EOF"), "PDF must end with %%EOF");
    }

    #[test]
    fn test_pdf_render_contains_text() {
        let fo_tree = minimal_document();
        let renderer = crate::PdfRenderer::new();
        let mut settings = renderer.document(&fo_tree);
        settings.compress = false;
        let bytes = renderer
            .convert_with(settings, &fo_tree)
            .expect("test: should succeed");
        let content = String::from_utf8_lossy(&bytes);
        assert!(
            content.contains("Hello, world!"),
            "PDF must contain the rendered text"
        );
    }

    // ── SVG rendering ─────────────────────────────────────────────────────────

    #[test]
    fn test_svg_render_produces_string() {
        let fo_tree = minimal_document();
        let renderer = crate::SvgRenderer::new();
        let result = renderer
            .convert(&fo_tree)
            .expect("test: should succeed")
            .to_string();
        assert!(!result.is_empty(), "SVG output must not be empty");
    }

    #[test]
    fn test_svg_render_has_xml_declaration() {
        let fo_tree = minimal_document();
        let renderer = crate::SvgRenderer::new();
        let result = renderer
            .convert(&fo_tree)
            .expect("test: should succeed")
            .to_string();
        assert!(
            result.starts_with("<?xml"),
            "SVG output must start with XML declaration"
        );
    }

    #[test]
    fn test_svg_render_has_svg_element() {
        let fo_tree = minimal_document();
        let renderer = crate::SvgRenderer::new();
        let result = renderer
            .convert(&fo_tree)
            .expect("test: should succeed")
            .to_string();
        assert!(
            result.contains("<svg"),
            "SVG output must contain <svg element"
        );
    }

    #[test]
    fn test_svg_render_contains_text() {
        let fo_tree = minimal_document();
        let renderer = crate::SvgRenderer::new();
        let result = renderer
            .convert(&fo_tree)
            .expect("test: should succeed")
            .to_string();
        assert!(
            result.contains("Hello, world!"),
            "SVG output must contain the rendered text"
        );
    }

    #[test]
    fn test_svg_render_pages_produces_one_page() {
        let fo_tree = minimal_document();
        let renderer = crate::SvgRenderer::new();
        let document = renderer.convert(&fo_tree).expect("test: should succeed");
        let pages = document.pages();
        assert_eq!(
            pages.len(),
            1,
            "single page-sequence must produce 1 SVG page"
        );
    }

    #[test]
    fn test_svg_render_each_page_is_valid_svg() {
        let fo_tree = minimal_document();
        let renderer = crate::SvgRenderer::new();
        let document = renderer.convert(&fo_tree).expect("test: should succeed");
        let pages = document.pages();
        for (i, page) in pages.iter().enumerate() {
            let page = page.to_document();
            assert!(
                page.contains("<svg"),
                "SVG page {i} must contain <svg element"
            );
            assert!(page.contains("</svg>"), "SVG page {i} must close </svg>");
        }
    }

    // ── PostScript rendering ──────────────────────────────────────────────────

    #[test]
    fn test_ps_render_produces_string() {
        let fo_tree = minimal_document();
        let renderer = crate::PsRenderer::new();
        let result = renderer.convert(&fo_tree).expect("test: should succeed");
        assert!(!result.is_empty(), "PostScript output must not be empty");
    }

    #[test]
    fn test_ps_render_has_ps_header() {
        let fo_tree = minimal_document();
        let renderer = crate::PsRenderer::new();
        let result = renderer.convert(&fo_tree).expect("test: should succeed");
        assert!(
            result.starts_with("%!PS-Adobe-3.0"),
            "PostScript output must start with %!PS-Adobe-3.0"
        );
    }

    #[test]
    fn test_ps_render_has_eof() {
        let fo_tree = minimal_document();
        let renderer = crate::PsRenderer::new();
        let result = renderer.convert(&fo_tree).expect("test: should succeed");
        assert!(
            result.contains("%%EOF"),
            "PostScript output must contain %%EOF"
        );
    }

    #[test]
    fn test_ps_render_has_one_page() {
        let fo_tree = minimal_document();
        let renderer = crate::PsRenderer::new();
        let result = renderer.convert(&fo_tree).expect("test: should succeed");
        assert!(
            result.contains("%%Pages: 1"),
            "single page-sequence must produce 1 PostScript page"
        );
    }

    // ── Text rendering ────────────────────────────────────────────────────────

    #[test]
    fn test_text_render_produces_string() {
        let fo_tree = minimal_document();
        let renderer = crate::TextRenderer::new();
        let result = renderer.convert(&fo_tree).expect("test: should succeed");
        assert!(!result.is_empty(), "text output must not be empty");
    }

    #[test]
    fn test_text_render_contains_content() {
        let fo_tree = minimal_document();
        let renderer = crate::TextRenderer::new();
        let result = renderer.convert(&fo_tree).expect("test: should succeed");
        assert!(
            result.contains("Hello, world!"),
            "text output must contain the rendered text"
        );
    }

    // ── Renderer constructors ─────────────────────────────────────────────────

    #[test]
    fn test_all_renderers_constructible() {
        let _pdf = crate::PdfRenderer::new();
        let _svg = crate::SvgRenderer::new();
        let _ps = crate::PsRenderer::new();
        let _text = crate::TextRenderer::new();
        // all renderers must be constructible without panicking
    }

    #[test]
    fn test_pdf_renderer_for_conversion_constructible() {
        let renderer = crate::PdfRenderer::for_conversion(&crate::Conversion::standard());
        let _ = renderer;
    }
}
