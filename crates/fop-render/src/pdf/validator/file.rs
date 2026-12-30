//! Loading the objects of a PDF file for the validator
//!
//! Unlike a viewer, which repairs what it can, this reports everything that is not as
//! ISO 32000-1, 7.5, says.

use std::collections::{BTreeMap, HashSet};
use std::io::Read;

use oxiarc_deflate::ZlibStreamDecoder;

use super::Issues;
use crate::pdf::document::object::{ObjectRef, PdfDict, PdfValue};
use crate::pdf::document::parse::SyntaxReader;
use crate::pdf::security::EncryptionDict;

/// Largest size of the decoded data of one stream
const MAX_DECODED: u64 = 1 << 30;

/// Depth to which references to references are followed
const MAX_INDIRECTION: usize = 16;

/// Where an object is
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Entry {
    Free,
    At { offset: usize, generation: u16 },
    InStream { container: u32, index: usize },
}

/// A stream with its data as it is after decryption
#[derive(Debug, Clone)]
pub(super) struct Stream {
    pub dict: PdfDict,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone)]
pub(super) enum Object {
    Value(PdfValue),
    Stream(Stream),
}

/// The objects of a file
pub(super) struct PdfFile {
    pub trailer: PdfDict,
    pub objects: BTreeMap<u32, Object>,
    /// Generations of the objects for which it is not 0
    generations: BTreeMap<u32, u16>,
    /// Whether strings and streams could not be decrypted
    pub locked: bool,
    /// Where the objects begin that are not in object streams
    pub offsets: BTreeMap<u32, usize>,
    /// Where the cross-reference tables begin
    pub tables: Vec<usize>,
}

impl PdfFile {
    /// Load a file, or `None` when nothing can be said about its objects
    pub fn load(data: &[u8], password: Option<&str>, issues: &mut Issues) -> Option<Self> {
        let version = check_header(data, issues)?;
        let start = find_xref(data, issues)?;
        let mut loader = Loader {
            data,
            issues,
            entries: BTreeMap::new(),
            lengths: BTreeMap::new(),
            pending: Vec::new(),
            has_object_streams: false,
            tables: Vec::new(),
        };
        let trailer = loader.read_sections(start)?;
        loader.check_size(&trailer);
        let mut objects = loader.read_objects();
        let access = loader.unlock(&trailer, &objects, version, password);
        let locked = matches!(access, Access::Locked);
        if let Access::Cipher(cipher) = &access {
            for (number, object) in &mut objects {
                loader.decrypt(cipher, *number, object);
            }
        }
        if !locked {
            loader.read_object_streams(&mut objects);
            loader.read_pending(&access, &mut objects);
        } else if loader.has_object_streams {
            loader.issues.warning(
                "the contents are not checked: most objects are in streams that are encrypted",
            );
            return None;
        }
        let generations = (loader.entries.iter())
            .filter_map(|(number, entry)| match entry {
                Entry::At { generation, .. } if *generation > 0 => Some((*number, *generation)),
                _ => None,
            })
            .collect();
        let offsets = (loader.entries.iter())
            .filter_map(|(number, entry)| match entry {
                Entry::At { offset, .. } => Some((*number, *offset)),
                _ => None,
            })
            .collect();
        Some(Self {
            offsets,
            tables: loader.tables,
            trailer,
            objects,
            generations,
            locked,
        })
    }

    /// The object that a reference leads to
    pub fn object(&self, target: ObjectRef) -> Option<&Object> {
        self.objects.get(&target.number())
    }

    /// Follow references to a value; `None` for null, streams and missing objects
    pub fn resolve<'a>(&'a self, value: &'a PdfValue) -> Option<&'a PdfValue> {
        resolve(&self.objects, value)
    }

    /// The value of a key, with references followed
    pub fn get<'a>(&'a self, dict: &'a PdfDict, key: &str) -> Option<&'a PdfValue> {
        dict.get(key).and_then(|value| self.resolve(value))
    }

    /// The dictionary that is the value of a key
    pub fn dict<'a>(&'a self, dict: &'a PdfDict, key: &str) -> Option<&'a PdfDict> {
        self.get(dict, key).and_then(PdfValue::as_dict)
    }

