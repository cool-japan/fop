//! Files that appear when they are complete, and output with a limit
//!
//! The front ends write pages as they are finished. An [`OutputFile`] gets them under a
//! temporary name in the directory of its target and is renamed at the end, so that nobody
//! ever sees half a document, and a run that fails leaves an older file as it was.

use fop_context::{Context, Resource};
use std::fs::{self, File, OpenOptions, Permissions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

/// So many bytes are collected before they go to the file.
const BUFFER: usize = 1 << 16;

/// The target of an output, with everything that is kept from an existing file
///
/// ```
/// use fop_render::OutputFile;
/// use std::io::Write;
///
/// # let directory = tempfile::tempdir()?;
/// let path = directory.path().join("out.txt");
/// std::fs::write(&path, "yesterday")?;
/// let mut file = OutputFile::new(&path)?.create()?;
/// file.write_all(b"today")?;
/// assert_eq!(std::fs::read(&path)?, b"yesterday");
/// file.commit()?;
/// assert_eq!(std::fs::read(&path)?, b"today");
/// # Ok::<(), std::io::Error>(())
/// ```
#[derive(Debug)]
pub struct OutputFile {
    /// The real file, if the path is a symbolic link
    target: PathBuf,
    /// Those of the existing file
    permissions: Option<Permissions>,
    /// A device or a pipe, which must not be replaced by a rename
    special: bool,
}

impl OutputFile {
    /// Looks at the target without changing it.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::IsADirectory`] and, for a file that is write-protected,
    /// [`io::ErrorKind::ReadOnlyFilesystem`], because a rename would get around that. Others
    /// if a symbolic link cannot be followed.
    pub fn new(path: &Path) -> io::Result<Self> {
        let mut file = Self {
            target: path.to_path_buf(),
            permissions: None,
            special: false,
        };
        // Windows says nothing about them that could be asked for below.
        if cfg!(windows) && std::path::absolute(path).is_ok_and(|path| is_device(&path)) {
            file.special = true;
            return Ok(file);
        }
        let Ok(metadata) = fs::metadata(path) else {
            // There may be a link to a file that does not exist yet, which must not become
            // a file itself.
            file.target = follow_links(path)?;
            return Ok(file);
        };
        if metadata.is_dir() {
            let message = "the path is a directory";
            return Err(io::Error::new(io::ErrorKind::IsADirectory, message));
        }
        file.special = !metadata.is_file();
        if !file.special {
            if metadata.permissions().readonly() {
                let message = "the file is write-protected";
                return Err(io::Error::new(io::ErrorKind::ReadOnlyFilesystem, message));
            }
            file.permissions = Some(metadata.permissions());
            file.target = fs::canonicalize(path)?;
        }
        Ok(file)
    }

    /// Starts to write under a temporary name.
    ///
    /// # Errors
    ///
    /// If the directory does not let files be made in it
    pub fn create(self) -> io::Result<StagedFile> {
        let to = if self.special {
            Staged::Held
        } else {
            let (temporary, file) = create_temporary(&self.target)?;
            // First the permissions: a private document must not be readable by others while
            // it is being written.
            if let Some(permissions) = &self.permissions {
                file.set_permissions(permissions.clone())?;
            }
            Staged::Temporary(temporary, Some(file))
        };
        Ok(StagedFile {
            target: self.target,
            is_new: self.permissions.is_none() && !self.special,
            buffer: Vec::new(),
            to,
        })
    }
}

/// A file that is written under a temporary name, which is removed again if there is no
/// [`StagedFile::commit`]
#[derive(Debug)]
pub struct StagedFile {
    target: PathBuf,
    /// Whether there was no such file before
    is_new: bool,
    buffer: Vec<u8>,
    to: Staged,
}

#[derive(Debug)]
enum Staged {
    /// The file is closed when it is complete, because a document can have thousands.
    Temporary(TemporaryFile, Option<File>),
    /// The data for a device or a pipe, which cannot take them back, stay in the buffer.
    Held,
}

impl StagedFile {
    /// Writes everything to the disk. There can be no lack of room after this, so it is
    /// done for all files before the first of them is given its name.
    ///
    /// # Errors
    ///
    /// Those of the file
    pub fn complete(&mut self) -> io::Result<()> {
        self.flush()?;
        if let Staged::Temporary(_, file) = &mut self.to {
            if let Some(file) = file.take() {
                file.sync_all()?;
            }
            self.buffer = Vec::new();
        }
        Ok(())
    }

    /// Completes the file and gives it its name.
    ///
    /// # Errors
    ///
    /// Those of the file; there is no new one then, and an older one is as it was
    pub fn commit(mut self) -> io::Result<Committed> {
        self.complete()?;
        match self.to {
            Staged::Temporary(temporary, _) => temporary.rename(&self.target)?,
            Staged::Held => OpenOptions::new()
                .write(true)
                .open(&self.target)?
                .write_all(&self.buffer)?,
        }
        Ok(Committed(self.is_new.then_some(self.target)))
    }

    /// Gives all files of a document their names, or none of them. The paths are those that
    /// the caller knows them by, and are returned.
    ///
    /// # Errors
    ///
    /// The first one, with the path of its file
    pub fn commit_all(files: Vec<(PathBuf, Self)>) -> Result<Vec<PathBuf>, (PathBuf, io::Error)> {
        let mut committed = Vec::new();
        let mut names = Vec::new();
        for (path, file) in files {
            match file.commit() {
                Ok(file) => committed.push(file),
                Err(error) => {
                    committed.into_iter().for_each(Committed::undo);
                    return Err((path, error));
                }
            }
            names.push(path);
        }
        Ok(names)
    }

    /// The name that the file has until [`Self::commit`]. A device or a pipe has none.
    #[must_use]
    pub fn temporary_path(&self) -> Option<&Path> {
        match &self.to {
            Staged::Temporary(TemporaryFile(path), _) => path.as_deref(),
            Staged::Held => None,
        }
    }

    /// The content so far
    ///
    /// # Errors
    ///
    /// Those of the file
    pub fn read(&mut self) -> io::Result<Vec<u8>> {
        self.flush()?;
        match &self.to {
            Staged::Temporary(TemporaryFile(Some(path)), _) => fs::read(path),
            Staged::Temporary(..) | Staged::Held => Ok(self.buffer.clone()),
        }
    }
}

impl Write for StagedFile {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.buffer.extend_from_slice(data);
        if self.buffer.len() >= BUFFER {
            self.flush()?;
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if let Staged::Temporary(TemporaryFile(Some(path)), file) = &mut self.to {
            if self.buffer.is_empty() {
                return Ok(());
            }
            let file = match file {
                Some(file) => file,
                None => file.insert(OpenOptions::new().append(true).open(path)?),
            };
            file.write_all(&self.buffer)?;
            self.buffer.clear();
        }
        Ok(())
    }
}

/// A file that has its name
#[derive(Debug)]
#[must_use = "dropping it keeps the file"]
pub struct Committed(Option<PathBuf>);

impl Committed {
    /// Removes the file again, if there was none before: one of several files of a document
    /// is of no use if another could not be written.
    pub fn undo(self) {
        if let Some(path) = self.0 {
            remove_quietly(&path);
        }
    }
}

fn remove_quietly(path: &Path) {
    if let Err(e) = fs::remove_file(path) {
        log::warn!("Could not remove {}: {e}", path.display());
    }
}

/// Whether an absolute path of Windows is that of a device: `NUL` becomes `\\.\NUL`.
fn is_device(absolute: &Path) -> bool {
    absolute
        .as_os_str()
        .as_encoded_bytes()
        .starts_with(br"\\.\")
}

/// The path that a symbolic link finally names, whether it exists or not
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

/// Removes the file unless it has been renamed
#[derive(Debug)]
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
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path);
        match file {
            Ok(file) => return Ok((TemporaryFile(Some(path)), file)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other("no free name for a temporary file"))
}

/// Counts what is written against [`Resource::OutputBytes`] of a job
///
/// Beyond the limit, writing fails, and the context has the reason.
#[derive(Debug)]
pub struct LimitedOutput<W> {
    context: Context,
    output: W,
}

impl<W: Write> LimitedOutput<W> {
    /// Writes to `output`.
    pub fn new(context: &Context, output: W) -> Self {
        Self {
            context: context.clone(),
            output,
        }
    }

    /// The output with everything that was written
    pub fn into_inner(self) -> W {
        self.output
    }
}

impl<W: Write> Write for LimitedOutput<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.write_all(data).map(|()| data.len())
    }

    fn write_all(&mut self, data: &[u8]) -> io::Result<()> {
        // A length always fits.
        self.context
            .charge(Resource::OutputBytes, data.len() as u64)
            .map_err(io::Error::other)?;
        self.output.write_all(data)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.output.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fop_context::Limits;

    fn names(dir: &Path) -> Vec<String> {
        let entries = fs::read_dir(dir).expect("test: read dir");
        let name = |entry: io::Result<fs::DirEntry>| entry.expect("test: entry").file_name();
        let mut names: Vec<String> = entries
            .map(|entry| name(entry).to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn write(path: &Path, data: &[u8]) -> io::Result<()> {
        let mut file = OutputFile::new(path)?.create()?;
        file.write_all(data)?;
        file.commit().map(|_| ())
    }

    /// Nobody sees a file before it is complete, and nothing is left of a run that stops
    /// before that.
    #[test]
    fn files_that_are_not_committed_vanish() {
        let dir = tempfile::tempdir().expect("test: temp dir");
        let path = dir.path().join("a.pdf");
        for old in [None, Some("yesterday")] {
            if let Some(old) = old {
                fs::write(&path, old).expect("test: write");
            }
            let before = names(dir.path());
            let mut file = OutputFile::new(&path)
                .and_then(OutputFile::create)
                .expect("test: create");
            file.write_all(&vec![b'x'; 3 * BUFFER])
                .expect("test: write");
            assert_eq!(names(dir.path()).len(), before.len() + 1);
            assert_eq!(fs::read_to_string(&path).ok().as_deref(), old);
            assert_eq!(file.read().expect("test: read").len(), 3 * BUFFER);
            // More can follow after the file has been closed.
            file.complete().expect("test: complete");
            file.write_all(b"y").expect("test: write");
            let content = file.read().expect("test: read");
            assert_eq!(
                (content.len(), content.last()),
                (3 * BUFFER + 1, Some(&b'y'))
            );
            drop(file);
            assert_eq!(names(dir.path()), before);
            assert_eq!(fs::read_to_string(&path).ok().as_deref(), old);
        }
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
    fn only_new_files_can_be_undone() {
        let dir = tempfile::tempdir().expect("test: temp dir");
        let (new, old) = (dir.path().join("new"), dir.path().join("old"));
        fs::write(&old, "x").expect("test: write");
        for path in [&new, &old] {
            let file = OutputFile::new(path).and_then(OutputFile::create);
            let done = file.and_then(StagedFile::commit).expect("test: commit");
            assert!(path.exists());
            done.undo();
        }
        assert_eq!(names(dir.path()), ["old"]);
    }

    #[test]
    fn all_files_get_their_names_or_none() {
        let dir = tempfile::tempdir().expect("test: temp dir");
        let start = |name: &str| {
            let path = dir.path().join(name);
            let file = OutputFile::new(&path).and_then(OutputFile::create);
            let mut file = file.expect("test: create");
            file.write_all(name.as_bytes()).expect("test: write");
            (path, file)
        };
        let files = vec![start("1"), start("2"), start("3")];
        // Meanwhile somebody makes a directory with the name of the second file.
        fs::create_dir(dir.path().join("2")).expect("test: mkdir");
        let (path, _) = StagedFile::commit_all(files).expect_err("test: 2 is a directory");
        assert_eq!(path, dir.path().join("2"));
        assert_eq!(names(dir.path()), ["2"]);

        let files = vec![start("1"), start("3")];
        let paths = StagedFile::commit_all(files).expect("test: commit");
        assert_eq!(paths, [dir.path().join("1"), dir.path().join("3")]);
        assert_eq!(names(dir.path()), ["1", "2", "3"]);
        assert_eq!(fs::read(&paths[1]).expect("test: read"), b"3");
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
        assert_eq!(error.kind(), io::ErrorKind::ReadOnlyFilesystem);
        assert_eq!(fs::read(&path).expect("test: read"), b"old");
        let error = write(dir.path(), b"new").expect_err("a directory");
        assert_eq!(error.kind(), io::ErrorKind::IsADirectory);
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
        assert_eq!(error.to_string(), "too many levels of symbolic links");
        assert!(circle.is_symlink());
    }

    #[test]
    fn devices_of_windows_are_known_by_their_paths() {
        assert!(is_device(Path::new(r"\\.\NUL")));
        for path in [
            r"C:\NUL.d\a.pdf",
            r"\\server\share\a.pdf",
            r"\\?\C:\a.pdf",
            "/dev/null",
        ] {
            assert!(!is_device(Path::new(path)), "{path}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn output_can_go_to_nowhere() {
        write(Path::new("NUL"), b"new").expect("test: the device");
        assert!(!fs::read_dir(".")
            .expect("test: directory")
            .flatten()
            .any(|entry| { entry.file_name().to_string_lossy().starts_with(".fop-") }));
    }

    #[test]
    fn a_name_of_the_maximum_length_is_possible() {
        let dir = tempfile::tempdir().expect("test: temp dir");
        let path = dir.path().join(format!("{}.pdf", "n".repeat(251)));
        write(&path, b"new").expect("must write");
        assert_eq!(fs::read(&path).expect("test: read"), b"new");
    }

    #[test]
    fn output_beyond_the_limit_stops_the_job() {
        let limits = Limits::default().with_max_output_bytes(Some(5));
        let context = Context::builder().limits(limits).build();
        let context = context.expect("test: context");
        let mut output = LimitedOutput::new(&context, Vec::new());
        output.write_all(b"12345").expect("test: at the limit");
        output.write_all(b"6").expect_err("test: beyond it");
        assert_eq!(output.into_inner(), b"12345");
        assert!(context.checkpoint().is_err());
    }
}
