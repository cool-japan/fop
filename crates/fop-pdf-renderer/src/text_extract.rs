//! PDF text extraction
//!
//! Walks a PDF content stream and extracts human-readable text without
//! rasterizing anything. The text of form XObjects comes where they are painted.  Best-effort: PDFs with obfuscated encodings or
//! missing ToUnicode CMaps may contain '?' placeholders.

use crate::content::{Operation, Token, Tokenizer, MAX_FORM_DEPTH};
use crate::diagnostics::{printable, Diagnostic, Diagnostics};
use crate::error::{PdfRenderError, Result};
use crate::font::{FontCache, LoadedFont};
use crate::parser::{PdfDictionary, PdfDocument, PdfPage};
use crate::text::decode_string_to_cids;
use std::sync::Arc;

/// Threshold for treating vertical movement as a line break (in text-space
/// units)
const V_MOVE_NEWLINE_THRESHOLD: f32 = 0.5;

/// Gap in a `TJ` array, in thousandths of the font size, from which it stands
/// for a space if the font has no width for one. A space is usually 250 to 330.
const DEFAULT_SPACE_WIDTH: f32 = 300.0;

/// Largest number of code points extracted from one page
const MAX_TEXT_CHARS: usize = 100_000_000;

/// The part of the graphics state that text extraction needs
#[derive(Clone, Default)]
struct State {
    /// `None` before the first `Tf` or if the resource is missing
    font: Option<Arc<LoadedFont>>,
    /// Leading value for `T*`
    leading: f32,
}

/// Walks a PDF content stream and collects its text, visible or not.
///
/// The same extractor can be used for several pages of the same document.
pub struct TextExtractor<'a> {
    doc: &'a PdfDocument,
}

impl<'a> TextExtractor<'a> {
    /// Create a new extractor bound to the given document.
    pub fn new(doc: &'a PdfDocument) -> Self {
        Self { doc }
    }

    /// Extract the text of `page` and report what could not be read.
    ///
    /// `Td`/`TD`/`T*` operators that represent a significant vertical
    /// movement insert a `\n` into the output heuristically. A wide gap within
    /// a `TJ` array inserts a space.
    pub fn extract_with_diagnostics(
        &mut self,
        page: &PdfPage,
    ) -> Result<(String, Vec<Diagnostic>)> {
        let diagnostics = Diagnostics::continuing(&page.diagnostics);
        let text = PageExtractor {
            doc: self.doc,
            resources: &page.resources,
            diagnostics: &diagnostics,
            // Resource names are only valid within a page.
            fonts: FontCache::default(),
            state: State::default(),
            saved: Vec::new(),
            line_f: None,
            out: String::new(),
            chars_left: MAX_TEXT_CHARS,
            pending_space: false,
            operators_left: self.doc.limits().max_operators,
            form_bytes_left: self.doc.limits().max_decoded_stream_bytes,
            open_forms: Vec::new(),
        }
        .extract(&page.content)?;
        Ok((text, diagnostics.into_vec()))
    }
}

struct PageExtractor<'a> {
    doc: &'a PdfDocument,
    resources: &'a PdfDictionary,
    diagnostics: &'a Diagnostics,
    fonts: FontCache,
    state: State,
    saved: Vec<State>,
    /// Vertical position set by the last `Tm` of this text object
    line_f: Option<f32>,
    out: String,
    chars_left: usize,
    /// A gap was found; it becomes a space if text without one follows.
    pending_space: bool,
    /// For the page and all of its forms
    operators_left: u64,
    form_bytes_left: usize,
    /// The forms around the current content, by the address of their dictionary
    open_forms: Vec<usize>,
}

impl<'a> PageExtractor<'a> {
    fn extract(mut self, content: &[u8]) -> Result<String> {
        self.run(content)?;
        Ok(self.out)
    }

    fn run(&mut self, content: &[u8]) -> Result<()> {
        let limits = self.doc.limits();
        let mut tokenizer = Tokenizer::new(content);
        while let Some(operation) = tokenizer.next_operation() {
            self.operators_left = self.operators_left.checked_sub(1).ok_or_else(|| {
                PdfRenderError::LimitExceeded(format!(
                    "a page has more than {} operators",
                    limits.max_operators
                ))
            })?;
            if operation.has_valid_operands() {
                self.execute(&operation)?;
            } else {
                self.diagnostics.malformed(format!(
                    "operator {} is ignored: its operands are missing or invalid",
                    printable(&operation.operator)
                ));
            }
        }
        tokenizer.report_problems(self.diagnostics);
        Ok(())
    }

