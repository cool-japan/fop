//! PDF objects and the one writer through which all of them reach the file
//!
//! Object numbers come from [`ObjectWriter::allocate`] only, so the
//! cross-reference table cannot disagree with the references. Every string goes
//! through [`ObjectWriter::put_string`] and every stream through
//! [`ObjectWriter::write_stream`], so neither encryption nor compression can miss
//! one.

use fop_types::{FopError, Result};
use oxiarc_deflate::zlib_compress;
use std::io::Write;

use crate::pdf::security::{ContentDigest, EncryptionDict};

/// Compression level of `FlateDecode` streams (1 to 9)
const FLATE_LEVEL: u8 = 6;

/// Reference to an indirect object
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ObjectRef {
    number: u32,
    generation: u16,
}

impl ObjectRef {
    /// A reference as it was read from a file.
    ///
    /// References to objects that are to be written come from
    /// [`ObjectWriter::allocate`].
    pub(crate) fn from_parts(number: u32, generation: u16) -> Self {
        Self { number, generation }
    }

    /// The object number
    pub fn number(self) -> u32 {
        self.number
    }

    /// The generation number (0 in all files written by this crate)
    pub fn generation(self) -> u16 {
        self.generation
    }
}

/// PDF value (ISO 32000-1, 7.3), without streams
#[derive(Debug, Clone, PartialEq)]
pub enum PdfValue {
    /// The null object
    Null,
    /// Boolean
    Boolean(bool),
    /// Integer number
    Integer(i64),
    /// Real number
    Real(f64),
    /// Name, without the leading slash and unescaped
    Name(String),
    /// Text string (7.9.2.2): written in PDFDocEncoding or in UTF-16BE
    Text(String),
    /// Byte string
    Bytes(Vec<u8>),
    /// Array
    Array(Vec<PdfValue>),
    /// Dictionary
    Dictionary(PdfDict),
    /// Indirect reference
    Reference(ObjectRef),
}

impl PdfValue {
    /// A name object
    pub fn name(name: impl Into<String>) -> Self {
        Self::Name(name.into())
    }

    /// A text string
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text(text.into())
    }

    /// An array of numbers
    pub(crate) fn numbers(values: &[f64]) -> Self {
        Self::Array(values.iter().copied().map(Self::Real).collect())
    }

    /// The integer
    pub(crate) fn as_integer(&self) -> Option<i64> {
        match self {
            Self::Integer(n) => Some(*n),
            _ => None,
        }
    }

    /// The number
    pub(crate) fn as_number(&self) -> Option<f64> {
        match self {
            Self::Integer(n) => Some(*n as f64),
            Self::Real(n) => Some(*n),
            _ => None,
        }
    }

    /// The name
    pub(crate) fn as_name(&self) -> Option<&str> {
        match self {
            Self::Name(name) => Some(name),
            _ => None,
        }
    }

    /// The elements of the array
    pub(crate) fn as_array(&self) -> Option<&[PdfValue]> {
        match self {
            Self::Array(items) => Some(items),
            _ => None,
        }
    }

    /// The dictionary
    pub(crate) fn as_dict(&self) -> Option<&PdfDict> {
        match self {
            Self::Dictionary(dict) => Some(dict),
            _ => None,
        }
    }

    /// The bytes of the string
    pub(crate) fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Self::Bytes(bytes) => Some(bytes),
            _ => None,
        }
    }
}

impl From<bool> for PdfValue {
    fn from(value: bool) -> Self {
        Self::Boolean(value)
    }
}

impl From<i32> for PdfValue {
    fn from(value: i32) -> Self {
        Self::Integer(value.into())
    }
}

impl From<i64> for PdfValue {
    fn from(value: i64) -> Self {
        Self::Integer(value)
    }
}

impl From<f64> for PdfValue {
    fn from(value: f64) -> Self {
        Self::Real(value)
    }
}

impl From<ObjectRef> for PdfValue {
    fn from(value: ObjectRef) -> Self {
        Self::Reference(value)
    }
}

impl From<PdfDict> for PdfValue {
    fn from(value: PdfDict) -> Self {
        Self::Dictionary(value)
    }
}

