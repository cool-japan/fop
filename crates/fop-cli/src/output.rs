//! Writing the result: all or nothing.
//!
//! Files are written under a temporary name in the target directory and renamed
//! when they are complete, so nobody ever sees a half-written document. The file
//! of an earlier run is removed first, so that a script that only looks at the
//! output file cannot take it for the result of a run that failed.

use log::warn;
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions, Permissions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::error::{CliError, CliResult, ErrorContext, ErrorKind};

/// Write the document to stdout.
pub fn write_stdout(data: &[u8]) -> CliResult<()> {
    let mut stdout = io::stdout().lock();
    match stdout.write_all(data).and_then(|()| stdout.flush()) {
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Err(CliError::broken_pipe()),
        result => result.or_error(ErrorKind::Io, || "Failed to write to stdout".to_string()),
    }
}

/// Several files that are written one after the other. Either all of them appear under
/// their final names or none does.
#[derive(Default)]
pub struct Staging(Vec<(OutputFile, Staged)>);

impl Staging {
    /// Write a file under a temporary name. It is removed again if there is no
    /// [`Self::commit`].
    pub fn add(&mut self, file: OutputFile, data: Vec<u8>) -> CliResult<()> {
        let staged = file
            .stage(data)
            .or_error(ErrorKind::Io, || file.failed("write"))?;
        self.0.push((file, staged));
        Ok(())
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Give all files their final names, which are returned.
    pub fn commit(self) -> CliResult<Vec<PathBuf>> {
        let mut done: Vec<OutputFile> = Vec::new();
        for (file, staged) in self.0 {
            if let Err(e) = file.commit(staged) {
                let written = done.iter().filter(|file| !file.special);
                written.for_each(|file| remove_quietly(&file.target));
                return Err(e).or_error(ErrorKind::Io, || file.failed("write"));
            }
            done.push(file);
        }
        Ok(done.into_iter().map(|file| file.path).collect())
    }
}

/// What a file has before it gets its final name
enum Staged {
    Temporary(TemporaryFile),
    /// The data for a device or a pipe, which cannot take them back
    Held(Vec<u8>),
}

fn remove_quietly(path: &Path) {
    if let Err(e) = fs::remove_file(path) {
        warn!("Could not remove {}: {e}", path.display());
    }
}

/// A file to be written, with everything that is kept from an existing one.
#[derive(Debug)]
pub struct OutputFile {
    /// The name from the command line, for messages.
    path: PathBuf,
    /// The real file, if `path` is a symbolic link.
    target: PathBuf,
    /// Permissions of the existing file.
    permissions: Option<Permissions>,
    /// A device or a pipe, which must not be replaced by a rename.
    special: bool,
}

impl OutputFile {
    /// Look at the target without changing it.
    pub fn new(path: &Path) -> CliResult<Self> {
        let mut file = Self {
            path: path.to_path_buf(),
            target: path.to_path_buf(),
            permissions: None,
            special: false,
        };
        let Ok(metadata) = fs::metadata(path) else {
            // A failed run removes the file behind a symbolic link; the next one
            // must create that file again and not replace the link.
            file.target = follow_links(path).or_error(ErrorKind::Io, || file.failed("resolve"))?;
            return Ok(file);
        };
        if metadata.is_dir() {
            return Err(CliError::io(format!(
                "Output path is a directory: {}",
                path.display()
            )));
        }
        file.special = !metadata.is_file();
        if !file.special {
            // Removing or renaming would get around the write protection.
            if metadata.permissions().readonly() {
                return Err(CliError::io(format!(
                    "Output file is write-protected: {}",
                    path.display()
                )));
            }
            file.permissions = Some(metadata.permissions());
            file.target =
                fs::canonicalize(path).or_error(ErrorKind::Io, || file.failed("resolve"))?;
        }
        Ok(file)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Remove the result of an earlier run.
    ///
    /// This happens before the conversion and not when it has failed, so that
    /// it also works for a run that is killed or overflows its stack.
    pub fn remove_old(&self) -> CliResult<()> {
        if self.permissions.is_some() {
            fs::remove_file(&self.target).or_error(ErrorKind::Io, || self.failed("replace"))?;
        }
        Ok(())
    }

    fn failed(&self, verb: &str) -> String {
        format!("Failed to {verb} output file: {}", self.path.display())
    }

    /// Write the data under a temporary name.
    fn stage(&self, data: Vec<u8>) -> io::Result<Staged> {
        if self.special {
            return Ok(Staged::Held(data));
        }
        let (temporary, mut file) = create_temporary(&self.target)?;
        // First the permissions: a private document must not be readable by
        // others while it is being written.
        if let Some(permissions) = &self.permissions {
            file.set_permissions(permissions.clone())?;
        }
        file.write_all(&data)?;
        file.sync_all()?;
        Ok(Staged::Temporary(temporary))
    }

    /// Give the file its final name.
    fn commit(&self, staged: Staged) -> io::Result<()> {
        match staged {
            Staged::Temporary(temporary) => temporary.rename(&self.target),
            Staged::Held(data) => OpenOptions::new()
                .write(true)
                .open(&self.target)?
                .write_all(&data),
        }
    }
}

/// The path that a symbolic link finally names, whether it exists or not.
fn follow_links(path: &Path) -> io::Result<PathBuf> {
    let mut path = path.to_path_buf();
    // The same limit as in the Linux kernel
    for _ in 0..40 {
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_symlink() => {
                let target = fs::read_link(&path)?;
                // An absolute target replaces the whole path.
                path = path
                    .parent()
                    .map_or_else(|| target.clone(), |parent| parent.join(&target));
            }
            _ => return Ok(path),
        }
    }
    Err(io::Error::other("too many levels of symbolic links"))
}

/// Removes the file unless it has been renamed.
struct TemporaryFile(Option<PathBuf>);

impl TemporaryFile {
    fn rename(mut self, target: &Path) -> io::Result<()> {
        if let Some(path) = &self.0 {
            fs::rename(path, target)?;
        }
        self.0 = None;
        Ok(())
    }
}

impl Drop for TemporaryFile {
    fn drop(&mut self) {
        if let Some(path) = &self.0 {
            remove_quietly(path);
        }
    }
}

fn create_temporary(target: &Path) -> io::Result<(TemporaryFile, File)> {
    if target.file_name().is_none() {
        return Err(io::Error::other("the path has no file name"));
    }
    // All pages of a document have their temporary files at the same time, so
    // every file gets a number of its own. The attempts are only for files that
    // another process with the same number has left behind.
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    for _ in 0..100 {
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        // Not derived from the target, whose name may have the maximum length.
        let path = target.with_file_name(format!(".fop-{}-{number}.tmp", std::process::id()));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((TemporaryFile(Some(path)), file)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other("no free name for a temporary file"))
}

/// Names of the files of a document with one image per page: the first page
/// gets the requested name, page 2 of `out.png` is `out-page2.png`.
pub fn page_file_name(requested: &Path, page: usize) -> PathBuf {
    if page == 1 {
        return requested.to_path_buf();
    }
    let mut name = requested
        .file_stem()
        .map(OsString::from)
        .unwrap_or_default();
    name.push(format!("-page{page}"));
    if let Some(extension) = requested.extension() {
        name.push(".");
        name.push(extension);
    }
    requested.with_file_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .expect("test: read dir")
            .map(|e| {
                e.expect("test: entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        names.sort();
        names
    }

    #[test]
    fn page_names() {
        let name = |requested, page| page_file_name(Path::new(requested), page);
        assert_eq!(name("d/out.png", 1), Path::new("d/out.png"));
        assert_eq!(name("d/out.png", 12), Path::new("d/out-page12.png"));
        assert_eq!(name("out.JPEG", 2), Path::new("out-page2.JPEG"));
        assert_eq!(name("out", 2), Path::new("out-page2"));
    }

    fn write_files(files: impl IntoIterator<Item = (OutputFile, Vec<u8>)>) -> CliResult<()> {
        let mut staging = Staging::default();
        for (file, data) in files {
            staging.add(file, data)?;
        }
        staging.commit().map(|_| ())
    }

    fn write(path: &Path, data: &[u8]) -> CliResult<()> {
        let file = OutputFile::new(path)?;
        file.remove_old()?;
        write_files([(file, data.to_vec())])
    }

    /// Nobody sees a page before all are complete, and nothing is left of a run that
    /// stops before that.
    #[test]
    fn files_that_are_not_committed_vanish() {
        let dir = tempfile::tempdir().expect("test: temp dir");
        let path = dir.path().join("1.png");
        let mut staging = Staging::default();
        let file = OutputFile::new(&path).expect("test: new");
        staging.add(file, b"x".to_vec()).expect("must write");
        assert!(!path.exists());
        assert_eq!((staging.len(), names(dir.path()).len()), (1, 1));
        drop(staging);
        assert!(names(dir.path()).is_empty());
    }

    #[test]
    fn replaces_the_content_and_leaves_no_temporary_file() {
        let dir = tempfile::tempdir().expect("test: temp dir");
        let path = dir.path().join("a.pdf");
        fs::write(&path, "a much longer old content").expect("test: write");
        write(&path, b"new").expect("must write");
        assert_eq!(fs::read(&path).expect("test: read"), b"new");
        assert_eq!(names(dir.path()), ["a.pdf"]);
    }

    #[test]
    fn one_impossible_file_prevents_all_of_them() {
        let dir = tempfile::tempdir().expect("test: temp dir");
        let files = [dir.path().join("1.png"), dir.path().join("missing/2.png")]
            .map(|path| (OutputFile::new(&path).expect("test: new"), b"x".to_vec()));
        let error = write_files(files).expect_err("the directory does not exist");
        assert_eq!(error.kind, ErrorKind::Io);
        assert!(names(dir.path()).is_empty());
    }

    #[test]
    fn hundreds_of_pages_can_be_written() {
        let dir = tempfile::tempdir().expect("test: temp dir");
        let files: Vec<_> = (1..=250)
            .map(|page| {
                let path = page_file_name(&dir.path().join("out.svg"), page);
                let file = OutputFile::new(&path).expect("test: new");
                (file, page.to_string().into_bytes())
            })
            .collect();
        write_files(files).expect("must write");
        assert_eq!(names(dir.path()).len(), 250);
        let last = fs::read(dir.path().join("out-page250.svg")).expect("test: read");
        assert_eq!(last, b"250");
    }

    #[test]
    fn a_write_protected_file_is_kept() {
        let dir = tempfile::tempdir().expect("test: temp dir");
        let path = dir.path().join("a.pdf");
        fs::write(&path, "old").expect("test: write");
        let mut permissions = fs::metadata(&path).expect("test: metadata").permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&path, permissions).expect("test: chmod");
        let error = write(&path, b"new").expect_err("must not be replaced");
        assert!(error.message().contains("write-protected"));
        assert_eq!(fs::read(&path).expect("test: read"), b"old");
    }

    #[cfg(unix)]
    #[test]
    fn symbolic_links_and_permissions_are_kept() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("test: temp dir");
        let real = dir.path().join("real.pdf");
        let link = dir.path().join("link.pdf");
        fs::write(&real, "old").expect("test: write");
        fs::set_permissions(&real, Permissions::from_mode(0o600)).expect("test: chmod");
        std::os::unix::fs::symlink(&real, &link).expect("test: symlink");
        write(&link, b"new").expect("must write");
        assert!(link.is_symlink());
        assert_eq!(fs::read(&real).expect("test: read"), b"new");
        let mode = fs::metadata(&real).expect("test: metadata").permissions();
        assert_eq!(mode.mode() & 0o777, 0o600);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_without_a_file_is_followed() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().expect("test: temp dir");
        fs::create_dir(dir.path().join("sub")).expect("test: mkdir");
        let link = dir.path().join("link.pdf");
        // link.pdf -> sub/second.pdf -> real.pdf (relative to sub)
        symlink("sub/second.pdf", &link).expect("test: symlink");
        symlink("real.pdf", dir.path().join("sub/second.pdf")).expect("test: symlink");
        write(&link, b"new").expect("must write");
        assert!(link.is_symlink());
        let real = dir.path().join("sub/real.pdf");
        assert!(!real.is_symlink());
        assert_eq!(fs::read(real).expect("test: read"), b"new");

        let circle = dir.path().join("circle.pdf");
        symlink("circle.pdf", &circle).expect("test: symlink");
        let error = write(&circle, b"new").expect_err("there is no target");
        assert_eq!(error.kind, ErrorKind::Io);
        assert!(circle.is_symlink());
    }

    #[test]
    fn a_name_of_the_maximum_length_is_possible() {
        let dir = tempfile::tempdir().expect("test: temp dir");
        let path = dir.path().join(format!("{}.pdf", "n".repeat(251)));
        write(&path, b"new").expect("must write");
        assert_eq!(fs::read(&path).expect("test: read"), b"new");
    }
}