    /// The stream that a value refers to
    pub fn stream<'a>(&'a self, mut value: &'a PdfValue) -> Option<&'a Stream> {
        for _ in 0..MAX_INDIRECTION {
            let PdfValue::Reference(target) = value else {
                return None;
            };
            match self.object(*target)? {
                Object::Stream(stream) => return Some(stream),
                Object::Value(next) => value = next,
            }
        }
        None
    }

    /// Whether there is an object with the number and the generation of a reference
    pub fn exists(&self, target: ObjectRef) -> bool {
        self.objects.contains_key(&target.number())
            && self.generations.get(&target.number()).copied().unwrap_or(0) == target.generation()
    }

    /// The data of a stream without its filters.
    ///
    /// `Ok(None)` when there is a filter that is not known here, such as those of
    /// images.
    pub fn decode(&self, stream: &Stream) -> Result<Option<Vec<u8>>, String> {
        decode(&self.objects, stream)
    }
}

fn resolve<'a>(
    objects: &'a BTreeMap<u32, Object>,
    mut value: &'a PdfValue,
) -> Option<&'a PdfValue> {
    for _ in 0..MAX_INDIRECTION {
        match value {
            PdfValue::Reference(target) => match objects.get(&target.number())? {
                Object::Value(next) => value = next,
                Object::Stream(_) => return None,
            },
            PdfValue::Null => return None,
            _ => return Some(value),
        }
    }
    None
}

fn decode(objects: &BTreeMap<u32, Object>, stream: &Stream) -> Result<Option<Vec<u8>>, String> {
    let filters = match stream.dict.get("Filter").and_then(|f| resolve(objects, f)) {
        None => return Ok(Some(stream.data.clone())),
        Some(PdfValue::Array(filters)) => filters.clone(),
        Some(filter) => vec![filter.clone()],
    };
    let parameters = match stream
        .dict
        .get("DecodeParms")
        .and_then(|p| resolve(objects, p))
    {
        None => Vec::new(),
        Some(PdfValue::Array(parameters)) => parameters.clone(),
        Some(parameters) => vec![parameters.clone()],
    };
    let mut data = stream.data.clone();
    for (index, filter) in filters.iter().enumerate() {
        match resolve(objects, filter).and_then(PdfValue::as_name) {
            Some("FlateDecode" | "Fl") => {}
            Some(_) => return Ok(None),
            None => return Err("/Filter is not a name or an array of names".to_string()),
        }
        data = inflate(&data)?;
        let parameters = parameters
            .get(index)
            .and_then(|p| resolve(objects, p))
            .and_then(PdfValue::as_dict);
        if let Some(parameters) = parameters {
            data = undo_predictor(data, parameters)?;
        }
    }
    Ok(Some(data))
}

fn inflate(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    ZlibStreamDecoder::new(data)
        .with_max_output(MAX_DECODED as usize + 1)
        .take(MAX_DECODED + 1)
        .read_to_end(&mut out)
        .map_err(|error| format!("the compressed data is damaged: {error}"))?;
    if out.len() as u64 > MAX_DECODED {
        return Err(format!("it decompresses to more than {MAX_DECODED} bytes"));
    }
    Ok(out)
}

