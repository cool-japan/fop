//! What accompanies a run from the first byte to the last: limits and events.

use fop::events::{INFORMATION_IGNORED, NO_FONTS, VERSION_IGNORED};
use fop::Error;
#[cfg(feature = "xslt")]
use fop::Transformed;
#[cfg(feature = "xslt")]
use fop_context::Resource;
use fop_context::{Action, CollectSink, Event, EventSink, LogSink, Severity, StopReason};
use fop_core::FoTree;
use std::sync::{Arc, Mutex, PoisonError};

use crate::error::{CliError, CliResult, Details, ErrorKind};
use crate::job::{Input, Job, Location};
use crate::report;

pub struct Session {
    pub job: fop::Job,
    events: Arc<EventLog>,
    /// What a document is that is stopped before it is laid out
    failure: ErrorKind,
    /// The name of the XSL-FO document, if it is a file. The result of a stylesheet is none.
    document: Option<String>,
}

/// A document before it is parsed
pub enum Document {
    Text(Vec<u8>),
    /// The result of a stylesheet, which is not text
    #[cfg(feature = "xslt")]
    Transformed(Transformed),
}

impl Session {
    /// The time for `--timeout` begins here.
    pub fn start(job: &Job, events: Arc<EventLog>) -> CliResult<Self> {
        let context = (job.context.clone())
            .with_cancel_token(crate::signals::token())
            .with_event_receiver(events.clone());
        let started = fop::Job::new(&context, Arc::clone(&job.configuration), job.settings());
        Ok(Self {
            job: started.map_err(|error| {
                let mut error = CliError::from(error).renamed("Failed to set up the conversion");
                error.kind = ErrorKind::Internal;
                error
            })?,
            events,
            failure: match job.output {
                Some(_) => ErrorKind::Conversion,
                None if job.fo_output.is_none() => ErrorKind::Validation,
                None => ErrorKind::Conversion,
            },
            document: match &job.input {
                Input::Fo(Location::File(path)) => Some(path.display().to_string()),
                _ => None,
            },
        })
    }

    /// Fail if the run has to stop: this always looks at the clock.
    pub fn check(&self) -> CliResult<()> {
        self.job.check().map_err(|error| self.error(error))
    }

    #[cfg(feature = "xslt")]
    pub fn charge(&self, resource: Resource, amount: usize) -> CliResult<()> {
        let charged = self.job.charge(resource, amount);
        charged.map_err(|error| self.error(error))
    }

    /// What an error of the library means for this run
    pub fn error(&self, error: Error) -> CliError {
        if let Some(StopReason::AbortedByEvent(id)) = error.stop_reason() {
            let last = self.events.take_last();
            let message = match &last {
                Some(last) if !last.is_shown => {
                    format!("Stopped by the event {id}: {}", last.event)
                }
                // Its message is shown already.
                _ => format!("Stopped by the event {id}"),
            };
            let mut stopped = CliError::new(self.failure, anyhow::anyhow!(message));
            let place = last.as_ref().and_then(|last| last.event.location);
            let file = last.and_then(|last| last.stylesheet);
            stopped.details = Details {
                kind: Some(error.kind().name()),
                code: Some(id.as_str().to_string()),
                file: file.or_else(|| place.and(self.document.clone())),
                place,
            };
            return stopped;
        }
        let mut error = CliError::from(error);
        if error.details.place.is_some() && error.details.file.is_none() {
            error.details.file.clone_from(&self.document);
        }
        if error.kind == ErrorKind::Conversion {
            error.kind = self.failure;
        }
        error
    }

    /// The same for a document from stdin, for which the library was given a description in
    /// place of the name of a file
    pub fn error_without_file(&self, error: Error, name: &str) -> CliError {
        let is_document = error.kind() == fop::ErrorKind::Document;
        let mut error = self.error(error);
        if is_document && error.details.file.as_deref() == Some(name) {
            error.details.file = None;
        }
        error
    }

    /// Parse the document. The problems that do not stop this become events.
    pub fn parse(&self, document: &Document, name: &str) -> CliResult<FoTree> {
        let messages = report::hold_parser_messages();
        let tree = match document {
            Document::Text(text) => self.job.parse(text, Some(name)),
            #[cfg(feature = "xslt")]
            Document::Transformed(document) => {
                self.events.set_stylesheets(document.origins());
                self.job.parse_result(document)
            }
        };
        let tree = tree.map_err(|error| match self.document {
            Some(_) => self.error(error),
            None => self.error_without_file(error, name),
        })?;
        // The last one says that there are more, which is an event as well.
        let has_more = tree.diagnostics.suppressed() > 0;
        messages.replace(tree.diagnostics.iter().count() + usize::from(has_more));
        let reported = self.job.report_problems(&tree);
        reported.map_err(|error| self.error(error))?;
        Ok(tree)
    }

