//! Parser for PDF objects (ISO 32000-1 §7.3)

use super::xref::XrefEntry;
use super::{PdfDictionary, PdfObject};
use crate::error::{PdfRenderError, Result};
use crate::filters::is_pdf_whitespace;
use crate::limits::Limits;
use std::collections::HashMap;

/// Reads objects from a byte slice.
///
/// `pos` never exceeds `data.len()`, and nothing read from the file is used as
/// an offset or a length without being checked against the data.
pub(crate) struct RawParser<'a> {
    data: &'a [u8],
    pos: usize,
    max_depth: usize,
    values_left: usize,
    /// Cross-reference entries, needed to look up an indirect `/Length`.
    entries: Option<&'a HashMap<u32, XrefEntry>>,
    /// Bytes inspected beyond the current position
    scanned: usize,
    /// Problems that did not prevent parsing
    issues: Vec<String>,
}

fn is_delimiter(byte: u8) -> bool {
    matches!(
        byte,
        b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
    )
}

/// Length of the regular-character token at the start of `data`
pub(crate) fn regular_len(data: &[u8]) -> usize {
    data.iter()
        .position(|&b| is_pdf_whitespace(b) || is_delimiter(b))
        .unwrap_or(data.len())
}

/// Offset of the first byte that is neither whitespace nor part of a comment
pub(crate) fn skip_whitespace_and_comments(data: &[u8], mut pos: usize) -> usize {
    while let Some(&byte) = data.get(pos) {
        if byte == b'%' {
            while data.get(pos).is_some_and(|b| !matches!(b, b'\n' | b'\r')) {
                pos += 1;
            }
        } else if is_pdf_whitespace(byte) {
            pos += 1;
        } else {
            break;
        }
    }
    pos
}

