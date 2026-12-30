//! Names of events, limited resources, and the reasons why a job stops
//!
//! These are the parts of the job context that errors carry. The context itself,
//! with limits, cancellation and the delivery of events, is in `fop-context`.

use std::fmt;
use thiserror::Error;

/// The name of a kind of event, such as `fonts.glyph-missing`
///
/// A name is stable, so a caller can filter on it. The part before the first dot
/// is the area that reports the event. It is not an enum: every crate declares
/// its own names as constants.
///
/// ```
/// use fop_types::EventId;
///
/// const GLYPH_MISSING: EventId = EventId::new("fonts.glyph-missing");
/// assert_eq!(GLYPH_MISSING.as_str(), "fonts.glyph-missing");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EventId(&'static str);

impl EventId {
    /// Declare a name: lower-case words joined by hyphens, in parts separated by
    /// dots
    #[must_use = "this returns a new value without modifying anything"]
    pub const fn new(name: &'static str) -> Self {
        Self(name)
    }

    /// The name as text
    #[must_use = "the result should be used"]
    pub const fn as_str(self) -> &'static str {
        self.0
    }
}

impl fmt::Display for EventId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

/// Something a job uses up, and that a caller can limit
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Resource {
    /// Bytes of the document
    InputBytes,
    /// Nodes of the formatting object tree
    Nodes,
    /// Elements that are open at once
    Depth,
    /// Pages of the output
    Pages,
    /// Areas made by layout
    Areas,
    /// Pixels of one image
    ImagePixels,
    /// Bytes of one image, font or other external resource
    ResourceBytes,
    /// Bytes of the output
    OutputBytes,
    /// Bytes that a stylesheet needs for strings, sequences, its compiled form and what it
    /// parses
    StylesheetMemory,
    /// Fonts in use
    Fonts,
}

impl fmt::Display for Resource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InputBytes => "input bytes",
            Self::Nodes => "nodes",
            Self::Depth => "nesting depth",
            Self::Pages => "pages",
            Self::Areas => "areas",
            Self::ImagePixels => "pixels of an image",
            Self::ResourceBytes => "bytes of a resource",
            Self::OutputBytes => "output bytes",
            Self::StylesheetMemory => "bytes of memory for the stylesheet",
            Self::Fonts => "fonts",
        })
    }
}

/// Why a job was stopped before its end
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Error)]
#[non_exhaustive]
pub enum StopReason {
    /// The caller cancelled the job
    #[error("the job was cancelled")]
    Cancelled,
    /// The time given to the job is over
    #[error("the time limit of the job is exceeded")]
    DeadlineExceeded,
    /// The job needs more of something than the caller allows
    #[error("limit exceeded: {resource} (maximum {maximum})")]
    LimitExceeded {
        /// What is limited
        resource: Resource,
        /// The greatest amount that is allowed
        maximum: u64,
    },
    /// The policy or the receiver of events asked to stop at this event
    #[error("stopped by the event {0}")]
    AbortedByEvent(EventId),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FopError;

    #[test]
    fn a_stopped_job_is_not_reported_as_another_error() {
        let reason = StopReason::LimitExceeded {
            resource: Resource::Pages,
            maximum: 10,
        };
        let error = FopError::from(reason);
        assert!(matches!(error, FopError::Stopped(r) if r == reason));
        assert_eq!(
            error.to_string(),
            "Processing stopped: limit exceeded: pages (maximum 10)"
        );
    }

    #[test]
    fn an_abort_names_its_event() {
        const ID: EventId = EventId::new("layout.keep-broken");
        assert_eq!(
            StopReason::AbortedByEvent(ID).to_string(),
            "stopped by the event layout.keep-broken"
        );
    }
}