    /// Look for references that lead nowhere. The result is a description of each problem.
    pub fn check_references(&self, tree: &FoTree) -> CliResult<Vec<String>> {
        let known = self.events.collected.events().len();
        let checked = self.job.check_references(tree);
        checked.map_err(|error| self.error(error))?;
        let events = self.events.collected.events().into_iter().skip(known);
        Ok(events.map(|event| event.to_string()).collect())
    }
}

/// Receives the events of a run: writes them to the log, and keeps them for the
/// JSON report. It stops the run at an event that is severe enough.
pub struct EventLog {
    collected: CollectSink,
    abort_on: Severity,
    /// The event that stops the run
    last: Mutex<Option<LastEvent>>,
    /// Whether to show what a stylesheet says
    shows_messages: bool,
    /// Where the places of the document are, if a stylesheet has made it
    #[cfg(feature = "xslt")]
    stylesheets: Mutex<fop::Origins>,
}

/// The event that has stopped a run
struct LastEvent {
    event: Event,
    /// Whether the log shows it
    is_shown: bool,
    /// The stylesheet that its location is in
    stylesheet: Option<String>,
}

/// What `<xsl:message>` says
const STYLESHEET_MESSAGE: &str = "xslt.message";

impl EventLog {
    pub fn new(abort_on: Severity, is_quiet: bool) -> Self {
        Self {
            collected: CollectSink::default(),
            abort_on,
            last: Mutex::default(),
            shows_messages: !is_quiet,
            #[cfg(feature = "xslt")]
            stylesheets: Mutex::default(),
        }
    }

    fn take_last(&self) -> Option<LastEvent> {
        self.last
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    #[cfg(feature = "xslt")]
    fn set_stylesheets(&self, origins: fop::Origins) {
        let stylesheets = self.stylesheets.lock();
        *stylesheets.unwrap_or_else(PoisonError::into_inner) = origins;
    }

    /// The stylesheet that the location of an event is in
    fn stylesheet(&self, event: &Event) -> Option<String> {
        if let Some(name) = event.param("stylesheet") {
            return Some(name.to_string());
        }
        // Those have a file of their own, which the log names.
        if event.id.as_str().starts_with("config.") {
            return None;
        }
        #[cfg(feature = "xslt")]
        {
            let stylesheets = self.stylesheets.lock();
            let stylesheets = stylesheets.unwrap_or_else(PoisonError::into_inner);
            stylesheets.file_at(event.location?)
        }
        #[cfg(not(feature = "xslt"))]
        None
    }

    /// The events so far
    pub fn take(&self) -> Vec<Event> {
        self.collected.take()
    }
}

/// The message for an event that is about options, with the names that the user has written.
/// It is not about the document, so the report does not have it.
fn about_options(event: &Event) -> Option<String> {
    let param = |name| event.param(name).unwrap_or_default();
    Some(match event.id {
        VERSION_IGNORED => {
            let given = param("given");
            let given = match param("origin") {
                "configuration" => format!("<version>{given}</version> in the configuration file"),
                _ => format!("--pdf-version {given}"),
            };
            format!(
                "The encryption needs PDF {}, so {given} is ignored",
                param("needed")
            )
        }
        INFORMATION_IGNORED => format!(
            "--{} is ignored, because the document defines it as '{}'",
            param("name"),
            param("value")
        ),
        NO_FONTS => format!(
            "There are no TrueType or OpenType fonts in {}",
            param("path")
        ),
        _ => return None,
    })
}

impl EventSink for EventLog {
    fn on_event(&self, event: &Event) -> Action {
        if let Some(message) = about_options(event) {
            log::warn!(target: "fop::render", "{message}");
            return Action::Continue;
        }
        let mut shown = event.clone();
        let stylesheet = self.stylesheet(event);
        if let Some(name) = &stylesheet {
            shown.message = format!("{} (in {name})", event.message);
        }
        LogSink.on_event(&shown);
        self.collected.on_event(event);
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
        *self.last.lock().unwrap_or_else(PoisonError::into_inner) = Some(LastEvent {
            event: event.clone(),
            is_shown: is_shown || event.severity > Severity::Info,
            stylesheet,
        });
        Action::Abort
    }
}
