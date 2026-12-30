//! Reading PDF syntax (ISO 32000-1, 7.2 and 7.3)
//!
//! Used by the validator, and by the serialiser for the dictionaries that other
//! modules hand over as text and for the names that a content stream uses.

use std::collections::HashSet;

use super::object::{ObjectRef, PdfDict, PdfValue};

/// Nesting of arrays and dictionaries beyond which a file is refused
const MAX_DEPTH: usize = 100;

/// Where and why reading stopped
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SyntaxError {
    /// Offset in the data that was read
    pub position: usize,
    /// What is wrong there
    pub message: String,
}

impl std::fmt::Display for SyntaxError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} at offset {}", self.message, self.position)
    }
}

type Result<T> = std::result::Result<T, SyntaxError>;

/// One element of a content stream
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ContentItem {
    /// An operand
    Operand(PdfValue),
    /// An operator
    Operator(String),
}

fn is_white(byte: u8) -> bool {
    matches!(byte, 0 | 9 | 10 | 12 | 13 | 32)
}

fn is_regular(byte: u8) -> bool {
    !is_white(byte)
        && !matches!(
            byte,
            b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
        )
}

/// Reads values from a position in a file or a stream
#[derive(Debug, Clone)]
pub(crate) struct SyntaxReader<'a> {
    data: &'a [u8],
    position: usize,
    odd_strings: usize,
}

impl<'a> SyntaxReader<'a> {
    /// Read from an offset
    pub fn new(data: &'a [u8], position: usize) -> Self {
        Self {
            data,
            position: position.min(data.len()),
            odd_strings: 0,
        }
    }

    /// Number of hexadecimal strings so far that lack their last digit
    pub fn odd_strings(&self) -> usize {
        self.odd_strings
    }

    /// The current offset
    pub fn position(&self) -> usize {
        self.position
    }

    fn error<T>(&self, message: impl Into<String>) -> Result<T> {
        Err(SyntaxError {
            position: self.position,
            message: message.into(),
        })
    }

    fn peek(&self) -> Option<u8> {
        self.data.get(self.position).copied()
    }

