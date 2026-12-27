//! Errors of this crate

use fop_types::{FopError, StopReason};
use thiserror::Error;

/// Why a text could not be shaped or a font not be used
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum FontError {
    /// The job was stopped; this is no fault of a font
    #[error(transparent)]
    Stopped(#[from] StopReason),
    /// Any other reason, for people
    #[error("{0}")]
    Other(String),
}

impl From<FontError> for FopError {
    fn from(error: FontError) -> Self {
        match error {
            FontError::Stopped(reason) => Self::Stopped(reason),
            FontError::Other(message) => Self::Font(message),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cancelled_job_is_not_reported_as_a_font_error() {
        let stopped = FopError::from(FontError::from(StopReason::Cancelled));
        assert!(matches!(stopped, FopError::Stopped(StopReason::Cancelled)));
        let other = FopError::from(FontError::Other("no glyphs".into()));
        assert_eq!(other.to_string(), "Font error: no glyphs");
    }
}
