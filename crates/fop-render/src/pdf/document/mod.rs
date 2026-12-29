//! The structure of a PDF file

mod attachment;
#[cfg(test)]
pub(super) mod by_hand;
mod gradient;
pub(crate) mod info;
mod labels;
mod links;
mod names;
pub(crate) mod object;
mod outline;
pub(crate) mod parse;
mod pdfa;
mod serialize;
mod stream;
mod types;
mod vector;
mod viewer;
pub(crate) mod xmp;
pub(crate) mod xmp_schemas;

pub(super) use object::ObjectRef;
pub(super) use stream::{DocumentStream, FormKind, PageParts};
pub(super) use vector::ShadingUse;

pub(crate) use attachment::{is_mime_type, mime_type};
pub use attachment::{FileRelationship, PdfAttachment};
pub(super) use links::{is_remote, percent_decoded};
pub use types::{
    Destination, LinkAnnotation, LinkDestination, PdfDocument, PdfInfo, PdfOutline, PdfOutlineItem,
    TransparentImages, WindowUse,
};
pub use viewer::ViewerSettings;

use fop_types::{FopError, Result};

use crate::pdf::compliance::{PdfALevel, PdfCompliance};
use crate::pdf::security::{EncryptionDict, PdfSecurity};

impl PdfDocument {
    /// Create a new PDF document
    pub fn new() -> Self {
        Self {
            version: "1.4".to_string(),
            info: PdfInfo::default(),
            images: Vec::new(),
            opacities: Vec::new(),
            outline: None,
            destinations: std::collections::HashMap::new(),
            font_manager: crate::pdf::font::FontManager::new(),
            encryption: None,
            security: None,
            file_id: None,
            compress: true,
            compliance: PdfCompliance::Standard,
            xmp_metadata: None,
            viewer: ViewerSettings::default(),
            attachments: Vec::new(),
            named_destinations: Vec::new(),
            transparent_images: TransparentImages::default(),
            problems: Vec::new(),
        }
    }

    /// Set an XMP packet for the `/Metadata` stream of the catalog.
    ///
    /// The one in the file agrees with the document information and has what is missing. The
    /// conversion fails if this one is not well-formed.
    pub fn set_xmp_metadata(&mut self, xmp: String) {
        self.xmp_metadata = Some(xmp);
    }

    /// Set the PDF compliance mode, and with PDF/A the version of PDF that it is based on
    ///
    /// # Errors
    /// Returns an error if PDF/A compliance is requested together with encryption,
    /// since all parts of ISO 19005 forbid encryption.
    ///
    /// Returns an error if PDF/UA-1 compliance is requested, because ISO 14289-1
    /// requires a complete tagged-PDF structure tree (StructTreeRoot with real `K`
    /// kids, `BDC`/`EMC` marked-content operators in every page stream, etc.) that
    /// this implementation does not yet produce.  Emitting `/Marked true` and an
    /// empty StructTreeRoot would be a false conformance claim rejected by veraPDF
    /// and PAC.  Full tagged-PDF support is planned for a future release.
    pub fn set_compliance(&mut self, compliance: PdfCompliance) -> Result<()> {
        if compliance.requires_pdfua() {
            return Err(FopError::Generic(
                "PDF/UA-1 tagged-PDF output is not yet implemented: \
                 ISO 14289-1 requires a complete structure tree with marked-content \
                 operators; a future release will add this feature"
                    .to_string(),
            ));
        }
        if compliance.requires_pdfa() && (self.encryption.is_some() || self.security.is_some()) {
            return Err(encrypted_pdfa(compliance));
        }
        if let Some(level) = compliance.pdfa() {
            let (major, minor) = level.pdf_version();
            self.version = format!("{major}.{minor}");
        }
        self.compliance = compliance;
        Ok(())
    }

    /// The index of an opacity
    fn opacity(&mut self, opacity: f64) -> usize {
        let known =
            (self.opacities.iter()).position(|known| (known - opacity).abs() < f64::EPSILON);
        known.unwrap_or_else(|| {
            self.opacities.push(opacity);
            self.opacities.len() - 1
        })
    }

    /// Set the document outline (bookmarks)
    pub fn set_outline(&mut self, outline: PdfOutline) {
        self.outline = Some(outline);
    }