/// Undo a predictor of table 8 of ISO 32000-1
fn undo_predictor(data: Vec<u8>, parameters: &PdfDict) -> Result<Vec<u8>, String> {
    let number = |key: &str, default: i64| -> Result<usize, String> {
        let value = match parameters.get(key) {
            None => default,
            Some(value) => value
                .as_integer()
                .ok_or_else(|| format!("/{key} is not an integer"))?,
        };
        usize::try_from(value)
            .ok()
            .filter(|value| *value <= 1 << 24)
            .ok_or_else(|| format!("/{key} {value} is out of range"))
    };
    let predictor = number("Predictor", 1)?;
    if predictor == 1 {
        return Ok(data);
    }
    let bits = number("Colors", 1)?.checked_mul(number("BitsPerComponent", 8)?);
    let columns = number("Columns", 1)?;
    let row = bits
        .and_then(|bits| bits.checked_mul(columns))
        .map(|bits| bits.div_ceil(8));
    let (Some(bits), Some(row)) = (bits, row) else {
        return Err("a row of the predictor is too long".to_string());
    };
    if row == 0 {
        return Err("a row of the predictor is empty".to_string());
    }
    if data.is_empty() {
        return Ok(data);
    }
    let step = bits.div_ceil(8);
    if predictor == 2 {
        if number("BitsPerComponent", 8)? != 8 {
            return Err("the TIFF predictor is known for 8 bits only".to_string());
        }
        let mut data = data;
        for line in data.chunks_mut(row) {
            for i in step..line.len() {
                line[i] = line[i].wrapping_add(line[i - step]);
            }
        }
        return Ok(data);
    }
    if !(10..=15).contains(&predictor) {
        return Err(format!("/Predictor {predictor} does not exist"));
    }
    if !data.len().is_multiple_of(row + 1) {
        return Err("the last row of the PNG predictor is not complete".to_string());
    }
    let mut out: Vec<u8> = Vec::with_capacity(data.len());
    let mut above = vec![0u8; row];
    for line in data.chunks(row + 1) {
        let mut current = line[1..].to_vec();
        for i in 0..row {
            let left = if i >= step { current[i - step] } else { 0 };
            let up = above[i];
            let up_left = if i >= step { above[i - step] } else { 0 };
            let predicted = match line[0] {
                0 => 0,
                1 => left,
                2 => up,
                3 => ((u16::from(left) + u16::from(up)) / 2) as u8,
                4 => {
                    let (a, b, c) = (i16::from(left), i16::from(up), i16::from(up_left));
                    let estimate = a + b - c;
                    let (da, db, dc) = (
                        (estimate - a).abs(),
                        (estimate - b).abs(),
                        (estimate - c).abs(),
                    );
                    if da <= db && da <= dc {
                        left
                    } else if db <= dc {
                        up
                    } else {
                        up_left
                    }
                }
                other => return Err(format!("a row has the PNG filter {other}")),
            };
            current[i] = current[i].wrapping_add(predicted);
        }
        out.extend_from_slice(&current);
        above = current;
    }
    Ok(out)
}

/// Check the first line and return the version (7.5.2)
pub(super) fn check_header(data: &[u8], issues: &mut Issues) -> Option<(u32, u32)> {
    let Some(rest) = data.strip_prefix(b"%PDF-") else {
        issues.error("the file does not begin with %PDF-");
        return None;
    };
    let end = rest.iter().position(|b| matches!(b, b'\r' | b'\n'));
    let version = String::from_utf8_lossy(&rest[..end.unwrap_or(rest.len())]).into_owned();
    let version = version.trim_end();
    let known = parse_version(version);
    if known.is_none() {
        issues.error(format!("\"{version}\" is not a version of PDF"));
    }
    known
}

fn parse_version(version: &str) -> Option<(u32, u32)> {
    version
        .split_once('.')
        .filter(|(major, minor)| major.len() == 1 && minor.len() == 1)
        .and_then(|(major, minor)| Some((major.parse().ok()?, minor.parse().ok()?)))
        .filter(|v| matches!(v, (1, 0..=7) | (2, 0)))
}

/// Find the offset of the last cross-reference section (7.5.5)
pub(super) fn find_xref(data: &[u8], issues: &mut Issues) -> Option<usize> {
    let end = data
        .iter()
        .rposition(|b| !b.is_ascii_whitespace())
        .map_or(0, |last| last + 1);
    let Some(body) = data[..end].strip_suffix(b"%%EOF") else {
        issues.error("the file does not end with %%EOF; it may be cut off");
        return None;
    };
    let keyword = b"startxref";
    let position = body
        .windows(keyword.len())
        .rposition(|window| window == keyword);
    let Some(position) = position else {
        issues.error("startxref is missing");
        return None;
    };
    let mut reader = SyntaxReader::new(body, position + keyword.len());
    match reader.unsigned() {
        Ok(offset) if reader.at_end() => Some(offset),
        _ => {
            issues.error("startxref is not followed by one offset");
            None
        }
    }
}

