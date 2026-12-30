//! Names of the events that this crate reports, besides those of the crates below it
//!
//! | Name | Event |
//! |---|---|
//! | `config.*` | an entry of the configuration file that has no effect |
//! | `options.*` | an option that has no effect or not the one that is meant |
//! | `fo.*`, `xslt.*` | the document, and the stylesheet that made it |
//! | `resources.*`, `images.*`, `fonts.*` | what the document needs |
//! | `layout.*`, `render.*` and others | the pages and the output |

use fop_context::{Action, Event, EventId, EventSink, Severity};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// The password for opening the file is empty, so everybody can open it.
pub const EMPTY_USER_PASSWORD: EventId = EventId::new("options.empty-user-password");
/// The algorithm of the encryption can be broken.
pub const WEAK_ENCRYPTION: EventId = EventId::new("options.weak-encryption");
/// A password is longer than the algorithm of the encryption allows. The parameter
/// `password` is `user` or `owner`.
pub const PASSWORD_SHORTENED: EventId = EventId::new("options.password-shortened");
/// The passwords of the owner and of the user are the same, so that the restrictions hold
/// for nobody.
pub const USELESS_RESTRICTIONS: EventId = EventId::new("options.useless-restrictions");
/// The encryption needs a later version of PDF than the one that was asked for. The
/// parameters are the version that is `needed`, the one that was `given`, and the `origin` of
/// that, which is `options` or `configuration`.
pub const VERSION_IGNORED: EventId = EventId::new("options.version-ignored");
/// The document says itself what an option says. The parameters are the `name` of the
/// option and the `value` in the document.
pub const INFORMATION_IGNORED: EventId = EventId::new("options.information-ignored");
/// The directories for fonts have none. The parameter `path` names them.
pub const NO_FONTS: EventId = EventId::new("options.no-fonts-in-directory");
/// The document has more problems than are kept. The parameter `count` is the number of those
/// that are not listed.
pub const PROBLEMS_OMITTED: EventId = EventId::new("fo.problems-omitted");

/// Between the job and the receiver of the caller
pub(crate) struct JobSink {
    receiver: Option<Arc<dyn EventSink>>,
    abort_on: Severity,
    /// Plain text is laid out with the standard fonts only, whose gaps do not matter
    /// there.
    without_fonts: bool,
    received: Mutex<Vec<Event>>,
    /// Where the places of the document are, if a stylesheet has made it
    #[cfg(feature = "xslt")]
    stylesheets: Mutex<fop_xslt::Origins>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl JobSink {
    pub fn new(
        receiver: Option<Arc<dyn EventSink>>,
        abort_on: Severity,
        without_fonts: bool,
    ) -> Self {
        Self {
            receiver,
            abort_on,
            without_fonts,
            received: Mutex::default(),
            #[cfg(feature = "xslt")]
            stylesheets: Mutex::default(),
        }
    }

    #[cfg(feature = "xslt")]
    pub fn set_stylesheets(&self, origins: fop_xslt::Origins) {
        *lock(&self.stylesheets) = origins;
    }

    /// The last event with this name
    pub fn last(&self, id: EventId) -> Option<Event> {
        let received = lock(&self.received);
        received.iter().rev().find(|event| event.id == id).cloned()
    }

    pub fn take(&self) -> Vec<Event> {
        std::mem::take(&mut *lock(&self.received))
    }

    /// Adds the stylesheet that the location of an event is in. If the event has a file of
    /// its own, the location is in that.
    #[cfg(feature = "xslt")]
    fn with_stylesheet(&self, event: &Event) -> Event {
        let event = event.clone();
        if event.param("stylesheet").is_some() || event.param("path").is_some() {
            return event;
        }
        let place = event.location;
        let file = place.and_then(|place| lock(&self.stylesheets).file_at(place));
        match file {
            Some(file) => event.with_param("stylesheet", file),
            None => event,
        }
    }

    #[cfg(not(feature = "xslt"))]
    fn with_stylesheet(&self, event: &Event) -> Event {
        event.clone()
    }
}

impl EventSink for JobSink {
    fn on_event(&self, event: &Event) -> Action {
        if self.without_fonts && event.id.as_str().starts_with("fonts.") {
            return Action::Continue;
        }
        let event = self.with_stylesheet(event);
        lock(&self.received).push(event.clone());
        let answer = self.receiver.as_ref().map(|to| to.on_event(&event));
        // What is about the options does not depend on the document.
        if event.severity >= self.abort_on && !event.id.as_str().starts_with("options.") {
            return Action::Abort;
        }
        answer.unwrap_or(Action::Continue)
    }
}