    /// Encrypt the document.
    ///
    /// All strings and streams are encrypted. The PDF version is raised to the first
    /// one that has the algorithm.
    ///
    /// # Errors
    /// When PDF/A is active, which forbids encryption (ISO 19005-1, 6.1.3).
    pub fn encrypt(&mut self, security: PdfSecurity) -> Result<()> {
        if self.compliance.requires_pdfa() {
            return Err(encrypted_pdfa(self.compliance));
        }
        self.security = Some(security);
        self.encryption = None;
        Ok(())
    }

    /// Encrypt the document with a dictionary that was computed for `file_id`.
    ///
    /// [`Self::encrypt`] does without the file identifier.
    ///
    /// # Errors
    /// When PDF/A is active, which forbids encryption (ISO 19005-1, 6.1.3).
    pub fn set_encryption(&mut self, encryption: EncryptionDict, file_id: Vec<u8>) -> Result<()> {
        if self.compliance.requires_pdfa() {
            return Err(encrypted_pdfa(self.compliance));
        }
        self.encryption = Some(encryption);
        self.security = None;
        self.file_id = Some(file_id);
        Ok(())
    }
}

fn encrypted_pdfa(compliance: PdfCompliance) -> FopError {
    let level = compliance.pdfa().unwrap_or(PdfALevel::A1b);
    FopError::Generic(format!(
        "{} compliance is incompatible with encryption ({}, 6.1.3)",
        level.name(),
        level.standard()
    ))
}

impl Default for PdfDocument {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod output_tests;

#[cfg(test)]
mod tests {
    use super::by_hand::{ByHand, PdfPage};

    #[test]
    fn test_pdf_document_creation() {
        let doc = ByHand::new();
        assert_eq!(doc.version, "1.4");
    }

    #[test]
    fn test_pdf_bytes() {
        let doc = ByHand::new();
        let bytes = doc.to_bytes().expect("test: should succeed");

        let header = String::from_utf8_lossy(&bytes[..8]);
        assert!(header.starts_with("%PDF-"));
    }

    #[test]
    fn test_pdf_encrypted_bytes() {
        use crate::pdf::security::{generate_file_id, PdfPermissions, PdfSecurity};

        let mut doc = ByHand::new();

        // Add a page with content
        let mut page = PdfPage::new(
            fop_types::Length::from_mm(210.0),
            fop_types::Length::from_mm(297.0),
        );
        page.add_text(
            "Secret Text",
            fop_types::Length::from_pt(100.0),
            fop_types::Length::from_pt(700.0),
            fop_types::Length::from_pt(12.0),
        );
        doc.add_page(page);

        // Set encryption
        let permissions = PdfPermissions {
            allow_print: false,
            allow_copy: false,
            ..Default::default()
        };
        let security = PdfSecurity::new("owner123", "user456", permissions);
        let file_id = generate_file_id("test-encrypted");
        let encryption_dict = security
            .compute_encryption_dict(&file_id)
            .expect("test: valid passwords");
        doc.set_encryption(encryption_dict, file_id)
            .expect("test: should succeed");

        let bytes = doc.to_bytes().expect("test: should succeed");
        let content = String::from_utf8_lossy(&bytes);

        // Verify encrypted PDF structure
        assert!(content.contains("%PDF-"));
        assert!(content.contains("/Filter /Standard"));
        assert!(content.contains("/V 2")); // Version 2 (RC4-128)
        assert!(content.contains("/R 3")); // Revision 3
        assert!(content.contains("/Length 128"));
        assert!(content.contains("/Encrypt")); // Trailer has /Encrypt
        assert!(content.contains("/ID [<")); // Trailer has /ID

        // Content stream should be encrypted (not contain plaintext)
        assert!(!content.contains("Secret Text"));
    }

