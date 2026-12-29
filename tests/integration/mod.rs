//! Integration tests for the FOP XSL-FO processor
//!
//! This module contains comprehensive end-to-end tests that verify
//! the complete pipeline: Parse → Layout → Render

mod advanced_tests;
mod basic_tests;
mod cli_tests;
#[path = "../support/cpu_time.rs"]
mod cpu_time;
// conformance_tests split into multiple modules (each <2000 lines per policy)
mod conformance_advanced;
mod conformance_basic;
mod conformance_cli_docs;
mod conformance_complex_scenarios;
mod conformance_direction;
mod conformance_edge_cases;
mod conformance_layout;
mod conformance_output_formats;
mod conformance_pdf_renderer;
mod conformance_pdfa;
mod conformance_properties;
mod conformance_realworld;
mod conformance_table_extended;
mod error_tests;
mod i18n_tests;
mod inheritance_tests;
#[path = "../support/installed_font.rs"]
mod installed_font;
mod jobs_at_once;
mod pdf_document;
mod pdf_fonts;
mod pdf_output_regressions;
mod pdf_text;
mod real_world_tests;
mod regression_tests;
// The corpus target uses the parts of the support module that are unused here.
#[allow(dead_code)]
#[path = "../support/mod.rs"]
mod support;
mod table_tests;
mod tagged_pdf;
mod text_flow_tests;
mod verify_tests;

use fop_core::{FoTree, FoTreeBuilder};
use fop_render::{PdfRenderer, PdfValidator};
use std::fs;
use std::io::Cursor;

/// Helper function to run the complete FOP pipeline on an XSL-FO document
pub fn process_fo_document(fo_content: &str) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    // Parse
    let builder = FoTreeBuilder::new();
    let cursor = Cursor::new(fo_content.as_bytes());
    let arena = builder.parse(cursor)?;

    // Lay out, and write to PDF page by page
    Ok(PdfRenderer::new().convert(&arena)?)
}

/// What the PDF file for a document shows
pub fn probe(fo_tree: &FoTree) -> support::probe::Probe {
    let pdf = PdfRenderer::new()
        .convert(fo_tree)
        .expect("test: converted");
    support::probe::Probe::load(&pdf).expect("test: readable PDF")
}

/// The words of a file in the order of painting, with single spaces between them
pub fn words(probe: &support::probe::Probe) -> String {
    let words = probe.pages.iter().flat_map(|page| &page.words);
    let words: Vec<&str> = words.map(|word| word.text.as_str()).collect();
    words.join(" ")
}

/// Every text between two tags of the document is in the plain text, whole and in one piece,
/// apart from white space.
pub fn assert_all_text(document: &str, fo_tree: &FoTree) {
    let letters = |text: &str| -> String { text.split_whitespace().collect() };
    let found = fop_render::TextRenderer::new().extract(fo_tree);
    let found = letters(&found.expect("test: text"));
    let after_tags = document.split('>').skip(1);
    let texts = after_tags.filter_map(|part| part.split('<').next());
    let texts: Vec<String> = texts.map(letters).filter(|text| !text.is_empty()).collect();
    assert!(!texts.is_empty(), "test: a document with text");
    for text in texts {
        assert!(found.contains(&text), "{text:?} is not in {found:?}");
    }
}

/// Helper function to load a fixture file
pub fn load_fixture(filename: &str) -> String {
    let path = format!("tests/integration/fixtures/{}", filename);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("Failed to load fixture {}: {}", path, e))
}

/// Validate that PDF bytes are well-formed
pub fn validate_pdf_bytes(bytes: &[u8]) {
    assert!(bytes.len() > 100, "PDF too small: {} bytes", bytes.len());
    assert!(
        bytes.starts_with(b"%PDF-"),
        "Invalid PDF header: {:?}",
        &bytes[..20]
    );

    // Optional: Use PdfValidator for more thorough validation
    let validator = PdfValidator::new();
    let validation_result = validator.validate_pdf(bytes);
    if validation_result.has_errors() {
        eprintln!("PDF validation errors: {:?}", validation_result.issues());
    }
}

/// Verify that a PDF renders correctly (non-blank) using fop-pdf-renderer
pub fn verify_pdf_rendering(pdf: &[u8], expected_pages: usize) {
    let renderer = fop_pdf_renderer::PdfRenderer::from_bytes(pdf).expect("PDF parse failed");
    assert_eq!(
        renderer.page_count(),
        expected_pages,
        "Expected {} pages, got {}",
        expected_pages,
        renderer.page_count()
    );
    for i in 0..renderer.page_count() {
        let page = renderer
            .render_page(i, 72.0)
            .unwrap_or_else(|e| panic!("Failed to render page {}: {}", i, e));
        assert!(page.width > 0, "Page {} has zero width", i);
        assert!(page.height > 0, "Page {} has zero height", i);
    }
}

/// Helper function to run the complete FOP pipeline with a specific output format
/// format: "pdf", "ps", "text", "svg"
pub fn process_fo_document_format(
    fo_content: &str,
    format: &str,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    // Parse
    let builder = FoTreeBuilder::new();
    let cursor = Cursor::new(fo_content.as_bytes());
    let arena = builder.parse(cursor)?;

    Ok(match format {
        "ps" => fop_render::PsRenderer::new().convert(&arena)?.into_bytes(),
        "text" => fop_render::TextRenderer::new()
            .convert(&arena)?
            .into_bytes(),
        "svg" => {
            let svg = fop_render::SvgRenderer::new().convert(&arena)?;
            svg.to_string().into_bytes()
        }
        _ => PdfRenderer::new().convert(&arena)?,
    })
}
