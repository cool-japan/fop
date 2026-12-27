//! Input stage in front of the XML tokenizer
//!
//! [`XmlSource`] turns the bytes of a document into UTF-8 with normalized line
//! ends, and knows the line and column of positions in it. It
//!
//! * finds the encoding from the byte order mark, the first bytes and the XML
//!   declaration (XML 1.0 appendix F) and decodes it;
//! * replaces `\r\n` and `\r` by `\n` (XML 1.0 section 2.11), and U+0085 and
//!   U+2028 too when the document is XML 1.1.

use fop_types::Location;
use quick_xml::encoding::{detect_encoding, DecodingReader, DetectedEncoding};
use quick_xml::events::BytesDecl;
use std::io::{self, BufRead, Cursor, Read};

/// How far to look for the end of the XML declaration.
const DECLARATION_WINDOW: usize = 1024;

type Prefixed<R> = io::Chain<Cursor<Vec<u8>>, R>;

/// Where the undecoded text comes from.
enum Upstream<R> {
    /// Bytes that are UTF-8, or are reported as invalid
    Utf8(Prefixed<R>),
    /// Any other encoding
    Other(Box<DecodingReader<Prefixed<R>>>),
}

/// A reader that yields a document as UTF-8 with normalized line ends
pub(super) struct XmlSource<R> {
    upstream: Upstream<R>,
    /// Whether U+0085 and U+2028 are line ends (XML 1.1)
    xml11: bool,
    /// Text that has been normalized, but not consumed
    out: Vec<u8>,
    out_pos: usize,
    /// First bytes of a character that the last chunk cut in two
    partial: Vec<u8>,
    /// A carriage return ended the last chunk; it has been written as `\n`
    after_cr: bool,
    /// Reported once the text in front of it has been consumed
    error: Option<io::Error>,
    position: Position,
    warning: Option<String>,
}

/// Tracks the line and column of the last event
#[derive(Default)]
struct Position {
    /// Bytes consumed since [`Self::offset`]
    recent: Vec<u8>,
    /// Offset the line and column belong to
    offset: u64,
    /// Zero-based line and column at [`Self::offset`]
    line: usize,
    column: usize,
}

impl Position {
    /// Line and column (zero-based) at `offset`, which is not before the mark.
    fn at(&self, offset: u64) -> (usize, usize) {
        let distance = usize::try_from(offset.saturating_sub(self.offset)).unwrap_or(usize::MAX);
        let text = &self.recent[..distance.min(self.recent.len())];
        // Count characters, not bytes: skip UTF-8 continuation bytes.
        let characters = |bytes: &[u8]| bytes.iter().filter(|b| **b & 0xC0 != 0x80).count();
        match text.iter().rposition(|b| *b == b'\n') {
            Some(last) => {
                let lines = text.iter().filter(|b| **b == b'\n').count();
                (self.line + lines, characters(&text[last + 1..]))
            }
            None => (self.line, self.column + characters(text)),
        }
    }
}

/// How to decode a document.
#[derive(Debug, PartialEq, Eq)]
enum Decoding {
    /// UTF-8, after a byte order mark of this many bytes
    Utf8 { bom: usize },
    /// UTF-16; the decoder finds the byte order in the same first bytes
    Utf16,
    /// The encoding with this label
    Label(String),
}