    #[test]
    fn test_pdf_without_encryption_has_plaintext() {
        let mut doc = ByHand::new();
        let mut page = PdfPage::new(
            fop_types::Length::from_mm(210.0),
            fop_types::Length::from_mm(297.0),
        );
        page.add_text(
            "Visible Text",
            fop_types::Length::from_pt(100.0),
            fop_types::Length::from_pt(700.0),
            fop_types::Length::from_pt(12.0),
        );
        doc.add_page(page);
        doc.compress = false;

        let bytes = doc.to_bytes().expect("test: should succeed");
        let content = String::from_utf8_lossy(&bytes);

        // Without encryption, text should be visible in the PDF
        assert!(content.contains("Visible Text"));
        // Should NOT have encryption entries
        assert!(!content.contains("/Encrypt"));
        assert!(!content.contains("/Filter /Standard"));
    }
}

#[cfg(test)]
mod tests_extended {
    use super::by_hand::{ByHand, PdfPage};
    use super::*;
    use crate::pdf::compliance::PdfCompliance;
    use crate::pdf::security::{generate_file_id, PdfPermissions, PdfSecurity};
    use fop_types::Length;

    #[test]
    fn test_pdf_document_default() {
        let doc = PdfDocument::default();
        assert_eq!(doc.version, "1.4");
    }

    #[test]
    fn test_pdf_compliance_pdfa1b_adds_version_info() {
        let mut doc = ByHand::new();
        doc.set_compliance(PdfCompliance::PdfA1b)
            .expect("test: should succeed");
        let bytes = doc.to_bytes().expect("test: should succeed");
        let content = String::from_utf8_lossy(&bytes);
        // PDF/A uses PDF 1.4
        assert!(content.contains("%PDF-1.4"));
    }

    #[test]
    fn test_pdf_document_to_bytes_starts_with_header() {
        let doc = ByHand::new();
        let bytes = doc.to_bytes().expect("test: should succeed");
        assert!(bytes.starts_with(b"%PDF-"));
    }

    #[test]
    fn test_pdf_document_to_bytes_ends_with_eof() {
        let doc = ByHand::new();
        let bytes = doc.to_bytes().expect("test: should succeed");
        let content = String::from_utf8_lossy(&bytes);
        assert!(content.contains("%%EOF"));
    }

    #[test]
    fn test_pdf_document_aes256_encryption() {
        let mut doc = ByHand::new();
        let mut page = PdfPage::new(Length::from_mm(210.0), Length::from_mm(297.0));
        page.add_text(
            "Private",
            Length::from_pt(72.0),
            Length::from_pt(700.0),
            Length::from_pt(12.0),
        );
        doc.add_page(page);

        let sec = PdfSecurity::new_aes256("owner", "user", PdfPermissions::default());
        let file_id = generate_file_id("aes-doc");
        let dict = sec
            .compute_encryption_dict(&file_id)
            .expect("test: valid passwords");
        doc.set_encryption(dict, file_id)
            .expect("test: should succeed");

        let bytes = doc.to_bytes().expect("test: should succeed");
        let content = String::from_utf8_lossy(&bytes);
        assert!(content.contains("/V 5")); // AES-256 version
        assert!(content.contains("/R 6")); // Revision 6
        assert!(content.contains("/OE <")); // owner encrypted key
    }

    #[test]
    fn test_pdf_outline_structure() {
        let mut doc = ByHand::new();
        let outline = PdfOutline {
            items: vec![
                PdfOutlineItem {
                    title: "Chapter 1".to_string(),
                    page_index: Some(0),
                    children: vec![],
                    ..Default::default()
                },
                PdfOutlineItem {
                    title: "Chapter 2".to_string(),
                    page_index: Some(1),
                    children: vec![],
                    ..Default::default()
                },
            ],
        };
        doc.set_outline(outline);

        // Add pages for the outline to reference
        for _ in 0..2 {
            let page = PdfPage::new(Length::from_mm(210.0), Length::from_mm(297.0));
            doc.add_page(page);
        }

        let bytes = doc.to_bytes().expect("test: should succeed");
        let content = String::from_utf8_lossy(&bytes);
        assert!(content.contains("Chapter 1"));
        assert!(content.contains("Chapter 2"));
        assert!(content.contains("/Outlines"));
    }
}

#[cfg(test)]
mod tests_document_comprehensive {
    use super::by_hand::{ByHand, PdfPage};
    use super::*;
    use fop_types::Length;

    // ── ByHand::new() ────────────────────────────────────────────────────

    #[test]
    fn test_new_produces_non_empty_output() {
        let doc = ByHand::new();
        let bytes = doc.to_bytes().expect("test: should succeed");
        assert!(!bytes.is_empty());
    }

    #[test]
    fn test_new_version_is_1_4() {
        let doc = ByHand::new();
        assert_eq!(doc.version, "1.4");
    }

