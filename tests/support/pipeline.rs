//! Runs FO documents through FOP and exposes the result to assertions.

use super::content::{interpret_page, Painted, TextRun};
use super::object::Document;
use fop_core::FoTreeBuilder;
use fop_layout::layout::StreamingLayoutEngine;
use fop_layout::LayoutEngine;
use fop_render::pdf::StreamingPdfRenderer;
use fop_render::PdfRenderer;
use std::io::Cursor;

/// The standard pipeline; the error names the stage that failed.
pub fn convert(fo: &str) -> Result<Vec<u8>, String> {
    let arena = FoTreeBuilder::new()
        .parse(Cursor::new(fo.as_bytes()))
        .map_err(|e| format!("parse: {e}"))?;
    let tree = LayoutEngine::new()
        .layout(&arena)
        .map_err(|e| format!("layout: {e}"))?;
    PdfRenderer::new()
        .render_with_fo(&tree, &arena)
        .and_then(|document| document.to_bytes())
        .map_err(|e| format!("render: {e}"))
}

pub fn standard_pdf(fo: &str) -> Vec<u8> {
    convert(fo).expect("test: standard pipeline")
}

pub fn streaming_pdf(fo: &str) -> Vec<u8> {
    let arena = FoTreeBuilder::new()
        .parse(Cursor::new(fo.as_bytes()))
        .expect("test: parse");
    let engine = StreamingLayoutEngine::new();
    let mut renderer = StreamingPdfRenderer::new();
    for page in engine.layout_streaming(&arena) {
        renderer
            .add_page(&page.expect("test: layout page"))
            .expect("test: render page");
    }
    renderer.to_bytes().expect("test: serialize")
}

/// Run `check` against the output of both pipelines.
pub fn for_both(fo: &str, mut check: impl FnMut(&str, &[u8])) {
    check("standard", &standard_pdf(fo));
    check("streaming", &streaming_pdf(fo));
}

/// The decoded content stream of every page, in page order.
pub fn page_streams(pdf: &[u8]) -> Vec<Vec<u8>> {
    let document = Document::load(pdf).expect("test: read PDF");
    let pages = document.pages().expect("test: page tree");
    pages
        .iter()
        .map(|p| document.page_content(p).expect("test: page content"))
        .collect()
}

pub fn painted_pages(pdf: &[u8]) -> Vec<Vec<Painted>> {
    let document = Document::load(pdf).expect("test: read PDF");
    let pages = document.pages().expect("test: page tree");
    pages
        .iter()
        .enumerate()
        .map(|(i, p)| interpret_page(&document, i, p).expect("test: interpret page"))
        .collect()
}

pub fn text_runs(pdf: &[u8]) -> Vec<TextRun> {
    painted_pages(pdf)
        .concat()
        .into_iter()
        .filter_map(|op| match op {
            Painted::Text(run) => Some(run),
            _ => None,
        })
        .collect()
}

/// The only run containing `needle`.
pub fn run<'a>(runs: &'a [TextRun], needle: &str) -> &'a TextRun {
    let hits: Vec<&TextRun> = runs.iter().filter(|r| r.text.contains(needle)).collect();
    assert_eq!(
        hits.len(),
        1,
        "{needle:?} must be painted once in {runs:#?}"
    );
    hits[0]
}
