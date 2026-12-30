//! Error types for FOP

use crate::StopReason;
use thiserror::Error;

/// Result type alias for FOP operations
pub type Result<T> = std::result::Result<T, FopError>;

/// Location information for errors
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Location {
    pub line: usize,
    pub column: usize,
}

impl Location {
    pub fn new(line: usize, column: usize) -> Self {
        Self { line, column }
    }

    pub fn unknown() -> Self {
        Self { line: 0, column: 0 }
    }
}

impl std::fmt::Display for Location {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.line == 0 && self.column == 0 {
            write!(f, "unknown location")
        } else {
            write!(f, "line {}, column {}", self.line, self.column)
        }
    }
}

/// Base error type for FOP operations
#[derive(Error, Debug)]
#[non_exhaustive]
pub enum FopError {
    /// XML parsing error
    #[error("XML parsing error at {location}: {message}")]
    XmlError { message: String, location: Location },

    /// Entity resolution error
    #[error("Entity resolution error at {location}: {message}")]
    EntityError { message: String, location: Location },

    /// The input is well-formed XML, but not an XSL-FO document
    #[error("Not an XSL-FO document at {location}: the root element is {found}, expected {{http://www.w3.org/1999/XSL/Format}}root")]
    NotAnFoDocument {
        /// Expanded name of the root element
        found: String,
        location: Location,
    },

    /// The document exceeds a processing limit
    #[error("Limit exceeded at {location}: {limit} (maximum {maximum})")]
    LimitExceeded {
        /// What is limited, e.g. "element nesting depth"
        limit: &'static str,
        maximum: usize,
        location: Location,
    },

    /// The job was stopped: cancelled, out of time, beyond a limit or by an event
    #[error("Processing stopped: {0}")]
    Stopped(#[from] StopReason),

    /// A font cannot be used
    #[error("Font error: {0}")]
    Font(String),

    /// Text has to be drawn, and there is no font file for one of the 14 standard fonts
    #[error(
        "the font {font} has to be drawn, but there is no font file that can stand in for it; \
         give one with the same widths, such as {similar}, or allow the fonts of the system"
    )]
    FontMissing {
        /// Name of the standard font
        font: &'static str,
        /// The family of a font that can stand in for it
        similar: &'static str,
    },

    /// An image cannot be used
    #[error("Image error: {0}")]
    Image(String),

    /// The document cannot be laid out
    #[error("Layout error: {0}")]
    Layout(String),

    /// The document cannot conform to a standard for its output, such as PDF/A
    #[error("{0}")]
    Conformance(String),

    /// Missing required attribute
    #[error("Missing required attribute {attribute} on element {element}")]
    MissingAttribute { element: String, attribute: String },

    /// I/O error
    #[error("I/O error: {0}")]
    IoError(#[from] std::io::Error),

    /// Generic error
    #[error("{0}")]
    Generic(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_say_what_is_wrong_and_where() {
        let location = Location::new(5, 12);
        let missing = std::io::Error::new(std::io::ErrorKind::NotFound, "file not found");
        for (error, expected) in [
            (
                FopError::XmlError {
                    message: "unexpected token".to_string(),
                    location,
                },
                "XML parsing error at line 5, column 12: unexpected token",
            ),
            (
                FopError::EntityError {
                    message: "unresolved entity".to_string(),
                    location: Location::unknown(),
                },
                "Entity resolution error at unknown location: unresolved entity",
            ),
            (
                FopError::NotAnFoDocument {
                    found: "html".to_string(),
                    location,
                },
                "Not an XSL-FO document at line 5, column 12: the root element is html, \
                 expected {http://www.w3.org/1999/XSL/Format}root",
            ),
            (
                FopError::FontMissing {
                    font: "Times-Bold",
                    similar: "Liberation Serif",
                },
                "the font Times-Bold has to be drawn, but there is no font file that can stand in \
                 for it; give one with the same widths, such as Liberation Serif, or allow the \
                 fonts of the system",
            ),
            (
                FopError::LimitExceeded {
                    limit: "element nesting depth",
                    maximum: 256,
                    location,
                },
                "Limit exceeded at line 5, column 12: element nesting depth (maximum 256)",
            ),
            (
                FopError::Stopped(StopReason::Cancelled),
                "Processing stopped: the job was cancelled",
            ),
            (FopError::Font("no table".into()), "Font error: no table"),
            (FopError::Image("no size".into()), "Image error: no size"),
            (FopError::Layout("no room".into()), "Layout error: no room"),
            (
                FopError::MissingAttribute {
                    element: "fo:marker".to_string(),
                    attribute: "marker-class-name".to_string(),
                },
                "Missing required attribute marker-class-name on element fo:marker",
            ),
            (missing.into(), "I/O error: file not found"),
            (FopError::Generic("<>&\"'".to_string()), "<>&\"'"),
        ] {
            assert_eq!(error.to_string(), expected);
        }
    }
}
