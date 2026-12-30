use fop_types::{Diagnostic, EventId, Location};
use std::fmt;

/// How serious an event is
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Severity {
    /// Nothing is wrong
    Info,
    /// The output can differ from what the author wants
    Warning,
    /// A part of the document is missing from the output or is wrong
    Error,
    /// The job cannot go on
    Fatal,
}

impl fmt::Display for Severity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
            Self::Fatal => "fatal",
        })
    }
}

/// Something that the caller should know about the document
///
/// The message contains no absolute path. If a path matters, it is in the
/// parameter `path`, which a service can leave out of what it shows to others.
///
/// ```
/// use fop_context::{Event, EventId, Severity};
///
/// const NOT_FOUND: EventId = EventId::new("resources.not-found");
/// let event = Event::new(NOT_FOUND, Severity::Error, "logo.png does not exist")
///     .with_param("uri", "logo.png");
/// assert_eq!(event.param("uri"), Some("logo.png"));
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    /// The kind of event
    pub id: EventId,
    /// How serious it is
    pub severity: Severity,
    /// Description for people
    pub message: String,
    /// Where in the document, if known
    pub location: Option<Location>,
    /// Names and values for programs. The first one says what the event is
    /// about; [`Context::report`](crate::Context::report) recognises repeats by it.
    pub params: Vec<(&'static str, String)>,
}

impl Event {
    /// Create an event without location and parameters
    #[must_use = "this returns a new value without modifying anything"]
    pub fn new(id: EventId, severity: Severity, message: impl Into<String>) -> Self {
        Self {
            id,
            severity,
            message: message.into(),
            location: None,
            params: Vec::new(),
        }
    }

    /// Set the location; [`Location::unknown`] counts as none
    #[must_use = "this returns a new value without modifying anything"]
    pub fn at(mut self, location: Location) -> Self {
        self.location = (location != Location::unknown()).then_some(location);
        self
    }

    /// Append a parameter
    #[must_use = "this returns a new value without modifying anything"]
    pub fn with_param(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.params.push((name, value.into()));
        self
    }

    /// The value of a parameter
    #[must_use = "the result should be used"]
    pub fn param(&self, name: &str) -> Option<&str> {
        self.params
            .iter()
            .find_map(|(n, value)| (*n == name).then_some(value.as_str()))
    }
}

/// The location, if known, and the message
impl fmt::Display for Event {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(location) = self.location {
            write!(f, "{location}: ")?;
        }
        f.write_str(&self.message)
    }
}

/// The problems that the FO parser collects are warnings, apart from a few
/// [errors](fop_types::DiagnosticCode::is_error).
impl From<&Diagnostic> for Event {
    fn from(diagnostic: &Diagnostic) -> Self {
        let severity = if diagnostic.code.is_error() {
            Severity::Error
        } else {
            Severity::Warning
        };
        Self::new(diagnostic.code.event_id(), severity, &diagnostic.message).at(diagnostic.location)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fop_types::DiagnosticCode;

    #[test]
    fn a_diagnostic_becomes_a_warning() {
        let mut diagnostic = Diagnostic {
            code: DiagnosticCode::InvalidPropertyValue,
            message: "bad value".into(),
            location: Location::new(3, 7),
        };
        let event = Event::from(&diagnostic);
        assert_eq!(event.id.as_str(), "fo.invalid-property-value");
        assert_eq!(event.severity, Severity::Warning);
        assert_eq!(event.location, Some(Location::new(3, 7)));
        assert_eq!(event.to_string(), diagnostic.to_string());

        diagnostic.location = Location::unknown();
        let event = Event::from(&diagnostic);
        assert_eq!(event.location, None);
        assert_eq!(event.to_string(), "bad value");

        diagnostic.code = DiagnosticCode::MissingProperty;
        assert_eq!(Event::from(&diagnostic).severity, Severity::Error);
    }
}
