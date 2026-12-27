//! What a document may load

use crate::ResourceKind;
use std::path::PathBuf;

/// What a document may load
///
/// The policy is about resources that the document names. What the caller hands
/// over, such as the content of a
/// [`MemoryResolver`](crate::MemoryResolver) or a resolver of its own, is allowed
/// with it, unless the kind of the resource is not. A `data:` URI needs no access
/// to anything, so every policy allows it.
///
/// Nothing here opens a network connection. A caller that wants `http:` supplies
/// a [`ResourceResolver`](crate::ResourceResolver) for it.
///
/// [`PolicyResolver`](crate::PolicyResolver) applies the policy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccessPolicy {
    files: LocalFiles,
    denied_kinds: Vec<ResourceKind>,
}

/// The local files that a document may read
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LocalFiles {
    /// These files, and what is below these directories
    Below(Vec<PathBuf>),
    Any,
}

impl AccessPolicy {
    /// No local files
    #[must_use]
    pub fn deny_all() -> Self {
        Self::below([])
    }

    /// Files below these directories, also in directories inside of them. A path
    /// of a file allows this file.
    ///
    /// A symbolic link is followed only if its target is allowed too.
    #[must_use]
    pub fn below(roots: impl IntoIterator<Item = PathBuf>) -> Self {
        Self {
            files: LocalFiles::Below(roots.into_iter().collect()),
            denied_kinds: Vec::new(),
        }
    }

    /// Every file that the process can read
    ///
    /// For documents that the user trusts, not for those that a service gets.
    #[must_use]
    pub fn any_local_file() -> Self {
        Self {
            files: LocalFiles::Any,
            denied_kinds: Vec::new(),
        }
    }

    /// Allows or forbids a kind of resource, wherever it comes from. All kinds
    /// are allowed at first.
    #[must_use]
    pub fn allow_kind(mut self, kind: ResourceKind, allowed: bool) -> Self {
        self.denied_kinds.retain(|denied| *denied != kind);
        if !allowed {
            self.denied_kinds.push(kind);
        }
        self
    }

    /// Whether resources of a kind may be loaded at all
    #[must_use]
    pub fn allows_kind(&self, kind: ResourceKind) -> bool {
        !self.denied_kinds.contains(&kind)
    }

    #[cfg(feature = "fs")]
    pub(crate) fn files(&self) -> &LocalFiles {
        &self.files
    }

    /// Replaces the allowed paths, unless one of them fails.
    #[cfg(feature = "fs")]
    pub(crate) fn map_roots<E>(
        mut self,
        replace: impl FnMut(PathBuf) -> Result<PathBuf, E>,
    ) -> Result<Self, E> {
        if let LocalFiles::Below(roots) = self.files {
            self.files =
                LocalFiles::Below(roots.into_iter().map(replace).collect::<Result<_, _>>()?);
        }
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_can_be_forbidden_and_allowed_again() {
        let policy = AccessPolicy::any_local_file().allow_kind(ResourceKind::Font, false);
        assert!(!policy.allows_kind(ResourceKind::Font));
        assert!(policy.allows_kind(ResourceKind::Image));
        let policy = policy.allow_kind(ResourceKind::Font, true);
        assert!(policy.allows_kind(ResourceKind::Font));
        assert_eq!(policy, AccessPolicy::any_local_file());
    }
}
