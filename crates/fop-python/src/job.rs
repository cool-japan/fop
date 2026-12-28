//! One conversion, from the document to the bytes of the output
//!
//! The same steps as in the `fop` command, for output that is one document.

use fop_context::{
    Action, Context, ContextBuilder, Event, EventId, EventSink, Limits, Location, Resource,
    Severity,
};
use fop_core::xml::ParseLimits;
use fop_core::{FoNodeData, FoTree, FoTreeBuilder, NodeId};
use fop_fonts::{FontPolicy, FontSet, StandardFonts};
use fop_layout::{AreaTree, AreaType, LayoutEngine, Services};
use fop_render::{Engine, PdfRenderer, SvgRenderer, TextRenderer};
use fop_resources::{ImageError, Uri};
use fop_types::{FopError, Result};
use std::sync::{Arc, Mutex, PoisonError};

/// The parser and the layout use the same name.
const UNSUPPORTED_ELEMENT: EventId = EventId::new("fo.unsupported-element");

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
/// gets its events.
pub fn convert(
    engine: &Engine,
    context: ContextBuilder,
    sink: Arc<dyn EventSink>,
    document: Document<'_>,
    base: Option<Uri>,
    format: Format,
) -> Result<Vec<u8>> {
    let sink = Arc::new(JobSink {
        sink,
        place: Mutex::default(),
        without_fonts: format == Format::Text,
    });
    let context = context
        .sink(Arc::clone(&sink) as _)
        .build()
        .map_err(|error| FopError::Generic(error.to_string()))?;
    let result = run(engine, &context, &sink, document, base, format);
    // This looks at the clock. If the job has to stop, that is the reason, whatever a
    // step has made of it.
    context.charge(Resource::Pages, 0)?;
    result
}

fn run(
    engine: &Engine,
    context: &Context,
    sink: &JobSink,
    document: Document<'_>,
    base: Option<Uri>,
    format: Format,
) -> Result<Vec<u8>> {
    // A length always fits.
    let charge = |resource, amount: usize| context.charge(resource, amount as u64);

    charge(Resource::InputBytes, document.len())?;
    let fo_tree = document.parse(context.limits())?;
    for diagnostic in fo_tree.diagnostics.iter() {
        context.report(Event::from(diagnostic))?;
    }
    charge(Resource::Nodes, fo_tree.len())?;

    // Plain text has neither fonts nor pictures.
    let standard;
    let engine = if format == Format::Text {
        standard = Engine::new(FontSet::standard_only());
        &standard
    } else {
        engine
    };
    let conversion = engine.conversion_of(context.clone(), format.font_policy(), base);
    if format != Format::Text {
        load_images(&fo_tree, conversion.services(), sink)?;
    }
    let areas = LayoutEngine::with_services(conversion.services()).layout(&fo_tree)?;
    // The layout engine does not count while it works.
    charge(Resource::Pages, page_count(&areas))?;
    charge(Resource::Areas, areas.len())?;

    let output = match format {
        Format::Pdf => PdfRenderer::for_conversion(&conversion)
            .render_with_fo(&areas, &fo_tree)?
            .to_bytes()?,
        Format::Svg => SvgRenderer::for_conversion(&conversion)
            .render_to_svg(&areas)?
            .into_bytes(),
        Format::Text => TextRenderer::new().render_to_text(&areas)?.into_bytes(),
    };
    charge(Resource::OutputBytes, output.len())?;
    Ok(output)
}

fn page_count(areas: &AreaTree) -> usize {
    areas
        .iter()
        .filter(|(_, node)| matches!(node.area.area_type, AreaType::Page))
        .count()
}

/// Loads the pictures that the document names, so that those that are missing or not
/// allowed are reported with their places.
///
/// The layout does not show pictures yet. That is reported too; when it does, it gets
/// them from the same store, and the second half of this can go.
fn load_images(tree: &FoTree, services: Services<'_>, sink: &JobSink) -> Result<()> {
    for (id, node) in tree.iter() {
        let element = match &node.data {
            FoNodeData::ExternalGraphic { src } => {
                sink.set_place(Some(node.location));
                let loaded = load_image(tree, id, src, services);
                sink.set_place(None);
                match loaded {
                    Ok(_) => "external-graphic",
                    Err(ImageError::Stopped(reason)) => return Err(reason.into()),
                    // This is reported already.
                    Err(_) => continue,
                }
            }
            FoNodeData::InstreamForeignObject { .. } => "instream-foreign-object",
            _ => continue,
        };
        let message = format!("fo:{element}: pictures are not shown yet");
        let event = Event::new(UNSUPPORTED_ELEMENT, Severity::Warning, message)
            .with_param("element", element)
            .at(node.location);
        services.ctx.report(event)?;
    }
    Ok(())
}

/// Loads the picture of a node. One with too many pixels is refused, as it will be when
/// it is drawn.
fn load_image(
    tree: &FoTree,
    node: NodeId,
    src: &str,
    services: Services<'_>,
) -> std::result::Result<(), ImageError> {
    let image = services.load_image(tree, node, src)?;
    let maximum = services.ctx.limits().max_image_pixels.unwrap_or(u64::MAX);
    if services
        .images
        .info(image)
        .is_some_and(|info| info.pixels() > maximum)
    {
        // This looks at the limit first, and reports the problem.
        services.images.decode(services.ctx, image)?;
    }
    Ok(())
}

/// Adds the place to events that do not know it
struct JobSink {
    sink: Arc<dyn EventSink>,
    /// Where the object is that is being worked on
    place: Mutex<Option<Location>>,
    /// Plain text is laid out with the standard fonts only, whose gaps do not matter
    /// there.
    without_fonts: bool,
}

impl JobSink {
    fn set_place(&self, place: Option<Location>) {
        *self.place.lock().unwrap_or_else(PoisonError::into_inner) = place;
    }
}

impl EventSink for JobSink {
    fn on_event(&self, event: &Event) -> Action {
        if self.without_fonts && event.id.as_str().starts_with("fonts.") {
            return Action::Continue;
        }
        let place = *self.place.lock().unwrap_or_else(PoisonError::into_inner);
        match place {
            Some(place) if event.location.is_none() => self.sink.on_event(&event.clone().at(place)),
            _ => self.sink.on_event(event),
        }
    }
}
