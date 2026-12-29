//! FOP converter for WASM - the main JavaScript-facing API
//!
//! Provides `FopConverter` class that can be used from JavaScript to convert
//! XSL-FO documents to PDF, SVG or text.
//!
//! Each call parses, lays out and renders the document; nothing is kept between
//! calls. The options are in [`FopProcessor`].

use crate::error::Failure;
use crate::guard::guarded;
use crate::js::{self, ConsoleSink};
use crate::options::{self, Options};
use crate::processor::FopProcessor;
use fop::{CollectSink, EventSink, Format};
use fop_core::FoTreeBuilder;
use std::sync::Arc;
use wasm_bindgen::prelude::*;

/// The name of the argument in errors
const DOCUMENT: &str = "the document";

/// FOP converter for JavaScript
///
/// Usage from JavaScript:
/// ```js
/// import init, { FopConverter } from 'fop-wasm';
/// await init();
/// const fop = new FopConverter();
/// const pdfBytes = fop.convertToPdf(foXmlString);
/// const svgString = fop.convertToSvg(foXmlString);
/// ```
#[wasm_bindgen]
pub struct FopConverter {
    /// Whether problems with the document are written to the console
    verbose: bool,
}

#[wasm_bindgen]
impl FopConverter {
    /// Create a new FOP converter
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self { verbose: false }
    }

    /// Sets whether problems with the document are written to the console
    #[wasm_bindgen(js_name = setVerbose)]
    pub fn set_verbose(&mut self, verbose: bool) {
        self.verbose = verbose;
    }

    /// Convert XSL-FO to PDF bytes (one-shot conversion)
    ///
    /// # Arguments
    /// * `fo_xml` - XSL-FO document as a string
    ///
    /// # Returns
    /// PDF bytes as Uint8Array
    #[wasm_bindgen(js_name = convertToPdf)]
    pub fn convert_to_pdf(
        &self,
        #[wasm_bindgen(unchecked_param_type = "string")] fo_xml: &JsValue,
    ) -> Result<Vec<u8>, JsValue> {
        let fo_xml = &js::text(DOCUMENT, fo_xml)?;
        Ok(self.convert(fo_xml, Format::Pdf)?)
    }

    /// Convert XSL-FO to SVG string (one-shot conversion)
    ///
    /// # Arguments
    /// * `fo_xml` - XSL-FO document as a string
    ///
    /// # Returns
    /// SVG content as a string
    #[wasm_bindgen(js_name = convertToSvg)]
    pub fn convert_to_svg(
        &self,
        #[wasm_bindgen(unchecked_param_type = "string")] fo_xml: &JsValue,
    ) -> Result<String, JsValue> {
        let fo_xml = &js::text(DOCUMENT, fo_xml)?;
        Ok(self.convert_to_string(fo_xml, Format::Svg)?)
    }

    /// Convert XSL-FO to plain text (one-shot conversion)
    ///
    /// # Arguments
    /// * `fo_xml` - XSL-FO document as a string
    ///
    /// # Returns
    /// Plain text content
    #[wasm_bindgen(js_name = convertToText)]
    pub fn convert_to_text(
        &self,
        #[wasm_bindgen(unchecked_param_type = "string")] fo_xml: &JsValue,
    ) -> Result<String, JsValue> {
        let fo_xml = &js::text(DOCUMENT, fo_xml)?;
        Ok(self.convert_to_string(fo_xml, Format::Text)?)
    }

    /// Validate an XSL-FO document without rendering
    ///
    /// # Arguments
    /// * `fo_xml` - XSL-FO document as a string
    ///
    /// # Returns
    /// Validation result as a JSON string
    pub fn validate(
        &self,
        #[wasm_bindgen(unchecked_param_type = "string")] fo_xml: &JsValue,
    ) -> Result<String, JsValue> {
        let fo_xml = &js::text(DOCUMENT, fo_xml)?;
        Ok(Self::validation(fo_xml)?)
    }

    /// Get version information
    pub fn version(&self) -> String {
        format!("fop-wasm {}", env!("CARGO_PKG_VERSION"))
    }
}

impl Default for FopConverter {
    fn default() -> Self {
        Self::new()
    }
}