/// A cross-reference section with its trailer
struct Section {
    dict: PdfDict,
    entries: Vec<(u32, Entry)>,
}

fn object_number(number: usize) -> Result<u32, String> {
    u32::try_from(number).map_err(|_| "an object number is too large".to_string())
}

/// How the strings and streams of a file can be read
enum Access {
    /// They are not encrypted
    Plain,
    Cipher(Cipher),
    /// The password or the method of encryption is not known
    Locked,
}

struct Cipher {
    encryption: EncryptionDict,
    /// Number of the encryption dictionary, which is not encrypted itself
    own_number: Option<u32>,
    /// Whether the metadata is not encrypted
    keep_metadata: bool,
}

impl Cipher {
    fn decrypt(&self, number: u32, generation: u16, object: &mut Object) -> fop_types::Result<()> {
        if Some(number) == self.own_number {
            return Ok(());
        }
        let decrypt = |data: &[u8]| self.encryption.decrypt_data(data, number, generation);
        let stream = match object {
            Object::Value(value) => return decrypt_strings(value, &decrypt),
            Object::Stream(stream) => stream,
        };
        let kind = stream.dict.get("Type").and_then(PdfValue::as_name);
        if kind == Some("XRef") {
            return Ok(());
        }
        let is_plain = kind == Some("Metadata") && self.keep_metadata;
        for value in stream.dict.values_mut() {
            decrypt_strings(value, &decrypt)?;
        }
        if !is_plain {
            stream.data = decrypt(&stream.data)?;
        }
        Ok(())
    }
}

struct Loader<'a, 'b> {
    data: &'a [u8],
    issues: &'b mut Issues,
    entries: BTreeMap<u32, Entry>,
    /// Integers from object streams, which may be the lengths of streams
    lengths: BTreeMap<u32, i64>,
    /// Numbers of the streams whose length is in an object stream. They are read after the
    /// object streams, which may have to be decrypted first.
    pending: Vec<u32>,
    has_object_streams: bool,
    /// The offsets of the tables that were read
    tables: Vec<usize>,
}

