use fop_context::{Resource, StopReason};
use fop_types::{FopError, Location};
use std::error::Error as StdError;
use std::fmt;

/// The result of a conversion or of a step of it
pub type Result<T> = std::result::Result<T, Error>;

/// What kind of thing went wrong
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ErrorKind {
    /// An option, or the configuration file, has a wrong value, or two options exclude each
    /// other.
    Options,
    /// A file cannot be read, or the output cannot be written.
    Io,
    /// The document is not well-formed XML or not XSL-FO.
    Document,
    /// The stylesheet has an error, or ended the transformation itself.
    Stylesheet,
    /// The document cannot conform to PDF/A or PDF/UA.
    Conformance,
    /// The document cannot be laid out or written.
    Conversion,
    /// The document needs more of something than the [limits](crate::Limits) allow.
    Limit,
    /// The time for the conversion was over.
    Timeout,
    /// Somebody has used the [`CancelToken`](crate::CancelToken).
    Cancelled,
    /// An event was severe enough, or its receiver asked for the end.
    Event,
}

impl ErrorKind {
    /// All kinds
    pub const ALL: [Self; 10] = [
        Self::Options,
        Self::Io,
        Self::Document,
        Self::Stylesheet,
        Self::Conformance,
        Self::Conversion,
        Self::Limit,
        Self::Timeout,
        Self::Cancelled,
        Self::Event,
    ];

    /// The name for programs
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Options => "options",
            Self::Io => "io",
            Self::Document => "document",
            Self::Stylesheet => "stylesheet",
            Self::Conformance => "conformance",
            Self::Conversion => "conversion",
            Self::Limit => "limit",
            Self::Timeout => "timeout",
            Self::Cancelled => "cancelled",
            Self::Event => "event",
        }
    }
}

/// Why there is no result
///
/// `Display` writes one message, and [`source`](StdError::source) leads to its cause.
/// [`Error::explain`] writes all of them in one line.
#[derive(Debug)]
pub struct Error {
    details: Box<Details>,
}

#[derive(Debug)]
struct Details {
    kind: ErrorKind,
    message: String,
    source: Option<Box<dyn StdError + Send + Sync>>,
    location: Option<Location>,
    file: Option<String>,
    code: Option<String>,
    reason: Option<StopReason>,
}

impl Error {
    /// The [code](Self::code) if a document needs an external entity that the access policy
    /// does not allow. The policy for it is [`AccessPolicy::below`](crate::AccessPolicy::below)
    /// with the directory of the file.
    pub const EXTERNAL_ENTITY: &'static str = "external-entity";
    /// The code if PNG or JPEG output needs a font file for one of the standard fonts, and
    /// there is none. With [`Context::with_font_file`](crate::Context::with_font_file) and
    /// the like a program gives one.
    pub const FONT_MISSING: &'static str = "font-missing";

    pub(crate) fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            details: Box::new(Details {
                kind,
                message: message.into(),
                source: None,
                location: None,
                file: None,
                code: None,
                reason: None,
            }),
        }
    }

    pub(crate) fn options(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Options, message)
    }

    #[must_use]
    pub(crate) fn because(mut self, source: impl StdError + Send + Sync + 'static) -> Self {
        self.details.source = Some(Box::new(source));
        self
    }

    #[must_use]
    pub(crate) fn at(mut self, location: Option<Location>) -> Self {
        self.details.location = location.filter(|place| *place != Location::unknown());
        self
    }

    #[must_use]
    pub(crate) fn in_file(mut self, file: Option<String>) -> Self {
        self.details.file = file;
        self
    }

    #[cfg(feature = "xslt")]
    #[must_use]
    pub(crate) fn with_code(mut self, code: impl Into<String>) -> Self {
        self.details.code = Some(code.into());
        self
    }

    /// The error for a job that had to stop. `message` says more than the reason.
    pub(crate) fn stopped(reason: StopReason, message: String) -> Self {
        let mut error = Self::new(kind_of(reason), message);
        error.details.code = code_of(reason);
        error.details.reason = Some(reason);
        error
    }

    /// An error of one of the crates below. `kind` is what it is unless it says more itself.
    pub(crate) fn from_fop(
        kind: ErrorKind,
        message: impl FnOnce() -> String,
        source: FopError,
    ) -> Self {
        let kind = match &source {
            FopError::Stopped(reason) => {
                return Self::stopped(*reason, format!("Stopped: {reason}"))
            }
            FopError::LimitExceeded { limit, .. } => {
                let mut error = Self::new(ErrorKind::Limit, message()).at(place_of(&source));
                error.details.code = code_of_limit(limit).map(str::to_string);
                return error.because(source);
            }
            FopError::Conformance(_) => ErrorKind::Conformance,
            _ => kind,
        };
        let mut error = Self::new(kind, message()).at(place_of(&source));
        if matches!(source, FopError::FontMissing { .. }) {
            error.details.code = Some(Self::FONT_MISSING.to_string());
        }
        error.because(source)
    }

    /// What kind of thing went wrong
    #[must_use]
    pub fn kind(&self) -> ErrorKind {
        self.details.kind
    }

    /// Where it is, if that is known: in [`file`](Self::file), or in the document if there
    /// is none
    #[must_use]
    pub fn location(&self) -> Option<Location> {
        self.details.location
    }

    /// The file or the stylesheet that the error is about, as the caller has named it
    #[must_use]
    pub fn file(&self) -> Option<&str> {
        self.details.file.as_deref()
    }

    /// A name for programs, for some errors: that of an XSLT error, such as `XTSE0010`; the
    /// [id](fop_context::EventId) of the event that has stopped the conversion; what is
    /// limited, such as `output-bytes`; [`Self::EXTERNAL_ENTITY`] or [`Self::FONT_MISSING`]
    #[must_use]
    pub fn code(&self) -> Option<&str> {
        self.details.code.as_deref()
    }

    /// Why the conversion was stopped, if it was
    #[must_use]
    pub fn stop_reason(&self) -> Option<StopReason> {
        self.details.reason
    }

    /// The message and those of all causes, separated by colons
    #[must_use]
    pub fn explain(&self) -> String {
        let mut text = self.to_string();
        let mut next = self.source();
        while let Some(cause) = next {
            let cause_text = cause.to_string();
            // Some errors show their cause themselves.
            if !text.ends_with(&cause_text) {
                text.push_str(": ");
                text.push_str(&cause_text);
            }
            next = cause.source();
        }
        text
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.details.message)
    }
}

