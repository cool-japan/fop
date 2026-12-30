//! Loading resources: the interface, and its implementations

mod chain;
mod deny;
#[cfg(feature = "fs")]
mod directory;
mod memory;
mod policy;

pub use self::{chain::*, deny::*, memory::*, policy::*};
#[cfg(feature = "fs")]
pub use directory::*;

use crate::{events, Uri, UriError};
use fop_context::EventId;
use std::fmt;
use std::sync::Arc;
use thiserror::Error;

/// What a resource is needed for
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ResourceKind {
    /// A picture, for example of `fo:external-graphic`
    Image,
    /// A font that the document names
    Font,
    /// An XSLT stylesheet, or a part of it
    Stylesheet,
    /// A file that a stylesheet reads with `document()` and the like, an external entity or
    /// document type of a stylesheet, or one that an XML catalog leads to
    Entity,
    /// An external entity or document type that the XML document for a stylesheet names
    /// itself. Whoever writes the document chooses the file, and its text gets into the
    /// output, so [`AccessPolicy::any_local_file`](crate::AccessPolicy::any_local_file)
    /// does not allow this kind.
    InputEntity,
    /// Hyphenation patterns
    Hyphenation,
    /// An ICC profile
    ColorProfile,
    /// A file that becomes a part of the output, for example of `pdf:embedded-file`
    EmbeddedFile,
}

/// A request for a resource
#[derive(Clone, Copy, Debug)]
pub struct ResourceRequest<'a> {
    /// The absolute URI. A fragment does not matter for loading.
    pub uri: &'a Uri,
    /// What the resource is needed for
    pub kind: ResourceKind,
    /// The largest size that the caller accepts
    pub max_bytes: u64,
}

/// The content of a resource
#[derive(Clone, PartialEq, Eq)]
pub struct ResourceData {
    /// The content
    pub bytes: Arc<[u8]>,
    /// The media type that came with the content, such as `image/png`. It is not
    /// checked against the content.
    pub media_type: Option<String>,
}

impl ResourceData {
    /// Refuses content that is larger than allowed.
    fn within(self, maximum: u64) -> Result<Self, ResourceError> {
        // A length always fits.
        if self.bytes.len() as u64 > maximum {
            return Err(ResourceError::TooLarge { maximum });
        }
        Ok(self)
    }
}

impl fmt::Debug for ResourceData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResourceData")
            .field("bytes", &self.bytes.len())
            .field("media_type", &self.media_type)
            .finish()
    }
}

/// Loads resources
///
/// A caller implements this to serve resources from a database or over the
/// network. [`PolicyResolver`] combines it with the resolvers of this crate.
pub trait ResourceResolver: Send + Sync {
    /// Loads a resource
    ///
    /// # Errors
    ///
    /// [`ResourceError::NotFound`] if this resolver does not have the resource.
    /// Only then others are asked, so this is also the answer for URIs that this
    /// resolver is not responsible for. Every other error is final.
    fn resolve(&self, request: &ResourceRequest<'_>) -> Result<ResourceData, ResourceError>;
}

/// Why a resource could not be loaded
///
/// The messages contain neither the URI nor a path.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum ResourceError {
    /// The policy does not allow the resource. Outside of the allowed
    /// directories this is also the answer for files that do not exist, so that a
    /// document cannot find out which files there are.
    #[error("access is not allowed")]
    Denied,
    /// There is no such resource
    #[error("the resource does not exist")]
    NotFound,
    /// The resource has more bytes than the request accepts
    #[error("the resource has more than {maximum} bytes")]
    TooLarge {
        /// The number of bytes that would have been accepted
        maximum: u64,
    },
    /// The path names a directory, a device, a pipe or a socket
    #[error("this is not a regular file")]
    NotAFile,
    /// Nothing can load URIs with this scheme
    #[error("nothing can load URIs with the scheme \"{0}\"")]
    UnsupportedScheme(String),
    /// The URI cannot be used
    #[error("{0}")]
    Invalid(String),
    /// Reading failed
    #[error("reading failed: {0}")]
    Io(std::io::ErrorKind),
}

impl ResourceError {
    /// The name of the event that tells the user about this error
    #[must_use]
    pub fn event_id(&self) -> EventId {
        match self {
            Self::Denied => events::DENIED,
            Self::NotFound | Self::NotAFile | Self::Invalid(_) | Self::Io(_) => events::NOT_FOUND,
            Self::TooLarge { .. } => events::TOO_LARGE,
            Self::UnsupportedScheme(_) => events::UNSUPPORTED_SCHEME,
        }
    }
}

impl From<UriError> for ResourceError {
    fn from(error: UriError) -> Self {
        Self::Invalid(error.to_string())
    }
}

#[cfg(test)]
mod tests;
