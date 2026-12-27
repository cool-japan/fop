//! Content stream tokenizer
//!
//! Every call consumes at least one byte or reports the end of the data, so
//! that reading arbitrary bytes always terminates.

use crate::diagnostics::{Diagnostic, DiagnosticKind, Diagnostics};
use crate::filters::is_pdf_whitespace;
use crate::limits::Limits;
use crate::parser::{
    decode_name, find, read_hex_string, read_literal_string, regular_len,
    skip_whitespace_and_comments, RawParser,
};

/// Largest number of operands kept for one operator, array elements included
const MAX_OPERANDS: usize = 1_000_000;

/// Longest name in bytes that is kept. ISO 32000-1 Annex C, Table C.1 allows
/// 127; names are copied with every graphics state.
const MAX_NAME_BYTES: usize = 512;

/// Most whitespace between the data of an inline image and `EI`
const MAX_INLINE_IMAGE_PADDING: usize = 16;

/// Largest nesting depth of arrays in a content stream
const MAX_ARRAY_DEPTH: usize = 32;

/// Largest number of values in one inline dictionary
const MAX_DICTIONARY_VALUES: usize = 10_000;

/// A content stream token
#[derive(Debug, Clone)]
pub(crate) enum Token {
    Number(f64),
    Name(String),
    StringBytes(Vec<u8>),
    /// An inline dictionary, as used by marked-content operators
    Dict,
    ArrayOpen,
    ArrayClose,
    /// A complete array. Only [`Tokenizer::next_operation`] produces it.
    Array(Vec<Token>),
    Operator(String),
}

/// An operator together with the operands that precede it
#[derive(Debug)]
pub(crate) struct Operation {
    pub operator: String,
    pub operands: Vec<Token>,
}

impl Operation {
    /// Whether the operator has the operands that ISO 32000-1 requires. Extra
    /// operands before them are tolerated; unknown operators need none.
    pub(crate) fn has_valid_operands(&self) -> bool {
        // n: number, s: string, a: array, N: name
        let expected = match self.operator.as_str() {
            "cm" | "c" | "Tm" => "nnnnnn",
            "v" | "y" | "re" | "k" | "K" => "nnnn",
            "rg" | "RG" => "nnn",
            "m" | "l" | "Td" | "TD" => "nn",
            "w" | "J" | "j" | "M" | "i" | "g" | "G" | "Tc" | "Tw" | "Tz" | "TL" | "Ts" | "Tr" => {
                "n"
            }
            "ri" | "gs" | "cs" | "CS" | "Do" | "sh" => "N",
            "Tf" => "Nn",
            "Tj" | "'" => "s",
            "\"" => "nns",
            "TJ" => "a",
            "d" => "an",
            _ => "",
        };
        let Some(start) = self.operands.len().checked_sub(expected.len()) else {
            return false;
        };
        self.operands[start..]
            .iter()
            .zip(expected.chars())
            .all(|(operand, kind)| match operand {
                Token::Number(_) => kind == 'n',
                Token::StringBytes(_) => kind == 's',
                Token::Array(_) => kind == 'a',
                Token::Name(_) => kind == 'N',
                _ => false,
            })
    }

    /// The last `N` operands as numbers; 0 for one that is missing
    pub(crate) fn numbers<const N: usize>(&self) -> [f32; N] {
        let mut values = [0.0; N];
        for (value, operand) in values.iter_mut().rev().zip(self.operands.iter().rev()) {
            if let Token::Number(number) = operand {
                *value = *number as f32;
            }
        }
        values
    }

    /// The first operand that is a name
    pub(crate) fn name(&self) -> &str {
        self.operands
            .iter()
            .find_map(|operand| match operand {
                Token::Name(name) => Some(name.as_str()),
                _ => None,
            })
            .unwrap_or("")
    }

    /// The last operand, if it is a string
    pub(crate) fn string(&self) -> &[u8] {
        match self.operands.last() {
            Some(Token::StringBytes(bytes)) => bytes,
            _ => &[],
        }
    }

    /// Elements of the first operand that is an array
    pub(crate) fn array(&self) -> &[Token] {
        self.operands
            .iter()
            .find_map(|operand| match operand {
                Token::Array(items) => Some(items.as_slice()),
                _ => None,
            })
            .unwrap_or(&[])
    }
}

pub(crate) struct Tokenizer<'a> {
    data: &'a [u8],
    pos: usize,
    problems: Vec<(&'static str, usize)>,
}