/// Decide from the first bytes of a document how to decode it. Returns a warning
/// too when the XML declaration contradicts them.
fn detect(prefix: &[u8], declaration: Declaration) -> io::Result<(Decoding, Option<String>)> {
    if prefix.starts_with(&[0, 0, 0xFE, 0xFF])
        || prefix.starts_with(&[0xFF, 0xFE, 0, 0])
        || prefix.starts_with(&[0, 0, 0, b'<'])
        || prefix.starts_with(&[b'<', 0, 0, 0])
    {
        return Err(unsupported_encoding("UTF-32"));
    }
    let bom = match detect_encoding(prefix) {
        Some(
            DetectedEncoding::Utf16LeBom
            | DetectedEncoding::Utf16BeBom
            | DetectedEncoding::Utf16LeLike
            | DetectedEncoding::Utf16BeLike,
        ) => return Ok((Decoding::Utf16, None)),
        Some(detected) => detected.bom_len(),
        None => 0,
    };
    let Some(name) = declaration.encoding.filter(|name| !is_utf8(name)) else {
        return Ok((Decoding::Utf8 { bom }, None));
    };
    // A byte order mark outranks the declaration, and text with one byte per
    // character is not UTF-16: a program transcoded it and kept the declaration.
    if bom > 0 || is_utf16(&name) {
        let warning = format!(
            "the document declares the encoding {name}, but its first bytes show another one; \
             it is read as UTF-8"
        );
        return Ok((Decoding::Utf8 { bom }, Some(warning)));
    }
    if BytesDecl::new("1.0", Some(&name), None).encoder().is_none() {
        return Err(unsupported_encoding(&name));
    }
    Ok((Decoding::Label(name), None))
}

impl<R: BufRead> XmlSource<R> {
    /// Detect the encoding of `inner` and prepare to read it.
    ///
    /// An encoding that is not supported is reported by the first read.
    pub(super) fn new(mut inner: R) -> Self {
        let detected = read_prefix(&mut inner).and_then(|prefix| {
            let declaration = Declaration::parse(&prefix);
            let xml11 = declaration.xml11;
            detect(&prefix, declaration)
                .map(|(decoding, warning)| (prefix, xml11, decoding, warning))
        });
        let (prefix, xml11, decoding, warning) = match detected {
            Ok(detected) => detected,
            Err(error) => {
                let mut source =
                    Self::with_upstream(Upstream::Utf8(chain(Vec::new(), inner)), false, None);
                source.error = Some(error);
                return source;
            }
        };
        let upstream = match decoding {
            Decoding::Utf8 { bom } => Upstream::Utf8(chain(prefix[bom..].to_vec(), inner)),
            Decoding::Utf16 => Upstream::Other(Box::new(DecodingReader::new(chain(prefix, inner)))),
            Decoding::Label(name) => {
                let mut decoder = DecodingReader::new(chain(prefix, inner));
                if let Some(encoding) = BytesDecl::new("1.0", Some(&name), None).encoder() {
                    decoder.set_encoding(encoding);
                }
                Upstream::Other(Box::new(decoder))
            }
        };
        Self::with_upstream(upstream, xml11, warning)
    }

    /// Read text that is UTF-8 already, whatever its XML declaration says.
    pub(super) fn from_utf8(mut inner: R) -> Self {
        let (prefix, error) = match read_prefix(&mut inner) {
            Ok(prefix) => (prefix, None),
            Err(error) => (Vec::new(), Some(error)),
        };
        let xml11 = Declaration::parse(&prefix).xml11;
        let text = prefix
            .strip_prefix("\u{FEFF}".as_bytes())
            .unwrap_or(&prefix)
            .to_vec();
        let mut source = Self::with_upstream(Upstream::Utf8(chain(text, inner)), xml11, None);
        source.error = error;
        source
    }

    fn with_upstream(upstream: Upstream<R>, xml11: bool, warning: Option<String>) -> Self {
        Self {
            upstream,
            xml11,
            out: Vec::new(),
            out_pos: 0,
            partial: Vec::new(),
            after_cr: false,
            error: None,
            position: Position::default(),
            warning,
        }
    }

    /// Take the warning about a contradictory encoding declaration.
    pub(super) fn take_warning(&mut self) -> Option<String> {
        self.warning.take()
    }

    /// Forget the text before `offset`; locations before it are lost.
    pub(super) fn mark(&mut self, offset: u64) {
        let (line, column) = self.position.at(offset);
        let distance = usize::try_from(offset.saturating_sub(self.position.offset))
            .unwrap_or(usize::MAX)
            .min(self.position.recent.len());
        self.position.recent.drain(..distance);
        self.position.offset = offset;
        self.position.line = line;
        self.position.column = column;
    }