impl From<Vec<PdfValue>> for PdfValue {
    fn from(value: Vec<PdfValue>) -> Self {
        Self::Array(value)
    }
}

/// Dictionary that keeps the order in which its entries were made
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PdfDict {
    entries: Vec<(String, PdfValue)>,
}

impl PdfDict {
    /// An empty dictionary
    pub fn new() -> Self {
        Self::default()
    }

    /// A dictionary with a `/Type` entry
    pub(crate) fn of_type(name: &str) -> Self {
        Self::new().with("Type", PdfValue::name(name))
    }

    /// Add or replace an entry
    pub fn insert(&mut self, key: impl Into<String>, value: impl Into<PdfValue>) {
        let (key, value) = (key.into(), value.into());
        match self.entries.iter_mut().find(|(name, _)| *name == key) {
            Some((_, old)) => *old = value,
            None => self.entries.push((key, value)),
        }
    }

    /// The dictionary with an entry added or replaced
    #[must_use]
    pub fn with(mut self, key: impl Into<String>, value: impl Into<PdfValue>) -> Self {
        self.insert(key, value);
        self
    }

    /// The value of a key
    pub fn get(&self, key: &str) -> Option<&PdfValue> {
        self.entries
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value)
    }

    /// The entries in order
    pub fn iter(&self) -> impl Iterator<Item = (&str, &PdfValue)> {
        self.entries
            .iter()
            .map(|(key, value)| (key.as_str(), value))
    }

    /// The values, to change them
    pub(crate) fn values_mut(&mut self) -> impl Iterator<Item = &mut PdfValue> {
        self.entries.iter_mut().map(|(_, value)| value)
    }

    /// Whether there are no entries
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// What [`ObjectWriter::write_stream`] may do to the data of a stream
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StreamData {
    /// Compress unless compression is switched off
    Compressible,
    /// Store as it is: already compressed, or to be found without decoding (XMP)
    Verbatim,
}

/// Writes indirect objects and the cross-reference table of a file
///
/// Each object goes to the output as soon as it is finished. What stays is its offset.
pub(crate) struct ObjectWriter<W> {
    output: W,
    /// The object that is being written
    out: Vec<u8>,
    /// Number of bytes that the output has
    position: u64,
    digest: ContentDigest,
    /// Offset of each object; `None` for one that was allocated but not written
    offsets: Vec<Option<u64>>,
    encryption: Option<EncryptionDict>,
    compress: bool,
}

impl<W: Write> ObjectWriter<W> {
    /// Start a file of a PDF version such as `1.4`
    pub fn new(
        output: W,
        version: &str,
        compress: bool,
        encryption: Option<EncryptionDict>,
    ) -> Result<Self> {
        let mut writer = Self {
            output,
            out: format!("%PDF-{version}\n").into_bytes(),
            position: 0,
            digest: ContentDigest::default(),
            offsets: Vec::new(),
            encryption,
            compress,
        };
        // Four bytes above 127 mark the file as binary (7.5.2).
        writer.out.extend_from_slice(b"%\xE2\xE3\xCF\xD3\n");
        writer.flush()?;
        Ok(writer)
    }

    /// Hands over what is written.
    fn flush(&mut self) -> Result<()> {
        self.output.write_all(&self.out)?;
        self.digest.update(&self.out);
        self.position += self.out.len() as u64;
        self.out.clear();
        // A large image should not keep its room.
        self.out.shrink_to(1 << 16);
        Ok(())
    }

    /// A new object, which must be written before [`Self::finish`]
    pub fn allocate(&mut self) -> ObjectRef {
        self.offsets.push(None);
        // No file of this crate comes near 2^32 objects: each has an entry of
        // 20 bytes in the cross-reference table.
        ObjectRef::from_parts(self.offsets.len() as u32, 0)
    }

    /// Consecutive new objects
    pub fn allocate_many(&mut self, count: usize) -> Vec<ObjectRef> {
        (0..count).map(|_| self.allocate()).collect()
    }

    /// Write an object that is not a stream
    pub fn write(&mut self, target: ObjectRef, value: &PdfValue) -> Result<()> {
        self.begin(target)?;
        self.put_value(value, Some(target))?;
        self.out.extend_from_slice(b"\nendobj\n");
        self.flush()
    }