impl StdError for Error {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        match &self.details.source {
            Some(source) => Some(source.as_ref()),
            None => None,
        }
    }
}

fn kind_of(reason: StopReason) -> ErrorKind {
    match reason {
        StopReason::Cancelled => ErrorKind::Cancelled,
        StopReason::DeadlineExceeded => ErrorKind::Timeout,
        StopReason::LimitExceeded { .. } => ErrorKind::Limit,
        StopReason::AbortedByEvent(_) => ErrorKind::Event,
        _ => ErrorKind::Conversion,
    }
}

fn code_of(reason: StopReason) -> Option<String> {
    let resource = match reason {
        StopReason::LimitExceeded { resource, .. } => resource,
        StopReason::AbortedByEvent(id) => return Some(id.as_str().to_string()),
        _ => return None,
    };
    let name = match resource {
        Resource::InputBytes => "input-bytes",
        Resource::Nodes => "nodes",
        Resource::Depth => "depth",
        Resource::Pages => "pages",
        Resource::Areas => "areas",
        Resource::ImagePixels => "image-pixels",
        Resource::ResourceBytes => "resource-bytes",
        Resource::OutputBytes => "output-bytes",
        Resource::StylesheetMemory => "stylesheet-memory",
        Resource::Fonts => "fonts",
        _ => return None,
    };
    Some(name.to_string())
}

/// The same name for a limit of [`FopError::LimitExceeded`], unless it is one of the parser
/// that nobody can set
pub(crate) fn code_of_limit(limit: &str) -> Option<&'static str> {
    (limit == "element nesting depth").then_some("depth")
}

pub(crate) fn place_of(error: &FopError) -> Option<Location> {
    match error {
        FopError::XmlError { location, .. }
        | FopError::EntityError { location, .. }
        | FopError::NotAnFoDocument { location, .. }
        | FopError::LimitExceeded { location, .. } => Some(*location),
        _ => None,
    }
}

/// A cause that is only a text, because the error behind it repeats itself in its causes
#[cfg(feature = "xslt")]
#[derive(Debug)]
pub(crate) struct Cause(pub String);

#[cfg(feature = "xslt")]
impl fmt::Display for Cause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(feature = "xslt")]
impl StdError for Cause {}

/// Attach a kind and a message to an underlying error.
pub(crate) trait ErrorContext<T> {
    fn or_error(self, kind: ErrorKind, message: impl FnOnce() -> String) -> Result<T>;
}

impl<T, E: StdError + Send + Sync + 'static> ErrorContext<T> for std::result::Result<T, E> {
    fn or_error(self, kind: ErrorKind, message: impl FnOnce() -> String) -> Result<T> {
        self.map_err(|error| Error::new(kind, message()).because(error))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_explanation_has_all_causes() {
        let error = Error::new(ErrorKind::Io, "Failed to write x.pdf")
            .because(FopError::from(std::io::Error::other("disk on fire")));
        assert_eq!(error.to_string(), "Failed to write x.pdf");
        assert_eq!(
            error.explain(),
            "Failed to write x.pdf: I/O error: disk on fire"
        );
    }

    #[test]
    fn errors_of_other_crates_keep_their_place_and_kind() {
        let location = Location::new(3, 7);
        let limit = "element nesting depth";
        let maximum = 200;
        let reason = StopReason::LimitExceeded {
            resource: Resource::Pages,
            maximum: 5,
        };
        for (source, kind, place, code) in [
            (
                FopError::XmlError {
                    message: "x".into(),
                    location,
                },
                ErrorKind::Document,
                Some(location),
                None,
            ),
            (
                FopError::LimitExceeded {
                    limit,
                    maximum,
                    location: Location::unknown(),
                },
                ErrorKind::Limit,
                None,
                Some("depth"),
            ),
            (
                FopError::LimitExceeded {
                    limit: "entity nesting depth",
                    maximum,
                    location,
                },
                ErrorKind::Limit,
                Some(location),
                None,
            ),
            (reason.into(), ErrorKind::Limit, None, Some("pages")),
        ] {
            let error = Error::from_fop(ErrorKind::Document, || "Failed".into(), source);
            assert_eq!(error.kind(), kind);
            assert_eq!(error.location(), place);
            assert_eq!(error.code(), code);
        }
    }

    #[test]
    fn names_of_kinds_are_different() {
        let names: std::collections::HashSet<_> = ErrorKind::ALL.map(ErrorKind::name).into();
        assert_eq!(names.len(), ErrorKind::ALL.len());
    }
}
