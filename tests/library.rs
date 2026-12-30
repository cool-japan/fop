//! The library `fop`: inputs, outputs, options, the context and errors of `fop::process`

#[path = "library/check.rs"]
mod check;
#[path = "library/context.rs"]
mod context;
#[path = "library/errors.rs"]
mod errors;
#[path = "library/inputs.rs"]
mod inputs;
#[path = "library/outputs.rs"]
mod outputs;

use fop::{process, Context, Input, Output, OutputOptions, Report, Result};
use tempfile::TempDir;

/// A document with this flow on pages of 300 by 400 points
fn document(flow: &str) -> String {
    format!(
        "<?xml version=\"1.0\"?>\n\
         <fo:root xmlns:fo=\"http://www.w3.org/1999/XSL/Format\">\n\
         <fo:layout-master-set><fo:simple-page-master master-name=\"A\" page-width=\"300pt\" \
         page-height=\"400pt\"><fo:region-body/></fo:simple-page-master></fo:layout-master-set>\n\
         <fo:page-sequence master-reference=\"A\"><fo:flow flow-name=\"xsl-region-body\">\n\
         {flow}\n\
         </fo:flow></fo:page-sequence></fo:root>"
    )
}

/// Two pages
fn two_pages() -> String {
    document("<fo:block>One</fo:block><fo:block break-before=\"page\">Two</fo:block>")
}

fn convert(
    input: Input<'_>,
    options: impl Into<OutputOptions>,
    context: &Context,
) -> Result<(Vec<u8>, Report)> {
    let mut data = Vec::new();
    let report = process(input, Output::to_writer(options, &mut data), context)?;
    Ok((data, report))
}

fn text_of(input: Input<'_>, context: &Context) -> Result<String> {
    let (data, _) = convert(input, fop::Format::Text, context)?;
    Ok(String::from_utf8(data).expect("test: UTF-8"))
}

fn directory() -> TempDir {
    tempfile::tempdir().expect("test: directory")
}

fn write(directory: &TempDir, name: &str, content: impl AsRef<[u8]>) -> std::path::PathBuf {
    let path = directory.path().join(name);
    std::fs::write(&path, content).expect("test: file");
    path
}

fn names(directory: &TempDir) -> Vec<String> {
    let entries = std::fs::read_dir(directory.path()).expect("test: directory");
    let mut names: Vec<_> = entries
        .map(|entry| entry.expect("test: entry").file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn ids(report: &Report) -> Vec<&str> {
    report
        .events
        .iter()
        .map(|event| event.id.as_str())
        .collect()
}
