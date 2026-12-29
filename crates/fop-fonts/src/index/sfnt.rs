//! Font files, read table by table
//!
//! A font can be tens of megabytes large, and a machine can have hundreds, so
//! the index reads only the tables it needs. No memory is reserved for more than
//! the file really contains, whatever its header says.

use super::FontSource;
use read_fonts::model::{Blob, Font, TableFunction};
use std::fmt;
use std::fs::File;
use std::io::{Error, ErrorKind, Read, Result, Seek, SeekFrom};
use std::sync::{Arc, OnceLock};

/// Largest number of faces of a collection
const MAX_FACES: u32 = 256;
/// Largest font file when the job sets no limit
const MAX_FILE: u64 = 1 << 30;

/// The bytes of a font file or a collection, shared by all its faces
pub(crate) struct FontData {
    source: FontSource,
    length: u64,
    complete: OnceLock<Option<Arc<[u8]>>>,
}

impl fmt::Debug for FontData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self.source)
    }
}

pub(super) fn malformed(what: &str) -> Error {
    Error::new(ErrorKind::InvalidData, what)
}

impl FontData {
    /// Looks at the size only. Devices, pipes and files above `maximum` bytes are
    /// refused; opening a pipe could wait for ever.
    pub(super) fn new(source: FontSource, maximum: Option<u64>) -> Result<Self> {
        let length = match &source {
            FontSource::File(path) => {
                let metadata = std::fs::metadata(path)?;
                if !metadata.is_file() {
                    return Err(malformed("not a regular file"));
                }
                metadata.len()
            }
            FontSource::Memory(bytes) => bytes.len() as u64,
        };
        let maximum = maximum.map_or(MAX_FILE, |maximum| maximum.min(MAX_FILE));
        if length > maximum {
            return Err(malformed(&format!(
                "larger than the limit of {maximum} bytes"
            )));
        }
        Ok(Self {
            source,
            length,
            complete: OnceLock::new(),
        })
    }

    /// The name of the file without its extension, for a font without names
    pub(super) fn file_name(&self) -> Option<Box<str>> {
        match &self.source {
            FontSource::File(path) => path.file_stem()?.to_str().map(Into::into),
            FontSource::Memory(_) => None,
        }
    }

    pub(super) fn reader(&self) -> Result<Reader<'_>> {
        Ok(Reader {
            length: self.length,
            input: match &self.source {
                FontSource::File(path) => Input::File(File::open(path)?),
                FontSource::Memory(bytes) => Input::Memory(bytes),
            },
        })
    }

    #[cfg(feature = "woff")]
    pub(super) fn is_woff(&self) -> Result<bool> {
        Ok(self.length >= 4 && matches!(&self.reader()?.read(0, 4)?[..], b"wOFF" | b"wOF2"))
    }

    /// All bytes, read once. `None` if the file is gone or has become shorter.
    pub(super) fn complete(&self) -> Option<&Arc<[u8]>> {
        self.complete
            .get_or_init(|| match &self.source {
                FontSource::Memory(bytes) => Some(Arc::clone(bytes)),
                FontSource::File(_) => self
                    .read_file()
                    // Whoever uses the font reports that it is gone.
                    .map_err(|error| log::debug!("a font cannot be read any more: {error}"))
                    .ok(),
            })
            .as_ref()
    }

    fn read_file(&self) -> Result<Arc<[u8]>> {
        let length = usize::try_from(self.length).map_err(|_| malformed("too large"))?;
        // Reads into the shared memory directly; a collection has some 20 MB.
        let mut bytes: Arc<[u8]> = std::iter::repeat_n(0, length).collect();
        if let (Some(target), Input::File(mut file)) =
            (Arc::get_mut(&mut bytes), self.reader()?.input)
        {
            file.read_exact(target)?;
        }
        Ok(bytes)
    }
}

pub(super) struct Reader<'a> {
    input: Input<'a>,
    length: u64,
}

enum Input<'a> {
    File(File),
    Memory(&'a [u8]),
}