    fn rest(&self) -> &'a [u8] {
        self.data.get(self.position..).unwrap_or_default()
    }

    /// Skip white space and comments
    pub fn skip_white(&mut self) {
        while let Some(byte) = self.peek() {
            if byte == b'%' {
                while self.peek().is_some_and(|b| b != b'\n' && b != b'\r') {
                    self.position += 1;
                }
            } else if is_white(byte) {
                self.position += 1;
            } else {
                break;
            }
        }
    }

    /// Whether only white space and comments are left
    pub fn at_end(&mut self) -> bool {
        self.skip_white();
        self.peek().is_none()
    }

    /// Take a keyword when it comes next
    pub fn take_keyword(&mut self, keyword: &str) -> bool {
        let mut ahead = self.clone();
        ahead.skip_white();
        let found = ahead.regular_token() == keyword.as_bytes();
        if found {
            *self = ahead;
        }
        found
    }

    /// Require a keyword
    pub fn expect_keyword(&mut self, keyword: &str) -> Result<()> {
        if self.take_keyword(keyword) {
            return Ok(());
        }
        self.skip_white();
        self.error(format!("expected \"{keyword}\""))
    }

    /// Require an integer that is not negative
    pub fn unsigned(&mut self) -> Result<usize> {
        self.skip_white();
        let start = self.position;
        let token = self.regular_token();
        let number = std::str::from_utf8(token)
            .ok()
            .filter(|text| text.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|text| text.parse().ok());
        match number {
            Some(number) => Ok(number),
            None => {
                self.position = start;
                self.error("expected an unsigned integer")
            }
        }
    }

    /// Read `N G obj`
    pub fn object_header(&mut self) -> Result<ObjectRef> {
        let number = self.unsigned()?;
        let generation = self.unsigned()?;
        self.expect_keyword("obj")?;
        match (u32::try_from(number), u16::try_from(generation)) {
            (Ok(number), Ok(generation)) => Ok(ObjectRef::from_parts(number, generation)),
            _ => self.error("the object number is out of range"),
        }
    }

    /// Step over the line end that follows the keyword `stream` (7.3.8.1)
    pub fn stream_line_end(&mut self) -> Result<()> {
        let rest = self.rest();
        if rest.starts_with(b"\r\n") {
            self.position += 2;
        } else if rest.starts_with(b"\n") {
            self.position += 1;
        } else {
            return self.error("\"stream\" is not followed by CR LF or LF");
        }
        Ok(())
    }

    fn regular_token(&mut self) -> &'a [u8] {
        let rest = self.rest();
        let length = rest
            .iter()
            .position(|&b| !is_regular(b))
            .unwrap_or(rest.len());
        self.position += length;
        &rest[..length]
    }

    /// Read a value; indirect references are recognised
    pub fn value(&mut self) -> Result<PdfValue> {
        self.nested_value(0, true)
    }

    fn nested_value(&mut self, depth: usize, references: bool) -> Result<PdfValue> {
        self.skip_white();
        if depth > MAX_DEPTH {
            return self.error("arrays and dictionaries are nested too deeply");
        }
        let rest = self.rest();
        match rest {
            [] => self.error("unexpected end of the data"),
            [b'/', ..] => self.name().map(PdfValue::Name),
            [b'(', ..] => self.literal_string().map(PdfValue::Bytes),
            [b'<', b'<', ..] => {
                self.position += 2;
                self.dictionary(depth, references).map(PdfValue::Dictionary)
            }
            [b'<', ..] => self.hex_string().map(PdfValue::Bytes),
            [b'[', ..] => {
                self.position += 1;
                let mut items = Vec::new();
                loop {
                    self.skip_white();
                    match self.peek() {
                        Some(b']') => {
                            self.position += 1;
                            return Ok(PdfValue::Array(items));
                        }
                        None => return self.error("the array is not closed"),
                        Some(_) => items.push(self.nested_value(depth + 1, references)?),
                    }
                }
            }
            [b'0'..=b'9' | b'+' | b'-' | b'.', ..] => self.number(references),
            _ => {
                let start = self.position;
                match self.regular_token() {
                    b"true" => Ok(PdfValue::Boolean(true)),
                    b"false" => Ok(PdfValue::Boolean(false)),
                    b"null" => Ok(PdfValue::Null),
                    token => {
                        let message = if token.is_empty() {
                            format!("unexpected \"{}\"", char::from(rest[0]))
                        } else {
                            format!("unexpected \"{}\"", String::from_utf8_lossy(token))
                        };
                        self.position = start;
                        self.error(message)
                    }
                }
            }
        }
    }

    fn dictionary(&mut self, depth: usize, references: bool) -> Result<PdfDict> {
        let mut dict = PdfDict::new();
        loop {
            self.skip_white();
            match self.rest() {
                [b'>', b'>', ..] => {
                    self.position += 2;
                    return Ok(dict);
                }
                [b'/', ..] => {
                    let start = self.position;
                    let key = self.name()?;
                    if dict.get(&key).is_some() {
                        self.position = start;
                        return self.error(format!("the key /{key} occurs twice"));
                    }
                    let value = self.nested_value(depth + 1, references)?;
                    dict.insert(key, value);
                }
                [] => return self.error("the dictionary is not closed"),
                _ => return self.error("a dictionary key is not a name"),
            }
        }
    }

    fn name(&mut self) -> Result<String> {
        self.position += 1;
        let token = self.regular_token();
        let mut bytes = Vec::with_capacity(token.len());
        let mut rest = token;
        while let Some((&first, tail)) = rest.split_first() {
            if first == b'#' {
                let digits = (tail.first().copied().and_then(hex_digit))
                    .zip(tail.get(1).copied().and_then(hex_digit));
                let Some((high, low)) = digits else {
                    return self.error("\"#\" in a name is not followed by two hexadecimal digits");
                };
                bytes.push(high << 4 | low);
                rest = &tail[2..];
            } else {
                bytes.push(first);
                rest = tail;
            }
        }
        // Names are bytes; one that is not UTF-8 is read as ISO 8859-1.
        Ok(String::from_utf8(bytes)
            .unwrap_or_else(|e| e.into_bytes().into_iter().map(char::from).collect()))
    }

    fn number(&mut self, references: bool) -> Result<PdfValue> {
        let start = self.position;
        let token = self.regular_token();
        let text = std::str::from_utf8(token).unwrap_or_default();
        let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
        let well_formed = digits.bytes().any(|b| b.is_ascii_digit())
            && digits.bytes().all(|b| b.is_ascii_digit() || b == b'.')
            && digits.matches('.').count() <= 1;
        if !well_formed {
            self.position = start;
            return self.error(format!(
                "\"{}\" is not a number",
                String::from_utf8_lossy(token)
            ));
        }
        if digits.contains('.') {
            return match text.parse() {
                Ok(number) => Ok(PdfValue::Real(number)),
                Err(_) => self.error(format!("\"{text}\" is not a number")),
            };
        }
        let Ok(number) = text.parse::<i64>() else {
            self.position = start;
            return self.error(format!("\"{text}\" is out of range"));
        };
        if references && !text.starts_with(['+', '-']) {
            let mut ahead = self.clone();
            if let Ok(generation) = ahead.unsigned() {
                if ahead.take_keyword("R") {
                    let target = u32::try_from(number)
                        .ok()
                        .zip(u16::try_from(generation).ok());
                    let Some((number, generation)) = target else {
                        return self.error("the reference is out of range");
                    };
                    self.position = ahead.position;
                    return Ok(ObjectRef::from_parts(number, generation).into());
                }
            }
        }
        Ok(PdfValue::Integer(number))
    }

    fn literal_string(&mut self) -> Result<Vec<u8>> {
        let start = self.position;
        self.position += 1;
        let mut bytes = Vec::new();
        let mut depth = 1usize;
        while let Some(byte) = self.peek() {
            self.position += 1;
            match byte {
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Ok(bytes);
                    }
                }
                b'\\' => {
                    let Some(escaped) = self.peek() else { break };
                    self.position += 1;
                    match escaped {
                        b'n' => bytes.push(b'\n'),
                        b'r' => bytes.push(b'\r'),
                        b't' => bytes.push(b'\t'),
                        b'b' => bytes.push(8),
                        b'f' => bytes.push(12),
                        b'0'..=b'7' => {
                            let mut code = u32::from(escaped - b'0');
                            for _ in 0..2 {
                                match self.peek() {
                                    Some(digit @ b'0'..=b'7') => {
                                        code = code * 8 + u32::from(digit - b'0');
                                        self.position += 1;
                                    }
                                    _ => break,
                                }
                            }
                            // High-order overflow is ignored (7.3.4.2).
                            bytes.push((code & 0xFF) as u8);
                        }
                        b'\r' => {
                            if self.peek() == Some(b'\n') {
                                self.position += 1;
                            }
                        }
                        b'\n' => {}
                        other => bytes.push(other),
                    }
                    continue;
                }
                // An end of line within a string is read as LF.
                b'\r' => {
                    if self.peek() == Some(b'\n') {
                        self.position += 1;
                    }
                    bytes.push(b'\n');
                    continue;
                }
                _ => {}
            }
            bytes.push(byte);
        }
        self.position = start;
        self.error("the string is not closed")
    }

    fn hex_string(&mut self) -> Result<Vec<u8>> {
        let start = self.position;
        self.position += 1;
        let mut digits = Vec::new();
        while let Some(byte) = self.peek() {
            self.position += 1;
            if byte == b'>' {
                self.odd_strings += digits.len() % 2;
                // A missing last digit is 0 (7.3.4.3).
                return Ok(digits
                    .chunks(2)
                    .map(|pair| pair[0] << 4 | pair.get(1).copied().unwrap_or(0))
                    .collect());
            }
            match hex_digit(byte) {
                Some(digit) => digits.push(digit),
                None if is_white(byte) => {}
                None => {
                    self.position -= 1;
                    return self.error("invalid character in a hexadecimal string");
                }
            }
        }
        self.position = start;
        self.error("the hexadecimal string is not closed")
    }

    /// The next operand or operator of a content stream, `None` at its end.
    ///
    /// An inline image is returned as its operands followed by the operator `EI`.
    pub fn content_item(&mut self) -> Result<Option<ContentItem>> {
        self.skip_white();
        let Some(first) = self.peek() else {
            return Ok(None);
        };
        let is_operator = first.is_ascii_alphabetic() || matches!(first, b'\'' | b'"');
        if is_operator && !self.is_constant() {
            let token = String::from_utf8_lossy(self.regular_token()).into_owned();
            if token == "ID" {
                self.skip_inline_image()?;
                return Ok(Some(ContentItem::Operator("EI".to_string())));
            }
            return Ok(Some(ContentItem::Operator(token)));
        }
        // There are no indirect references in content streams (7.8.2).
        self.nested_value(0, false)
            .map(|value| Some(ContentItem::Operand(value)))
    }

    /// Takes a number of a content stream with at most 15 digits, for which this is exact.
    /// Anything else is left for [`Self::content_item`].
    fn short_number(&mut self) -> Option<f64> {
        let rest = self.rest();
        let start = usize::from(rest.first() == Some(&b'-'));
        let (mut digits, mut value, mut decimals) = (0, 0_u64, None);
        let mut length = start;
        for &byte in &rest[start..] {
            match byte {
                b'0'..=b'9' => {
                    value = value * 10 + u64::from(byte - b'0');
                    digits += 1;
                    decimals = decimals.map(|count| count + 1);
                }
                b'.' if decimals.is_none() => decimals = Some(0_usize),
                _ if is_regular(byte) => return None,
                _ => break,
            }
            if digits > 15 {
                return None;
            }
            length += 1;
        }
        if digits == 0 {
            return None;
        }
        self.position += length;
        // Both are exact, so that the quotient is rounded once.
        let number = value as f64 / 10_f64.powi(decimals.unwrap_or(0) as i32);
        Some(if start == 1 { -number } else { number })
    }

    /// Takes an operator of a content stream that nothing else belongs to.
    fn plain_operator(&mut self) -> Option<&'a [u8]> {
        let first = self.peek()?;
        if !first.is_ascii_alphabetic() && !matches!(first, b'\'' | b'"') {
            return None;
        }
        let start = self.position;
        let token = self.regular_token();
        if matches!(token, b"ID" | b"true" | b"false" | b"null") {
            self.position = start;
            return None;
        }
        Some(token)
    }

    fn is_constant(&self) -> bool {
        matches!(self.clone().regular_token(), b"true" | b"false" | b"null")
    }

    fn skip_inline_image(&mut self) -> Result<()> {
        let rest = self.rest();
        let end = (1..rest.len()).find(|&i| {
            is_white(rest[i - 1])
                && rest[i..].starts_with(b"EI")
                && rest.get(i + 2).is_none_or(|&b| is_white(b))
        });
        match end {
            Some(end) => {
                self.position += end + 2;
                Ok(())
            }
            None => self.error("the inline image is not closed"),
        }
    }
}

