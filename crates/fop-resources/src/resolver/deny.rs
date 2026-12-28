//! The resolver that loads nothing

use super::{ResourceData, ResourceError, ResourceRequest, ResourceResolver};

/// Refuses every request, also for `data:`
///
/// To allow `data:` only, use the default of
/// [`PolicyResolver`](super::PolicyResolver).
#[derive(Clone, Copy, Debug, Default)]
pub struct DenyAll;

impl ResourceResolver for DenyAll {
    fn resolve(&self, _: &ResourceRequest<'_>) -> Result<ResourceData, ResourceError> {
        Err(ResourceError::Denied)
    }
}
