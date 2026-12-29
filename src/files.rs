//! Files that appear when all of them are complete

use crate::error::{Error, ErrorContext, ErrorKind, Result};
use crate::page_file_name;
use fop_render::{OutputFile, StagedFile};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

fn failed(path: &Path) -> String {
    format!("Failed to write output file: {}", path.display())
}

/// Looks at the target of an output without changing it.
pub(crate) fn look_at(path: &Path) -> Result<OutputFile> {
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() && !parent.is_dir() => {
            let message = format!("Output directory does not exist: {}", parent.display());
            return Err(Error::new(ErrorKind::Io, message).in_file(name_of(path)));
        }
        _ => {}
    }
    let looked = OutputFile::new(path).map_err(|error| {
        let what = match error.kind() {
            io::ErrorKind::IsADirectory => "Output path is a directory",
            // Renaming would get around the write protection.
            io::ErrorKind::ReadOnlyFilesystem => "Output file is write-protected",
            _ => return Error::new(ErrorKind::Io, failed(path)).because(error),
        };
        Error::new(ErrorKind::Io, format!("{what}: {}", path.display()))
    });
    looked.map_err(|error| error.in_file(name_of(path)))
}

fn name_of(path: &Path) -> Option<String> {
    Some(path.display().to_string())
}

/// The files of one document, under temporary names. They are removed again if there is no
/// [`Self::commit`].
#[derive(Debug)]
pub(crate) struct Files {
    requested: PathBuf,
    /// The one that was looked at before the conversion
    first: Option<OutputFile>,
    done: Vec<(PathBuf, StagedFile)>,
}

impl Files {
    /// No file yet; [`Self::write`] adds them.
    pub fn new(requested: &Path) -> Result<Self> {
        Ok(Self {
            first: Some(look_at(requested)?),
            requested: requested.to_path_buf(),
            done: Vec::new(),
        })
    }

    /// One file, which [`Self::append`] writes
    pub fn single(requested: &Path) -> Result<Self> {
        let mut files = Self::new(requested)?;
        files.start()?;
        Ok(files)
    }

    /// The name of the next file
    pub fn next_path(&self) -> PathBuf {
        page_file_name(&self.requested, self.done.len() + 1)
    }

    fn start(&mut self) -> Result<()> {
        let path = self.next_path();
        let file = match self.first.take() {
            Some(file) => file,
            None => look_at(&path)?,
        };
        let file = file.create().or_error(ErrorKind::Io, || failed(&path))?;
        self.done.push((path, file));
        Ok(())
    }

    /// Writes to the last file.
    pub fn append(&mut self, data: &[u8]) -> Result<()> {
        match self.done.last_mut() {
            Some((path, file)) => file
                .write_all(data)
                .or_error(ErrorKind::Io, || failed(path)),
            None => Ok(()),
        }
    }

    /// Writes the next file.
    pub fn write(&mut self, data: &[u8]) -> Result<()> {
        self.start()?;
        self.append(data)?;
        self.complete()
    }

    fn complete(&mut self) -> Result<()> {
        match self.done.last_mut() {
            Some((path, file)) => file.complete().or_error(ErrorKind::Io, || failed(path)),
            None => Ok(()),
        }
    }

    /// Gives all files their names, which are returned, or none of them.
    pub fn commit(mut self) -> Result<Vec<PathBuf>> {
        self.complete()?;
        let mut committed = Vec::new();
        let mut names = Vec::new();
        for (path, file) in self.done {
            match file.commit() {
                Ok(file) => committed.push(file),
                Err(error) => {
                    committed.into_iter().for_each(|file| file.undo());
                    return Err(error).or_error(ErrorKind::Io, || failed(&path));
                }
            }
            names.push(path);
        }
        Ok(names)
    }
}