impl<'a> Tokenizer<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            problems: Vec::new(),
        }
    }

    /// Record the syntax errors found so far
    pub(crate) fn report_problems(&self, diagnostics: &Diagnostics) {
        for &(message, count) in &self.problems {
            diagnostics.add(Diagnostic {
                count,
                ..Diagnostic::new(DiagnosticKind::Malformed, message)
            });
        }
    }

    fn problem(&mut self, message: &'static str) {
        match self.problems.iter_mut().find(|(m, _)| *m == message) {
            Some((_, count)) => *count += 1,
            None => self.problems.push((message, 1)),
        }
    }

    pub(crate) fn next_token(&mut self) -> Option<Token> {
        loop {
            self.pos = skip_whitespace_and_comments(self.data, self.pos);
            let byte = *self.data.get(self.pos)?;
            let token = match byte {
                b'[' => {
                    self.pos += 1;
                    Token::ArrayOpen
                }
                b']' => {
                    self.pos += 1;
                    Token::ArrayClose
                }
                b'(' => {
                    let (bytes, end, closed) = read_literal_string(self.data, self.pos);
                    self.pos = end;
                    if !closed {
                        self.problem("unterminated string in the content stream");
                    }
                    Token::StringBytes(bytes)
                }
                b'<' if self.data.get(self.pos + 1) == Some(&b'<') => {
                    let mut parser = RawParser::new(self.data, &Limits::default())
                        .at(self.pos)
                        .with_value_budget(MAX_DICTIONARY_VALUES);
                    match parser.parse_dictionary() {
                        Ok(_) => {
                            self.pos = parser.pos();
                            if !parser.take_issues().is_empty() {
                                self.problem("malformed dictionary in the content stream");
                            }
                            Token::Dict
                        }
                        Err(_) => {
                            // Too deep or too large. What was read is lost:
                            // reading it again from the next "<<" on would
                            // multiply the effort.
                            self.pos = parser.pos().max(self.pos + 2);
                            self.problem("malformed dictionary in the content stream");
                            continue;
                        }
                    }
                }
                b'<' => {
                    let (bytes, end, valid) = read_hex_string(self.data, self.pos);
                    self.pos = end;
                    if !valid {
                        self.problem("malformed hexadecimal string in the content stream");
                    }
                    Token::StringBytes(bytes)
                }
                b'/' => {
                    let start = self.pos + 1;
                    let length = regular_len(&self.data[start..]);
                    self.pos = start + length;
                    if length > MAX_NAME_BYTES {
                        self.problem("a name in the content stream is too long; it is cut off");
                    }
                    let kept = start + length.min(MAX_NAME_BYTES);
                    Token::Name(decode_name(&self.data[start..kept]))
                }
                b'-' | b'+' | b'.' | b'0'..=b'9' => Token::Number(self.read_number()),
                b')' | b'>' | b'{' | b'}' => {
                    // A delimiter that starts no token must still be consumed.
                    self.pos += 1;
                    self.problem("stray delimiter in the content stream");
                    continue;
                }
                _ => {
                    let start = self.pos;
                    self.pos += regular_len(&self.data[start..]).max(1);
                    let bytes = &self.data[start..self.pos];
                    Token::Operator(String::from_utf8_lossy(bytes).into_owned())
                }
            };
            return Some(token);
        }
    }

    fn read_number(&mut self) -> f64 {
        let start = self.pos;
        // The first byte is a sign, a digit or a period; consuming it here
        // guarantees progress.
        self.pos += 1;
        let mut seen_period = self.data[start] == b'.';
        while let Some(&byte) = self.data.get(self.pos) {
            match byte {
                b'0'..=b'9' => {}
                b'.' if !seen_period => seen_period = true,
                _ => break,
            }
            self.pos += 1;
        }
        let value = std::str::from_utf8(&self.data[start..self.pos])
            .ok()
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|value| value.is_finite());
        match value {
            Some(value) => value,
            None => {
                self.problem("malformed number in the content stream");
                0.0
            }
        }
    }

    /// Read operands up to and including the next operator.
    ///
    /// The data of an inline image is skipped: the operation `ID` has the
    /// image dictionary as its operands, and the next one follows `EI`.
    pub(crate) fn next_operation(&mut self) -> Option<Operation> {
        let mut operands: Vec<Token> = Vec::new();
        let mut open_arrays: Vec<Vec<Token>> = Vec::new();
        let mut count = 0;
        while let Some(token) = self.next_token() {
            let finished = match token {
                // These keywords are values, in the dictionary of an inline
                // image for example.
                Token::Operator(word) if matches!(word.as_str(), "true" | "false" | "null") => {
                    Token::Operator(word)
                }
                Token::Operator(operator) => {
                    while let Some(array) = open_arrays.pop() {
                        self.problem("unterminated array in the content stream");
                        open_arrays
                            .last_mut()
                            .unwrap_or(&mut operands)
                            .push(Token::Array(array));
                    }
                    if operator == "ID" {
                        self.skip_inline_image_data(&operands);
                    }
                    return Some(Operation { operator, operands });
                }
                Token::ArrayOpen => {
                    if open_arrays.len() < MAX_ARRAY_DEPTH {
                        open_arrays.push(Vec::new());
                    } else {
                        self.problem("arrays are nested too deeply in the content stream");
                    }
                    continue;
                }
                Token::ArrayClose => match open_arrays.pop() {
                    Some(array) => Token::Array(array),
                    None => {
                        self.problem("unexpected ']' in the content stream");
                        continue;
                    }
                },
                other => other,
            };
            count += 1;
            if count > MAX_OPERANDS {
                self.problem("too many operands in the content stream");
            } else {
                open_arrays
                    .last_mut()
                    .unwrap_or(&mut operands)
                    .push(finished);
            }
        }
        if count > 0 || !open_arrays.is_empty() {
            self.problem("operands without an operator at the end of the content stream");
        }
        None
    }

    /// Move behind the `EI` that ends the inline image whose `ID` was just read
    fn skip_inline_image_data(&mut self, dictionary: &[Token]) {
        // A single whitespace character separates ID from the data (§8.9.7).
        if self
            .data
            .get(self.pos)
            .is_some_and(|&b| is_pdf_whitespace(b))
        {
            self.pos += 1;
        }
        let after_data = inline_image_length(dictionary)
            .and_then(|length| self.pos.checked_add(length))
            .filter(|&end| end <= self.data.len())
            .map(|end| {
                let padding = self.data[end..]
                    .iter()
                    .take(MAX_INLINE_IMAGE_PADDING)
                    .take_while(|&&b| is_pdf_whitespace(b))
                    .count();
                end + padding
            })
            .filter(|&end| self.data[end..].starts_with(b"EI"));
        if let Some(end) = after_data {
            self.pos = end + 2;
            return;
        }
        let mut start = self.pos;
        while let Some(offset) = find(&self.data[start..], b"EI") {
            let position = start + offset;
            if self.ends_inline_image(position) {
                self.pos = position + 2;
                return;
            }
            start = position + 2;
        }
        self.pos = self.data.len();
        self.problem("inline image without EI in the content stream");
    }

    /// Whether the `EI` at `position` is the operator and not image data: it is
    /// a separate token and ordinary content follows.
    fn ends_inline_image(&self, position: usize) -> bool {
        const LOOKAHEAD: usize = 16;
        let separated = position
            .checked_sub(1)
            .and_then(|before| self.data.get(before))
            .is_some_and(|&b| is_pdf_whitespace(b));
        let rest = &self.data[position + 2..];
        separated
            && rest.first().is_none_or(|&b| is_pdf_whitespace(b))
            && rest
                .iter()
                .take(LOOKAHEAD)
                .all(|&b| (b != 0 && is_pdf_whitespace(b)) || b.is_ascii_graphic())
    }
}

