//! Writing the result: files appear when all of them are complete.

use fop_context::Resource;
use fop_render::{OutputFile, StagedFile};
use std::ffi::OsString;
use std::fmt;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use crate::error::{CliError, CliResult, ErrorContext, ErrorKind};
use crate::session::Session;
use crate::signals;

/// So many bytes are collected before they go to stdout.
const BUFFER: usize = 1 << 16;

fn failed(verb: &str, path: &Path) -> String {
    format!("Failed to {verb} output file: {}", path.display())
}

/// Looks at the target of an output without changing it.
pub fn output_file(path: &Path) -> CliResult<OutputFile> {
    OutputFile::new(path).map_err(|error| {
        let what = match error.kind() {
            io::ErrorKind::IsADirectory => "Output path is a directory",
            // Renaming would get around the write protection.
            io::ErrorKind::ReadOnlyFilesystem => "Output file is write-protected",
            _ => {
                let error = anyhow::Error::new(error).context(failed("resolve", path));
                return CliError::new(ErrorKind::Io, error);
            }
        };
        CliError::io(format!("{what}: {}", path.display()))
    })
}

/// Write the document to stdout.
pub fn write_stdout(data: &[u8]) -> CliResult<()> {
    let mut stdout = io::stdout().lock();
    let write = || stdout.write_all(data).and_then(|()| stdout.flush());
    match signals::while_waiting(write) {
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Err(CliError::broken_pipe()),
        result => result.or_error(ErrorKind::Io, || "Failed to write to stdout".to_string()),
    }
}

/// What the writers of a document share: how much they have written, and why one of them
/// could not go on. A renderer passes on only the message of such an error.
#[derive(Clone)]
pub struct Tally<'s> {
    session: &'s Session,
    state: Arc<Mutex<(u64, Option<CliError>)>>,
}

impl<'s> Tally<'s> {
    pub fn new(session: &'s Session) -> Self {
        Self {
            session,
            state: Arc::default(),
        }
    }

    fn with<T>(&self, change: impl FnOnce(&mut (u64, Option<CliError>)) -> T) -> T {
        change(&mut self.state.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Number of bytes
    pub fn bytes(&self) -> u64 {
        self.with(|(bytes, _)| *bytes)
    }

    /// The first error, once
    pub fn take_error(&self) -> Option<CliError> {
        self.with(|(_, error)| error.take())
    }

    /// Counts bytes against the limit.
    pub fn count(&self, bytes: usize) -> CliResult<()> {
        self.session.charge(Resource::OutputBytes, bytes)?;
        self.with(|(total, _)| *total += bytes as u64);
        Ok(())
    }

    /// Keeps an error for the end, and makes one of another kind that says the same.
    pub fn keep<T, E>(&self, result: CliResult<T>, other: fn(String) -> E) -> Result<T, E> {
        result.map_err(|error| {
            let message = error.message();
            self.with(|(_, first)| {
                first.get_or_insert(error);
            });
            other(message)
        })
    }
}

/// Where the bytes of a document go
pub enum Destination {
    Stdout,
    /// They stay in memory, because it is not certain that they may go to stdout.
    Memory,
    File(PathBuf, StagedFile),
}

/// Takes the bytes of one document.
pub struct Writer<'s> {
    tally: Tally<'s>,
    to: Destination,
    /// Without the bytes that are on their way to stdout. If the run fails before there are
    /// enough of them, stdout stays empty.
    buffer: Vec<u8>,
}

impl<'s> Writer<'s> {
    pub fn new(tally: &Tally<'s>, to: Destination) -> Self {
        Self {
            tally: tally.clone(),
            to,
            buffer: Vec::new(),
        }
    }

    fn take(&mut self, data: &[u8]) -> CliResult<()> {
        self.tally.count(data.len())?;
        match &mut self.to {
            Destination::Memory => self.buffer.extend_from_slice(data),
            Destination::File(path, file) => file
                .write_all(data)
                .or_error(ErrorKind::Io, || failed("write", path))?,
            Destination::Stdout => {
                self.buffer.extend_from_slice(data);
                if self.buffer.len() >= BUFFER {
                    write_stdout(&self.buffer)?;
                    self.buffer.clear();
                }
            }
        }
        Ok(())
    }

