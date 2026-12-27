//! Resources that the caller hands over as bytes

use super::{ResourceData, ResourceError, ResourceRequest, ResourceResolver};
use crate::Uri;
use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

/// Loads resources that were added under a URI. Copies share the bytes.
#[derive(Clone, Default)]
pub struct MemoryResolver {
    resources: HashMap<Uri, Arc<[u8]>>,
}

impl MemoryResolver {
    /// A resolver without resources
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a resource, or replaces it. A fragment of the URI does not count.
    pub fn insert(&mut self, uri: &Uri, bytes: impl Into<Arc<[u8]>>) {
        self.resources.insert(uri.without_fragment(), bytes.into());
    }
}

impl fmt::Debug for MemoryResolver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.resources.keys()).finish()
    }
}

impl ResourceResolver for MemoryResolver {
    fn resolve(&self, request: &ResourceRequest<'_>) -> Result<ResourceData, ResourceError> {
        let bytes = self
            .resources
            .get(&request.uri.without_fragment())
            .ok_or(ResourceError::NotFound)?;
        let data = ResourceData {
            bytes: Arc::clone(bytes),
            media_type: None,
        };
        data.within(request.max_bytes)
    }
}