    /// Write a dictionary object
    pub fn write_dict(&mut self, target: ObjectRef, dict: PdfDict) -> Result<()> {
        self.write(target, &PdfValue::Dictionary(dict))
    }

    /// Write the encryption dictionary, whose strings are not encrypted (7.6.1)
    pub fn write_encryption_dict(&mut self, target: ObjectRef, dict: PdfDict) -> Result<()> {
        self.begin(target)?;
        self.put_value(&PdfValue::Dictionary(dict), None)?;
        self.out.extend_from_slice(b"\nendobj\n");
        self.flush()
    }

    /// Write a stream; `/Length` and, when it is compressed here, `/Filter` are added
    pub fn write_stream(
        &mut self,
        target: ObjectRef,
        mut dict: PdfDict,
        data: &[u8],
        kind: StreamData,
    ) -> Result<()> {
        let mut data = std::borrow::Cow::Borrowed(data);
        if self.compress && kind == StreamData::Compressible {
            if dict.get("Filter").is_some() {
                return Err(FopError::Generic(format!(
                    "PDF object {}: a stream with a filter cannot be compressed again",
                    target.number()
                )));
            }
            data = zlib_compress(&data, FLATE_LEVEL)
                .map_err(|e| {
                    FopError::Generic(format!(
                        "PDF object {}: the stream cannot be compressed: {e}",
                        target.number()
                    ))
                })?
                .into();
            dict.insert("Filter", PdfValue::name("FlateDecode"));
        }
        if let Some(encryption) = &self.encryption {
            data = encryption
                .encrypt_data(&data, target.number(), target.generation())?
                .into();
        }
        dict.insert("Length", data.len() as i64);

        self.begin(target)?;
        self.put_dict(&dict, Some(target))?;
        self.out.extend_from_slice(b"\nstream\n");
        self.out.extend_from_slice(&data);
        self.out.extend_from_slice(b"\nendstream\nendobj\n");
        self.flush()
    }

    /// The output so far
    #[cfg(test)]
    pub fn output(&self) -> &W {
        &self.output
    }

    /// An identifier made from the bytes written so far
    pub fn file_id(&self) -> Vec<u8> {
        self.digest.file_id()
    }

    /// Write the cross-reference table and the trailer.
    ///
    /// `/Size` is added to the trailer. Its strings are not encrypted: the only ones
    /// are those of `/ID` (7.6.1).
    pub fn finish(mut self, trailer: PdfDict) -> Result<W> {
        let start = self.position;
        self.out
            .extend_from_slice(format!("xref\n0 {}\n", self.offsets.len() + 1).as_bytes());
        self.out.extend_from_slice(b"0000000000 65535 f \n");
        for (index, offset) in self.offsets.iter().enumerate() {
            let offset = offset.ok_or_else(|| {
                FopError::Generic(format!(
                    "PDF object {} was referred to but not written",
                    index + 1
                ))
            })?;
            self.out
                .extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
        }
        let mut dict = PdfDict::new().with("Size", self.offsets.len() as i64 + 1);
        for (key, value) in trailer.iter() {
            dict.insert(key, value.clone());
        }
        self.out.extend_from_slice(b"trailer\n");
        self.put_dict(&dict, None)?;
        self.out
            .extend_from_slice(format!("\nstartxref\n{start}\n%%EOF\n").as_bytes());
        self.flush()?;
        self.output.flush()?;
        Ok(self.output)
    }

    fn begin(&mut self, target: ObjectRef) -> Result<()> {
        // An object that failed is not in the output.
        self.out.clear();
        let position = self.position;
        let slot = (target.number() as usize)
            .checked_sub(1)
            .and_then(|index| self.offsets.get_mut(index))
            .ok_or_else(|| {
                FopError::Generic(format!(
                    "PDF object {} was never allocated",
                    target.number()
                ))
            })?;
        if slot.replace(position).is_some() {
            return Err(FopError::Generic(format!(
                "PDF object {} is written twice",
                target.number()
            )));
        }
        self.out.extend_from_slice(
            format!("{} {} obj\n", target.number(), target.generation()).as_bytes(),
        );
        Ok(())
    }

