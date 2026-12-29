//! WebAssembly bindings for the fop XSL-FO processor
//!
//! Converts XSL-FO, or XML with an XSLT stylesheet, in browsers and in Node.js.
//!
//! # JavaScript Usage
//!
//! ```javascript
//! import init, { FopConverter, convertFoToPdf } from 'fop-wasm';
//! await init();
//!
//! // Class-based API
//! const fop = new FopConverter();
//! const pdfBytes = fop.convertToPdf(foXmlString);
//! const svgString = fop.convertToSvg(foXmlString);
//!
//! // One-shot function API
//! const pdfBytes = convertFoToPdf(foXmlString);
//! ```
//!
//! [`FopProcessor`] takes fonts, pictures, stylesheets, limits and a function for events, and
//! has options for each conversion. What it throws is an `Error`, see [`error::Failure`].

pub mod converter;
pub mod error;
pub mod guard;
mod js;
pub mod options;
pub mod processor;

pub use converter::{convert_fo_to_pdf, convert_fo_to_svg, supported_formats, FopConverter};
pub use processor::FopProcessor;

// ============================================================================
// Unit tests for lib.rs (module-level re-exports and public surface)
// ============================================================================
//
// Note: `JsValue::from_str` panics on non-wasm32 native targets, so errors for
// JavaScript are tested in `tests/web.rs` and `tests/package`.