/// Data length of an uncompressed inline image in a device colour space
fn inline_image_length(dictionary: &[Token]) -> Option<usize> {
    let entry = |short: &str, long: &str| {
        dictionary.chunks_exact(2).find_map(|pair| match &pair[0] {
            Token::Name(key) if key == short || key == long => Some(&pair[1]),
            _ => None,
        })
    };
    let number = |short, long| match entry(short, long) {
        Some(Token::Number(value)) if *value >= 0.0 => Some(*value as u64),
        _ => None,
    };
    if entry("F", "Filter").is_some() {
        return None;
    }
    let bits_per_pixel = match entry("CS", "ColorSpace") {
        Some(Token::Name(space)) => {
            let components: u64 = match space.as_str() {
                "G" | "DeviceGray" => 1,
                "RGB" | "DeviceRGB" => 3,
                "CMYK" | "DeviceCMYK" => 4,
                _ => return None,
            };
            components.checked_mul(number("BPC", "BitsPerComponent")?)?
        }
        // An image mask has one bit per pixel and no colour space.
        None => 1,
        Some(_) => return None,
    };
    let row = number("W", "Width")?
        .checked_mul(bits_per_pixel)?
        .div_ceil(8);
    usize::try_from(row.checked_mul(number("H", "Height")?)?).ok()
}
