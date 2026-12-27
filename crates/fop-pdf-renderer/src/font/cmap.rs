//! ToUnicode CMap parser (ISO 32000-1 §9.10.3)

use crate::content::{Token, Tokenizer};
use crate::diagnostics::Diagnostics;
use std::collections::HashMap;

/// Largest number of mappings read from one CMap. A CMap for two-byte codes
/// has at most 65536.
const MAX_MAPPINGS: usize = 1 << 18;

/// Largest destination string in bytes
const MAX_DESTINATION_BYTES: usize = 512;

/// Parse a ToUnicode CMap stream into a mapping from character code to text
pub(crate) fn parse_to_unicode(data: &[u8], diagnostics: &Diagnostics) -> HashMap<u32, String> {
    let mut map = HashMap::new();
    let mut budget = MAX_MAPPINGS;
    let mut tokenizer = Tokenizer::new(data);
    while let Some(operation) = tokenizer.next_operation() {
        let complete = match operation.operator.as_str() {
            "endbfchar" => read_bf_chars(&operation.operands, &mut map, &mut budget),
            "endbfrange" => read_bf_ranges(&operation.operands, &mut map, &mut budget),
            "usecmap" => false,
            _ => true,
        };
        if !complete {
            diagnostics.font("a ToUnicode CMap has entries that cannot be used");
        }
    }
    map
}

/// `<code> <text>` pairs. Returns whether all of them were used.
fn read_bf_chars(operands: &[Token], map: &mut HashMap<u32, String>, budget: &mut usize) -> bool {
    let mut complete = operands.len().is_multiple_of(2);
    for pair in operands.chunks_exact(2) {
        match (code(&pair[0]), text(&pair[1], 0)) {
            (Some(code), Some(text)) if *budget > 0 => {
                *budget -= 1;
                map.insert(code, text);
            }
            _ => complete = false,
        }
    }
    complete
}

/// `<first> <last> <text>` or `<first> <last> [<text> ...]` triples
fn read_bf_ranges(operands: &[Token], map: &mut HashMap<u32, String>, budget: &mut usize) -> bool {
    let mut complete = operands.len().is_multiple_of(3);
    for triple in operands.chunks_exact(3) {
        let (Some(first), Some(last)) = (code(&triple[0]), code(&triple[1])) else {
            complete = false;
            continue;
        };
        let Some(span) = last.checked_sub(first) else {
            complete = false;
            continue;
        };
        if span as usize >= *budget {
            complete = false;
            continue;
        }
        *budget -= span as usize + 1;
        for (offset, code) in (first..=last).enumerate() {
            let destination = match &triple[2] {
                Token::Array(items) => items.get(offset).and_then(|item| text(item, 0)),
                item => text(item, offset as u32),
            };
            match destination {
                Some(destination) => {
                    map.insert(code, destination);
                }
                None => complete = false,
            }
        }
    }
    complete
}

/// A character code: one to four bytes, big-endian
fn code(token: &Token) -> Option<u32> {
    match token {
        Token::StringBytes(bytes) if (1..=4).contains(&bytes.len()) => Some(
            bytes
                .iter()
                .fold(0, |code, &byte| (code << 8) | u32::from(byte)),
        ),
        _ => None,
    }
}

/// A destination string in UTF-16BE, with `offset` added to its last character
fn text(token: &Token, offset: u32) -> Option<String> {
    let Token::StringBytes(bytes) = token else {
        return None;
    };
    if bytes.is_empty() || bytes.len() > MAX_DESTINATION_BYTES {
        return None;
    }
    let mut text = if let [byte] = bytes.as_slice() {
        // Not allowed, but seen in practice: a single byte
        char::from(*byte).to_string()
    } else if bytes.len() % 2 == 0 {
        let units: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
            .collect();
        String::from_utf16(&units).ok()?
    } else {
        return None;
    };
    if offset > 0 {
        let last = text.pop()?;
        text.push(char::from_u32(u32::from(last).checked_add(offset)?)?);
    }
    Some(text)
}