    /// The location behind the last character that was handed out.
    pub(super) fn end_location(&self) -> Location {
        let read = u64::try_from(self.position.recent.len()).unwrap_or(u64::MAX);
        self.location(self.position.offset.saturating_add(read))
    }

    /// The location of `offset`, which must not lie before the last mark.
    pub(super) fn location(&self, offset: u64) -> Location {
        let (line, column) = self.position.at(offset);
        Location::new(line + 1, column + 1)
    }

    /// Read the next chunk into `out`. Leaves it empty at the end of the input.
    fn refill(&mut self) -> io::Result<()> {
        self.out.clear();
        self.out_pos = 0;
        if let Some(error) = self.error.take() {
            return Err(error);
        }
        while self.out.is_empty() {
            let chunk = match &mut self.upstream {
                Upstream::Utf8(reader) => reader.fill_buf()?,
                Upstream::Other(reader) => reader.fill_buf()?,
            };
            let read = chunk.len();
            if read == 0 {
                if self.partial.is_empty() {
                    return Ok(());
                }
                self.partial.clear();
                return Err(invalid_utf8());
            }
            let mut bytes = std::mem::take(&mut self.partial);
            bytes.extend_from_slice(chunk);
            match &mut self.upstream {
                Upstream::Utf8(reader) => reader.consume(read),
                Upstream::Other(reader) => reader.consume(read),
            }

            let valid = match std::str::from_utf8(&bytes) {
                Ok(_) => bytes.len(),
                Err(error) => {
                    if error.error_len().is_some() {
                        self.error = Some(invalid_utf8());
                    } else {
                        self.partial = bytes[error.valid_up_to()..].to_vec();
                    }
                    error.valid_up_to()
                }
            };
            self.normalize_line_ends(&bytes[..valid]);
            if self.out.is_empty() {
                if let Some(error) = self.error.take() {
                    return Err(error);
                }
            }
        }
        Ok(())
    }

    /// Append `text`, which is valid UTF-8, to `out`.
    fn normalize_line_ends(&mut self, text: &[u8]) {
        let mut i = 0;
        while let Some(&byte) = text.get(i) {
            let after_cr = std::mem::replace(&mut self.after_cr, byte == b'\r');
            match byte {
                b'\r' => self.out.push(b'\n'),
                // The second half of `\r\n`
                b'\n' if after_cr => {}
                0xC2 if self.xml11 && text[i..].starts_with("\u{85}".as_bytes()) => {
                    if !after_cr {
                        self.out.push(b'\n');
                    }
                    i += 1;
                }
                0xE2 if self.xml11 && text[i..].starts_with("\u{2028}".as_bytes()) => {
                    self.out.push(b'\n');
                    i += 2;
                }
                _ => self.out.push(byte),
            }
            i += 1;
        }
    }
}

impl<R: BufRead> Read for XmlSource<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let count = self.fill_buf()?.read(buf)?;
        self.consume(count);
        Ok(count)
    }
}

impl<R: BufRead> BufRead for XmlSource<R> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        if self.out_pos >= self.out.len() {
            self.refill()?;
        }
        Ok(&self.out[self.out_pos..])
    }

    fn consume(&mut self, amount: usize) {
        let end = (self.out_pos + amount).min(self.out.len());
        self.position
            .recent
            .extend_from_slice(&self.out[self.out_pos..end]);
        self.out_pos = end;
    }
}

/// The parts of the XML declaration that matter before tokenizing.
#[derive(Default)]
struct Declaration {
    encoding: Option<String>,
    xml11: bool,
}