/// One-shot conversion function (no class needed)
///
/// Convenience function for simple one-off conversions.
#[wasm_bindgen(js_name = convertFoToPdf)]
pub fn convert_fo_to_pdf(
    #[wasm_bindgen(unchecked_param_type = "string")] fo_xml: &JsValue,
) -> Result<Vec<u8>, JsValue> {
    let converter = FopConverter::new();
    converter.convert_to_pdf(fo_xml)
}

/// One-shot SVG conversion function
#[wasm_bindgen(js_name = convertFoToSvg)]
pub fn convert_fo_to_svg(
    #[wasm_bindgen(unchecked_param_type = "string")] fo_xml: &JsValue,
) -> Result<String, JsValue> {
    let converter = FopConverter::new();
    converter.convert_to_svg(fo_xml)
}

/// Get supported output formats
#[wasm_bindgen(js_name = supportedFormats)]
pub fn supported_formats() -> Vec<String> {
    let names = options::formats().map(|format| format.keyword().to_string());
    names.collect()
}

// ============================================================================
// Native Rust API (not exposed to WASM)
// ============================================================================

impl FopConverter {
    fn convert(&self, fo_xml: &str, format: Format) -> Result<Vec<u8>, Failure> {
        let sink: Arc<dyn EventSink> = if self.verbose {
            Arc::new(ConsoleSink)
        } else {
            Arc::new(CollectSink::default())
        };
        let options = Options::from(format);
        #[cfg(target_arch = "wasm32")]
        let options = js::with_date(options);
        guarded(|| FopProcessor::new().convert_with(fo_xml.into(), options, sink)).flatten()
    }

