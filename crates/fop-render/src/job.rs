//! One conversion, from the document to the bytes of the output
//!
//! [`convert`] takes the same steps as the `fop` command: it counts what the job uses,
//! reports problems of the document, and sets plain text without a look at its fonts.
//!
//! ```
//! use fop_context::CollectSink;
//! use fop_render::job::{convert, Document, Format};
//! use fop_render::Engine;
//! use std::sync::Arc;
//!
//! # fn main() -> fop_types::Result<()> {
//! let document = r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
//!   <fo:layout-master-set>
//!     <fo:simple-page-master master-name="page"><fo:region-body/></fo:simple-page-master>
//!   </fo:layout-master-set>
//!   <fo:page-sequence master-reference="page">
//!     <fo:flow flow-name="xsl-region-body"><fo:block>Hello</fo:block></fo:flow>
//!   </fo:page-sequence>
//! </fo:root>"#;
//! let engine = Engine::default();
//! let events = Arc::new(CollectSink::default());
//! let document = Document::Text(document);
//! let output = (Format::Text, Vec::new());
//! let text = convert(&engine, engine.context(), events.clone(), document, None, output)?;
//! assert_eq!(String::from_utf8_lossy(&text).trim(), "Hello");
//! assert!(events.take().is_empty());
//! # Ok(())
//! # }
//! ```

use crate::{Engine, LimitedOutput, PdfRenderer, SvgRenderer, TextRenderer};
use fop_context::{Action, Context, ContextBuilder, Event, EventSink, Limits, Resource};
use fop_core::xml::ParseLimits;
use fop_core::{FoTree, FoTreeBuilder};
use fop_fonts::{FontPolicy, FontSet, StandardFonts};
use fop_resources::Uri;
use fop_types::{FopError, Result};
use std::io::Write;
use std::sync::Arc;

/// An output format
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// `pdf`
    Pdf,
    /// `svg`, with the pages below each other
    Svg,
    /// `text`
    Text,
}

impl Format {
    /// The format with this name
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "pdf" => Some(Self::Pdf),
            "svg" => Some(Self::Svg),
            "text" => Some(Self::Text),
            _ => None,
        }
    }

    fn font_policy(self) -> FontPolicy {
        FontPolicy {
            // SVG names its fonts.
            need_embedding: self == Self::Pdf,
            standard_fonts: StandardFonts::ByName,
        }
    }
}

/// An XSL-FO document
#[derive(Clone, Copy, Debug)]
pub enum Document<'a> {
    /// Text that is decoded; an encoding that it declares does not count
    Text(&'a str),
    /// A file in the encoding that it declares
    Bytes(&'a [u8]),
}

impl Document<'_> {
    /// Reads the document.
    pub fn parse(self, limits: &Limits) -> Result<FoTree> {
        let mut parse_limits = ParseLimits::default();
        if let Some(depth) = limits.max_depth {
            parse_limits.max_element_depth = usize::try_from(depth).unwrap_or(usize::MAX);
        }
        let builder = FoTreeBuilder::new().with_limits(parse_limits);
        match self {
            Self::Text(text) => builder.parse_str(text),
            Self::Bytes(bytes) => builder.parse(bytes),
        }
    }

    fn len(self) -> usize {
        match self {
            Self::Text(text) => text.len(),
            Self::Bytes(bytes) => bytes.len(),
        }
    }
}

/// Converts a document. `context` has the limits and the time of the job, and `sink`
/// gets its events. The output gets each page as soon as it is finished, except for SVG,
/// and is of use only if this succeeds.
pub fn convert<W: Write>(
    engine: &Engine,
    context: ContextBuilder,
    sink: Arc<dyn EventSink>,
    document: Document<'_>,
    base: Option<Uri>,
    (format, output): (Format, W),
) -> Result<W> {
    let sink: Arc<dyn EventSink> = if format == Format::Text {
        Arc::new(WithoutFonts(sink))
    } else {
        sink
    };
    let context = context
        .sink(sink)
        .build()
        .map_err(|error| FopError::Generic(error.to_string()))?;
    let result = run(engine, &context, document, base, format, output);
    // This looks at the clock. If the job has to stop, that is the reason, whatever a
    // step has made of it.
    context.charge(Resource::Pages, 0)?;
    result
}

fn run<W: Write>(
    engine: &Engine,
    context: &Context,
    document: Document<'_>,
    base: Option<Uri>,
    format: Format,
    output: W,
) -> Result<W> {
    // A length always fits.
    let charge = |resource, amount: usize| context.charge(resource, amount as u64);

    charge(Resource::InputBytes, document.len())?;
    let fo = document.parse(context.limits())?;
    for diagnostic in fo.diagnostics.iter() {
        context.report(Event::from(diagnostic))?;
    }
    charge(Resource::Nodes, fo.len())?;

    let policy = format.font_policy();
    let conversion = if format == Format::Text {
        // Plain text has no fonts.
        engine.conversion_with(FontSet::standard_only(), context.clone(), policy, base)
    } else {
        engine.conversion_of(context.clone(), policy, base)
    };
    let mut output = LimitedOutput::new(context, output);
    let output = match format {
        Format::Pdf => {
            let renderer = PdfRenderer::for_conversion(&conversion);
            let mut sink = renderer.stream(renderer.document(&fo), &fo, output)?;
            conversion.lay_out(&fo, &mut sink)?;
            sink.finish()?
        }
        Format::Svg => {
            let document = SvgRenderer::for_conversion(&conversion).convert(&fo)?;
            write!(output, "{document}")?;
            output
        }
        Format::Text => {
            let mut sink = TextRenderer::new().stream(&fo, &conversion, output);
            conversion.lay_out(&fo, &mut sink)?;
            sink.finish()?
        }
    };
    Ok(output.into_inner())
}

/// Leaves out what is about fonts: plain text is laid out with the standard ones only, whose
/// gaps do not matter there.
struct WithoutFonts(Arc<dyn EventSink>);

impl EventSink for WithoutFonts {
    fn on_event(&self, event: &Event) -> Action {
        if event.id.as_str().starts_with("fonts.") {
            Action::Continue
        } else {
            self.0.on_event(event)
        }
    }
}