    fn execute(&mut self, operation: &Operation) -> Result<()> {
        match operation.operator.as_str() {
            "q" => {
                if self.saved.len() >= self.doc.limits().max_graphics_state_depth {
                    return Err(PdfRenderError::LimitExceeded(
                        "q operators are nested too deeply".to_string(),
                    ));
                }
                self.saved.push(self.state.clone());
            }
            "Q" => match self.saved.pop() {
                Some(state) => self.state = state,
                None => self.diagnostics.malformed("Q without a matching q"),
            },

            "BT" => self.line_f = None,
            "Tf" => {
                self.state.font =
                    self.fonts
                        .get(self.doc, self.resources, operation.name(), self.diagnostics)?;
            }
            "TL" => [self.state.leading] = operation.numbers(),

            // ---- Text positioning: detect vertical moves ----
            "Td" | "TD" => {
                let [_, ty] = operation.numbers();
                if operation.operator == "TD" {
                    self.state.leading = -ty;
                }
                self.move_vertically(ty);
            }
            "Tm" => {
                let [f] = operation.numbers();
                if let Some(previous) = self.line_f {
                    self.move_vertically(f - previous);
                }
                self.line_f = Some(f);
            }
            "T*" => self.move_vertically(-self.state.leading),

            // ---- Text showing ----
            "Tj" => self.show(operation.string())?,
            "'" | "\"" => {
                self.move_vertically(-self.state.leading);
                self.show(operation.string())?;
            }
            "TJ" => {
                let space = self
                    .state
                    .font
                    .as_ref()
                    .filter(|font| !font.is_composite())
                    .map(|font| font.advance_width(u32::from(b' ')))
                    .filter(|&width| width > 0.0)
                    .unwrap_or(DEFAULT_SPACE_WIDTH);
                for item in operation.array() {
                    match item {
                        Token::StringBytes(bytes) => self.show(bytes)?,
                        // A negative number moves to the right.
                        Token::Number(n) if -(*n as f32) > space * 0.6 => {
                            self.pending_space = true;
                        }
                        _ => {}
                    }
                }
                self.pending_space = false;
            }

            "Do" => self.extract_form(operation.name())?,
            // Everything else does not concern text.
            _ => {}
        }
        Ok(())
    }

    /// The text of a form XObject; images have none.
    fn extract_form(&mut self, name: &str) -> Result<()> {
        let doc: &'a PdfDocument = self.doc;
        let Some((dict, raw)) = doc.get_xobject(self.resources, name) else {
            return Ok(());
        };
        if doc.objects().name(dict, "Subtype") != Some("Form") {
            return Ok(());
        }
        let key = std::ptr::from_ref(dict) as usize;
        if self.open_forms.contains(&key) {
            self.diagnostics
                .malformed(format!("form {} contains itself", printable(name)));
            return Ok(());
        }
        if self.open_forms.len() >= MAX_FORM_DEPTH {
            return Err(PdfRenderError::LimitExceeded(format!(
                "forms are nested deeper than {MAX_FORM_DEPTH}"
            )));
        }
        let content = match doc.decode_stream_data(dict, raw) {
            Ok(content) => content,
            Err(e @ PdfRenderError::LimitExceeded(_)) => return Err(e),
            Err(e) => {
                self.diagnostics
                    .malformed(format!("form {} cannot be read: {e}", printable(name)));
                return Ok(());
            }
        };
        let left = self
            .form_bytes_left
            .checked_sub(content.len().max(raw.len()));
        self.form_bytes_left = left.ok_or_else(|| {
            PdfRenderError::LimitExceeded("the forms of a page are too large".to_string())
        })?;
        let resources = doc.objects().dict(dict, "Resources");
        let resources = resources.unwrap_or(self.resources);
        let resources = std::mem::replace(&mut self.resources, resources);
        let (state, line_f) = (self.state.clone(), self.line_f.take());
        let saved = std::mem::take(&mut self.saved);
        self.open_forms.push(key);
        self.run(&content)?;
        self.open_forms.pop();
        (self.state, self.saved, self.line_f) = (state, saved, line_f);
        self.resources = resources;
        Ok(())
    }

