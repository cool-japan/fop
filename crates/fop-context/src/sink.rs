use crate::{Event, Severity};
use std::sync::{Arc, Mutex, PoisonError};

/// What the job does after an event
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Go on, unless the policy stops the job
    Continue,
    /// Stop the job
    Abort,
}

/// Receives the events of a job
///
/// Several threads can call it at the same time.
pub trait EventSink: Send + Sync {
    /// Called for each event that is not a repeat, with the severity that the
    /// policy gave it
    fn on_event(&self, event: &Event) -> Action;
}

/// Writes events to the [`log`], followed by the parameter `path` if there is one
#[derive(Debug, Clone, Copy, Default)]
pub struct LogSink;

impl EventSink for LogSink {
    fn on_event(&self, event: &Event) -> Action {
        let level = match event.severity {
            Severity::Info => log::Level::Info,
            Severity::Warning => log::Level::Warn,
            Severity::Error | Severity::Fatal => log::Level::Error,
        };
        match event.param("path") {
            Some(path) => log::log!(level, "{event} ({path}) [{}]", event.id),
            None => log::log!(level, "{event} [{}]", event.id),
        }
        Action::Continue
    }
}

/// Keeps the events for later
///
/// ```
/// use fop_context::{CollectSink, Context, Event, EventId, Severity, StopReason};
/// use std::sync::Arc;
///
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// const BLANK: EventId = EventId::new("example.blank-page");
/// let sink = Arc::new(CollectSink::default());
/// let context = Context::builder().sink(sink.clone()).build()?;
/// context.report(Event::new(BLANK, Severity::Info, "page 2 is blank"))?;
/// assert_eq!(sink.take()[0].message, "page 2 is blank");
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Default)]
pub struct CollectSink(Mutex<Vec<Event>>);

impl CollectSink {
    /// Remove and return the events received so far, in their order
    #[must_use = "the events are removed from the sink"]
    pub fn take(&self) -> Vec<Event> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// The events received so far, in their order
    #[must_use = "the result should be used"]
    pub fn events(&self) -> Vec<Event> {
        let events = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        events.clone()
    }
}

impl EventSink for CollectSink {
    fn on_event(&self, event: &Event) -> Action {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(event.clone());
        Action::Continue
    }
}

/// Passes each event to several receivers
///
/// All of them get the event; the job stops if one asks for it.
pub struct TeeSink(Vec<Arc<dyn EventSink>>);

impl TeeSink {
    /// Pass events to these receivers, in this order
    #[must_use = "this returns a new value without modifying anything"]
    pub fn new(sinks: Vec<Arc<dyn EventSink>>) -> Self {
        Self(sinks)
    }
}

impl EventSink for TeeSink {
    fn on_event(&self, event: &Event) -> Action {
        self.0.iter().fold(Action::Continue, |action, sink| {
            match sink.on_event(event) {
                Action::Continue => action,
                Action::Abort => Action::Abort,
            }
        })
    }
}
