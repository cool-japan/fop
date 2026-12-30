//! The resolver that applies an access policy

use super::{ChainResolver, ResourceData, ResourceError, ResourceRequest, ResourceResolver};
use crate::{decode_data_uri, AccessPolicy};
use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use thiserror::Error;

/// A directory of an [`AccessPolicy`] that cannot be used
///
/// The message is for the caller who set the policy, and contains the path.
#[derive(Debug, Error)]
#[error("cannot allow access below {}: {source}", path.display())]
pub struct RootError {
    /// The path as it is in the policy
    pub path: PathBuf,
    /// What the system answered
    pub source: io::Error,
}

/// Loads what an [`AccessPolicy`] allows
///
/// This is the resolver for the resources of a document. It answers `data:`
/// itself, then asks the resolvers that the caller has added, and reads `file:`
/// last. There is nothing in it that uses the network.
///
/// ```
/// use fop_resources::{
///     AccessPolicy, MemoryResolver, PolicyResolver, ResourceError, ResourceKind,
///     ResourceRequest, ResourceResolver, Uri,
/// };
/// use std::sync::Arc;
///
/// let logo = Uri::parse("https://example.org/logo.svg")?;
/// let mut added = MemoryResolver::new();
/// added.insert(&logo, *b"<svg/>");
/// let resolver = PolicyResolver::new(&AccessPolicy::deny_all(), [Arc::new(added) as _])?;
///
/// let load = |uri: &Uri| {
///     resolver.resolve(&ResourceRequest {
///         uri,
///         kind: ResourceKind::Image,
///         max_bytes: 1000,
///     })
/// };
/// assert_eq!(&*load(&logo)?.bytes, b"<svg/>");
/// assert_eq!(&*load(&Uri::parse("data:,abc")?)?.bytes, b"abc");
/// assert_eq!(load(&Uri::parse("file:///etc/passwd")?), Err(ResourceError::Denied));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug)]
pub struct PolicyResolver {
    policy: AccessPolicy,
    added: ChainResolver,
    #[cfg(feature = "fs")]
    files: super::DirectoryResolver,
}

impl PolicyResolver {
    /// Applies a policy to what is loaded from files and from the resolvers in
    /// `added`, which are asked in this order
    ///
    /// Without the feature `fs` no file is allowed, whatever the policy says.
    ///
    /// # Errors
    ///
    /// If a directory of the policy does not exist, or cannot be read.
    pub fn new(
        policy: &AccessPolicy,
        added: impl IntoIterator<Item = Arc<dyn ResourceResolver>>,
    ) -> Result<Self, RootError> {
        Ok(Self {
            #[cfg(feature = "fs")]
            files: super::DirectoryResolver::new(policy)?,
            policy: policy.clone(),
            added: ChainResolver::new(added),
        })
    }
}

impl Default for PolicyResolver {
    /// Loads only what is in the document itself, as `data:`
    fn default() -> Self {
        let policy = AccessPolicy::deny_all();
        Self {
            #[cfg(feature = "fs")]
            files: super::DirectoryResolver::nothing(),
            policy,
            added: ChainResolver::default(),
        }
    }
}

impl ResourceResolver for PolicyResolver {
    fn resolve(&self, request: &ResourceRequest<'_>) -> Result<ResourceData, ResourceError> {
        if !self.policy.allows_kind(request.kind) {
            return Err(ResourceError::Denied);
        }
        let scheme = request.uri.scheme();
        if scheme == "data" {
            return decode_data_uri(request.uri, request.max_bytes);
        }
        match self.added.resolve(request) {
            Err(ResourceError::NotFound) => {}
            result => return result?.within(request.max_bytes),
        }
        if scheme != "file" {
            return Err(ResourceError::UnsupportedScheme(scheme.to_string()));
        }
        #[cfg(feature = "fs")]
        return self.files.resolve(request);
        #[cfg(not(feature = "fs"))]
        return Err(ResourceError::Denied);
    }
}
