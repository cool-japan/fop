//! How a program that converts many documents uses FOP: one engine with fonts, and for each
//! document limits, a deadline, access to files, events and settings of the PDF file.
//!
//! `cargo run --example embedding`

use fop_context::{CancelToken, CollectSink, Event, EventPolicy, Limits, Severity, StopReason};
use fop_core::FoTreeBuilder;
use fop_fonts::{FontPolicy, FontSetBuilder, StandardFonts};
use fop_render::{Engine, FopError, PdfRenderer};
use fop_resources::{ImageStoreOptions, MemoryResolver, Uri};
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
fn engine() -> Result<Engine, Box<dyn std::error::Error>> {
    // `add_file`, `add_directory` and `system_fonts(true)` add fonts.
    let fonts = FontSetBuilder::new().system_fonts(false);
    // What documents may load: here only what the program has itself. `DirectoryResolver`
    // reads files below directories; a program can also implement `ResourceResolver`.
    let mut files = MemoryResolver::new();
    files.insert(&Uri::parse(&format!("{BASE}logo.svg"))?, LOGO.as_bytes());
    let limits = Limits::strict();
    let engine = Engine::new(fonts.build(&Default::default())?)
        .with_resolver(Arc::new(files))
        .with_image_options(ImageStoreOptions::default())
        .with_limits(limits);
    Ok(engine)
}

fn convert(
    engine: &Engine,
    document: &str,
    cancel: CancelToken,
) -> Result<(Vec<u8>, Vec<Event>), FopError> {
    let events = Arc::new(CollectSink::default());
    let context = engine
        .context()
        .deadline(Duration::from_secs(30))
        // Another thread can stop the job with it.
        .cancel_token(cancel)
        .sink(events.clone())
        // A missing picture ends the job, which is an error only otherwise.
        .policy(EventPolicy::default().severity("resources.not-found", Severity::Fatal))
        .build()
        .map_err(|error| FopError::Generic(error.to_string()))?;

    let tree = FoTreeBuilder::new().parse_str(document)?;
    for problem in tree.diagnostics.iter() {
        context.report(Event::from(problem))?;
    }
    let policy = FontPolicy {
        need_embedding: true,
        standard_fonts: StandardFonts::ByName,
    };
    let base = Uri::parse(BASE).map_err(|error| FopError::Generic(error.to_string()))?;
    let conversion = engine.conversion_of(context, policy, Some(base));
    let renderer = PdfRenderer::for_conversion(&conversion);
    let mut settings = renderer.document(&tree);
    settings.info.title = Some("Invoice".into());
    let mut sink = renderer.stream(settings, &tree, Vec::new())?;
    conversion.lay_out(&tree, &mut sink)?;
    Ok((sink.finish()?, events.take()))
}

pub fn main() -> Result<(), Box<dyn std::error::Error>> {
    let engine = engine()?;

    let (pdf, events) = convert(&engine, &document("logo.svg"), CancelToken::default())?;
    println!("{} bytes, {} event(s)", pdf.len(), events.len());

    // Why a job has stopped
    match convert(&engine, &document("other.svg"), CancelToken::default()) {
        Err(FopError::Stopped(StopReason::AbortedByEvent(id))) => println!("stopped by {id}"),
        other => return Err(format!("not expected: {:?}", other.map(|_| ())).into()),
    }
    let cancelled = CancelToken::default();
    cancelled.cancel();
    match convert(&engine, &document("logo.svg"), cancelled) {
        Err(FopError::Stopped(StopReason::Cancelled)) => println!("cancelled"),
        other => return Err(format!("not expected: {:?}", other.map(|_| ())).into()),
    }
    Ok(())
}