impl Declaration {
    /// Read the declaration from the first bytes of a document, dropping zero
    /// bytes so that UTF-16 text is readable too. Its syntax is checked later,
    /// by the tokenizer.
    fn parse(prefix: &[u8]) -> Self {
        let text: String = prefix
            .iter()
            .filter(|b| b.is_ascii() && **b != 0)
            .map(|b| char::from(*b))
            .collect();
        let Some(declaration) = text
            .strip_prefix("<?xml")
            .filter(|rest| rest.starts_with(|c: char| c.is_ascii_whitespace()))
            .and_then(|rest| rest.split_once("?>"))
            .map(|(declaration, _)| declaration)
        else {
            return Self::default();
        };
        Self {
            encoding: pseudo_attribute(declaration, "encoding"),
            xml11: pseudo_attribute(declaration, "version").as_deref() == Some("1.1"),
        }
    }
}

/// The value of `name="value"` in an XML declaration.
fn pseudo_attribute(declaration: &str, name: &str) -> Option<String> {
    let (_, rest) = declaration.split_once(name)?;
    let rest = rest.trim_start().strip_prefix('=')?.trim_start();
    let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    let (value, _) = rest[1..].split_once(quote)?;
    Some(value.to_string())
}

fn is_utf8(name: &str) -> bool {
    ["UTF-8", "UTF8", "US-ASCII", "ASCII"]
        .iter()
        .any(|label| name.eq_ignore_ascii_case(label))
}

fn is_utf16(name: &str) -> bool {
    ["UTF-16", "UTF-16LE", "UTF-16BE", "UTF16", "ISO-10646-UCS-2"]
        .iter()
        .any(|label| name.eq_ignore_ascii_case(label))
}

fn chain<R: BufRead>(prefix: Vec<u8>, inner: R) -> Prefixed<R> {
    Cursor::new(prefix).chain(inner)
}

/// Read up to the end of the XML declaration, or a few bytes if there is none.
fn read_prefix<R: BufRead>(inner: &mut R) -> io::Result<Vec<u8>> {
    let mut prefix = Vec::new();
    let mut byte = [0u8; 1];
    while prefix.len() < DECLARATION_WINDOW {
        match inner.read(&mut byte) {
            Ok(0) => break,
            Ok(_) => prefix.push(byte[0]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
        // Four bytes are enough to recognize every signature. A declaration
        // ends with '>', which UTF-16 LE follows with a zero byte.
        if prefix.len() > 4 && prefix[prefix.len() - 2] == b'>' {
            break;
        }
    }
    Ok(prefix)
}

fn invalid_utf8() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "the document is not valid UTF-8; if it uses another encoding, its XML declaration \
         has to name it",
    )
}

