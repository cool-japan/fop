//! Why an image cannot be used

use super::ImageFormat;
use crate::{events, ResourceError};
use fop_context::{EventId, StopReason};
use fop_types::FopError;
use thiserror::Error;

/// Why an image cannot be used
///
/// The messages contain neither the URI nor a path.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum ImageError {
    /// The whole job has to stop. This says nothing about the image.
    #[error(transparent)]
    Stopped(#[from] StopReason),
    /// The data could not be loaded
    #[error(transparent)]
    Resource(#[from] ResourceError),
    /// The format is not known, or there is no decoder for it
    #[error("{}", unsupported(*.0))]
    UnsupportedFormat(ImageFormat),
    /// There is a decoder for the format, but not for this kind of image
    #[error("this kind of {format} image is not supported: {reason}")]
    UnsupportedFeature {
        /// The format of the image
        format: ImageFormat,
        /// What the decoder does not know
        reason: String,
    },
    /// The data is not what the format prescribes, or its end is missing
    #[error("the {format} image is damaged: {reason}")]
    Damaged {
        /// The format of the image
        format: ImageFormat,
        /// What is wrong
        reason: String,
    },
    /// The image has more pixels than allowed. Nothing was allocated for them.
    #[error("the image has {width} x {height} pixels, more than the {maximum} that are allowed")]
    TooLarge {
        /// Pixels in a row
        width: u32,
        /// Number of rows
        height: u32,
        /// The number of pixels that would have been accepted
        maximum: u64,
    },
    /// The id is not from this store
    #[error("the store does not have this image")]
    UnknownId,
}

fn unsupported(format: ImageFormat) -> String {
    match format {
        ImageFormat::Unknown => "the format of the image is not known".into(),
        format => format!("{format} images are not supported"),
    }
}

impl ImageError {
    /// The name of the event that tells the user about this error, or `None` if
    /// the image is not to blame
    #[must_use]
    pub fn event_id(&self) -> Option<EventId> {
        match self {
            Self::Stopped(_) | Self::UnknownId => None,
            Self::Resource(error) => Some(error.event_id()),
            Self::UnsupportedFormat(_) | Self::UnsupportedFeature { .. } => {
                Some(events::IMAGE_UNSUPPORTED_FORMAT)
            }
            Self::Damaged { .. } => Some(events::IMAGE_DAMAGED),
            Self::TooLarge { .. } => Some(events::IMAGE_TOO_LARGE),
        }
    }

    pub(super) fn damaged(format: ImageFormat, reason: impl ToString) -> Self {
        Self::Damaged {
            format,
            reason: reason.to_string(),
        }
    }

    pub(super) fn unsupported(format: ImageFormat, reason: impl ToString) -> Self {
        Self::UnsupportedFeature {
            format,
            reason: reason.to_string(),
        }
    }
}

/// A stopped job stays a stopped job, so that it is not reported as a problem of
/// an image.
impl From<ImageError> for FopError {
    fn from(error: ImageError) -> Self {
        match error {
            ImageError::Stopped(reason) => Self::Stopped(reason),
            error => Self::Image(error.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stopped_job_is_no_problem_of_an_image() {
        let error = ImageError::from(StopReason::Cancelled);
        assert_eq!(error.event_id(), None);
        assert!(matches!(
            FopError::from(error),
            FopError::Stopped(StopReason::Cancelled)
        ));
        let error = FopError::from(ImageError::UnsupportedFormat(ImageFormat::WebP));
        assert_eq!(
            error.to_string(),
            "Image error: WebP images are not supported"
        );
    }
}