    /// Write a value; `owner` is the object it belongs to, `None` where strings stay
    /// unencrypted
    fn put_value(&mut self, value: &PdfValue, owner: Option<ObjectRef>) -> Result<()> {
        match value {
            PdfValue::Null => self.out.extend_from_slice(b"null"),
            PdfValue::Boolean(value) => self.out.extend_from_slice(value.to_string().as_bytes()),
            PdfValue::Integer(value) => self.out.extend_from_slice(value.to_string().as_bytes()),
            PdfValue::Real(value) => {
                let number = format_real(*value)?;
                self.out.extend_from_slice(number.as_bytes());
            }
            PdfValue::Name(name) => put_name(&mut self.out, name),
            PdfValue::Text(text) => self.put_string(&encode_text_string(text), owner)?,
            PdfValue::Bytes(bytes) => self.put_string(bytes, owner)?,
            PdfValue::Array(items) => {
                self.out.push(b'[');
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        self.out.push(b' ');
                    }
                    self.put_value(item, owner)?;
                }
                self.out.push(b']');
            }
            PdfValue::Dictionary(dict) => self.put_dict(dict, owner)?,
            PdfValue::Reference(target) => self.out.extend_from_slice(
                format!("{} {} R", target.number(), target.generation()).as_bytes(),
            ),
        }
        Ok(())
    }

    fn put_dict(&mut self, dict: &PdfDict, owner: Option<ObjectRef>) -> Result<()> {
        self.out.extend_from_slice(b"<<\n");
        for (key, value) in dict.iter() {
            put_name(&mut self.out, key);
            self.out.push(b' ');
            self.put_value(value, owner)?;
            self.out.push(b'\n');
        }
        self.out.extend_from_slice(b">>");
        Ok(())
    }

    /// The one place where strings are written
    fn put_string(&mut self, bytes: &[u8], owner: Option<ObjectRef>) -> Result<()> {
        match (&self.encryption, owner) {
            (Some(encryption), Some(owner)) => {
                let data = encryption.encrypt_data(bytes, owner.number(), owner.generation())?;
                put_hex_string(&mut self.out, &data);
            }
            _ if owner.is_some() && bytes.iter().all(|b| matches!(b, 0x20..=0x7E)) => {
                self.out.push(b'(');
                for &byte in bytes {
                    if matches!(byte, b'(' | b')' | b'\\') {
                        self.out.push(b'\\');
                    }
                    self.out.push(byte);
                }
                self.out.push(b')');
            }
            _ => put_hex_string(&mut self.out, bytes),
        }
        Ok(())
    }
}

fn put_hex_string(out: &mut Vec<u8>, bytes: &[u8]) {
    const DIGITS: &[u8; 16] = b"0123456789ABCDEF";
    out.push(b'<');
    for byte in bytes {
        out.push(DIGITS[usize::from(byte >> 4)]);
        out.push(DIGITS[usize::from(byte & 15)]);
    }
    out.push(b'>');
}

/// Write a name, with `#xx` for everything but regular characters (7.3.5)
fn put_name(out: &mut Vec<u8>, name: &str) {
    out.push(b'/');
    out.extend_from_slice(escape_name(name).as_bytes());
}

/// The characters of a name as they are written after the slash
pub(crate) fn escape_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for byte in name.bytes() {
        let regular = matches!(byte, 0x21..=0x7E)
            && !matches!(
                byte,
                b'#' | b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
            );
        if regular {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("#{byte:02X}"));
        }
    }
    out
}

/// A real number without an exponent, which PDF does not have (7.3.3)
fn format_real(value: f64) -> Result<String> {
    if !value.is_finite() {
        return Err(FopError::Generic(format!(
            "{value} cannot be written as a PDF number"
        )));
    }
    let mut text = format!("{value:.4}");
    let trimmed = text.trim_end_matches('0').trim_end_matches('.').len();
    text.truncate(trimmed);
    Ok(if text == "-0" { "0".to_string() } else { text })
}