fn hex_digit(byte: u8) -> Option<u8> {
    char::from(byte).to_digit(16).map(|digit| digit as u8)
}

/// What a content stream refers to and needs
#[derive(Debug, Clone, Default)]
pub(crate) struct ContentUse {
    /// The names in it, among which are those of its resources
    pub names: HashSet<String>,
    /// Whether it sets a colour of `DeviceCMYK`
    pub cmyk: bool,
    /// How deeply `q` is nested
    pub depth: usize,
    /// Length of the longest string in bytes
    pub longest_string: usize,
    /// The largest number without its sign
    pub largest_number: f64,
    /// How many `q` have no `Q`
    pub open: usize,
}

impl ContentUse {
    fn measure(&mut self, value: &PdfValue) {
        match value {
            PdfValue::Bytes(bytes) => self.longest_string = self.longest_string.max(bytes.len()),
            PdfValue::Array(items) => items.iter().for_each(|item| self.measure(item)),
            _ => {
                if let Some(number) = value.as_number() {
                    self.largest_number = self.largest_number.max(number.abs());
                }
            }
        }
    }

    /// Read a content stream, or `None` when its syntax is wrong
    pub fn of(content: &[u8]) -> Option<Self> {
        Self::part(content, 0)
    }

    /// The same for a part of the content of a page, before which so many `q` are open
    pub fn part(content: &[u8], open: usize) -> Option<Self> {
        let mut used = Self::default();
        let mut depth = open;
        let mut reader = SyntaxReader::new(content, 0);
        loop {
            reader.skip_white();
            if let Some(number) = reader.short_number() {
                used.largest_number = used.largest_number.max(number.abs());
                continue;
            }
            if let Some(operator) = reader.plain_operator() {
                match operator {
                    b"q" => {
                        depth += 1;
                        used.depth = used.depth.max(depth);
                    }
                    b"Q" => depth = depth.saturating_sub(1),
                    b"k" | b"K" => used.cmyk = true,
                    _ => {}
                }
                continue;
            }
            match reader.content_item().ok()? {
                None => break,
                Some(ContentItem::Operand(PdfValue::Name(name))) => {
                    used.cmyk |= name == "DeviceCMYK";
                    used.names.insert(name);
                }
                Some(ContentItem::Operand(value)) => used.measure(&value),
                // The end of an image
                Some(ContentItem::Operator(_)) => {}
            }
        }
        used.open = depth;
        Some(used)
    }