#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod tests {
    use crate::converter::{supported_formats, FopConverter};

    // ------------------------------------------------------------------
    // Shared minimal FO fixture
    // ------------------------------------------------------------------

    const MINIMAL_FO: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4"
                           page-width="210mm" page-height="297mm">
      <fo:region-body/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:block>lib.rs test content</fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"#;

    // ------------------------------------------------------------------
    // supported_formats (re-exported via lib.rs)
    // ------------------------------------------------------------------

    #[test]
    fn test_supported_formats_re_export_available() {
        let fmts = supported_formats();
        assert!(!fmts.is_empty());
    }

    #[test]
    fn test_supported_formats_contains_pdf() {
        assert!(supported_formats().contains(&"pdf".to_string()));
    }

    #[test]
    fn test_supported_formats_contains_svg() {
        assert!(supported_formats().contains(&"svg".to_string()));
    }

    #[test]
    fn test_supported_formats_contains_text() {
        assert!(supported_formats().contains(&"text".to_string()));
    }

    #[test]
    fn test_supported_formats_are_those_of_the_library() {
        let raster: &[&str] = if cfg!(feature = "raster") {
            &["png", "jpeg"]
        } else {
            &[]
        };
        let formats = [&["pdf", "ps", "svg"], raster, &["text"]].concat();
        assert_eq!(supported_formats(), formats);
    }

    // ------------------------------------------------------------------
    // FopConverter constructable in non-wasm context
    // ------------------------------------------------------------------

    #[test]
    fn test_fop_converter_can_be_constructed() {
        let _c = FopConverter::new();
    }

    #[test]
    fn test_fop_converter_default() {
        let _c = FopConverter::default();
    }

    #[test]
    fn test_fop_converter_version_string() {
        let v = FopConverter::new().version();
        assert!(
            v.starts_with("fop-wasm"),
            "Version must start with crate name, got: {}",
            v
        );
    }

    #[test]
    fn test_fop_converter_version_not_empty() {
        assert!(!FopConverter::new().version().is_empty());
    }

    // ------------------------------------------------------------------
    // fo_to_pdf
    // ------------------------------------------------------------------

    #[test]
    fn test_convert_fo_to_pdf_valid_fo() {
        let result = FopConverter::fo_to_pdf(MINIMAL_FO);
        assert!(
            result.is_ok(),
            "valid FO must produce Ok: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_convert_fo_to_pdf_produces_pdf_header() {
        let bytes = FopConverter::fo_to_pdf(MINIMAL_FO).expect("test: should succeed");
        assert!(bytes.starts_with(b"%PDF-"), "output must start with %PDF-");
    }

    #[test]
    fn test_convert_fo_to_pdf_invalid_fo_returns_err() {
        let result = FopConverter::fo_to_pdf("<invalid-xml></not-closed>");
        assert!(result.is_err(), "invalid FO must return Err");
    }

    #[test]
    fn test_convert_fo_to_pdf_empty_input_no_panic() {
        let _ = FopConverter::fo_to_pdf("");
    }

    #[test]
    fn test_convert_fo_to_pdf_result_not_empty() {
        let bytes = FopConverter::fo_to_pdf(MINIMAL_FO).expect("test: should succeed");
        assert!(!bytes.is_empty(), "PDF output must not be empty");
    }

    // ------------------------------------------------------------------
    // fo_to_svg
    // ------------------------------------------------------------------

    #[test]
    fn test_convert_fo_to_svg_returns_svg() {
        let result = FopConverter::fo_to_svg(MINIMAL_FO);
        assert!(result.is_ok(), "SVG conversion of valid FO must succeed");
        assert!(
            result.expect("test: should succeed").contains("<svg"),
            "output must contain <svg"
        );
    }

    #[test]
    fn test_convert_fo_to_svg_invalid_fo_returns_err() {
        let result = FopConverter::fo_to_svg("<invalid-xml></not-closed>");
        assert!(result.is_err(), "invalid FO must return SVG Err");
    }

    #[test]
    fn test_convert_fo_to_svg_empty_input_no_panic() {
        let _ = FopConverter::fo_to_svg("");
    }

    #[test]
    fn test_convert_fo_to_svg_svg_not_empty() {
        let svg = FopConverter::fo_to_svg(MINIMAL_FO).expect("test: should succeed");
        assert!(!svg.is_empty(), "SVG output must not be empty");
    }

    // ------------------------------------------------------------------
    // fo_validate
    // ------------------------------------------------------------------

    #[test]
    fn test_validate_fo_valid_returns_positive_count() {
        let result = FopConverter::fo_validate(MINIMAL_FO);
        assert!(result.is_ok(), "valid FO must pass validation");
        assert!(
            result.expect("test: should succeed") > 0,
            "node count must be > 0"
        );
    }

    #[test]
    fn test_validate_fo_invalid_xml_returns_err() {
        let result = FopConverter::fo_validate("<bad");
        assert!(result.is_err(), "invalid XML must fail validation");
    }

    #[test]
    fn test_validate_fo_empty_returns_err_or_zero() {
        let result = FopConverter::fo_validate("");
        if let Ok(n) = result {
            assert_eq!(n, 0, "empty string should yield 0 nodes if Ok");
        } // expected: Err case is acceptable
    }

    /// The message quotes the document, so it can hold any character.
    #[test]
    fn validate_returns_json_whatever_the_message_contains() {
        let converter = FopConverter::new();
        // A backslash, a line break, and a quotation mark
        for document in ["<a\\x/>", "<a b=\"&c\nd;\"/>", "<a xmlns='\"\\x'/>"] {
            let json = converter.validate(document).expect("test: JSON");
            let value: serde_json::Value = serde_json::from_str(&json)
                .unwrap_or_else(|error| panic!("{document:?}: {error} in {json}"));
            assert_eq!(value["valid"], false);
            let message = fop_core::FoTreeBuilder::new()
                .parse_str(document)
                .map_or_else(|error| error.to_string(), |_| String::new());
            assert_eq!(value["error"], message.as_str());
        }
    }

    // ------------------------------------------------------------------
    // fo_to_text
    // ------------------------------------------------------------------

    #[test]
    fn test_convert_fo_to_text_contains_content() {
        let result = FopConverter::fo_to_text(MINIMAL_FO);
        assert!(result.is_ok(), "text conversion must succeed");
        let text = result.expect("test: should succeed");
        assert!(!text.is_empty(), "text output must not be empty");
    }

    #[test]
    fn test_convert_fo_to_text_invalid_fo_returns_err() {
        let result = FopConverter::fo_to_text("<invalid-xml></not-closed>");
        assert!(result.is_err(), "invalid FO must return text Err");
    }
}