/// The bytes of a text string: PDFDocEncoding when it has all characters, otherwise
/// UTF-16BE with a byte order mark (7.9.2.2)
pub(crate) fn encode_text_string(text: &str) -> Vec<u8> {
    if let Some(bytes) = encode_pdf_doc(text) {
        // These would be read as the byte order mark of UTF-16BE or of UTF-8.
        if !bytes.starts_with(&[0xFE, 0xFF]) && !bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
            return bytes;
        }
    }
    let mut bytes = vec![0xFE, 0xFF];
    bytes.extend(text.encode_utf16().flat_map(u16::to_be_bytes));
    bytes
}

/// The text of a text string
#[cfg(test)]
pub(crate) fn decode_text_string(bytes: &[u8]) -> String {
    if let Some(utf16) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        let units: Vec<u16> = utf16
            .chunks(2)
            .map(|pair| u16::from_be_bytes([pair[0], pair.get(1).copied().unwrap_or(0)]))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    if let Some(utf8) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(utf8).into_owned();
    }
    bytes.iter().map(|&byte| pdf_doc_char(byte)).collect()
}

/// Encode in PDFDocEncoding, or `None` when a character is missing from it
pub(crate) fn encode_pdf_doc(text: &str) -> Option<Vec<u8>> {
    text.chars()
        .map(|c| match c {
            '\t' | '\n' | '\r' | ' '..='~' | '\u{A1}'..='\u{AC}' | '\u{AE}'..='\u{FF}' => {
                u8::try_from(u32::from(c)).ok()
            }
            _ => PDF_DOC_SPECIAL
                .iter()
                .find(|(_, special)| *special == c)
                .map(|(byte, _)| *byte),
        })
        .collect()
}

#[cfg(test)]
fn pdf_doc_char(byte: u8) -> char {
    PDF_DOC_SPECIAL
        .iter()
        .find(|(code, _)| *code == byte)
        .map_or(char::from(byte), |(_, special)| *special)
}

