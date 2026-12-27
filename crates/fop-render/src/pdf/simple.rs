//! Simple programmatic PDF document builder.
//!
//! Provides a high-level builder for generating text-only A4 PDF documents
//! without requiring an area tree or XSL-FO pipeline. Suitable for audit logs,
//! verification reports, and other programmatically-generated documents.

use fop_types::{Length, Result};

use crate::pdf::document::{PdfDocument, PdfPage};
use crate::pdf::win_ansi;

/// The 14 standard PDF Type1 builtin fonts.
///
/// These fonts are guaranteed to be available in all PDF readers without embedding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BuiltinFont {
    /// Helvetica (sans-serif)
    Helvetica,
    /// Helvetica Bold
    HelveticaBold,
    /// Helvetica Oblique
    HelveticaOblique,
    /// Helvetica Bold Oblique
    HelveticaBoldOblique,
    /// Times Roman (serif)
    TimesRoman,
    /// Times Bold
    TimesBold,
    /// Times Italic
    TimesItalic,
    /// Times Bold Italic
    TimesBoldItalic,
    /// Courier (monospace)
    Courier,
    /// Courier Bold
    CourierBold,
    /// Courier Oblique
    CourierOblique,
    /// Courier Bold Oblique
    CourierBoldOblique,
    /// Symbol font
    Symbol,
    /// Zapf Dingbats font
    ZapfDingbats,
}

impl BuiltinFont {
    /// Name of the font in the resources of a page.
    ///
    /// Embedded fonts are `F2`, `F3` and so on, so these have a letter of their own.
    pub(crate) fn resource_name(self) -> &'static str {
        match self {
            Self::Helvetica => "F1",
            Self::HelveticaBold => "B2",
            Self::HelveticaOblique => "B3",
            Self::HelveticaBoldOblique => "B4",
            Self::TimesRoman => "B5",
            Self::TimesBold => "B6",
            Self::TimesItalic => "B7",
            Self::TimesBoldItalic => "B8",
            Self::Courier => "B9",
            Self::CourierBold => "B10",
            Self::CourierOblique => "B11",
            Self::CourierBoldOblique => "B12",
            Self::Symbol => "B13",
            Self::ZapfDingbats => "B14",
        }
    }

    /// Returns the PDF BaseFont name (e.g. `Helvetica`).
    pub(crate) fn base_font_name(self) -> &'static str {
        match self {
            Self::Helvetica => "Helvetica",
            Self::HelveticaBold => "Helvetica-Bold",
            Self::HelveticaOblique => "Helvetica-Oblique",
            Self::HelveticaBoldOblique => "Helvetica-BoldOblique",
            Self::TimesRoman => "Times-Roman",
            Self::TimesBold => "Times-Bold",
            Self::TimesItalic => "Times-Italic",
            Self::TimesBoldItalic => "Times-BoldItalic",
            Self::Courier => "Courier",
            Self::CourierBold => "Courier-Bold",
            Self::CourierOblique => "Courier-Oblique",
            Self::CourierBoldOblique => "Courier-BoldOblique",
            Self::Symbol => "Symbol",
            Self::ZapfDingbats => "ZapfDingbats",
        }
    }

    /// Whether the font is written with `/Encoding /WinAnsiEncoding`; the two
    /// symbolic fonts keep their built-in encoding.
    pub(crate) fn uses_win_ansi(self) -> bool {
        !matches!(self, Self::Symbol | Self::ZapfDingbats)
    }
}

/// Convert mm to PDF points (1 pt = 1/72 inch, 1 inch = 25.4 mm).
#[inline]
fn mm_to_pt(mm: f32) -> f32 {
    mm * 72.0 / 25.4
}