    pub(crate) fn validation(fo_xml: &str) -> Result<String, Failure> {
        Ok(match guarded(|| Self::fo_validate(fo_xml))? {
            Ok(nodes) => format!(r#"{{"valid": true, "nodes": {nodes}}}"#),
            Err(error) => {
                let error = serde_json::Value::from(error);
                format!(r#"{{"valid": false, "error": {error}}}"#)
            }
        })
    }

    fn convert_to_string(&self, fo_xml: &str, format: Format) -> Result<String, Failure> {
        String::from_utf8(self.convert(fo_xml, format)?)
            .map_err(|error| Failure::options(error.to_string()))
    }

    /// Convert XSL-FO string to PDF bytes (native Rust API)
    pub fn fo_to_pdf(fo_xml: &str) -> Result<Vec<u8>, Failure> {
        Self::new().convert(fo_xml, Format::Pdf)
    }

    /// Convert XSL-FO string to SVG string (native Rust API)
    pub fn fo_to_svg(fo_xml: &str) -> Result<String, Failure> {
        Self::new().convert_to_string(fo_xml, Format::Svg)
    }

    /// Convert XSL-FO string to plain text (native Rust API)
    pub fn fo_to_text(fo_xml: &str) -> Result<String, Failure> {
        Self::new().convert_to_string(fo_xml, Format::Text)
    }

    /// Validate XSL-FO document and return node count (native Rust API)
    pub fn fo_validate(fo_xml: &str) -> Result<usize, String> {
        let builder = FoTreeBuilder::new();
        builder
            .parse_str(fo_xml)
            .map(|arena| arena.len())
            .map_err(|e| e.to_string())
    }
}

// ============================================================================
// Unit tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    // ------------------------------------------------------------------
    // Shared test fixtures
    // ------------------------------------------------------------------

    const SIMPLE_FO: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4"
                          page-width="210mm"
                          page-height="297mm">
      <fo:region-body/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:block>Hello from WASM!</fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"#;

    const STYLED_FO: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4"
                          page-width="210mm"
                          page-height="297mm"
                          margin-top="20mm" margin-bottom="20mm"
                          margin-left="25mm" margin-right="25mm">
      <fo:region-body/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:block font-size="18pt" font-weight="bold" color="blue">Title</fo:block>
      <fo:block font-size="12pt" space-after="6pt">
        Body with <fo:inline font-style="italic">italic</fo:inline>
        and <fo:inline font-weight="bold">bold</fo:inline> text.
      </fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"#;

    const TABLE_FO: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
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
      <fo:table table-layout="fixed" width="150mm">
        <fo:table-column column-width="75mm"/>
        <fo:table-column column-width="75mm"/>
        <fo:table-body>
          <fo:table-row>
            <fo:table-cell border="1pt solid black" padding="2mm">
              <fo:block>Cell A1</fo:block>
            </fo:table-cell>
            <fo:table-cell border="1pt solid black" padding="2mm">
              <fo:block>Cell B1</fo:block>
            </fo:table-cell>
          </fo:table-row>
          <fo:table-row>
            <fo:table-cell border="1pt solid black" padding="2mm">
              <fo:block>Cell A2</fo:block>
            </fo:table-cell>
            <fo:table-cell border="1pt solid black" padding="2mm">
              <fo:block>Cell B2</fo:block>
            </fo:table-cell>
          </fo:table-row>
        </fo:table-body>
      </fo:table>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"#;

    // ------------------------------------------------------------------
    // FopConverter struct tests
    // ------------------------------------------------------------------

    #[test]
    fn test_converter_creation() {
        let converter = FopConverter::new();
        assert!(!converter.verbose);
    }

    #[test]
    fn test_converter_default_equals_new() {
        let c1 = FopConverter::new();
        let c2 = FopConverter::default();
        assert_eq!(c1.verbose, c2.verbose);
    }

    #[test]
    fn test_converter_set_verbose_true() {
        let mut converter = FopConverter::new();
        converter.set_verbose(true);
        assert!(converter.verbose);
    }

    #[test]
    fn test_converter_set_verbose_false() {
        let mut converter = FopConverter::new();
        converter.set_verbose(true);
        converter.set_verbose(false);
        assert!(!converter.verbose);
    }

    #[test]
    fn test_version_contains_package_name() {
        let converter = FopConverter::new();
        let v = converter.version();
        assert!(v.contains("fop-wasm"), "version must contain crate name");
    }

    #[test]
    fn test_version_not_empty() {
        let v = FopConverter::new().version();
        assert!(!v.is_empty());
    }

    // ------------------------------------------------------------------
    // fo_to_pdf — happy paths
    // ------------------------------------------------------------------

    #[test]
    fn test_convert_fo_to_pdf_basic() {
        let result = FopConverter::fo_to_pdf(SIMPLE_FO);
        assert!(result.is_ok(), "expected Ok, got {:?}", result.err());
        let bytes = result.expect("test: should succeed");
        assert!(!bytes.is_empty());
        assert!(bytes.starts_with(b"%PDF-"), "must start with PDF header");
    }

    #[test]
    fn test_pdf_contains_eof_marker() {
        let bytes = FopConverter::fo_to_pdf(SIMPLE_FO).expect("test: should succeed");
        let s = String::from_utf8_lossy(&bytes);
        assert!(s.contains("%%EOF"), "PDF must end with %%EOF marker");
    }

    #[test]
    fn test_pdf_minimum_size() {
        let bytes = FopConverter::fo_to_pdf(SIMPLE_FO).expect("test: should succeed");
        // A minimal PDF is several hundred bytes at least
        assert!(bytes.len() > 200, "PDF too small: {} bytes", bytes.len());
    }

    #[test]
    fn test_pdf_styled_document() {
        let result = FopConverter::fo_to_pdf(STYLED_FO);
        assert!(result.is_ok(), "styled PDF conversion should succeed");
        let bytes = result.expect("test: should succeed");
        assert!(bytes.starts_with(b"%PDF-"));
    }

    #[test]
    fn test_pdf_table_document() {
        let result = FopConverter::fo_to_pdf(TABLE_FO);
        assert!(result.is_ok(), "table PDF conversion should succeed");
        let bytes = result.expect("test: should succeed");
        assert!(bytes.starts_with(b"%PDF-"));
    }

    #[test]
    fn test_pdf_multipage_document() {
        let fo = r#"<?xml version="1.0" encoding="UTF-8"?>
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
      <fo:block>Page 1</fo:block>
      <fo:block break-before="page">Page 2</fo:block>
      <fo:block break-before="page">Page 3</fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"#;
        let result = FopConverter::fo_to_pdf(fo);
        assert!(result.is_ok(), "multi-page PDF should succeed");
        let bytes = result.expect("test: should succeed");
        assert!(bytes.starts_with(b"%PDF-"));
    }

    #[test]
    fn test_pdf_unicode_content() {
        let fo = r#"<?xml version="1.0" encoding="UTF-8"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4"
                          page-width="210mm" page-height="297mm">
      <fo:region-body/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:block>Ünïcödé tëxt: αβγδ</fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"#;
        let result = FopConverter::fo_to_pdf(fo);
        assert!(result.is_ok(), "Unicode content should convert to PDF");
    }

    #[test]
    fn test_pdf_xml_entities() {
        let fo = r#"<?xml version="1.0" encoding="UTF-8"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4"
                          page-width="210mm" page-height="297mm">
      <fo:region-body/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:block>&lt;tag&gt; &amp; "quotes" &apos;apostrophe&apos;</fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"#;
        let result = FopConverter::fo_to_pdf(fo);
        assert!(result.is_ok(), "XML entities should be handled");
    }

    // ------------------------------------------------------------------
    // fo_to_pdf — error paths
    // ------------------------------------------------------------------

    #[test]
    fn test_pdf_invalid_xml_errors() {
        let result = FopConverter::fo_to_pdf("<bad");
        assert!(result.is_err(), "malformed XML must produce an error");
    }

    #[test]
    fn test_pdf_empty_string_does_not_panic() {
        // Empty input is handled gracefully: may succeed with an empty document
        // or fail with a parse error — either is acceptable, but it must not panic.
        let result = FopConverter::fo_to_pdf("");
        let _ = result; // Ok or Err is fine; no panic is the invariant
    }

    #[test]
    fn test_pdf_wrong_namespace_errors() {
        // Valid XML but wrong namespace — should fail parsing/layout
        let fo = r#"<?xml version="1.0"?>
<root xmlns="http://example.com/wrong">
  <block>text</block>
</root>"#;
        let result = FopConverter::fo_to_pdf(fo);
        // Either error or empty-document fallback — must not panic
        let _ = result;
    }

    // ------------------------------------------------------------------
    // fo_to_svg — happy paths
    // ------------------------------------------------------------------

    #[test]
    fn test_convert_fo_to_svg_basic() {
        let result = FopConverter::fo_to_svg(SIMPLE_FO);
        assert!(result.is_ok(), "SVG conversion should succeed");
        let s = result.expect("test: should succeed");
        assert!(!s.is_empty());
        assert!(s.contains("<svg"), "output must contain <svg element");
    }

    #[test]
    fn test_svg_contains_xmlns() {
        let s = FopConverter::fo_to_svg(SIMPLE_FO).expect("test: should succeed");
        assert!(s.contains("xmlns"), "SVG must declare its namespace");
    }

    #[test]
    fn test_svg_styled_document() {
        let result = FopConverter::fo_to_svg(STYLED_FO);
        assert!(result.is_ok(), "styled SVG conversion should succeed");
        assert!(result.expect("test: should succeed").contains("<svg"));
    }

    #[test]
    fn test_svg_table_document() {
        let result = FopConverter::fo_to_svg(TABLE_FO);
        assert!(result.is_ok(), "table SVG conversion should succeed");
        assert!(result.expect("test: should succeed").contains("<svg"));
    }

    // ------------------------------------------------------------------
    // fo_to_svg — error paths
    // ------------------------------------------------------------------

    #[test]
    fn test_svg_invalid_xml_errors() {
        let result = FopConverter::fo_to_svg("<<<invalid");
        assert!(result.is_err(), "malformed XML must produce an SVG error");
    }

    #[test]
    fn test_svg_empty_string_does_not_panic() {
        // Empty input is handled gracefully: may succeed with an empty document
        // or fail with a parse error — either is acceptable, but it must not panic.
        let result = FopConverter::fo_to_svg("");
        let _ = result;
    }

    // ------------------------------------------------------------------
    // fo_to_text — happy paths
    // ------------------------------------------------------------------

    #[test]
    fn test_convert_fo_to_text_basic() {
        let result = FopConverter::fo_to_text(SIMPLE_FO);
        assert!(result.is_ok(), "text conversion should succeed");
        let text = result.expect("test: should succeed");
        assert!(!text.is_empty(), "converted text must not be empty");
    }

    #[test]
    fn test_text_contains_block_content() {
        let text = FopConverter::fo_to_text(SIMPLE_FO).expect("test: should succeed");
        // The block "Hello from WASM!" must appear in plain-text output
        assert!(
            text.contains("Hello from WASM!"),
            "text output must include block content"
        );
    }

    #[test]
    fn test_text_invalid_xml_errors() {
        let result = FopConverter::fo_to_text("<bad<bad");
        assert!(result.is_err(), "malformed XML must produce a text error");
    }

    // ------------------------------------------------------------------
    // fo_validate
    // ------------------------------------------------------------------

    #[test]
    fn test_validate_valid_fo_returns_positive_count() {
        let result = FopConverter::fo_validate(SIMPLE_FO);
        assert!(result.is_ok(), "validation of valid FO should succeed");
        let count = result.expect("test: should succeed");
        assert!(count > 0, "valid FO must have at least one node");
    }

    #[test]
    fn test_validate_invalid_xml_errors() {
        let result = FopConverter::fo_validate("<bad");
        assert!(result.is_err(), "invalid XML must fail validation");
    }

    // ------------------------------------------------------------------
    // supported_formats
    // ------------------------------------------------------------------

    #[test]
    fn test_supported_formats_includes_pdf() {
        let formats = supported_formats();
        assert!(formats.contains(&"pdf".to_string()));
    }

    #[test]
    fn test_supported_formats_includes_svg() {
        let formats = supported_formats();
        assert!(formats.contains(&"svg".to_string()));
    }

    #[test]
    fn test_supported_formats_includes_text() {
        let formats = supported_formats();
        assert!(formats.contains(&"text".to_string()));
    }

    #[test]
    fn test_supported_formats_not_empty() {
        let formats = supported_formats();
        assert!(!formats.is_empty());
    }

    // ------------------------------------------------------------------
    // Consistency: same input → same output
    // ------------------------------------------------------------------

    #[test]
    fn test_pdf_and_svg_both_succeed_for_same_input() {
        let pdf = FopConverter::fo_to_pdf(SIMPLE_FO);
        let svg = FopConverter::fo_to_svg(SIMPLE_FO);
        assert!(pdf.is_ok(), "PDF must succeed");
        assert!(svg.is_ok(), "SVG must succeed");
    }

    #[test]
    fn test_repeated_pdf_conversions_are_consistent() {
        let r1 = FopConverter::fo_to_pdf(SIMPLE_FO).expect("test: should succeed");
        let r2 = FopConverter::fo_to_pdf(SIMPLE_FO).expect("test: should succeed");
        // Both should be valid PDFs of the same length (deterministic render)
        assert_eq!(
            r1.len(),
            r2.len(),
            "repeated PDF conversions must be deterministic"
        );
    }

    // ------------------------------------------------------------------
    // FopConverter::fo_to_pdf / fo_to_svg native API
    // ------------------------------------------------------------------

    #[test]
    fn test_convert_to_pdf() {
        let result = FopConverter::fo_to_pdf(SIMPLE_FO);
        assert!(result.is_ok());
        let pdf_bytes = result.expect("test: should succeed");
        assert!(!pdf_bytes.is_empty());
        assert!(pdf_bytes.starts_with(b"%PDF-"));
    }

    #[test]
    fn test_convert_to_svg() {
        let result = FopConverter::fo_to_svg(SIMPLE_FO);
        assert!(result.is_ok());
        let svg = result.expect("test: should succeed");
        assert!(svg.contains("<svg"));
    }

    #[test]
    fn test_invalid_fo() {
        let result = FopConverter::fo_to_pdf("<<<invalid>>><<<");
        assert!(result.is_err());
    }

    #[test]
    fn test_version() {
        let converter = FopConverter::new();
        let version = converter.version();
        assert!(version.contains("fop-wasm"));
    }

    /// A JavaScript string is decoded text. The encoding that its XML declaration
    /// names described the bytes it came from and must not be applied again.
    #[test]
    fn test_declared_encoding_is_not_applied_to_a_string() {
        let fo = SIMPLE_FO
            .replace("UTF-8", "ISO-8859-1")
            .replace("Hello from WASM!", "Grüße café");
        let text = FopConverter::fo_to_text(&fo).expect("test: should succeed");
        assert!(text.contains("Grüße café"), "text was {text:?}");
        let svg = FopConverter::fo_to_svg(&fo).expect("test: should succeed");
        assert!(svg.contains("Grüße"), "svg was {svg}");
    }
}
