//! What accompanies a run from the first byte to the last: limits and events.

use fop_context::{
    Action, CollectSink, Context, Event, EventId, EventSink, Location, LogSink, Resource, Severity,
    StopReason,
};
use fop_core::xml::ParseLimits;
use fop_core::{FoNodeData, FoTree, FoTreeBuilder, NodeId};
use fop_layout::Services;
use fop_resources::ImageError;
use std::io::{Cursor, Read};
use std::sync::{Arc, Mutex, PoisonError};

use crate::error::{CliError, CliResult, ErrorContext, ErrorKind};
use crate::job::{Job, OutputFormat};
use crate::report;

/// The parser and the layout use the same name.
const UNSUPPORTED_ELEMENT: EventId = EventId::new("fo.unsupported-element");

pub struct Session {
    pub context: Context,
    events: Arc<EventLog>,
    /// What a document is that is stopped before it is laid out
    pub failure: ErrorKind,
}

/// A document before it is parsed
pub enum Document {
    Text(Vec<u8>),
    /// The result of a stylesheet, which is not text
    #[cfg(feature = "xslt")]
    Transformed(Arc<crate::xslt::Transformed>),
}

impl Session {
    /// The time for `--timeout` begins here.
    pub fn start(job: &Job, events: Arc<EventLog>) -> CliResult<Self> {
        let mut context = Context::builder()
            .limits(job.control.limits.clone())
            .policy(job.control.policy.clone())
            .sink(events.clone());
        if let Some(timeout) = job.control.timeout {
            context = context.deadline(timeout);
        }
        Ok(Self {
            context: context.build().or_error(ErrorKind::Internal, || {
                "Failed to set up the conversion".into()
            })?,
            events,
            failure: match job.output {
                Some(_) => ErrorKind::Conversion,
                None if job.fo_output.is_none() => ErrorKind::Validation,
                None => ErrorKind::Conversion,
            },
        })
    }

    /// Fail if the run has to stop: this always looks at the clock.
    pub fn check(&self) -> CliResult<()> {
        self.charge(Resource::Pages, 0)
    }

    pub fn charge(&self, resource: Resource, amount: usize) -> CliResult<()> {
        // A length always fits.
        self.context
            .charge(resource, amount as u64)
            .map_err(|reason| self.stopped(reason))
    }

    /// Report what the configuration file has without an effect.
    pub fn report_findings(&self, findings: &[Event]) -> CliResult<()> {
        findings.iter().try_for_each(|event| {
            let result = self.context.report(event.clone());
            result.map_err(|reason| self.stopped(reason))
        })
    }

    pub fn stopped(&self, reason: StopReason) -> CliError {
        let message = match reason {
            StopReason::AbortedByEvent(id) => match self.events.take_hidden() {
                Some(event) => format!("Stopped by the event {id}: {event}"),
                // Its message is shown already.
                None => format!("Stopped by the event {id}"),
            },
            _ => format!("Stopped: {reason}"),
        };
        CliError::new(self.failure, anyhow::anyhow!(message))
    }

    /// The result of a step. If the run has to stop, this is the error, whatever the
    /// step has made of it.
    pub fn finish<T>(&self, result: CliResult<T>) -> CliResult<T> {
        self.check()?;
        result
    }

    /// Read to the end, or to the limit of the input.
    pub fn read(&self, source: impl Read) -> std::io::Result<Vec<u8>> {
        let mut data = Vec::new();
        match self.context.limits().max_input_bytes {
            // One more byte shows that it is too much.
            Some(maximum) => source
                .take(maximum.saturating_add(1))
                .read_to_end(&mut data)?,
            None => { source }.read_to_end(&mut data)?,
        };
        Ok(data)
    }

    /// Parse the document. The problems that do not stop this become events.
    pub fn parse(&self, document: &Document, name: &str) -> CliResult<FoTree> {
        self.check()?;
        let mut limits = ParseLimits::default();
        if let Some(depth) = self.context.limits().max_depth {
            limits.max_element_depth = usize::try_from(depth).unwrap_or(usize::MAX);
        }
        let messages = report::hold_parser_messages();
        let tree = match document {
            Document::Text(text) => {
                self.charge(Resource::InputBytes, text.len())?;
                FoTreeBuilder::new()
                    .with_limits(limits)
                    .parse(Cursor::new(text))
                    .or_error(self.failure, || {
                        format!("Failed to parse XSL-FO document {name}")
                    })?
            }
            #[cfg(feature = "xslt")]
            Document::Transformed(document) => {
                self.events.set_stylesheets(Arc::clone(document));
                document.fo_tree(limits, self)?
            }
        };
        messages.replace(tree.diagnostics.iter().count());
        for diagnostic in tree.diagnostics.iter() {
            self.context
                .report(Event::from(diagnostic))
                .map_err(|reason| self.stopped(reason))?;
        }
        self.charge(Resource::Nodes, tree.len())?;
        self.check()?;
        Ok(tree)
    }

