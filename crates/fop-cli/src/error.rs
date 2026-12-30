//! Error categories of the `fop` command and the process exit codes they map to.

use fop_context::Location;
use std::fmt;
use std::path::Path;

/// Why a run failed. Every category has its own process exit code, so that
/// scripts can tell a typing mistake from a broken document or a full disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    /// The document could not be parsed, laid out or rendered, or the run was stopped
    /// by a limit or an event.
    Conversion,
    /// The command line is wrong or asks for something that is not supported.
    Usage,
    /// `--validate-only`, `--validate` or `--render-verify` found a problem.
    Validation,
    /// A file, stdin or stdout could not be read or written.
    Io,
    /// A bug in the program itself (a panic).
    Internal,
}

impl ErrorKind {
    /// Process exit code of this category. Documented in USAGE.md and `--help`.
    pub fn exit_code(self) -> i32 {
        match self {
            Self::Conversion => 1,
            Self::Usage => 2,
            Self::Validation => 3,
            Self::Io => 4,
            Self::Internal => 70,
        }
    }
}

/// What programs are told about an error. The library says it for its own errors.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Details {
    /// A finer category than [`ErrorKind`], by the names of [`fop::ErrorKind`]
    pub kind: Option<&'static str>,
    /// Such as the name of an XSLT error or of a limit
    pub code: Option<String>,
    pub file: Option<String>,
    /// In that file
    pub place: Option<Location>,
}

/// An error together with its category.
#[derive(Debug)]
pub struct CliError {
    pub kind: ErrorKind,
    /// The reader of our stdout went away. Nobody is left to read a message,
    /// so only the exit code reports it.
    pub broken_pipe: bool,
    pub details: Details,
    source: anyhow::Error,
}

/// Result type of the command-line front end.
pub type CliResult<T> = Result<T, CliError>;

impl CliError {
    pub fn new(kind: ErrorKind, source: anyhow::Error) -> Self {
        Self {
            kind,
            broken_pipe: false,
            details: Details::default(),
            source,
        }
    }

    /// The file that the error is about
    #[must_use]
    pub fn in_file(mut self, path: &Path) -> Self {
        self.details.file = Some(path.display().to_string());
        self
    }

    /// The name of the category in the JSON report
    pub fn kind_name(&self) -> &'static str {
        self.details.kind.unwrap_or(match self.kind {
            ErrorKind::Conversion => fop::ErrorKind::Conversion.name(),
            ErrorKind::Usage => fop::ErrorKind::Options.name(),
            ErrorKind::Validation => "validation",
            ErrorKind::Io => fop::ErrorKind::Io.name(),
            ErrorKind::Internal => "internal",
        })
    }

    pub fn usage(message: impl fmt::Display) -> Self {
        Self::new(ErrorKind::Usage, anyhow::anyhow!("{message}"))
    }

    pub fn conversion(message: impl fmt::Display) -> Self {
        Self::new(ErrorKind::Conversion, anyhow::anyhow!("{message}"))
    }

    pub fn validation(message: impl fmt::Display) -> Self {
        Self::new(ErrorKind::Validation, anyhow::anyhow!("{message}"))
    }

    pub fn io(message: impl fmt::Display) -> Self {
        Self::new(ErrorKind::Io, anyhow::anyhow!("{message}"))
    }

    pub fn internal(message: impl fmt::Display) -> Self {
        Self::new(ErrorKind::Internal, anyhow::anyhow!("{message}"))
    }

    /// The reader at the other end of stdout has gone away.
    pub fn broken_pipe() -> Self {
        Self {
            broken_pipe: true,
            ..Self::io("The reader of the output closed the pipe")
        }
    }

    /// The same with another message, which names the option
    pub fn renamed(self, message: impl fmt::Display) -> Self {
        let mut causes = self.causes().into_iter().rev();
        let source = match causes.next() {
            Some(first) => causes
                .fold(anyhow::anyhow!(first), |error, cause| error.context(cause))
                .context(message.to_string()),
            None => anyhow::anyhow!("{message}"),
        };
        Self { source, ..self }
    }

    /// The top-level message.
    pub fn message(&self) -> String {
        self.source.to_string()
    }

    /// The messages of the underlying errors, outermost first.
    pub fn causes(&self) -> Vec<String> {
        self.source
            .chain()
            .skip(1)
            .map(ToString::to_string)
            .collect()
    }
}

/// The category of an error of the library that is not about the document
impl From<fop::Error> for CliError {
    fn from(error: fop::Error) -> Self {
        let kind = match error.kind() {
            fop::ErrorKind::Options => ErrorKind::Usage,
            fop::ErrorKind::Io => ErrorKind::Io,
            _ => ErrorKind::Conversion,
        };
        let advice = error.code().and_then(advice);
        let details = Details {
            kind: Some(error.kind().name()),
            code: error.code().map(str::to_string),
            file: error.file().map(str::to_string),
            place: error.location(),
        };
        let error = Self {
            details,
            ..Self::new(kind, anyhow::Error::new(error))
        };
        let Some(advice) = advice else {
            return error;
        };
        let causes = error.causes().into_iter().rev();
        let source = causes.fold(anyhow::anyhow!(advice), |source, cause| {
            source.context(cause)
        });
        let source = source.context(error.message());
        Self { source, ..error }
    }
}

/// The options that help against an error of the library
fn advice(code: &str) -> Option<&'static str> {
    match code {
        fop::Error::EXTERNAL_ENTITY => Some(
            "to allow it, name the file or a directory above it with --allow, and also those of \
             the pictures and of what the stylesheet loads, or map it with --catalog=FILE",
        ),
        "stylesheet-memory" => Some("--limit stylesheet-memory=NUMBER sets another maximum"),
        fop::Error::FONT_MISSING => Some(
            "to give a font, use --font-file or --font-dir; without --no-system-fonts the \
             installed fonts are used, unless the configuration has fonts and no <auto-detect/>",
        ),
        _ => None,
    }
}

/// Attach a category and a message to an underlying error.
pub trait ErrorContext<T> {
    fn or_error(self, kind: ErrorKind, message: impl FnOnce() -> String) -> CliResult<T>;
}

impl<T, E> ErrorContext<T> for Result<T, E>
where
    E: std::error::Error + Send + Sync + 'static,
{
    fn or_error(self, kind: ErrorKind, message: impl FnOnce() -> String) -> CliResult<T> {
        self.map_err(|e| CliError::new(kind, anyhow::Error::new(e).context(message())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_codes_are_distinct_and_stable() {
        let codes = [
            ErrorKind::Conversion,
            ErrorKind::Usage,
            ErrorKind::Validation,
            ErrorKind::Io,
            ErrorKind::Internal,
        ]
        .map(ErrorKind::exit_code);
        assert_eq!(codes, [1, 2, 3, 4, 70]);
    }

    #[test]
    fn context_keeps_the_underlying_message() {
        let result: Result<(), _> = Err(std::io::Error::other("disk on fire"));
        let error = result
            .or_error(ErrorKind::Io, || "Failed to write x.pdf".to_string())
            .expect_err("the error must be kept");
        assert_eq!(error.message(), "Failed to write x.pdf");
        assert_eq!(error.causes(), ["disk on fire"]);
        assert_eq!(error.kind, ErrorKind::Io);
        let error = error.renamed("--pdf x.pdf");
        assert_eq!(error.message(), "--pdf x.pdf");
        assert_eq!(error.causes(), ["disk on fire"]);
        assert_eq!(error.kind, ErrorKind::Io);
    }
}