/// The inside of a literal string in the built-in encoding of a symbolic font.
///
/// A character up to U+00FF stands for the code with its number; others have none and
/// become `?`.
fn encode_symbolic(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text
        .chars()
        .map(|c| u8::try_from(u32::from(c)).unwrap_or(b'?'))
    {
        match byte {
            b'(' | b')' | b'\\' => {
                out.push('\\');
                out.push(char::from(byte));
            }
            b' '..=b'~' => out.push(char::from(byte)),
            _ => out.push_str(&format!("\\{byte:03o}")),
        }
    }
    out
}

/// High-level builder for simple text-only A4 PDF documents.
///
/// Does NOT require an area tree or FO pipeline — suitable for reports
/// generated programmatically (audit logs, verification reports, etc.).
///
/// # Example
/// ```no_run
/// use fop_render::pdf::simple::{BuiltinFont, SimpleDocumentBuilder};
///
/// let mut builder = SimpleDocumentBuilder::new("My Report");
/// builder.text("Hello, world!", 12.0, 20.0, 280.0, BuiltinFont::Helvetica);
/// let bytes = builder.save()?;
/// assert!(bytes.starts_with(b"%PDF-"));
/// # Ok::<(), fop_types::FopError>(())
/// ```
pub struct SimpleDocumentBuilder {
    document: PdfDocument,
    /// Content of the page currently being written to
    content: Vec<u8>,
}

impl SimpleDocumentBuilder {
    /// Create a new builder for a document with the given title.
    pub fn new(title: impl Into<String>) -> Self {
        let mut document = PdfDocument::new();
        document.info.title = Some(title.into()).filter(|title| !title.is_empty());
        Self {
            document,
            content: Vec::new(),
        }
    }

    /// Set the document author.
    pub fn set_author(&mut self, s: impl Into<String>) -> &mut Self {
        self.document.info.author = Some(s.into());
        self
    }

    /// Set the document subject.
    pub fn set_subject(&mut self, s: impl Into<String>) -> &mut Self {
        self.document.info.subject = Some(s.into());
        self
    }

    /// Set the document creation date (PDF date format, e.g. `D:20260515120000`).
    pub fn set_creation_date(&mut self, s: impl Into<String>) -> &mut Self {
        self.document.info.creation_date = Some(s.into());
        self
    }

    /// Set the document language tag (BCP 47, e.g. `en-US`).
    pub fn set_lang(&mut self, s: impl Into<String>) -> &mut Self {
        self.document.info.lang = Some(s.into());
        self
    }

    /// Set a raw XMP metadata packet to embed in the PDF `/Metadata` stream.
    ///
    /// Its title, creators, description and other properties that `/Info` has as well
    /// are used there unless they are set here. Caller-set values always win.
    pub fn set_xmp_metadata(&mut self, s: impl Into<String>) -> &mut Self {
        self.document.set_xmp_metadata(s.into());
        self
    }

    /// Whether streams are compressed; on by default
    pub fn set_compress(&mut self, compress: bool) -> &mut Self {
        self.document.compress = compress;
        self
    }

    /// Write text at an absolute position on the current page.
    ///
    /// Coordinates are in millimetres from the bottom-left corner of the page
    /// (standard PDF coordinate system). The font size is in PDF points.
    pub fn text(&mut self, text: &str, size_pt: f32, x_mm: f32, y_mm: f32, font: BuiltinFont) {
        let name = self.document.add_standard_font(font);
        let string = if font.uses_win_ansi() {
            win_ansi::encode_literal(text)
        } else {
            encode_symbolic(text)
        };
        let (x, y) = (mm_to_pt(x_mm), mm_to_pt(y_mm));
        self.content.extend_from_slice(
            format!("BT\n/{name} {size_pt} Tf\n{x} {y} Td\n({string}) Tj\nET\n").as_bytes(),
        );
    }

    /// Finalise the current page and start a new blank page.
    ///
    /// The current page is preserved even if it is empty, matching the behaviour
    /// expected by callers that create explicit page-break points.
    pub fn new_page(&mut self) {
        let mut page = PdfPage::new(Length::from_mm(210.0), Length::from_mm(297.0));
        page.content = std::mem::take(&mut self.content);
        self.document.add_page(page);
    }