    /// Load the pictures that the document names, so that those that are missing or
    /// not allowed are reported with their places.
    ///
    /// The layout does not show pictures yet. That is reported too; when it does, it
    /// gets them from the same store, and the second half of this can go.
    pub fn load_images(&self, tree: &FoTree, services: Services<'_>) -> CliResult<()> {
        for (id, node) in tree.iter() {
            let element = match &node.data {
                FoNodeData::ExternalGraphic { src } => {
                    self.events.set_place(Some(node.location));
                    let loaded = load_image(tree, id, src, services);
                    self.events.set_place(None);
                    match loaded {
                        Ok(_) => "external-graphic",
                        Err(ImageError::Stopped(reason)) => return Err(self.stopped(reason)),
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
            self.context
                .report(event)
                .map_err(|reason| self.stopped(reason))?;
        }
        Ok(())
    }
}

/// Loads the picture of a node. One with too many pixels is refused, as it will be when
/// it is drawn.
fn load_image(
    tree: &FoTree,
    node: NodeId,
    src: &str,
    services: Services<'_>,
) -> Result<(), ImageError> {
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

/// Receives the events of a run: writes them to the log, and keeps them for the
/// JSON report. It stops the run at an event that is severe enough.
pub struct EventLog {
    collected: CollectSink,
    abort_on: Severity,
    /// The event that stops the run, if the log does not show it
    hidden: Mutex<Option<Event>>,
    /// Where the object is that is being worked on
    place: Mutex<Option<Location>>,
    /// Plain text is laid out with the standard fonts only, whose gaps do not matter
    /// there.
    without_fonts: bool,
    /// Whether to show what a stylesheet says
    shows_messages: bool,
    /// Where the places of the document are, if a stylesheet has made it
    #[cfg(feature = "xslt")]
    stylesheets: Mutex<Option<Arc<crate::xslt::Transformed>>>,
}

/// What `<xsl:message>` says
const STYLESHEET_MESSAGE: &str = "xslt.message";

impl EventLog {
    pub fn new(format: Option<OutputFormat>, abort_on: Severity, is_quiet: bool) -> Self {
        Self {
            collected: CollectSink::default(),
            abort_on,
            hidden: Mutex::default(),
            place: Mutex::default(),
            without_fonts: format == Some(OutputFormat::Text),
            shows_messages: !is_quiet,
            #[cfg(feature = "xslt")]
            stylesheets: Mutex::default(),
        }
    }

    fn take_hidden(&self) -> Option<Event> {
        self.hidden
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    fn set_place(&self, place: Option<Location>) {
        *self.place.lock().unwrap_or_else(PoisonError::into_inner) = place;
    }

    #[cfg(feature = "xslt")]
    fn set_stylesheets(&self, document: Arc<crate::xslt::Transformed>) {
        let stylesheets = self.stylesheets.lock();
        *stylesheets.unwrap_or_else(PoisonError::into_inner) = Some(document);
    }

    /// The stylesheet or configuration file that the location of an event is in
    fn stylesheet(&self, event: &Event) -> Option<String> {
        if let Some(name) = event.param("stylesheet") {
            return Some(name.to_string());
        }
        // Those have a file of their own.
        if event.id.as_str().starts_with("config.") {
            return event.param("path").map(str::to_string);
        }
        #[cfg(feature = "xslt")]
        {
            let stylesheets = self.stylesheets.lock();
            let stylesheets = stylesheets.unwrap_or_else(PoisonError::into_inner);
            stylesheets.as_ref()?.file_at(event.location?)
        }
        #[cfg(not(feature = "xslt"))]
        None
    }

    /// The events so far
    pub fn take(&self) -> Vec<Event> {
        self.collected.take()
    }
}

impl EventSink for EventLog {
    fn on_event(&self, event: &Event) -> Action {
        if self.without_fonts && event.id.as_str().starts_with("fonts.") {
            return Action::Continue;
        }
        let mut event = event.clone();
        if event.location.is_none() {
            let place = *self.place.lock().unwrap_or_else(PoisonError::into_inner);
            event = event.at(place.unwrap_or_else(Location::unknown));
        }
        let mut shown = event.clone();
        if let Some(name) = self.stylesheet(&event) {
            shown.message = format!("{} (in {name})", event.message);
            if event.param("stylesheet").is_none() && event.param("path").is_none() {
                event = event.with_param("stylesheet", name);
            }
        }
        LogSink.on_event(&shown);
        self.collected.on_event(&event);
        // Information is shown with --verbose only, apart from what a stylesheet says.
        let mut is_shown = log::log_enabled!(target: "fop_context::sink", log::Level::Info);
        if self.shows_messages
            && !is_shown
            && event.severity == Severity::Info
            && event.id.as_str() == STYLESHEET_MESSAGE
        {
            report::message(format_args!("Message at {shown}"));
            is_shown = true;
        }
        if event.severity < self.abort_on {
            return Action::Continue;
        }
        if event.severity == Severity::Info && !is_shown {
            *self.hidden.lock().unwrap_or_else(PoisonError::into_inner) = Some(event);
        }
        Action::Abort
    }
}