fn unsupported_encoding(name: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        format!("unsupported encoding: {name}"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Decode `bytes`, handing them out `step` bytes at a time.
    fn decode(bytes: &[u8], step: usize) -> io::Result<String> {
        let reader = io::BufReader::with_capacity(step, bytes);
        let mut text = String::new();
        XmlSource::new(reader).read_to_string(&mut text)?;
        Ok(text)
    }

    fn utf16(text: &str, big_endian: bool, bom: bool) -> Vec<u8> {
        let mark = if bom { "\u{FEFF}" } else { "" };
        format!("{mark}{text}")
            .encode_utf16()
            .flat_map(|unit| {
                if big_endian {
                    unit.to_be_bytes()
                } else {
                    unit.to_le_bytes()
                }
            })
            .collect()
    }

    #[test]
    fn decodes_declared_encodings() {
        let document = |name: &str, content: &[u8]| {
            let mut bytes = format!("<?xml version='1.0' encoding='{name}'?><a>").into_bytes();
            bytes.extend_from_slice(content);
            bytes.extend_from_slice(b"</a>");
            bytes
        };
        for (name, content, expected) in [
            ("ISO-8859-1", &b"caf\xE9"[..], "café"),
            ("windows-1252", b"\x80 5 \x96 6", "€ 5 – 6"),
            ("Shift_JIS", b"\x93\xFA\x96\x7B", "日本"),
            ("EUC-JP", b"\xC6\xFC\xCB\xDC", "日本"),
            ("utf-8", "日本".as_bytes(), "日本"),
        ] {
            for step in [1, 3, 4096] {
                let text = decode(&document(name, content), step).expect("test: decode");
                assert!(text.ends_with(&format!("<a>{expected}</a>")), "{text}");
            }
        }
    }

    #[test]
    fn decodes_utf16_with_and_without_a_byte_order_mark() {
        let xml = "<?xml version=\"1.0\" encoding=\"UTF-16\"?>\r\n<a>é日𝄞</a>";
        for (big_endian, bom) in [(false, true), (true, true), (false, false), (true, false)] {
            for step in [1, 5, 4096] {
                let text = decode(&utf16(xml, big_endian, bom), step).expect("test: decode");
                assert_eq!(text, xml.replace("\r\n", "\n"));
            }
        }
    }

    #[test]
    fn strips_the_utf8_byte_order_mark() {
        assert_eq!(decode(b"\xEF\xBB\xBF<a/>", 1).expect("test"), "<a/>");
        assert_eq!(decode(b"<a/>", 1).expect("test"), "<a/>");
        assert_eq!(decode(b"", 1).expect("test"), "");
    }

    #[test]
    fn normalizes_line_ends() {
        // XML 1.0 section 2.11
        for step in [1, 2, 4096] {
            assert_eq!(
                decode(b"<a>1\r\n2\r3\n\n4\r\r\n5\xC2\x85</a>", step).expect("test"),
                "<a>1\n2\n3\n\n4\n\n5\u{85}</a>"
            );
            // XML 1.1 section 2.11
            assert_eq!(
                decode(
                    "<?xml version='1.1'?><a>1\r\u{85}2\u{85}3\u{2028}4</a>".as_bytes(),
                    step
                )
                .expect("test"),
                "<?xml version='1.1'?><a>1\n2\n3\n4</a>"
            );
        }
    }

    #[test]
    fn unknown_encodings_are_errors() {
        for (bytes, name) in [
            (
                &b"<?xml version='1.0' encoding='x-bogus'?><a/>"[..],
                "x-bogus",
            ),
            (b"\xFF\xFE\0\0<\0\0\0", "UTF-32"),
        ] {
            let error = decode(bytes, 4096).expect_err("test: unsupported");
            assert!(error.to_string().contains(name), "{error}");
        }
    }

    #[test]
    fn invalid_utf8_is_reported_after_the_valid_text() {
        let mut source = XmlSource::new(&b"<a>\nab\xFF</a>"[..]);
        let mut text = Vec::new();
        source.read_to_end(&mut text).expect_err("test: invalid");
        assert_eq!(source.location(6), Location::new(2, 3));

        // A character cut off at the end of the input
        assert!(decode(b"<a>\xE6\x97", 4096).is_err());
    }

    #[test]
    fn contradictory_declarations_are_reported() {
        for bytes in [
            &b"\xEF\xBB\xBF<?xml version='1.0' encoding='ISO-8859-1'?><a/>"[..],
            b"<?xml version='1.0' encoding='UTF-16'?><a/>",
        ] {
            let mut source = XmlSource::new(bytes);
            let warning = source.take_warning().expect("test: warning");
            assert!(warning.contains("read as UTF-8"), "{warning}");
        }
    }

    #[test]
    fn columns_count_characters() {
        let mut source = XmlSource::from_utf8("日本\n語x<".as_bytes());
        let mut text = String::new();
        source.read_to_string(&mut text).expect("test: read");
        assert_eq!(source.location(6), Location::new(1, 3));
        assert_eq!(source.location(10), Location::new(2, 2));
        source.mark(7);
        assert_eq!(source.location(10), Location::new(2, 2));
        source.mark(10);
        assert_eq!(source.location(11), Location::new(2, 3));
    }
}
