//! Fonts in directories, among them those of the platform

use fop_types::StopReason;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Directories nested deeper than this are not searched.
const MAX_DEPTH: usize = 16;

/// What tells files and directories apart, however many paths lead to them
#[cfg(unix)]
type Identity = (u64, u64);
#[cfg(not(unix))]
type Identity = PathBuf;

#[cfg(unix)]
fn identity(_: &Path, metadata: &std::fs::Metadata) -> Option<Identity> {
    use std::os::unix::fs::MetadataExt;
    Some((metadata.dev(), metadata.ino()))
}

#[cfg(not(unix))]
fn identity(path: &Path, _: &std::fs::Metadata) -> Option<Identity> {
    std::fs::canonicalize(path).ok()
}

/// Searches directories. Each directory and each file is found once only, also
/// when symbolic links lead to it again.
#[derive(Default)]
pub(super) struct Scanner {
    seen: BTreeSet<Identity>,
}

impl Scanner {
    /// The font files below `dir`, sorted by name within each directory.
    ///
    /// `checkpoint` is called for every entry.
    pub(super) fn files(
        &mut self,
        dir: &Path,
        recursive: bool,
        checkpoint: &dyn Fn() -> Result<(), StopReason>,
    ) -> Result<Vec<PathBuf>, StopReason> {
        let mut files = Vec::new();
        let depth = if recursive { MAX_DEPTH } else { 0 };
        if self.is_new(dir) {
            self.search(dir, depth, checkpoint, &mut files)?;
        }
        Ok(files)
    }

    fn is_new(&mut self, path: &Path) -> bool {
        std::fs::metadata(path)
            .ok()
            .and_then(|metadata| identity(path, &metadata))
            .is_some_and(|identity| self.seen.insert(identity))
    }

    fn search(
        &mut self,
        dir: &Path,
        depth: usize,
        checkpoint: &dyn Fn() -> Result<(), StopReason>,
        files: &mut Vec<PathBuf>,
    ) -> Result<(), StopReason> {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Ok(());
        };
        let mut paths = Vec::new();
        for entry in entries.flatten() {
            checkpoint()?;
            paths.push(entry.path());
        }
        // A listing has no defined order, but numbers of faces depend on it.
        paths.sort();
        for path in paths {
            checkpoint()?;
            if path.is_dir() {
                if depth > 0 && self.is_new(&path) {
                    self.search(&path, depth - 1, checkpoint, files)?;
                }
            } else if is_font_file(&path) && self.is_new(&path) {
                files.push(path);
            }
        }
        Ok(())
    }
}

fn is_font_file(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            ["ttf", "otf", "ttc", "otc"]
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known))
        })
}

/// The directories in which the platform keeps fonts. Unknown platforms, such as
/// WebAssembly, have none.
pub(super) fn system_font_dirs() -> Vec<PathBuf> {
    let variable = |name| std::env::var_os(name).map(PathBuf::from);
    let below = |base: Option<PathBuf>, parts: &str| base.map(|base| base.join(parts));
    let dirs = if cfg!(target_os = "linux") {
        vec![
            Some("/usr/share/fonts".into()),
            Some("/usr/local/share/fonts".into()),
            below(variable("HOME"), ".fonts"),
            below(variable("HOME"), ".local/share/fonts"),
        ]
    } else if cfg!(target_os = "macos") {
        vec![
            Some("/Library/Fonts".into()),
            Some("/System/Library/Fonts".into()),
            below(variable("HOME"), "Library/Fonts"),
        ]
    } else if cfg!(target_os = "windows") {
        vec![
            below(variable("WINDIR"), "Fonts"),
            below(variable("LOCALAPPDATA"), "Microsoft/Windows/Fonts"),
        ]
    } else {
        Vec::new()
    };
    dirs.into_iter().flatten().collect()
}
