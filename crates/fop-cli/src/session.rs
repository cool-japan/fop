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

use crate::error::{CliError, CliResult, ErrorKind};
use crate::job::Job;
use crate::report;

pub struct Session {
    pub job: fop::Job,
    events: Arc<EventLog>,
    /// What a document is that is stopped before it is laid out
    failure: ErrorKind,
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
            let message = match self.events.take_hidden() {
                Some(event) => format!("Stopped by the event {id}: {event}"),
                // Its message is shown already.
                None => format!("Stopped by the event {id}"),
            };
            return CliError::new(self.failure, anyhow::anyhow!(message));
        }
        let mut error = CliError::from(error);
        if error.kind == ErrorKind::Conversion {
            error.kind = self.failure;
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
        let tree = tree.map_err(|error| self.error(error))?;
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
    /// The event that stops the run, if the log does not show it
    hidden: Mutex<Option<Event>>,
    /// Whether to show what a stylesheet says
    shows_messages: bool,
    /// Where the places of the document are, if a stylesheet has made it
    #[cfg(feature = "xslt")]
    stylesheets: Mutex<fop::Origins>,
}

/// What `<xsl:message>` says
const STYLESHEET_MESSAGE: &str = "xslt.message";

impl EventLog {
    pub fn new(abort_on: Severity, is_quiet: bool) -> Self {
        Self {
            collected: CollectSink::default(),
            abort_on,
            hidden: Mutex::default(),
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
        if let Some(name) = self.stylesheet(event) {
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
        if event.severity == Severity::Info && !is_shown {
            *self.hidden.lock().unwrap_or_else(PoisonError::into_inner) = Some(event.clone());
        }
        Action::Abort
    }
}