    /// Serialise all pages to a PDF file.
    ///
    /// The current (last) page is automatically finalised. If no calls to
    /// `text()` or `new_page()` have been made the resulting PDF will contain
    /// a single empty page, which is valid.
    ///
    /// # Errors
    ///
    /// When the creation date is malformed or the XMP packet is not well-formed; see
    /// [`PdfDocument::to_bytes`].
    pub fn save(mut self) -> Result<Vec<u8>> {
        self.new_page();
        self.document.to_bytes()
    }

    /// Returns the page height in millimetres (always 297 mm for A4).
    pub fn page_height_mm(&self) -> f32 {
        297.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_simple_builder_produces_pdf_header() {
        let builder = SimpleDocumentBuilder::new("Test");
        let bytes = builder.save().expect("test: valid document");
        assert!(bytes.starts_with(b"%PDF-"), "output must start with %PDF-");
    }

    #[test]
    fn test_simple_builder_contains_eof() {
        let builder = SimpleDocumentBuilder::new("Test");
        let bytes = builder.save().expect("test: valid document");
        let content = String::from_utf8_lossy(&bytes);
        assert!(content.contains("%%EOF"), "output must contain %%EOF");
    }

    #[test]
    fn test_simple_builder_text_appears_in_output() {
        let mut builder = SimpleDocumentBuilder::new("Test");
        builder.set_compress(false);
        builder.text("Hello World", 12.0, 20.0, 280.0, BuiltinFont::Helvetica);
        let bytes = builder.save().expect("test: valid document");
        let content = String::from_utf8_lossy(&bytes);
        assert!(
            content.contains("Hello World"),
            "text must appear in PDF bytes"
        );
    }

    #[test]
    fn test_simple_builder_bold_font_in_output() {
        let mut builder = SimpleDocumentBuilder::new("Bold Test");
        builder.text("Bold Title", 18.0, 20.0, 280.0, BuiltinFont::HelveticaBold);
        let bytes = builder.save().expect("test: valid document");
        let content = String::from_utf8_lossy(&bytes);
        // F2 is the name of the first embedded font of a document.
        assert!(
            content.contains("/B2 "),
            "HelveticaBold must be in the resources as B2"
        );
        assert!(
            content.contains("Helvetica-Bold"),
            "Helvetica-Bold font must appear in resources"
        );
    }

    #[test]
    fn test_simple_builder_page_height() {
        let builder = SimpleDocumentBuilder::new("Test");
        assert!((builder.page_height_mm() - 297.0).abs() < f32::EPSILON);
    }

    #[test]
    fn test_simple_builder_new_page_creates_multiple_pages() {
        let mut builder = SimpleDocumentBuilder::new("Multi-page");
        builder.set_compress(false);
        builder.text("Page 1", 12.0, 20.0, 280.0, BuiltinFont::Helvetica);
        builder.new_page();
        builder.text("Page 2", 12.0, 20.0, 280.0, BuiltinFont::Helvetica);
        let bytes = builder.save().expect("test: valid document");
        let content = String::from_utf8_lossy(&bytes);
        assert!(content.contains("Page 1"), "page 1 text must appear");
        assert!(content.contains("Page 2"), "page 2 text must appear");
        // At least /Count 2 must be present
        assert!(content.contains("/Count 2"), "PDF must report 2 pages");
    }

    #[test]
    fn test_mm_to_pt_conversion() {
        // 25.4mm = 72pt (1 inch)
        let pt = mm_to_pt(25.4);
        assert!((pt - 72.0).abs() < 0.001);
    }

    /// The symbolic fonts have codes of their own (ISO 32000-1, D.5 and D.6), so a
    /// character stands for the code with its number, never for its UTF-8 bytes.
    #[test]
    fn symbolic_fonts_get_one_byte_for_a_character() {
        assert_eq!(encode_symbolic("a(b)\\"), "a\\(b\\)\\\\");
        assert_eq!(encode_symbolic("\u{B7}\u{3B1}\n"), "\\267?\\012");
    }

    #[test]
    fn each_font_is_in_the_resources_of_the_pages_that_use_it() {
        let mut builder = SimpleDocumentBuilder::new("Fonts");
        builder.set_compress(false);
        builder.text("one", 12.0, 20.0, 280.0, BuiltinFont::TimesBold);
        builder.new_page();
        builder.text("two", 12.0, 20.0, 280.0, BuiltinFont::Symbol);
        builder.text("three", 12.0, 20.0, 270.0, BuiltinFont::TimesBold);
        let bytes = builder.save().expect("test: valid document");
        let text = String::from_utf8_lossy(&bytes);
        assert_eq!(text.matches("/BaseFont /Times-Bold\n").count(), 1);
        assert_eq!(text.matches("/B6 ").count(), 4, "two resources, two uses");
        assert_eq!(text.matches("/B13 ").count(), 2);
        assert!(text.contains("/BaseFont /Symbol\n>>"), "no /Encoding");
        let result = crate::pdf::PdfValidator::new_strict().validate_pdf(&bytes);
        assert_eq!(result, crate::pdf::ValidationResult::Valid);
    }

    /// Errors used to be hidden behind an empty document.
    #[test]
    fn a_broken_packet_is_an_error() {
        let mut builder = SimpleDocumentBuilder::new("Broken");
        builder.set_xmp_metadata("<x:xmpmeta>");
        assert!(builder.save().is_err());
        let mut builder = SimpleDocumentBuilder::new("Broken");
        builder.set_creation_date("yesterday");
        assert!(builder.save().is_err());
    }

    #[test]
    fn test_simple_builder_empty_document_is_valid_pdf() {
        let builder = SimpleDocumentBuilder::new("Empty");
        let bytes = builder.save().expect("test: valid document");
        // Must have PDF header, xref, startxref, %%EOF
        let content = String::from_utf8_lossy(&bytes);
        assert!(content.contains("%PDF-"));
        assert!(content.contains("xref"));
        assert!(content.contains("startxref"));
        assert!(content.contains("%%EOF"));
    }

    // ── XMP / metadata tests ──────────────────────────────────────────────────

    #[test]
    fn test_simple_builder_xmp_emits_metadata_stream_fast_path() {
        let mut b = SimpleDocumentBuilder::new("XMP Fast");
        let xmp = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"/></x:xmpmeta>"#;
        b.set_xmp_metadata(xmp);
        b.text("hello", 12.0, 100.0, 700.0, BuiltinFont::Helvetica);
        let bytes = b.save().expect("test: valid document");
        let output = String::from_utf8_lossy(&bytes);
        assert!(
            output.contains("/Type /Metadata"),
            "should have /Type /Metadata"
        );
        assert!(
            output.contains("/Subtype /XML"),
            "should have /Subtype /XML"
        );
    }

    #[test]
    fn test_simple_builder_xmp_emits_metadata_stream_slow_path() {
        let mut b = SimpleDocumentBuilder::new("XMP Slow");
        let xmp = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"/></x:xmpmeta>"#;
        b.set_xmp_metadata(xmp);
        b.text("hello", 12.0, 100.0, 700.0, BuiltinFont::HelveticaBold);
        let bytes = b.save().expect("test: valid document");
        let output = String::from_utf8_lossy(&bytes);
        assert!(
            output.contains("/Type /Metadata"),
            "should have /Type /Metadata"
        );
        assert!(
            output.contains("/Subtype /XML"),
            "should have /Subtype /XML"
        );
    }

    #[test]
    fn test_simple_builder_xmp_syncs_dc_creator_to_author() {
        let mut b = SimpleDocumentBuilder::new("DC Test");
        let xmp = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/" xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:dc="http://purl.org/dc/elements/1.1/"><rdf:RDF><rdf:Description rdf:about=""><dc:creator><rdf:Bag><rdf:li>Alice</rdf:li></rdf:Bag></dc:creator></rdf:Description></rdf:RDF></x:xmpmeta>"#;
        b.set_xmp_metadata(xmp);
        b.text("x", 12.0, 100.0, 700.0, BuiltinFont::HelveticaBold);
        let bytes = b.save().expect("test: valid document");
        let output = String::from_utf8_lossy(&bytes);
        assert!(
            output.contains("/Author"),
            "should have /Author from DC creator"
        );
        assert!(
            output.contains("Alice"),
            "should contain Alice from dc:creator"
        );
    }

    #[test]
    fn test_simple_builder_caller_author_wins_over_dc() {
        let mut b = SimpleDocumentBuilder::new("Priority Test");
        let xmp = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/" xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:dc="http://purl.org/dc/elements/1.1/"><rdf:RDF><rdf:Description rdf:about=""><dc:creator><rdf:Bag><rdf:li>Alice</rdf:li></rdf:Bag></dc:creator></rdf:Description></rdf:RDF></x:xmpmeta>"#;
        b.set_xmp_metadata(xmp);
        b.set_author("Bob");
        b.text("x", 12.0, 100.0, 700.0, BuiltinFont::HelveticaBold);
        let bytes = b.save().expect("test: valid document");
        let output = String::from_utf8_lossy(&bytes);
        assert!(output.contains("Bob"), "Bob should be in output");
        // Alice should NOT appear in the /Info dict (Bob wins)
        // Note: Alice may appear in the XMP stream body itself — we check /Author only.
        // Find the /Author entry
        let info_author_bob = output.contains("/Author (Bob)");
        let info_author_alice = output.contains("/Author (Alice)");
        assert!(info_author_bob, "Bob should be /Author value");
        assert!(
            !info_author_alice,
            "Alice from DC should not be /Author (Bob wins)"
        );
    }

    #[test]
    fn test_simple_builder_emits_id_trailer_when_metadata_present() {
        let mut b = SimpleDocumentBuilder::new("ID Test");
        b.set_author("Someone");
        b.text("x", 12.0, 100.0, 700.0, BuiltinFont::HelveticaBold);
        let bytes = b.save().expect("test: valid document");
        let output = String::from_utf8_lossy(&bytes);
        // Find trailer section and check for /ID
        let trailer_pos = output.rfind("trailer").expect("should have trailer");
        let trailer_section = &output[trailer_pos..];
        assert!(
            trailer_section.contains("/ID [<"),
            "trailer should contain /ID [<..."
        );
    }

    #[test]
    fn test_simple_builder_lang_in_catalog() {
        let mut b = SimpleDocumentBuilder::new("Lang Test");
        b.set_lang("en-US");
        b.text("x", 12.0, 100.0, 700.0, BuiltinFont::HelveticaBold);
        let bytes = b.save().expect("test: valid document");
        let output = String::from_utf8_lossy(&bytes);
        assert!(output.contains("/Lang"), "should have /Lang in catalog");
        assert!(output.contains("en-US"), "should contain en-US");
    }

    #[test]
    fn test_simple_builder_escapes_parens_in_info() {
        let mut b = SimpleDocumentBuilder::new("Paren Test");
        b.set_author("(parenthesised)");
        b.text("x", 12.0, 100.0, 700.0, BuiltinFont::HelveticaBold);
        let bytes = b.save().expect("test: valid document");
        let output = String::from_utf8_lossy(&bytes);
        // After escaping, ( → \( and ) → \)
        assert!(
            output.contains(r"\(parenthesised\)"),
            "parentheses in /Author must be escaped; output snippet: {:?}",
            &output[output.find("/Author").unwrap_or(0)
                ..std::cmp::min(output.len(), output.find("/Author").unwrap_or(0) + 60)]
        );
    }
}