    /// Adds what another part of the page uses.
    pub fn add(&mut self, other: Self) {
        self.names.extend(other.names);
        self.cmyk |= other.cmyk;
        self.depth = self.depth.max(other.depth);
        self.longest_string = self.longest_string.max(other.longest_string);
        self.largest_number = self.largest_number.max(other.largest_number);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Read one value that takes up all of the data
    fn parse_value(data: &[u8]) -> Result<PdfValue> {
        let mut reader = SyntaxReader::new(data, 0);
        let value = reader.value()?;
        if !reader.at_end() {
            return reader.error("unexpected data after the value");
        }
        Ok(value)
    }

    #[test]
    fn values_are_read() {
        let value = parse_value(
            b"<< /A#20B [1 -2.5 true null 3 0 R] % comment\n/S (a\\(b\\101\\\nc(d)) /H <48 6> >>",
        )
        .expect("test: valid");
        let dict = value.as_dict().expect("test: dictionary");
        assert_eq!(
            dict.get("A B"),
            Some(&PdfValue::Array(vec![
                PdfValue::Integer(1),
                PdfValue::Real(-2.5),
                PdfValue::Boolean(true),
                PdfValue::Null,
                PdfValue::Reference(ObjectRef::from_parts(3, 0)),
            ]))
        );
        assert_eq!(
            dict.get("S").and_then(PdfValue::as_bytes),
            Some(&b"a(bAc(d)"[..])
        );
        assert_eq!(dict.get("H").and_then(PdfValue::as_bytes), Some(&b"H`"[..]));
    }

    #[test]
    fn broken_values_are_refused() {
        for (data, message) in [
            (&b"<< /A 1"[..], "not closed"),
            (b"[1 2", "not closed"),
            (b"(abc", "not closed"),
            (b"<4G>", "hexadecimal"),
            (b"1.2.3", "not a number"),
            (b"--1", "not a number"),
            (b"<< /A 1 /A 2 >>", "occurs twice"),
            (b"<< 1 2 >>", "not a name"),
            (b"/A#G0", "hexadecimal digits"),
            (b"1 2", "after the value"),
            (b"", "end of the data"),
        ] {
            let error = parse_value(data).expect_err("test: broken");
            assert!(error.message.contains(message), "{error}");
        }
        assert!(parse_value(&b"[".repeat(5000))
            .expect_err("test: too deep")
            .message
            .contains("too deeply"));
    }

    #[test]
    fn names_in_strings_are_not_used_names() {
        let used = ContentUse::of(b"q /GS1 gs BT /F2 12 Tf (see /F9 and \\) /Im3) Tj ET q Q Q")
            .expect("test: valid");
        let mut names: Vec<_> = used.names.into_iter().collect();
        names.sort();
        assert_eq!(names, ["F2", "GS1"]);
        assert_eq!(used.depth, 2);
        assert!(!used.cmyk);
        assert!(ContentUse::of(b"0 0 0 1 k").expect("test: valid").cmyk);
        assert!(ContentUse::of(b"BT (open").is_none());
    }

    /// ISO 32000-1, 7.3.3
    #[test]
    fn short_numbers_are_those_of_the_standard_library() {
        for text in [
            "0",
            "-0",
            "12",
            "-7.25",
            ".5",
            "4.",
            "-.002",
            "0.1",
            "123456789012345",
            "1234567.12345678",
            "0.00000000000003",
            "595.276",
        ] {
            let data = format!("{text} Tf");
            let mut reader = SyntaxReader::new(data.as_bytes(), 0);
            let number = reader.short_number().expect("test: a number");
            let expected: f64 = text.parse().expect("test: a number");
            assert_eq!(number.to_bits(), expected.to_bits(), "{text}");
            assert_eq!(reader.position(), text.len());
        }
        for text in [
            "",
            "-",
            ".",
            "1.2.3",
            "1-2",
            "+1",
            "1e3",
            "1234567890123456",
            "q",
            "(1)",
        ] {
            let mut reader = SyntaxReader::new(text.as_bytes(), 0);
            assert_eq!(reader.short_number(), None, "{text}");
            assert_eq!(reader.position(), 0);
        }
        let used = ContentUse::of(b"1 0 0 1 -72.5 20 cm[(a)-300(b)]TJ").expect("test: valid");
        assert_eq!(used.largest_number, 300.0);
        assert!(ContentUse::of(b"1.2.3 w").is_none());
        assert!(ContentUse::of(b"1 0 0 1 +900 20 cm").is_some_and(|u| u.largest_number == 900.0));
    }

    #[test]
    fn inline_images_are_skipped() {
        let used = ContentUse::of(b"BI /W 1 /H 1 ID \x00(<\xFF EI /Im1 Do").expect("test: valid");
        assert!(used.names.contains("Im1"));
    }
}
