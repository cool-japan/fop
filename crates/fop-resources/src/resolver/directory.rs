//! Resources in local files

use super::{ResourceData, ResourceError, ResourceRequest, ResourceResolver, RootError};
use crate::policy::LocalFiles;
use crate::AccessPolicy;
use std::fs::{self, File};
use std::io::{ErrorKind, Read};
use std::path::{Component, Path, PathBuf};

/// Reads the local files that an [`AccessPolicy`] allows
///
/// - Whether a file is allowed depends on where it is after all symbolic links
///   have been followed. A hard link cannot be told from another file.
/// - Only regular files are read, no directories, devices or pipes.
/// - For a path outside of the allowed directories the answer is
///   [`ResourceError::Denied`], whether something is there or not.
/// - For URIs with other schemes than `file` it is [`ResourceError::NotFound`], so
///   that a [`ChainResolver`](super::ChainResolver) goes on.
///
/// # Files that change at the same time
///
/// The file is opened after its path has been checked. Who can replace files
/// below an allowed directory at that moment can put a link there and get another
/// file read, or a pipe and keep the reader waiting. So do not allow a directory
/// in which somebody can write whom you do not trust.
#[derive(Clone, Debug)]
pub struct DirectoryResolver {
    /// The directories in it are canonical.
    policy: AccessPolicy,
}

impl DirectoryResolver {
    /// Reads files as far as the policy allows it
    ///
    /// Relative paths in the policy are relative to the present working directory.
    ///
    /// # Errors
    ///
    /// If a directory of the policy does not exist, or cannot be read.
    pub fn new(policy: &AccessPolicy) -> Result<Self, RootError> {
        let policy = policy.clone().map_roots(|path| {
            fs::canonicalize(&path).map_err(|source| RootError { path, source })
        })?;
        Ok(Self { policy })
    }

    /// Reads no files
    pub(super) fn nothing() -> Self {
        Self {
            policy: AccessPolicy::deny_all(),
        }
    }

    /// Whether the policy allows a canonical path
    fn permits(&self, path: &Path) -> bool {
        match self.policy.files() {
            LocalFiles::Any => true,
            LocalFiles::Below(roots) => roots.iter().any(|root| path.starts_with(root)),
        }
    }

    /// Whether what keeps a path from being resolved is in an allowed place
    ///
    /// Goes from the root to the component that cannot be resolved. A symbolic
    /// link without a target counts as outside, because the target may be there.
    fn fails_in_allowed_place(&self, path: &Path) -> bool {
        let mut resolved = PathBuf::new();
        for component in path.components() {
            let next = resolved.join(component);
            // On Windows, the drive without the root is relative.
            if !next.is_absolute() {
                resolved = next;
                continue;
            }
            match fs::canonicalize(&next) {
                Ok(canonical) => resolved = canonical,
                Err(_) => {
                    let is_link = fs::symlink_metadata(&next).is_ok_and(|m| m.is_symlink());
                    return !is_link && self.permits(&resolved);
                }
            }
        }
        // Somebody has just created it.
        false
    }
}

impl ResourceResolver for DirectoryResolver {
    fn resolve(&self, request: &ResourceRequest<'_>) -> Result<ResourceData, ResourceError> {
        if !self.policy.allows_kind(request.kind) {
            return Err(ResourceError::Denied);
        }
        if request.uri.scheme() != "file" {
            return Err(ResourceError::NotFound);
        }
        let path = without_dot_segments(&request.uri.to_file_path()?);
        match fs::canonicalize(&path) {
            Ok(path) if self.permits(&path) => read(&path, request.max_bytes),
            Ok(_) => Err(ResourceError::Denied),
            Err(error)
                if *self.policy.files() == LocalFiles::Any
                    || self.fails_in_allowed_place(&path) =>
            {
                Err(io_error(&error))
            }
            Err(_) => Err(ResourceError::Denied),
        }
    }
}

/// Removes `.` and `..` as in a URI, where `%2e` is the same as a dot.
///
/// The system would look for the directories in front of `..`, and a document
/// could find out with `/home/somebody/../../allowed/logo.png` whether there is a
/// `somebody`.
fn without_dot_segments(path: &Path) -> PathBuf {
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            // At the root this does nothing.
            Component::ParentDir => {
                result.pop();
            }
            component => result.push(component),
        }
    }
    result
}

/// Reads a regular file with at most `maximum` bytes.
fn read(path: &Path, maximum: u64) -> Result<ResourceData, ResourceError> {
    let io_error = |error| io_error(&error);
    // Opening a pipe would wait for a writer, and opening a device can have
    // effects, so the first check is on the path.
    if !fs::metadata(path).map_err(io_error)?.is_file() {
        return Err(ResourceError::NotAFile);
    }
    let file = File::open(path).map_err(io_error)?;
    let metadata = file.metadata().map_err(io_error)?;
    if !metadata.is_file() {
        return Err(ResourceError::NotAFile);
    }
    if metadata.len() > maximum {
        return Err(ResourceError::TooLarge { maximum });
    }
    // The file may grow, and files in /proc have the length zero.
    let mut bytes = Vec::new();
    file.take(maximum.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(io_error)?;
    let data = ResourceData {
        bytes: bytes.into(),
        media_type: None,
    };
    data.within(maximum)
}

fn io_error(error: &std::io::Error) -> ResourceError {
    match error.kind() {
        // A file where the path has a directory
        ErrorKind::NotFound | ErrorKind::NotADirectory => ResourceError::NotFound,
        kind => ResourceError::Io(kind),
    }
}