impl<'a> Loader<'a, '_> {
    /// Read all cross-reference sections, newest first, and return the newest trailer
    fn read_sections(&mut self, start: usize) -> Option<PdfDict> {
        let mut newest = None;
        let mut pending = vec![start];
        let mut seen = HashSet::new();
        while let Some(offset) = pending.pop() {
            if !seen.insert(offset) {
                self.issues
                    .error("the cross-reference sections form a circle");
                return newest;
            }
            let section = match self.read_section(offset) {
                Ok(section) => section,
                Err(message) => {
                    self.issues.error(format!(
                        "there is no valid cross-reference section at offset {offset}: {message}"
                    ));
                    return newest;
                }
            };
            if self
                .data
                .get(offset..)
                .is_some_and(|d| d.starts_with(b"xref"))
            {
                self.tables.push(offset);
            }
            // In a file for old and new readers, objects of the stream are free in the
            // table (7.5.8.4), so the stream comes before the free entries.
            let (used, free): (Vec<_>, Vec<_>) =
                (section.entries.into_iter()).partition(|(_, entry)| *entry != Entry::Free);
            self.add(used);
            if let Some(hidden) = self.offset(&section.dict, "XRefStm") {
                match self.read_section(hidden) {
                    Ok(hidden) => self.add(hidden.entries),
                    Err(message) => self.issues.error(format!(
                        "there is no cross-reference stream at offset {hidden}: {message}"
                    )),
                }
            }
            self.add(free);
            pending.extend(self.offset(&section.dict, "Prev"));
            newest.get_or_insert(section.dict);
        }
        newest
    }

    /// Entries of newer sections hide those of older ones
    fn add(&mut self, entries: Vec<(u32, Entry)>) {
        for (number, entry) in entries {
            self.entries.entry(number).or_insert(entry);
        }
    }

    fn offset(&mut self, dict: &PdfDict, key: &str) -> Option<usize> {
        let value = dict.get(key)?;
        let offset = value.as_integer().and_then(|n| usize::try_from(n).ok());
        if offset.is_none() {
            self.issues.error(format!("/{key} is not an offset"));
        }
        offset
    }

    fn read_section(&self, offset: usize) -> Result<Section, String> {
        let mut reader = SyntaxReader::new(self.data, offset);
        if self
            .data
            .get(offset..)
            .is_some_and(|d| d.starts_with(b"xref"))
        {
            self.read_table(&mut reader)
        } else {
            self.read_xref_stream(&mut reader)
        }
    }

    fn read_table(&self, reader: &mut SyntaxReader<'a>) -> Result<Section, String> {
        let mut entries = Vec::new();
        let text = |error: crate::pdf::document::parse::SyntaxError| error.to_string();
        reader.expect_keyword("xref").map_err(text)?;
        while !reader.take_keyword("trailer") {
            let first = reader.unsigned().map_err(text)?;
            let count = reader.unsigned().map_err(text)?;
            reader.skip_white();
            for index in 0..count {
                let position = reader.position();
                let entry = self.data.get(position..position + 20);
                let entry = entry.and_then(parse_table_entry).ok_or_else(|| {
                    format!(
                        "the entry of object {} at offset {position} does not have the \
                         form \"nnnnnnnnnn ggggg n\" with a line end, 20 bytes long",
                        first + index
                    )
                })?;
                entries.push((object_number(first + index)?, entry));
                *reader = SyntaxReader::new(self.data, position + 20);
            }
        }
        match reader.value().map_err(text)? {
            PdfValue::Dictionary(dict) => Ok(Section { dict, entries }),
            _ => Err("the trailer is not a dictionary".to_string()),
        }
    }

    fn read_xref_stream(&self, reader: &mut SyntaxReader<'_>) -> Result<Section, String> {
        let mut entries = Vec::new();
        let (_, object) = self.read_object(reader)?;
        let Object::Stream(stream) = object else {
            return Err("the object is not a stream".to_string());
        };
        if stream.dict.get("Type").and_then(PdfValue::as_name) != Some("XRef") {
            return Err("the stream is not of the type /XRef".to_string());
        }
        let data = decode(&BTreeMap::new(), &stream)?.ok_or("its filter is not known")?;
        let numbers = |key: &str| -> Option<Vec<usize>> {
            let values = stream.dict.get(key)?.as_array()?;
            (values.iter())
                .map(|value| value.as_integer().and_then(|n| usize::try_from(n).ok()))
                .collect()
        };
        let widths = numbers("W")
            .filter(|w| w.len() == 3 && w.iter().all(|width| *width <= 8))
            .ok_or("/W is not an array of three field widths")?;
        let size = stream
            .dict
            .get("Size")
            .and_then(PdfValue::as_integer)
            .and_then(|n| usize::try_from(n).ok())
            .ok_or("/Size is missing")?;
        let index = numbers("Index").unwrap_or_else(|| vec![0, size]);
        let width: usize = widths.iter().sum();
        if width == 0 {
            return Err("its entries are empty".to_string());
        }
        let mut rows = data.chunks_exact(width);
        for section in index.chunks_exact(2) {
            for number in section[0]..section[0].saturating_add(section[1]) {
                let row = rows.next().ok_or("it has fewer entries than /Index says")?;
                let (kind, rest) = row.split_at(widths[0]);
                let (second, third) = rest.split_at(widths[1]);
                let field =
                    |bytes: &[u8]| bytes.iter().fold(0u64, |n, b| n << 8 | u64::from(*b)) as usize;
                let entry = match if kind.is_empty() { 1 } else { field(kind) } {
                    0 => Entry::Free,
                    1 => Entry::At {
                        offset: field(second),
                        generation: field(third) as u16,
                    },
                    2 => Entry::InStream {
                        container: field(second) as u32,
                        index: field(third),
                    },
                    // Unknown types are references to null (table 18).
                    _ => Entry::Free,
                };
                entries.push((object_number(number)?, entry));
            }
        }
        let dict = stream.dict;
        Ok(Section { dict, entries })
    }

    /// `/Size` is one more than the highest object number (table 15)
    fn check_size(&mut self, trailer: &PdfDict) {
        let highest = self.entries.keys().next_back().copied().unwrap_or(0);
        match trailer.get("Size").and_then(PdfValue::as_integer) {
            None => self.issues.error("/Size is missing in the trailer"),
            Some(size) if size <= i64::from(highest) => self.issues.error(format!(
                "/Size is {size}, but there is an object with the number {highest}"
            )),
            Some(_) => {}
        }
        if matches!(self.entries.get(&0), Some(entry) if *entry != Entry::Free) {
            self.issues.error("object 0 is in use");
        }
    }

    fn read_objects(&mut self) -> BTreeMap<u32, Object> {
        let mut objects = BTreeMap::new();
        self.has_object_streams =
            (self.entries.values()).any(|entry| matches!(entry, Entry::InStream { .. }));
        let numbers: Vec<_> = self.entries.keys().copied().collect();
        for number in numbers {
            if let Some(object) = self.read_entry(number) {
                objects.insert(number, object);
            }
        }
        objects
    }

    /// Read the object with a number, unless it is in an object stream
    fn read_entry(&mut self, number: u32) -> Option<Object> {
        let Some(Entry::At { offset, generation }) = self.entries.get(&number).copied() else {
            return None;
        };
        if self.has_packed_length(offset) {
            self.pending.push(number);
            return None;
        }
        let expected = ObjectRef::from_parts(number, generation);
        match self.read_object(&mut SyntaxReader::new(self.data, offset)) {
            Ok((found, object)) if found == expected => return Some(object),
            Ok((found, _)) => self.issues.error(format!(
                "the cross-reference table says that object {number} {generation} is at \
                 offset {offset}, but object {} {} is there",
                found.number(),
                found.generation()
            )),
            Err(message) => self
                .issues
                .error(format!("object {number} at offset {offset}: {message}")),
        }
        None
    }

    /// Whether `/Length` of a stream is in an object stream that was not read yet. That is
    /// allowed but for the lengths of object streams themselves (7.5.7).
    fn has_packed_length(&self, offset: usize) -> bool {
        if !self.lengths.is_empty() || !self.has_object_streams {
            return false;
        }
        let mut reader = SyntaxReader::new(self.data, offset);
        let dict = match reader.object_header().and_then(|_| reader.value()) {
            Ok(PdfValue::Dictionary(dict)) if reader.take_keyword("stream") => dict,
            _ => return false,
        };
        let Some(PdfValue::Reference(length)) = dict.get("Length") else {
            return false;
        };
        let entry = self.entries.get(&length.number());
        matches!(entry, Some(Entry::InStream { .. }))
    }

    /// Read the streams whose length was in an object stream
    fn read_pending(&mut self, access: &Access, objects: &mut BTreeMap<u32, Object>) {
        let pending = std::mem::take(&mut self.pending);
        for number in pending {
            if let Some(mut object) = self.read_entry(number) {
                if let Access::Cipher(cipher) = access {
                    self.decrypt(cipher, number, &mut object);
                }
                objects.insert(number, object);
            }
        }
        // Without any length these were not read.
        for number in std::mem::take(&mut self.pending) {
            self.issues.error(format!(
                "/Length of the stream of object {number} is not an integer"
            ));
        }
    }

    /// Read `N G obj ... endobj`
    fn read_object(&self, reader: &mut SyntaxReader<'_>) -> Result<(ObjectRef, Object), String> {
        let text = |error: crate::pdf::document::parse::SyntaxError| error.to_string();
        let target = reader.object_header().map_err(text)?;
        let value = reader.value().map_err(text)?;
        if !reader.take_keyword("stream") {
            reader.expect_keyword("endobj").map_err(text)?;
            return Ok((target, Object::Value(value)));
        }
        let PdfValue::Dictionary(dict) = value else {
            return Err("a stream has no dictionary".to_string());
        };
        reader.stream_line_end().map_err(text)?;
        let length = match dict.get("Length") {
            Some(PdfValue::Integer(length)) => Some(*length),
            Some(PdfValue::Reference(length)) => self.indirect_length(*length),
            _ => None,
        };
        let length = length
            .and_then(|length| usize::try_from(length).ok())
            .ok_or("/Length of the stream is missing or not an integer")?;
        let start = reader.position();
        let data = start
            .checked_add(length)
            .and_then(|end| self.data.get(start..end))
            .ok_or_else(|| format!("/Length {length} reaches beyond the end of the file"))?;
        let mut after = SyntaxReader::new(self.data, start + length);
        if !after.take_keyword("endstream") {
            return Err(format!(
                "/Length is {length}, but \"endstream\" does not follow there"
            ));
        }
        after.expect_keyword("endobj").map_err(text)?;
        let data = data.to_vec();
        Ok((target, Object::Stream(Stream { dict, data })))
    }

    fn indirect_length(&self, target: ObjectRef) -> Option<i64> {
        match self.entries.get(&target.number())? {
            Entry::Free => None,
            Entry::At { offset, .. } => {
                let mut reader = SyntaxReader::new(self.data, *offset);
                let found = reader.object_header().ok()?;
                (found == target).then(|| reader.value().ok()?.as_integer())?
            }
            Entry::InStream { .. } if target.generation() == 0 => {
                self.lengths.get(&target.number()).copied()
            }
            Entry::InStream { .. } => None,
        }
    }

    /// Find out how the strings and streams are encrypted
    fn unlock(
        &mut self,
        trailer: &PdfDict,
        objects: &BTreeMap<u32, Object>,
        version: (u32, u32),
        password: Option<&str>,
    ) -> Access {
        let Some(entry) = trailer.get("Encrypt") else {
            return Access::Plain;
        };
        let own_number = match entry {
            PdfValue::Reference(target) => Some(target.number()),
            _ => None,
        };
        let Some(dict) = resolve(objects, entry).and_then(PdfValue::as_dict) else {
            self.issues.error("/Encrypt is not a dictionary");
            return Access::Locked;
        };
        let numbers = ["V", "R"].map(|key| dict.get(key).and_then(PdfValue::as_integer));
        if let [Some(v), Some(r)] = numbers {
            if !EncryptionDict::is_known(dict) {
                self.issues.warning(format!(
                    "the contents are not checked: encryption with /V {v} /R {r} and its \
                     filters is not known here"
                ));
                return Access::Locked;
            }
        }
        let mut encryption = match EncryptionDict::from_dict(dict) {
            Ok(encryption) => encryption,
            Err(message) => {
                self.issues
                    .error(format!("the encryption dictionary: {message}"));
                return Access::Locked;
            }
        };
        let needed = encryption.algorithm.required_version();
        // The catalog may name a later version than the header (table 28).
        let catalog = trailer.get("Root").and_then(|root| resolve(objects, root));
        let raised = catalog
            .and_then(PdfValue::as_dict)
            .and_then(|catalog| parse_version(catalog.get("Version")?.as_name()?));
        let version = raised.map_or(version, |raised| version.max(raised));
        if version < needed {
            self.issues.error(format!(
                "the file is PDF {}.{}, but its encryption needs PDF {}.{}",
                version.0, version.1, needed.0, needed.1
            ));
        }
        let file_id = trailer
            .get("ID")
            .and_then(PdfValue::as_array)
            .and_then(|id| id.first())
            .and_then(PdfValue::as_bytes);
        let Some(file_id) = file_id else {
            self.issues
                .error("an encrypted file needs /ID in the trailer (table 15)");
            return Access::Locked;
        };
        match encryption.unlock(password.unwrap_or_default(), file_id) {
            Ok(true) => {}
            Ok(false) if password.is_none() => return Access::Locked,
            Ok(false) => {
                self.issues.error("the password does not open the file");
                return Access::Locked;
            }
            Err(error) => {
                self.issues.error(error.to_string());
                return Access::Locked;
            }
        }
        let keep_metadata = matches!(dict.get("EncryptMetadata"), Some(PdfValue::Boolean(false)));
        Access::Cipher(Cipher {
            encryption,
            own_number,
            keep_metadata,
        })
    }

    fn decrypt(&mut self, cipher: &Cipher, number: u32, object: &mut Object) {
        let generation = match self.entries.get(&number) {
            Some(Entry::At { generation, .. }) => *generation,
            _ => 0,
        };
        if let Err(error) = cipher.decrypt(number, generation, object) {
            self.issues.error(format!("object {number}: {error}"));
        }
    }

    /// Read the objects in object streams (7.5.7)
    fn read_object_streams(&mut self, objects: &mut BTreeMap<u32, Object>) {
        let mut wanted: BTreeMap<u32, Vec<(u32, usize)>> = BTreeMap::new();
        for (number, entry) in &self.entries {
            if let Entry::InStream { container, index } = entry {
                wanted
                    .entry(*container)
                    .or_default()
                    .push((*number, *index));
            }
        }
        for (container, members) in wanted {
            let found = match objects.get(&container) {
                Some(Object::Stream(stream)) => read_object_stream(objects, stream),
                _ => Err("it is not a stream".to_string()),
            };
            let found = match found {
                Ok(found) => found,
                Err(message) => {
                    self.issues
                        .error(format!("object stream {container}: {message}"));
                    continue;
                }
            };
            for (number, index) in members {
                match found.get(index) {
                    Some((name, value)) if *name == number as usize => {
                        if let Some(length) = value.as_integer() {
                            self.lengths.insert(number, length);
                        }
                        objects.insert(number, Object::Value(value.clone()));
                    }
                    _ => self.issues.error(format!(
                        "object {number} is not at index {index} of object stream {container}"
                    )),
                }
            }
        }
    }
}