    #[test]
    fn test_new_has_no_outline() {
        let doc = ByHand::new();
        assert!(doc.outline.is_none());
    }

    // ── PDF version header ────────────────────────────────────────────────────

    #[test]
    fn test_pdf_header_starts_with_pdf_1_4() {
        let doc = ByHand::new();
        let bytes = doc.to_bytes().expect("test: should succeed");
        assert!(bytes.starts_with(b"%PDF-1.4"));
    }

    #[test]
    fn test_pdf_header_present_in_output() {
        let doc = ByHand::new();
        let bytes = doc.to_bytes().expect("test: should succeed");
        let s = String::from_utf8_lossy(&bytes);
        assert!(s.contains("%PDF-"));
    }

    // ── Page count in catalog ─────────────────────────────────────────────────

    #[test]
    fn test_page_count_zero_pages_in_catalog() {
        let doc = ByHand::new();
        let bytes = doc.to_bytes().expect("test: should succeed");
        let s = String::from_utf8_lossy(&bytes);
        assert!(s.contains("/Count 0"));
    }

    #[test]
    fn test_page_count_one_page_in_catalog() {
        let mut doc = ByHand::new();
        doc.add_page(PdfPage::new(Length::from_mm(210.0), Length::from_mm(297.0)));
        let bytes = doc.to_bytes().expect("test: should succeed");
        let s = String::from_utf8_lossy(&bytes);
        assert!(s.contains("/Count 1"));
    }

    #[test]
    fn test_page_count_three_pages_in_catalog() {
        let mut doc = ByHand::new();
        for _ in 0..3 {
            doc.add_page(PdfPage::new(Length::from_mm(210.0), Length::from_mm(297.0)));
        }
        let bytes = doc.to_bytes().expect("test: should succeed");
        let s = String::from_utf8_lossy(&bytes);
        assert!(s.contains("/Count 3"));
        assert_eq!(doc.pages.len(), 3);
    }

    // ── Info dictionary fields ────────────────────────────────────────────────

    #[test]
    fn test_info_title_appears_in_output() {
        let mut doc = ByHand::new();
        doc.info.title = Some("My Test Document".to_string());
        let bytes = doc.to_bytes().expect("test: should succeed");
        let s = String::from_utf8_lossy(&bytes);
        assert!(s.contains("/Title (My Test Document)"));
    }

    #[test]
    fn test_info_author_appears_in_output() {
        let mut doc = ByHand::new();
        doc.info.author = Some("Jane Doe".to_string());
        let bytes = doc.to_bytes().expect("test: should succeed");
        let s = String::from_utf8_lossy(&bytes);
        assert!(s.contains("/Author (Jane Doe)"));
    }

    #[test]
    fn test_info_subject_appears_in_output() {
        let mut doc = ByHand::new();
        doc.info.subject = Some("Unit Testing".to_string());
        let bytes = doc.to_bytes().expect("test: should succeed");
        let s = String::from_utf8_lossy(&bytes);
        assert!(s.contains("/Subject (Unit Testing)"));
    }

    #[test]
    fn test_info_creation_date_appears_in_output() {
        let mut doc = ByHand::new();
        doc.info.creation_date = Some("D:20260220120000".to_string());
        let bytes = doc.to_bytes().expect("test: should succeed");
        let s = String::from_utf8_lossy(&bytes);
        assert!(s.contains("/CreationDate (D:20260220120000)"));
    }

    /// ISO 32000-1, table 15 and 14.3.3: `/Info` is an indirect reference, and names the
    /// software and the creation date even when the document says nothing about itself
    #[test]
    fn test_info_without_metadata_names_the_producer() {
        let doc = ByHand::new();
        let bytes = doc.to_bytes().expect("test: should succeed");
        let s = String::from_utf8_lossy(&bytes);
        assert!(!s.contains("/Info <<"));
        assert!(s.contains("/Producer (COOLJAPAN FOP "));
        assert!(s.contains("/CreationDate (D:"));
        assert!(!s.contains("/Title"));
    }

