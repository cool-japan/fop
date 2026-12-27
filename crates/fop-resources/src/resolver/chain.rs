//! Several resolvers, one after the other

use super::{ResourceData, ResourceError, ResourceRequest, ResourceResolver};
use std::fmt;
use std::sync::Arc;

/// Asks one resolver after the other, as long as the answer is
/// [`ResourceError::NotFound`]
///
/// Every other error is final. In particular, what one resolver denies is not
/// asked of the next.
#[derive(Clone, Default)]
pub struct ChainResolver {
    resolvers: Vec<Arc<dyn ResourceResolver>>,
}

impl ChainResolver {
    /// A chain that asks in the given order
    #[must_use]
    pub fn new(resolvers: impl IntoIterator<Item = Arc<dyn ResourceResolver>>) -> Self {
        Self {
            resolvers: resolvers.into_iter().collect(),
        }
    }
}

impl fmt::Debug for ChainResolver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ChainResolver({} resolvers)", self.resolvers.len())
    }
}

impl ResourceResolver for ChainResolver {
    fn resolve(&self, request: &ResourceRequest<'_>) -> Result<ResourceData, ResourceError> {
        self.resolvers
            .iter()
            .map(|resolver| resolver.resolve(request))
            .find(|result| !matches!(result, Err(ResourceError::NotFound)))
            .unwrap_or(Err(ResourceError::NotFound))
    }
}