/// Codes of PDFDocEncoding that differ from ISO 8859-1 (Annex D.3)
const PDF_DOC_SPECIAL: [(u8, char); 40] = [
    (0x18, '\u{02D8}'),
    (0x19, '\u{02C7}'),
    (0x1A, '\u{02C6}'),
    (0x1B, '\u{02D9}'),
    (0x1C, '\u{02DD}'),
    (0x1D, '\u{02DB}'),
    (0x1E, '\u{02DA}'),
    (0x1F, '\u{02DC}'),
    (0x80, '\u{2022}'),
    (0x81, '\u{2020}'),
    (0x82, '\u{2021}'),
    (0x83, '\u{2026}'),
    (0x84, '\u{2014}'),
    (0x85, '\u{2013}'),
    (0x86, '\u{0192}'),
    (0x87, '\u{2044}'),
    (0x88, '\u{2039}'),
    (0x89, '\u{203A}'),
    (0x8A, '\u{2212}'),
    (0x8B, '\u{2030}'),
    (0x8C, '\u{201E}'),
    (0x8D, '\u{201C}'),
    (0x8E, '\u{201D}'),
    (0x8F, '\u{2018}'),
    (0x90, '\u{2019}'),
    (0x91, '\u{201A}'),
    (0x92, '\u{2122}'),
    (0x93, '\u{FB01}'),
    (0x94, '\u{FB02}'),
    (0x95, '\u{0141}'),
    (0x96, '\u{0152}'),
    (0x97, '\u{0160}'),
    (0x98, '\u{0178}'),
    (0x99, '\u{017D}'),
    (0x9A, '\u{0131}'),
    (0x9B, '\u{0142}'),
    (0x9C, '\u{0153}'),
    (0x9D, '\u{0161}'),
    (0x9E, '\u{017E}'),
    (0xA0, '\u{20AC}'),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn writer(compress: bool) -> ObjectWriter<Vec<u8>> {
        ObjectWriter::new(Vec::new(), "1.4", compress, None).expect("test: writer")
    }

    fn write_one(value: &PdfValue) -> String {
        let mut writer = writer(true);
        let target = writer.allocate();
        writer.write(target, value).expect("test: writable");
        let start =
            usize::try_from(writer.offsets[0].expect("test: written")).expect("test: small");
        String::from_utf8(writer.output[start..].to_vec()).expect("test: ASCII")
    }

    #[test]
    fn names_are_escaped() {
        assert_eq!(
            write_one(&PdfValue::name("A B#(é)/")),
            "1 0 obj\n/A#20B#23#28#C3#A9#29#2F\nendobj\n"
        );
    }

    #[test]
    fn reals_have_no_exponent_and_no_trailing_zeros() {
        assert_eq!(format_real(1e-9).expect("test"), "0");
        assert_eq!(format_real(-0.00001).expect("test"), "0");
        assert_eq!(format_real(595.0).expect("test"), "595");
        assert_eq!(format_real(100.0).expect("test"), "100");
        assert_eq!(format_real(0.12345).expect("test"), "0.1235");
        assert_eq!(format_real(-2.5).expect("test"), "-2.5");
        assert!(format_real(f64::NAN).is_err());
        assert!(format_real(f64::INFINITY).is_err());
    }

    #[test]
    fn strings_are_literal_only_when_printable_ascii() {
        assert_eq!(
            write_one(&PdfValue::text(r"a(b)\c")),
            "1 0 obj\n(a\\(b\\)\\\\c)\nendobj\n"
        );
        assert_eq!(
            write_one(&PdfValue::text("line\nend")),
            "1 0 obj\n<6C696E650A656E64>\nendobj\n"
        );
    }

    #[test]
    fn text_strings_use_pdf_doc_encoding_or_utf_16() {
        assert_eq!(encode_text_string("café"), b"caf\xE9");
        assert_eq!(encode_text_string("€ –"), b"\xA0 \x85");
        assert_eq!(
            encode_text_string("日本"),
            [0xFE, 0xFF, 0x65, 0xE5, 0x67, 0x2C]
        );
        assert_eq!(
            encode_text_string("😀"),
            [0xFE, 0xFF, 0xD8, 0x3D, 0xDE, 0x00]
        );
        // U+00AD has no code, and "þÿ" would be read as a byte order mark.
        for text in ["a\u{AD}b", "þÿ", "ï»¿x", "", "½ Łódź ﬁ", "日本😀"] {
            assert_eq!(decode_text_string(&encode_text_string(text)), text);
        }
    }

    #[test]
    fn streams_are_compressed_unless_switched_off_or_verbatim() {
        for (compress, kind, compressed) in [
            (true, StreamData::Compressible, true),
            (true, StreamData::Verbatim, false),
            (false, StreamData::Compressible, false),
        ] {
            let mut writer = writer(compress);
            let target = writer.allocate();
            let data = b"q Q ".repeat(50);
            writer
                .write_stream(target, PdfDict::new(), &data, kind)
                .expect("test: writable");
            let text = String::from_utf8_lossy(&writer.output).into_owned();
            assert_eq!(text.contains("/Filter /FlateDecode"), compressed);
            assert_eq!(text.contains("/Length 200\n"), !compressed);
        }
    }

    #[test]
    fn unwritten_and_doubly_written_objects_are_errors() {
        let mut writer = writer(true);
        let target = writer.allocate();
        writer.write(target, &PdfValue::Null).expect("test: once");
        let twice = writer.write(target, &PdfValue::Null);
        assert!(twice
            .expect_err("test: twice")
            .to_string()
            .contains("twice"));
        writer.allocate();
        let missing = writer.finish(PdfDict::new());
        assert!(missing
            .expect_err("test: missing")
            .to_string()
            .contains("object 2"));
    }

    #[test]
    fn cross_reference_table_points_at_the_objects() {
        let mut writer = writer(true);
        let refs = writer.allocate_many(2);
        // Written in the opposite order of the numbers
        writer.write(refs[1], &PdfValue::Integer(2)).expect("test");
        writer.write(refs[0], &PdfValue::Integer(1)).expect("test");
        let offsets = writer.offsets.clone();
        let bytes = writer
            .finish(PdfDict::new().with("Root", refs[0]))
            .expect("test: complete");
        for (offset, start) in offsets.iter().zip(["1 0 obj\n1", "2 0 obj\n2"]) {
            let offset = offset.expect("test: written");
            let start_of_object = usize::try_from(offset).expect("test: small");
            assert!(bytes[start_of_object..].starts_with(start.as_bytes()));
            assert!(String::from_utf8_lossy(&bytes).contains(&format!("{offset:010} 00000 n \n")));
        }
    }
}