    #[test]
    fn test_info_all_fields_set() {
        let mut doc = ByHand::new();
        doc.info.title = Some("Full Meta".to_string());
        doc.info.author = Some("Author A".to_string());
        doc.info.subject = Some("Subject S".to_string());
        doc.info.creation_date = Some("D:20260101".to_string());
        let bytes = doc.to_bytes().expect("test: should succeed");
        let s = String::from_utf8_lossy(&bytes);
        assert!(s.contains("/Title (Full Meta)"));
        assert!(s.contains("/Author (Author A)"));
        assert!(s.contains("/Subject (Subject S)"));
        assert!(s.contains("/CreationDate (D:20260101)"));
    }

    // ── Cross-reference table structure ───────────────────────────────────────

    #[test]
    fn test_xref_table_present() {
        let doc = ByHand::new();
        let bytes = doc.to_bytes().expect("test: should succeed");
        let s = String::from_utf8_lossy(&bytes);
        assert!(s.contains("xref\n"));
    }

    #[test]
    fn test_xref_free_object_zero() {
        let doc = ByHand::new();
        let bytes = doc.to_bytes().expect("test: should succeed");
        let s = String::from_utf8_lossy(&bytes);
        // Object 0 must be the free-object entry
        assert!(s.contains("0000000000 65535 f "));
    }

    #[test]
    fn test_xref_entries_use_n_type() {
        let doc = ByHand::new();
        let bytes = doc.to_bytes().expect("test: should succeed");
        let s = String::from_utf8_lossy(&bytes);
        // At least one in-use entry must be present
        assert!(s.contains(" 00000 n "));
    }

    // ── Trailer dictionary ────────────────────────────────────────────────────

    #[test]
    fn test_trailer_has_root_reference() {
        let doc = ByHand::new();
        let bytes = doc.to_bytes().expect("test: should succeed");
        let s = String::from_utf8_lossy(&bytes);
        assert!(s.contains("/Root 1 0 R"));
    }

    #[test]
    fn test_trailer_has_size_entry() {
        let doc = ByHand::new();
        let bytes = doc.to_bytes().expect("test: should succeed");
        let s = String::from_utf8_lossy(&bytes);
        // Trailer must contain a /Size entry
        assert!(s.contains("/Size "));
    }

    // ── startxref offset ─────────────────────────────────────────────────────

    #[test]
    fn test_startxref_keyword_present() {
        let doc = ByHand::new();
        let bytes = doc.to_bytes().expect("test: should succeed");
        let s = String::from_utf8_lossy(&bytes);
        assert!(s.contains("startxref\n"));
    }

    #[test]
    fn test_startxref_offset_is_nonzero() {
        let doc = ByHand::new();
        let bytes = doc.to_bytes().expect("test: should succeed");
        let s = String::from_utf8_lossy(&bytes);
        // Find startxref and read the number after it
        let idx = s.find("startxref\n").expect("test: should succeed");
        let after = &s[idx + "startxref\n".len()..];
        let offset_str: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
        let offset: usize = offset_str.parse().expect("test: should succeed");
        assert!(offset > 0);
    }

    #[test]
    fn test_eof_marker_present() {
        let doc = ByHand::new();
        let bytes = doc.to_bytes().expect("test: should succeed");
        let s = String::from_utf8_lossy(&bytes);
        assert!(s.contains("%%EOF"));
    }

    // ── Document ID in trailer ────────────────────────────────────────────────

    #[test]
    fn test_file_id_appears_in_trailer_as_id_array() {
        use crate::pdf::security::generate_file_id;
        let mut doc = ByHand::new();
        let fid = generate_file_id("id-test");
        // Set file_id directly (without encryption)
        doc.file_id = Some(fid);
        let bytes = doc.to_bytes().expect("test: should succeed");
        let s = String::from_utf8_lossy(&bytes);
        assert!(s.contains("/ID [<"));
    }

    // ── Opacities ─────────────────────────────────────────

    #[test]
    fn opacities_are_shared() {
        let mut doc = PdfDocument::new();
        let indices = [0.5, 0.5, 0.7, 0.5].map(|opacity| doc.opacity(opacity));
        assert_eq!(indices, [0, 0, 1, 0]);
        assert_eq!(doc.opacities, [0.5, 0.7]);
    }

    // ── Catalog structure ─────────────────────────────────────────────────────