/// Decode a name after its slash, including `#xx` escapes (§7.3.5)
pub(crate) fn decode_name(raw: &[u8]) -> String {
    let hex = |b: Option<&u8>| b.and_then(|&b| char::from(b).to_digit(16));
    let mut bytes = Vec::with_capacity(raw.len());
    let mut i = 0;
    while let Some(&byte) = raw.get(i) {
        match (byte, hex(raw.get(i + 1)), hex(raw.get(i + 2))) {
            (b'#', Some(high), Some(low)) => {
                bytes.push((high * 16 + low) as u8);
                i += 3;
            }
            _ => {
                bytes.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Read a literal string that starts at `pos` with `(`. Returns the bytes, the
/// offset after the string and whether the closing parenthesis was present.
pub(crate) fn read_literal_string(data: &[u8], pos: usize) -> (Vec<u8>, usize, bool) {
    let mut pos = pos + 1;
    let mut result = Vec::new();
    let mut depth = 1usize;
    while let Some(&byte) = data.get(pos) {
        pos += 1;
        match byte {
            b'\\' => {
                let (decoded, len) = decode_string_escape(&data[pos..]);
                result.extend(decoded);
                pos += len;
            }
            b'(' => {
                depth += 1;
                result.push(byte);
            }
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return (result, pos, true);
                }
                result.push(byte);
            }
            _ => result.push(byte),
        }
    }
    (result, pos, false)
}

/// Read a hexadecimal string that starts at `pos` with `<`. Returns the bytes,
/// the offset after the string and whether the string was well formed.
pub(crate) fn read_hex_string(data: &[u8], pos: usize) -> (Vec<u8>, usize, bool) {
    let mut pos = pos + 1;
    let mut result = Vec::new();
    let mut high: Option<u8> = None;
    let mut valid = true;
    let mut closed = false;
    while let Some(&byte) = data.get(pos) {
        pos += 1;
        if byte == b'>' {
            closed = true;
            break;
        }
        let digit = match byte {
            b'0'..=b'9' => byte - b'0',
            b'a'..=b'f' => byte - b'a' + 10,
            b'A'..=b'F' => byte - b'A' + 10,
            _ => {
                valid &= is_pdf_whitespace(byte);
                continue;
            }
        };
        match high.take() {
            None => high = Some(digit << 4),
            Some(h) => result.push(h | digit),
        }
    }
    result.extend(high);
    (result, pos, valid && closed)
}

/// Decode the escape sequence of a literal string that follows a backslash
/// (ISO 32000-1 §7.3.4.2). Returns the byte it stands for, if any, and the
/// number of input bytes consumed.
pub(crate) fn decode_string_escape(data: &[u8]) -> (Option<u8>, usize) {
    let Some(&first) = data.first() else {
        return (None, 0);
    };
    match first {
        b'n' => (Some(b'\n'), 1),
        b'r' => (Some(b'\r'), 1),
        b't' => (Some(b'\t'), 1),
        b'b' => (Some(0x08), 1),
        b'f' => (Some(0x0C), 1),
        b'0'..=b'7' => {
            let digits = data
                .iter()
                .take(3)
                .take_while(|b| matches!(b, b'0'..=b'7'))
                .count();
            // High-order overflow is ignored, as the specification demands.
            let value = data[..digits]
                .iter()
                .fold(0u8, |v, b| v.wrapping_mul(8).wrapping_add(b - b'0'));
            (Some(value), digits)
        }
        // A backslash at the end of a line continues the string.
        b'\r' if data.get(1) == Some(&b'\n') => (None, 2),
        b'\r' | b'\n' => (None, 1),
        other => (Some(other), 1),
    }
}

impl<'a> RawParser<'a> {
    pub(crate) fn new(data: &'a [u8], limits: &Limits) -> Self {
        Self {
            data,
            pos: 0,
            max_depth: limits.max_nesting_depth,
            values_left: limits.max_object_values,
            entries: None,
            scanned: 0,
            issues: Vec::new(),
        }
    }

    /// Start at `pos` (clamped to the end of the data)
    pub(crate) fn at(mut self, pos: usize) -> Self {
        self.pos = pos.min(self.data.len());
        self
    }

    /// Allow at most `count` more values
    pub(crate) fn with_value_budget(mut self, count: usize) -> Self {
        self.values_left = count;
        self
    }

    /// Resolve an indirect stream `/Length` through these entries
    pub(crate) fn with_entries(mut self, entries: &'a HashMap<u32, XrefEntry>) -> Self {
        self.entries = Some(entries);
        self
    }

    pub(crate) fn pos(&self) -> usize {
        self.pos
    }

    pub(crate) fn values_left(&self) -> usize {
        self.values_left
    }

    pub(crate) fn scanned(&self) -> usize {
        self.scanned
    }

    pub(crate) fn take_issues(&mut self) -> Vec<String> {
        std::mem::take(&mut self.issues)
    }

    fn peek(&self) -> Option<u8> {
        self.data.get(self.pos).copied()
    }

    pub(crate) fn starts_with(&self, keyword: &[u8]) -> bool {
        self.data[self.pos..].starts_with(keyword)
    }

    pub(crate) fn consume_keyword(&mut self, keyword: &[u8]) -> bool {
        let found = self.starts_with(keyword);
        if found {
            self.pos += keyword.len();
        }
        found
    }

    pub(crate) fn skip_whitespace(&mut self) {
        self.pos = skip_whitespace_and_comments(self.data, self.pos);
    }

    /// Read an integer, skipping leading whitespace
    pub(crate) fn read_integer(&mut self) -> Result<i64> {
        self.skip_whitespace();
        let start = self.pos;
        if matches!(self.peek(), Some(b'-' | b'+')) {
            self.pos += 1;
        }
        self.skip_digits();
        std::str::from_utf8(&self.data[start..self.pos])
            .ok()
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| PdfRenderError::Parse(format!("expected an integer at offset {start}")))
    }

    fn skip_digits(&mut self) {
        while self.peek().is_some_and(|b| b.is_ascii_digit()) {
            self.pos += 1;
        }
    }

    /// Parse `N G obj <object>`, returning the object number and the object
    pub(crate) fn parse_indirect_object(&mut self) -> Result<(i64, PdfObject)> {
        let number = self.read_integer()?;
        self.read_integer()?;
        self.skip_whitespace();
        if !self.consume_keyword(b"obj") {
            return Err(PdfRenderError::Parse(format!(
                "expected 'obj' at offset {}",
                self.pos
            )));
        }
        Ok((number, self.parse_object()?))
    }

    pub(crate) fn parse_object(&mut self) -> Result<PdfObject> {
        self.parse_nested(0)
    }

    fn parse_nested(&mut self, depth: usize) -> Result<PdfObject> {
        if depth > self.max_depth {
            return Err(PdfRenderError::LimitExceeded(format!(
                "objects are nested more than {} levels deep",
                self.max_depth
            )));
        }
        self.values_left = self.values_left.checked_sub(1).ok_or_else(|| {
            PdfRenderError::LimitExceeded("the file contains too many values".to_string())
        })?;

        self.skip_whitespace();
        let Some(byte) = self.peek() else {
            return Ok(PdfObject::Null);
        };
        match byte {
            b'/' => Ok(PdfObject::Name(self.read_name())),
            b'(' => {
                let (bytes, end, closed) = read_literal_string(self.data, self.pos);
                self.pos = end;
                if !closed {
                    self.issues.push("unterminated string".to_string());
                }
                Ok(PdfObject::String(bytes))
            }
            b'<' if self.starts_with(b"<<") => {
                let dict = self.parse_dictionary_at(depth)?;
                self.skip_whitespace();
                if self.consume_keyword(b"stream") {
                    let raw = self.read_stream_data(&dict);
                    Ok(PdfObject::Stream(dict, raw))
                } else {
                    Ok(PdfObject::Dictionary(dict))
                }
            }
            b'<' => {
                let (bytes, end, valid) = read_hex_string(self.data, self.pos);
                self.pos = end;
                if !valid {
                    self.issues.push("malformed hexadecimal string".to_string());
                }
                Ok(PdfObject::String(bytes))
            }
            b'[' => {
                self.pos += 1;
                let mut items = Vec::new();
                loop {
                    self.skip_whitespace();
                    match self.peek() {
                        Some(b']') => {
                            self.pos += 1;
                            break;
                        }
                        None => {
                            self.issues.push("unterminated array".to_string());
                            break;
                        }
                        Some(_) => items.push(self.parse_nested(depth + 1)?),
                    }
                }
                Ok(PdfObject::Array(items))
            }
            b'-' | b'+' | b'.' | b'0'..=b'9' => Ok(self.parse_number()),
            _ => {
                let start = self.pos;
                // At least one byte is consumed, whatever it is.
                self.pos += regular_len(&self.data[start..]).max(1);
                match &self.data[start..self.pos] {
                    b"true" => Ok(PdfObject::Boolean(true)),
                    b"false" => Ok(PdfObject::Boolean(false)),
                    b"null" => Ok(PdfObject::Null),
                    other => {
                        self.issues.push(format!(
                            "unexpected '{}'",
                            crate::diagnostics::printable(&String::from_utf8_lossy(other))
                        ));
                        Ok(PdfObject::Null)
                    }
                }
            }
        }
    }

    /// Parse a number, or an indirect reference `N G R`
    fn parse_number(&mut self) -> PdfObject {
        let start = self.pos;
        if matches!(self.peek(), Some(b'-' | b'+')) {
            self.pos += 1;
        }
        self.skip_digits();
        let is_real = self.peek() == Some(b'.');
        if is_real {
            self.pos += 1;
            self.skip_digits();
        }
        let end = self.pos;
        let text = std::str::from_utf8(&self.data[start..end]).unwrap_or("");

        if !is_real {
            if let Some(reference) = self.parse_reference_tail(text) {
                return reference;
            }
            if let Ok(value) = text.parse::<i64>() {
                return PdfObject::Integer(value);
            }
        }
        // Integers that do not fit into 64 bits become reals.
        match text.parse::<f64>() {
            Ok(value) if value.is_finite() => PdfObject::Real(value),
            _ => {
                self.issues.push("malformed number".to_string());
                PdfObject::Integer(0)
            }
        }
    }

    /// After the integer `number`: parse `G R`, or leave the position alone.
    fn parse_reference_tail(&mut self, number: &str) -> Option<PdfObject> {
        let saved = self.pos;
        let reference = (|| {
            let number = number.parse::<u32>().ok()?;
            self.skip_whitespace();
            let start = self.pos;
            self.skip_digits();
            let generation = std::str::from_utf8(&self.data[start..self.pos])
                .ok()?
                .parse::<u16>()
                .ok()?;
            self.skip_whitespace();
            if regular_len(&self.data[self.pos..]) == 1 && self.consume_keyword(b"R") {
                Some(PdfObject::Reference(number, generation))
            } else {
                None
            }
        })();
        if reference.is_none() {
            self.pos = saved;
        }
        reference
    }

    /// Parse a dictionary; the position must be at `<<`.
    pub(crate) fn parse_dictionary(&mut self) -> Result<PdfDictionary> {
        self.parse_dictionary_at(0)
    }

    fn parse_dictionary_at(&mut self, depth: usize) -> Result<PdfDictionary> {
        self.pos = (self.pos + 2).min(self.data.len());
        let mut map = HashMap::new();
        loop {
            self.skip_whitespace();
            if self.consume_keyword(b">>") {
                break;
            }
            match self.peek() {
                None => {
                    self.issues.push("unterminated dictionary".to_string());
                    break;
                }
                Some(b'/') => {
                    let key = self.read_name();
                    self.skip_whitespace();
                    let value = if self.starts_with(b">>") {
                        self.issues.push(format!(
                            "no value for /{}",
                            crate::diagnostics::printable(&key)
                        ));
                        PdfObject::Null
                    } else {
                        self.parse_nested(depth + 1)?
                    };
                    map.insert(key, value);
                }
                Some(_) => {
                    self.issues.push("dictionary key is not a name".to_string());
                    let rest = &self.data[self.pos..];
                    self.pos += regular_len(rest).max(1);
                }
            }
        }
        Ok(PdfDictionary(map))
    }

    /// Read the name at the current position, which must be a slash
    fn read_name(&mut self) -> String {
        self.pos += 1;
        let len = regular_len(&self.data[self.pos..]);
        let raw = &self.data[self.pos..self.pos + len];
        self.pos += len;
        decode_name(raw)
    }

    /// Read the bytes after the `stream` keyword.
    ///
    /// `/Length` is used when `endstream` follows the data it delimits;
    /// otherwise the data ends at the next `endstream`.
    fn read_stream_data(&mut self, dict: &PdfDictionary) -> Vec<u8> {
        if self.peek() == Some(b'\r') {
            self.pos += 1;
        }
        if self.peek() == Some(b'\n') {
            self.pos += 1;
        }
        let start = self.pos;
        let declared = self
            .stream_length(dict)
            .and_then(|len| start.checked_add(len))
            .filter(|&end| end <= self.data.len());
        if let Some(end) = declared {
            let mut after = end;
            while self.data.get(after).is_some_and(|&b| is_pdf_whitespace(b)) {
                after += 1;
            }
            self.scanned += after - end;
            if self.data[after..].starts_with(b"endstream") {
                self.pos = after + b"endstream".len();
                return self.data[start..end].to_vec();
            }
        }

        let rest = &self.data[start..];
        let end = match find(rest, b"endstream") {
            Some(offset) => {
                self.issues
                    .push("stream /Length is missing or wrong".to_string());
                self.pos = start + offset + b"endstream".len();
                self.scanned += offset;
                // The end-of-line before endstream is not part of the data.
                let data = &rest[..offset];
                let data = data.strip_suffix(b"\n").unwrap_or(data);
                start + data.strip_suffix(b"\r").unwrap_or(data).len()
            }
            None => {
                self.issues.push("stream without endstream".to_string());
                self.scanned += rest.len();
                self.pos = declared.unwrap_or(self.data.len());
                self.pos
            }
        };
        self.data[start..end].to_vec()
    }

    fn stream_length(&mut self, dict: &PdfDictionary) -> Option<usize> {
        match dict.get("Length")? {
            PdfObject::Integer(length) => usize::try_from(*length).ok(),
            PdfObject::Reference(number, _) => {
                let XrefEntry::InUse(offset) = *self.entries?.get(number)? else {
                    return None;
                };
                let mut parser = RawParser::new(self.data, &Limits::default()).at(offset);
                let length = parser.read_integer_object(*number);
                self.scanned += parser.pos.saturating_sub(offset);
                usize::try_from(length?).ok()
            }
            _ => None,
        }
    }

    /// Parse `number G obj <integer>`
    fn read_integer_object(&mut self, number: u32) -> Option<i64> {
        if self.read_integer().ok()? != i64::from(number) {
            return None;
        }
        self.read_integer().ok()?;
        self.skip_whitespace();
        if !self.consume_keyword(b"obj") {
            return None;
        }
        self.read_integer().ok()
    }
}

/// Offset of the first occurrence of `needle`
pub(crate) fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    let first = *needle.first()?;
    let mut start = 0;
    while let Some(offset) = haystack[start..].iter().position(|&b| b == first) {
        let candidate = start + offset;
        if haystack[candidate..].starts_with(needle) {
            return Some(candidate);
        }
        start = candidate + 1;
    }
    None
}
