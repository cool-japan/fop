//! The resolver that loads nothing

use super::{ResourceData, ResourceError, ResourceRequest, ResourceResolver};

/// Refuses every request, also for `data:`
///
/// To allow `data:` only, use a [`PolicyResolver`](super::PolicyResolver) with
/// [`AccessPolicy::deny_all`](crate::AccessPolicy::deny_all).
#[derive(Clone, Copy, Debug, Default)]
pub struct DenyAll;

impl ResourceResolver for DenyAll {
    fn resolve(&self, _: &ResourceRequest<'_>) -> Result<ResourceData, ResourceError> {
        Err(ResourceError::Denied)
    }
}