fn parse_table_entry(entry: &[u8]) -> Option<Entry> {
    let digits = |range: std::ops::Range<usize>| -> Option<usize> {
        let field = entry.get(range)?;
        if !field.iter().all(u8::is_ascii_digit) {
            return None;
        }
        std::str::from_utf8(field).ok()?.parse().ok()
    };
    let (offset, generation) = (digits(0..10)?, digits(11..16)?);
    if entry[10] != b' ' || entry[16] != b' ' {
        return None;
    }
    if !matches!(&entry[18..20], b" \n" | b" \r" | b"\r\n") {
        return None;
    }
    match entry[17] {
        b'f' => Some(Entry::Free),
        b'n' => Some(Entry::At {
            offset,
            generation: u16::try_from(generation).ok()?,
        }),
        _ => None,
    }
}

fn decrypt_strings(
    value: &mut PdfValue,
    decrypt: &impl Fn(&[u8]) -> fop_types::Result<Vec<u8>>,
) -> fop_types::Result<()> {
    match value {
        PdfValue::Bytes(bytes) => *bytes = decrypt(bytes)?,
        PdfValue::Array(items) => {
            for item in items {
                decrypt_strings(item, decrypt)?;
            }
        }
        PdfValue::Dictionary(dict) => {
            for item in dict.values_mut() {
                decrypt_strings(item, decrypt)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn read_object_stream(
    objects: &BTreeMap<u32, Object>,
    stream: &Stream,
) -> Result<Vec<(usize, PdfValue)>, String> {
    let data = decode(objects, stream)?.ok_or("its filter is not known")?;
    let number = |key: &str| {
        (stream.dict.get(key))
            .and_then(PdfValue::as_integer)
            .and_then(|n| usize::try_from(n).ok())
            .ok_or_else(|| format!("/{key} is missing"))
    };
    let (count, first) = (number("N")?, number("First")?);
    let mut header = SyntaxReader::new(&data, 0);
    let mut found = Vec::new();
    for _ in 0..count {
        let name = header.unsigned().map_err(|e| e.to_string())?;
        let offset = header.unsigned().map_err(|e| e.to_string())?;
        let value = SyntaxReader::new(&data, first.saturating_add(offset))
            .value()
            .map_err(|e| format!("object {name}: {e}"))?;
        found.push((name, value));
    }
    Ok(found)
}