    /// Ends a document that is complete.
    pub fn finish(self) -> CliResult<Finished> {
        match self.to {
            Destination::Memory => return Ok(Finished::Held(self.buffer)),
            Destination::Stdout => write_stdout(&self.buffer)?,
            Destination::File(path, file) => {
                let mut staging = Staging::default();
                staging.add(path, file)?;
                return Ok(Finished::Files(staging));
            }
        }
        Ok(Finished::Written)
    }
}

impl Write for Writer<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.write_all(data).map(|()| data.len())
    }

    fn write_all(&mut self, data: &[u8]) -> io::Result<()> {
        let result = self.take(data);
        self.tally.keep(result, io::Error::other)
    }

    /// The end is [`Writer::finish`].
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl fmt::Debug for Writer<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Writer").finish_non_exhaustive()
    }
}

/// A document that is complete
pub enum Finished {
    /// It is on stdout.
    Written,
    /// It may go to stdout after the last checks.
    Held(Vec<u8>),
    /// Its files wait for their names.
    Files(Staging),
}

/// Files that are complete, but have temporary names. Either all of them get their final
/// names or none does.
#[derive(Default)]
pub struct Staging(Vec<(PathBuf, StagedFile)>);

impl Staging {
    fn add(&mut self, path: PathBuf, mut file: StagedFile) -> CliResult<()> {
        file.complete()
            .or_error(ErrorKind::Io, || failed("write", &path))?;
        self.0.push((path, file));
        Ok(())
    }

    /// Writes a file under a temporary name. It is removed again if there is no
    /// [`Self::commit`].
    pub fn write(&mut self, path: &Path, file: OutputFile, data: &[u8]) -> CliResult<()> {
        let mut file = create(path, file)?;
        file.write_all(data)
            .or_error(ErrorKind::Io, || failed("write", path))?;
        self.add(path.to_path_buf(), file)
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// The content of the files, one after the other
    pub fn read(&mut self) -> impl Iterator<Item = CliResult<Vec<u8>>> + '_ {
        self.0.iter_mut().map(|(path, file)| {
            file.read()
                .or_error(ErrorKind::Io, || failed("read back", path))
        })
    }

    /// Give all files their final names, which are returned.
    pub fn commit(self) -> CliResult<Vec<PathBuf>> {
        let mut done = Vec::new();
        let mut names = Vec::new();
        for (path, file) in self.0 {
            match file.commit() {
                Ok(file) => done.push(file),
                Err(e) => {
                    for file in done {
                        file.undo();
                    }
                    return Err(e).or_error(ErrorKind::Io, || failed("write", &path));
                }
            }
            names.push(path);
        }
        Ok(names)
    }
}

/// Starts to write a file under a temporary name.
pub fn create(path: &Path, file: OutputFile) -> CliResult<StagedFile> {
    let file = file
        .create()
        .or_error(ErrorKind::Io, || failed("write", path))?;
    if let Some(path) = file.temporary_path() {
        signals::note_file(path);
    }
    Ok(file)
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
    use std::fs;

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

    fn write_files(files: impl IntoIterator<Item = (PathBuf, Vec<u8>)>) -> CliResult<()> {
        let mut staging = Staging::default();
        for (path, data) in files {
            staging.write(&path, output_file(&path)?, &data)?;
        }
        staging.commit().map(|_| ())
    }

    /// Nobody sees a page before all are complete, and nothing is left of a run that
    /// stops before that.
    #[test]
    fn files_that_are_not_committed_vanish() {
        let dir = tempfile::tempdir().expect("test: temp dir");
        let path = dir.path().join("1.png");
        let mut staging = Staging::default();
        let file = output_file(&path).expect("test: new");
        staging.write(&path, file, b"x").expect("must write");
        assert!(!path.exists());
        assert_eq!((staging.len(), names(dir.path()).len()), (1, 1));
        let content: Vec<_> = staging.read().map(|data| data.ok()).collect();
        assert_eq!(content, [Some(b"x".to_vec())]);
        drop(staging);
        assert!(names(dir.path()).is_empty());
    }

    #[test]
    fn one_impossible_file_prevents_all_of_them() {
        let dir = tempfile::tempdir().expect("test: temp dir");
        let files = [dir.path().join("1.png"), dir.path().join("missing/2.png")]
            .map(|path| (path, b"x".to_vec()));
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
                (path, page.to_string().into_bytes())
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
        let error = write_files([(path.clone(), b"new".to_vec())]);
        let error = error.expect_err("must not be replaced");
        assert!(error.message().contains("write-protected"));
        assert_eq!(fs::read(&path).expect("test: read"), b"old");
    }
}
