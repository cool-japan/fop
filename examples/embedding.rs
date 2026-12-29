//! How a program that converts many documents uses FOP: one context with fonts, access to
//! files, limits and a timeout, and for each document events, a token for cancelling and the
//! settings of the PDF file.
//!
//! `cargo run --example embedding`

use fop::{
    process, CancelToken, Context, DocumentInformation, Error, ErrorKind, Input, Limits, Output,
    PdfOptions, Report, Severity, Uri,
};
use fop_resources::MemoryResolver;
use std::sync::Arc;
use std::time::Duration;

const BASE: &str = "memory:/invoice/";
const LOGO: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20" fill="navy"/></svg>"#;

fn document(picture: &str) -> String {
    format!(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4" page-width="210mm" page-height="297mm">
      <fo:region-body margin="1in"/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:block><fo:external-graphic src="{picture}"/> Invoice</fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"#
    )
}

/// One for the whole program; several threads can use it at once.
fn context() -> Result<Context, Box<dyn std::error::Error>> {
    // What documents may load: here only what the program has itself. `with_access` allows
    // files below directories; a program can also implement `ResourceResolver`.
    let mut files = MemoryResolver::new();
    files.insert(&Uri::parse(&format!("{BASE}logo.svg"))?, LOGO.as_bytes());
    // `with_font_file`, `with_font_directory` and `with_system_fonts(true)` add fonts, and
    // `with_configuration_file` reads an `fop.xconf`.
    Ok(Context::new()
        .with_resolver(Arc::new(files))
        .with_base(BASE)?
        .with_limits(Limits::strict())
        .with_timeout(Some(Duration::from_secs(30)))
        // A missing picture ends the job, which is an error only otherwise.
        .with_severity("resources.not-found", Severity::Fatal))
}

fn convert(
    context: &Context,
    document: &str,
    cancel: CancelToken,
) -> Result<(Vec<u8>, Report), Error> {
    // This is cheap and shares the fonts. Another thread can stop the job with the token.
    let context = context.clone().with_cancel_token(cancel);
    let options = PdfOptions {
        information: DocumentInformation {
            title: Some("Invoice".into()),
            ..DocumentInformation::default()
        },
        ..PdfOptions::default()
    };
    let mut pdf = Vec::new();
    let output = Output::to_writer(options, &mut pdf);
    let report = process(Input::text(document), output, &context)?;
    Ok((pdf, report))
}

pub fn main() -> Result<(), Box<dyn std::error::Error>> {
    let context = context()?;

    let (pdf, report) = convert(&context, &document("logo.svg"), CancelToken::default())?;
    println!(
        "{} page(s), {} bytes, {} event(s)",
        report.pages,
        pdf.len(),
        report.events.len()
    );

    // Why a job has stopped
    match convert(&context, &document("other.svg"), CancelToken::default()) {
        Err(error) if error.kind() == ErrorKind::Event => {
            println!("stopped by {}", error.code().unwrap_or_default());
        }
        other => return Err(format!("not expected: {:?}", other.map(|_| ())).into()),
    }
    let cancelled = CancelToken::default();
    cancelled.cancel();
    match convert(&context, &document("logo.svg"), cancelled) {
        Err(error) if error.kind() == ErrorKind::Cancelled => println!("cancelled"),
        other => return Err(format!("not expected: {:?}", other.map(|_| ())).into()),
    }
    Ok(())
}