impl Reader<'_> {
    pub(super) fn contains(&self, offset: u32, length: u32) -> bool {
        u64::from(offset) + u64::from(length) <= self.length
    }

    fn read(&mut self, offset: u32, length: u32) -> Result<Vec<u8>> {
        if !self.contains(offset, length) {
            return Err(malformed("a part lies outside of the file"));
        }
        let (start, length) = (offset as usize, length as usize);
        match &mut self.input {
            Input::File(file) => {
                file.seek(SeekFrom::Start(u64::from(offset)))?;
                let mut bytes = vec![0; length];
                file.read_exact(&mut bytes)?;
                Ok(bytes)
            }
            Input::Memory(bytes) => bytes
                .get(start..start + length)
                .map(<[u8]>::to_vec)
                .ok_or_else(|| malformed("a part lies outside of the file")),
        }
    }

    /// Where the table directory of each face begins
    pub(super) fn faces(&mut self) -> Result<Vec<u32>> {
        let header = self.read(0, 12)?;
        match header.get(..4) {
            Some([0, 1, 0, 0] | b"OTTO" | b"true") => Ok(vec![0]),
            Some(b"ttcf") => {
                let count = u32_at(&header, 8);
                if count == 0 || count > MAX_FACES {
                    return Err(malformed("a collection must have 1 to 256 faces"));
                }
                let offsets = self.read(12, count * 4)?;
                Ok(offsets.chunks_exact(4).map(|o| u32_at(o, 0)).collect())
            }
            _ => Err(malformed("not a TrueType or OpenType font")),
        }
    }

    pub(super) fn directory(&mut self, offset: u32) -> Result<Directory> {
        let header = self.read(offset, 12)?;
        let start = offset
            .checked_add(12)
            .ok_or_else(|| malformed("a face lies outside of the file"))?;
        let records = self.read(start, u32::from(u16_at(&header, 4)) * 16)?;
        Ok(Directory(
            records
                .chunks_exact(16)
                .map(|record| Table {
                    tag: [record[0], record[1], record[2], record[3]],
                    offset: u32_at(record, 8),
                    length: u32_at(record, 12),
                })
                .collect(),
        ))
    }

    /// The table, or an empty one if the face does not have it.
    pub(super) fn table(
        &mut self,
        directory: &Directory,
        tag: &[u8; 4],
        maximum: u32,
    ) -> Result<Vec<u8>> {
        match directory.find(tag) {
            Some(table) if table.length > maximum => Err(malformed("a table is too large")),
            Some(table) => self.read(table.offset, table.length),
            None => Ok(Vec::new()),
        }
    }
}

struct Table {
    tag: [u8; 4],
    offset: u32,
    length: u32,
}

/// The tables of one face
pub(super) struct Directory(Vec<Table>);

impl Directory {
    fn find(&self, tag: &[u8; 4]) -> Option<&Table> {
        self.0.iter().find(|table| table.tag == *tag)
    }

    /// Whether the face has the table completely.
    pub(super) fn has(&self, reader: &Reader<'_>, tag: &[u8; 4]) -> bool {
        self.find(tag)
            .is_some_and(|table| table.length > 0 && reader.contains(table.offset, table.length))
    }
}

/// Largest table that is read alone. Real `cmap` tables stay far below it; only
/// tables with outlines can be larger, and those are read with the whole font.
const MAX_TABLE: u32 = 32 << 20;

/// The font that begins at `offset`; each table is read when it is asked for.
pub(super) fn font_by_tables(data: &Arc<FontData>, offset: u32) -> Option<Font> {
    let directory = data.reader().and_then(|mut r| r.directory(offset)).ok()?;
    let data = Arc::clone(data);
    let table = TableFunction::new(Arc::new(move |tag| {
        let mut reader = data.reader().ok()?;
        let bytes = reader.table(&directory, &tag.to_be_bytes(), MAX_TABLE);
        bytes.ok().filter(|bytes| !bytes.is_empty()).map(Blob::from)
    }));
    Font::new(table, 0)
}

/// The number at `offset`, or 0 behind the end
pub(super) fn u16_at(data: &[u8], offset: usize) -> u16 {
    match data.get(offset..offset + 2) {
        Some(&[a, b]) => u16::from_be_bytes([a, b]),
        _ => 0,
    }
}

fn u32_at(data: &[u8], offset: usize) -> u32 {
    u32::from(u16_at(data, offset)) << 16 | u32::from(u16_at(data, offset + 2))
}