    fn move_vertically(&mut self, distance: f32) {
        if distance.abs() > V_MOVE_NEWLINE_THRESHOLD {
            self.out.push('\n');
        }
    }

    /// Decode `bytes` through the current font (if any) and append the text.
    fn show(&mut self, bytes: &[u8]) -> Result<()> {
        let font = self.state.font.clone();
        let is_composite = font.as_ref().is_some_and(|font| font.is_composite());
        for cid in decode_string_to_cids(bytes, is_composite) {
            let text = self.text_of(font.as_deref(), cid);
            if self.pending_space {
                self.pending_space = false;
                if !text.starts_with(' ') && !self.out.ends_with([' ', '\n']) {
                    self.out.push(' ');
                }
            }
            // One code can stand for a long string, so count what it yields.
            self.chars_left = self.chars_left.checked_sub(text.len()).ok_or_else(|| {
                PdfRenderError::LimitExceeded("a page has too much text".to_string())
            })?;
            self.out.push_str(&text);
        }
        Ok(())
    }

    /// Text for a character code.
    ///
    /// 1. ToUnicode CMap, or else the encoding of a simple font
    /// 2. No font, or a code that the encoding leaves undefined: Latin-1
    /// 3. '?' if nothing is known; this is reported
    fn text_of(&self, font: Option<&LoadedFont>, cid: u32) -> String {
        if let Some(font) = font {
            if let Some(text) = font.text(cid) {
                // Control characters of a simple font without ToUnicode
                if cid >= 0x20 || font.cid_to_text(cid).is_some() {
                    if font.cid_to_text(cid).is_none() && font.is_guessed(cid) {
                        self.diagnostics.unsupported(format!(
                            "encoding of font {} beyond ASCII; characters may be wrong",
                            printable(&font.base_font)
                        ));
                    }
                    return text;
                }
            }
            self.diagnostics.font(format!(
                "font {} has no Unicode value for a character",
                printable(&font.base_font)
            ));
            if font.is_composite() {
                return "?".to_string();
            }
        }
        match char::from_u32(cid) {
            Some(character) if cid >= 0x20 => character.to_string(),
            _ => "?".to_string(),
        }
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::PdfDocument;

    // -----------------------------------------------------------------------
    // Helpers shared by tests
    // -----------------------------------------------------------------------

    /// Build a minimal 1-page PDF whose content stream is `content`.
    /// If `font_dict_entry` is Some, it is inserted into the Resources/Font dict:
    ///   e.g. `"/F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>"`
    fn build_pdf_with_content_and_font(content: &[u8], font_dict_entry: Option<&str>) -> Vec<u8> {
        let mut out: Vec<u8> = Vec::new();
        out.extend_from_slice(b"%PDF-1.4\n");

        // Object 1: Catalog
        let o1 = out.len();
        out.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");

        // Object 2: Pages
        let o2 = out.len();
        out.extend_from_slice(b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n");

        // Object 4: Content stream
        let stream_hdr = format!("4 0 obj\n<< /Length {} >>\nstream\n", content.len());
        let o4 = out.len();
        out.extend_from_slice(stream_hdr.as_bytes());
        out.extend_from_slice(content);
        out.extend_from_slice(b"\nendstream\nendobj\n");

        // Object 3: Page — includes Resources/Font if requested
        let o3 = out.len();
        let resources_str = if let Some(font_entry) = font_dict_entry {
            format!("/Resources << /Font << {} >> >>", font_entry)
        } else {
            String::new()
        };
        let page_dict = format!(
            "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R {} >>\nendobj\n",
            resources_str
        );
        out.extend_from_slice(page_dict.as_bytes());

        let xref_pos = out.len();
        out.extend_from_slice(b"xref\n0 5\n");
        out.extend_from_slice(b"0000000000 65535 f \n");
        out.extend_from_slice(format!("{:010} 00000 n \n", o1).as_bytes());
        out.extend_from_slice(format!("{:010} 00000 n \n", o2).as_bytes());
        out.extend_from_slice(format!("{:010} 00000 n \n", o3).as_bytes());
        out.extend_from_slice(format!("{:010} 00000 n \n", o4).as_bytes());
        out.extend_from_slice(b"trailer\n<< /Size 5 /Root 1 0 R >>\n");
        out.extend_from_slice(b"startxref\n");
        out.extend_from_slice(format!("{}\n", xref_pos).as_bytes());
        out.extend_from_slice(b"%%EOF\n");
        out
    }

    fn extract_from_content(content: &[u8], font_entry: Option<&str>) -> String {
        let pdf = build_pdf_with_content_and_font(content, font_entry);
        let doc = PdfDocument::from_bytes(&pdf).expect("parse PDF");
        let page = doc.get_page(0).expect("get page 0");
        let mut extractor = TextExtractor::new(&doc);
        extractor
            .extract_with_diagnostics(&page)
            .expect("test: text")
            .0
    }

    // -----------------------------------------------------------------------
    // Test: empty content stream returns ""
    // -----------------------------------------------------------------------

    #[test]
    fn test_extract_text_returns_empty_for_blank_page() {
        let text = extract_from_content(b"", None);
        assert!(
            text.is_empty(),
            "blank page should produce empty string, got {:?}",
            text
        );
    }

    // -----------------------------------------------------------------------
    // Test: BT/ET with no text operators returns ""
    // -----------------------------------------------------------------------

    #[test]
    fn test_extract_text_bt_et_only_returns_empty() {
        let text = extract_from_content(b"BT ET", None);
        assert!(
            text.is_empty(),
            "BT/ET without Tf/Tj should be empty, got {:?}",
            text
        );
    }

    // -----------------------------------------------------------------------
    // Test: Tj with WinAnsi font — basic ASCII round-trip
    // -----------------------------------------------------------------------

    #[test]
    fn test_extract_text_tj_winанsi_font() {
        // (Hello) Tj — using WinAnsi fallback (no ToUnicode CMap)
        let content = b"BT /F1 12 Tf (Hello) Tj ET";
        let font_entry = "/F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>";
        let text = extract_from_content(content, Some(font_entry));
        assert!(
            text.contains("Hello"),
            "Expected 'Hello' in text, got {:?}",
            text
        );
    }

    // -----------------------------------------------------------------------
    // Test: TJ array handling — strings extracted, integer kerning skipped
    // -----------------------------------------------------------------------

    #[test]
    fn test_extract_text_from_tj_array() {
        // [(He) -20 (ll) 10 (o)] TJ
        // The tokenizer flattens this to b"Hello" before the TJ operator fires.
        let content = b"BT /F1 12 Tf [(He) -20 (ll) 10 (o)] TJ ET";
        let font_entry = "/F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>";
        let text = extract_from_content(content, Some(font_entry));
        assert!(
            text.contains("Hello"),
            "TJ array should decode to 'Hello', got {:?}",
            text
        );
    }

    // -----------------------------------------------------------------------
    // Test: apostrophe operator (T* + Tj)
    // -----------------------------------------------------------------------

    #[test]
    fn test_extract_text_apostrophe_operator() {
        // ' is T* then Tj — with leading=14 it should insert a newline
        let content = b"BT /F1 12 Tf 14 TL (First) Tj (Second) ' ET";
        let font_entry = "/F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>";
        let text = extract_from_content(content, Some(font_entry));
        assert!(
            text.contains("First") && text.contains("Second"),
            "' operator: expected both strings in output, got {:?}",
            text
        );
    }

    // -----------------------------------------------------------------------
    // Test: missing ToUnicode CMap — graceful fallback, no panic
    // -----------------------------------------------------------------------

    #[test]
    fn test_extract_text_handles_missing_to_unicode() {
        // Font with no ToUnicode CMap.  Bytes 0x48='H', 0x69='i' → ASCII.
        let content = b"BT /F1 12 Tf (Hi) Tj ET";
        let font_entry = "/F1 << /Type /Font /Subtype /Type1 /BaseFont /Courier >>";
        // Must not panic; should return best-effort text
        let result = {
            let pdf = build_pdf_with_content_and_font(content, Some(font_entry));
            let doc = PdfDocument::from_bytes(&pdf).expect("parse");
            let page = doc.get_page(0).expect("page");
            let mut ex = TextExtractor::new(&doc);
            ex.extract_with_diagnostics(&page).map(|(text, _)| text)
        };
        assert!(result.is_ok(), "should not error on missing ToUnicode");
        let text = result.expect("extract_page");
        // 'H' (0x48) and 'i' (0x69) are printable ASCII — fallback should work
        assert!(
            text.contains('H') && text.contains('i'),
            "WinAnsi fallback: expected 'Hi', got {:?}",
            text
        );
    }

    // -----------------------------------------------------------------------
    // Test: composite (Type0) font with no ToUnicode emits '?'
    // -----------------------------------------------------------------------

    #[test]
    fn test_extract_text_type0_no_to_unicode_emits_question_marks() {
        // Two 2-byte CIDs → two '?' because no ToUnicode
        let content = b"BT /F1 12 Tf <00410042> Tj ET";
        let font_entry = "/F1 << /Type /Font /Subtype /Type0 /BaseFont /HiraginoSans /Encoding /Identity-H /DescendantFonts [<< /Type /Font /Subtype /CIDFontType2 /BaseFont /HiraginoSans >>] >>";
        let text = extract_from_content(content, Some(font_entry));
        // Each 2-byte CID with no ToUnicode → '?'
        assert!(
            text.chars().all(|c| c == '?'),
            "Type0 without ToUnicode should emit only '?', got {:?}",
            text
        );
        assert_eq!(text.len(), 2, "Two CIDs should give two '?' chars");
    }

    // -----------------------------------------------------------------------
    // Test: Td vertical movement inserts newline
    // -----------------------------------------------------------------------

    #[test]
    fn test_extract_text_td_vertical_inserts_newline() {
        // 0 -14 Td moves down — should insert '\n' heuristically
        let content = b"BT /F1 12 Tf (Line1) Tj 0 -14 Td (Line2) Tj ET";
        let font_entry = "/F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>";
        let text = extract_from_content(content, Some(font_entry));
        assert!(
            text.contains("Line1") && text.contains("Line2"),
            "expected both lines, got {:?}",
            text
        );
        assert!(
            text.contains('\n'),
            "Td with ty=-14 should insert newline, got {:?}",
            text
        );
    }

    // -----------------------------------------------------------------------
    // Test: horizontal-only Td does NOT insert newline
    // -----------------------------------------------------------------------

    #[test]
    fn test_extract_text_horizontal_td_no_newline() {
        // 10 0 Td — only horizontal movement, no newline expected
        let content = b"BT /F1 12 Tf (A) Tj 10 0 Td (B) Tj ET";
        let font_entry = "/F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>";
        let text = extract_from_content(content, Some(font_entry));
        assert!(
            !text.contains('\n'),
            "horizontal Td should not insert newline, got {:?}",
            text
        );
        assert!(
            text.contains('A') && text.contains('B'),
            "expected both chars, got {:?}",
            text
        );
    }

    // -----------------------------------------------------------------------
    // Test: non-text content (path operators) does not pollute text output
    // -----------------------------------------------------------------------

    #[test]
    fn test_extract_text_ignores_path_operators() {
        let content = b"0 0 0 rg 10 10 100 100 re f BT /F1 12 Tf (OK) Tj ET";
        let font_entry = "/F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>";
        let text = extract_from_content(content, Some(font_entry));
        assert_eq!(
            text, "OK",
            "path operators should not appear in text output, got {:?}",
            text
        );
    }

    // -----------------------------------------------------------------------
    // Test: no font set — bytes decoded via WinAnsi fallback
    // -----------------------------------------------------------------------

    #[test]
    fn test_extract_text_no_font_winанsi_fallback() {
        // No Tf — still should not panic, return Latin-1 decoded chars
        let content = b"BT (Hi) Tj ET";
        let text = extract_from_content(content, None);
        // 'H' = 0x48, 'i' = 0x69 — WinAnsi fallback
        assert!(
            text.contains('H') && text.contains('i'),
            "no-font fallback: expected 'Hi', got {:?}",
            text
        );
    }
}