    #[test]
    fn test_catalog_type_present() {
        let doc = ByHand::new();
        let bytes = doc.to_bytes().expect("test: should succeed");
        let s = String::from_utf8_lossy(&bytes);
        assert!(s.contains("/Type /Catalog"));
    }

    #[test]
    fn test_catalog_pages_reference_present() {
        let doc = ByHand::new();
        let bytes = doc.to_bytes().expect("test: should succeed");
        let s = String::from_utf8_lossy(&bytes);
        assert!(s.contains("/Pages 2 0 R"));
    }

    // ── set_compliance errors ─────────────────────────────────────────────────

    #[test]
    fn test_set_compliance_pdfa_with_encryption_returns_error() {
        use crate::pdf::compliance::PdfCompliance;
        use crate::pdf::security::{generate_file_id, PdfPermissions, PdfSecurity};
        let mut doc = ByHand::new();
        let sec = PdfSecurity::new("owner", "user", PdfPermissions::default());
        let fid = generate_file_id("enc");
        let dict = sec
            .compute_encryption_dict(&fid)
            .expect("test: valid passwords");
        doc.set_encryption(dict, fid).expect("test: should succeed");
        let result = doc.set_compliance(PdfCompliance::PdfA1b);
        assert!(result.is_err());
    }

    #[test]
    fn test_info_escapes_parentheses_in_title() {
        let mut doc = ByHand::new();
        doc.info.title = Some("(parenthesised)".to_string());
        let bytes = doc.to_bytes().expect("test: should succeed");
        let content = String::from_utf8_lossy(&bytes);
        // The raw string r"\(parenthesised\)" is the PDF-escaped form
        assert!(
            content.contains(r"/Title (\(parenthesised\))"),
            "Expected PDF-escaped title with backslash-escaped parentheses; got:\n{}",
            content
        );
        // The unescaped form must NOT appear
        assert!(!content.contains("/Title ((parenthesised))"));
    }

    // ── PDF/UA-1 honest error tests ───────────────────────────────────────────

    /// `set_compliance(PdfUA1)` must return an error rather than silently
    /// producing a PDF that falsely claims UA-1 conformance with an empty
    /// StructTreeRoot (which veraPDF/PAC would reject).
    #[test]
    fn test_set_compliance_pdfua1_returns_not_implemented_error() {
        use crate::pdf::compliance::PdfCompliance;
        let mut doc = ByHand::new();
        let result = doc.set_compliance(PdfCompliance::PdfUA1);
        assert!(
            result.is_err(),
            "PDF/UA-1 set_compliance must return Err (tagged-PDF not implemented)"
        );
        let msg = result.unwrap_err().to_string();
        assert!(
            msg.contains("PDF/UA-1"),
            "Error message must mention PDF/UA-1; got: {msg}"
        );
    }

    /// `set_compliance(PdfA1bUA1)` must also error because the UA-1 part
    /// is not implemented regardless of the PDF/A-1b part.
    #[test]
    fn test_set_compliance_pdfa1bua1_returns_not_implemented_error() {
        use crate::pdf::compliance::PdfCompliance;
        let mut doc = ByHand::new();
        let result = doc.set_compliance(PdfCompliance::PdfA1bUA1);
        assert!(
            result.is_err(),
            "PDF/A-1b+UA-1 set_compliance must return Err (UA-1 tagged-PDF not implemented)"
        );
        let msg = result.unwrap_err().to_string();
        assert!(
            msg.contains("PDF/UA-1"),
            "Error message must mention PDF/UA-1; got: {msg}"
        );
    }

    /// Even if a caller bypasses `set_compliance` by writing to the `pub`
    /// `compliance` field directly, `to_bytes()` must still return an error
    /// rather than emit false `/Marked true` + empty StructTreeRoot markers.
    #[test]
    fn test_to_bytes_pdfua1_via_direct_field_returns_error() {
        use crate::pdf::compliance::PdfCompliance;
        let mut doc = ByHand::new();
        // Bypass set_compliance by writing the field directly.
        doc.compliance = PdfCompliance::PdfUA1;
        let result = doc.to_bytes();
        assert!(
            result.is_err(),
            "to_bytes() with PdfUA1 compliance must return Err, not a non-conformant PDF"
        );
        // Also verify the false markers are absent — to_bytes errored before writing them.
        // (The error path means no bytes are returned, so there is nothing to scan.)
    }
}
