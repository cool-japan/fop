//! Runs FO documents through FOP and exposes the result to assertions.

use super::content::{interpret_page, Painted, TextRun};
use super::object::Document;
use fop::{Context, ErrorKind, Format, Input, Output};
use std::error::Error;

/// Without fonts of the system; the error names the stage that failed.
pub fn convert(fo: &str) -> Result<Vec<u8>, String> {
    let mut pdf = Vec::new();
    let output = Output::to_writer(Format::Pdf, &mut pdf);
    match fop::process(Input::text(fo), output, &Context::new()) {
        Ok(_) => Ok(pdf),
        Err(error) => {
            let stage = match error.kind() {
                ErrorKind::Document => "parse",
                _ => "convert",
            };
            let reason = error.source().map(ToString::to_string);
            Err(format!("{stage}: {}", reason.unwrap_or(error.to_string())))
        }
    }
}

pub fn pdf_of(fo: &str) -> Vec<u8> {
    convert(fo).expect("test: converted")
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
