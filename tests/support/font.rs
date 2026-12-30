//! Fonts as a PDF consumer sees them: codes, advance widths and Unicode text.

use super::object::{Dict, Document, Lexer, Object, Result};
use super::std14;
use std::collections::BTreeMap;

/// Stands for a character code whose Unicode value cannot be recovered.
pub const UNMAPPED: char = '\u{FFFD}';

const WIN_ANSI_80_9F: [char; 32] = [
    '\u{20AC}', UNMAPPED, '\u{201A}', '\u{0192}', '\u{201E}', '\u{2026}', '\u{2020}', '\u{2021}',
    '\u{02C6}', '\u{2030}', '\u{0160}', '\u{2039}', '\u{0152}', UNMAPPED, '\u{017D}', UNMAPPED,
    UNMAPPED, '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}', '\u{2013}', '\u{2014}',
    '\u{02DC}', '\u{2122}', '\u{0161}', '\u{203A}', '\u{0153}', UNMAPPED, '\u{017E}', '\u{0178}',
];

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CMap {
    /// Code lengths in bytes, taken from the codespace ranges.
    code_lengths: Vec<usize>,
    map: BTreeMap<u32, String>,
}

impl CMap {
    pub fn parse(data: &[u8]) -> Result<Self> {
        let mut cmap = CMap::default();
        let mut lexer = Lexer::new(data, 0);
        let mut operands: Vec<Object> = Vec::new();
        while let Some(token) = lexer.next()? {
            let Object::Keyword(word) = &token else {
                operands.push(token);
                continue;
            };
            match word.as_str() {
                "endcodespacerange" => {
                    cmap.code_lengths = operands
                        .iter()
                        .filter_map(|o| o.as_string().map(<[u8]>::len))
                        .collect();
                    cmap.code_lengths.sort_unstable();
                    cmap.code_lengths.dedup();
                }
                "endbfchar" => {
                    for pair in operands.chunks(2) {
                        let [code, text] = pair else {
                            return Err("odd number of bfchar operands".into());
                        };
                        cmap.map.insert(code_of(code)?, utf16(text)?);
                    }
                }
                "endbfrange" => {
                    for range in operands.chunks(3) {
                        let [low, high, target] = range else {
                            return Err("incomplete bfrange".into());
                        };
                        cmap.add_range(code_of(low)?, code_of(high)?, target)?;
                    }
                }
                _ => {}
            }
            operands.clear();
        }
        Ok(cmap)
    }

    fn add_range(&mut self, low: u32, high: u32, target: &Object) -> Result<()> {
        if high < low || high - low > 0xFFFF {
            return Err(format!("bad bfrange {low:#x}..{high:#x}"));
        }
        if let Some(texts) = target.as_array() {
            for (code, text) in (low..=high).zip(texts) {
                self.map.insert(code, utf16(text)?);
            }
            return Ok(());
        }
        let mut first: Vec<char> = utf16(target)?.chars().collect();
        let last = first.pop().ok_or("empty bfrange target")?;
        for code in low..=high {
            let c = char::from_u32(u32::from(last) + code - low).unwrap_or(UNMAPPED);
            let text = first.iter().copied().chain([c]).collect();
            self.map.insert(code, text);
        }
        Ok(())
    }
}

fn code_of(object: &Object) -> Result<u32> {
    let bytes = object.as_string().ok_or("CMap code is not a string")?;
    Ok(bytes.iter().fold(0, |code, &b| code << 8 | u32::from(b)))
}

fn utf16(object: &Object) -> Result<String> {
    let bytes = object.as_string().ok_or("CMap target is not a string")?;
    let units = bytes
        .chunks(2)
        .map(|pair| u16::from(pair[0]) << 8 | u16::from(pair.get(1).copied().unwrap_or(0)));
    Ok(char::decode_utf16(units)
        .map(|c| c.unwrap_or(UNMAPPED))
        .collect())
}

/// One shown character code.
#[derive(Debug, Clone, PartialEq)]
pub struct Code {
    pub text: String,
    /// Advance in thousandths of the font size.
    pub width: f64,
    /// Word spacing applies to the single-byte code 32 only (9.3.3).
    pub is_word_space: bool,
}

#[derive(Debug, Clone)]
enum Widths {
    Simple(Box<[f64; 256]>),
    Composite {
        default: f64,
        widths: BTreeMap<u32, f64>,
    },
}

#[derive(Debug, Clone)]
pub struct Font {
    /// `/BaseFont` without a subset tag.
    pub name: String,
    widths: Widths,
    encoding: Option<Box<[char; 256]>>,
    to_unicode: Option<CMap>,
}

impl Font {
    pub fn load(document: &Document, dict: &Dict) -> Result<Self> {
        let base_font = document
            .get(dict, "BaseFont")
            .and_then(Object::as_name)
            .ok_or("font without /BaseFont")?;
        let name = strip_subset_tag(base_font).to_string();
        let to_unicode = match document.get(dict, "ToUnicode") {
            Some(stream) => Some(CMap::parse(&document.stream_data(stream)?)?),
            None => None,
        };
        let subtype = document.get(dict, "Subtype").and_then(Object::as_name);
        if subtype == Some("Type0") {
            let encoding = document.get(dict, "Encoding").and_then(Object::as_name);
            if !matches!(encoding, Some("Identity-H" | "Identity-V")) {
                return Err(format!("{name}: unsupported CMap {encoding:?}"));
            }
            let descendants = document
                .get(dict, "DescendantFonts")
                .and_then(Object::as_array)
                .and_then(|fonts| fonts.first())
                .and_then(|font| document.resolve(font).as_dict())
                .ok_or_else(|| format!("{name}: no descendant font"))?;
            return Ok(Self {
                widths: composite_widths(document, descendants)?,
                name,
                encoding: None,
                to_unicode,
            });
        }
        if !matches!(subtype, Some("Type1" | "TrueType" | "MMType1")) {
            return Err(format!("{name}: unsupported font type {subtype:?}"));
        }
        Ok(Self {
            widths: Widths::Simple(simple_widths(document, dict, &name)?),
            encoding: Some(simple_encoding(document, dict)?),
            name,
            to_unicode,
        })
    }

    pub fn decode(&self, bytes: &[u8]) -> Result<Vec<Code>> {
        match &self.widths {
            Widths::Simple(widths) => Ok(bytes
                .iter()
                .map(|&b| {
                    let mapped = self
                        .to_unicode
                        .as_ref()
                        .and_then(|m| m.map.get(&u32::from(b)).cloned());
                    let encoded = || {
                        self.encoding
                            .as_ref()
                            .map_or(UNMAPPED, |e| e[usize::from(b)])
                            .to_string()
                    };
                    Code {
                        text: mapped.unwrap_or_else(encoded),
                        width: widths[usize::from(b)],
                        is_word_space: b == b' ',
                    }
                })
                .collect()),
            Widths::Composite { default, widths } => {
                if !bytes.len().is_multiple_of(2) {
                    return Err(format!("{}: odd number of bytes in 2-byte text", self.name));
                }
                if let Some(cmap) = &self.to_unicode {
                    if cmap.code_lengths.iter().any(|&n| n != 2) {
                        return Err(format!(
                            "{}: ToUnicode codes are not 2 bytes long",
                            self.name
                        ));
                    }
                }
                Ok(bytes
                    .chunks_exact(2)
                    .map(|pair| {
                        let code = u32::from(pair[0]) << 8 | u32::from(pair[1]);
                        let text = self
                            .to_unicode
                            .as_ref()
                            .and_then(|m| m.map.get(&code).cloned())
                            .unwrap_or_else(|| UNMAPPED.to_string());
                        Code {
                            text,
                            width: widths.get(&code).copied().unwrap_or(*default),
                            is_word_space: false,
                        }
                    })
                    .collect())
            }
        }
    }
}

/// `ABCDEF+Name` is a subset of `Name` (ISO 32000-1, 9.6.4).
pub fn strip_subset_tag(name: &str) -> &str {
    match name.split_once('+') {
        Some((tag, rest)) if tag.len() == 6 && tag.bytes().all(|b| b.is_ascii_uppercase()) => rest,
        _ => name,
    }
}

fn simple_widths(document: &Document, dict: &Dict, name: &str) -> Result<Box<[f64; 256]>> {
    let Some(listed) = dict.get("Widths") else {
        return std14::widths(name)
            .map(Box::new)
            .ok_or_else(|| format!("{name}: no /Widths and not a standard text font"));
    };
    let listed = document
        .numbers(listed)
        .ok_or_else(|| format!("{name}: malformed /Widths"))?;
    let first = document
        .get(dict, "FirstChar")
        .and_then(Object::as_number)
        .ok_or_else(|| format!("{name}: /Widths without /FirstChar"))? as usize;
    let missing = document
        .get_dict(dict, "FontDescriptor")
        .and_then(|d| document.get(d, "MissingWidth"))
        .and_then(Object::as_number)
        .unwrap_or(0.0);
    let mut widths = Box::new([missing; 256]);
    for (slot, width) in widths.iter_mut().skip(first).zip(listed) {
        *slot = width;
    }
    Ok(widths)
}

fn simple_encoding(document: &Document, dict: &Dict) -> Result<Box<[char; 256]>> {
    let encoding = document.get(dict, "Encoding");
    let base = match encoding {
        Some(Object::Name(name)) => Some(name.as_str()),
        Some(Object::Dict(d)) => document.get(d, "BaseEncoding").and_then(Object::as_name),
        _ => None,
    };
    let is_type1 = document.get(dict, "Subtype").and_then(Object::as_name) == Some("Type1");
    let mut table = Box::new([UNMAPPED; 256]);
    for (code, slot) in (0u8..=255).zip(table.iter_mut()) {
        *slot = match (code, base) {
            // StandardEncoding, the default of a Type 1 font, differs from
            // ASCII in the two quotes (ISO 32000-1, D.2).
            (0x27, None) if is_type1 => '\u{2019}',
            (0x60, None) if is_type1 => '\u{2018}',
            (0x20..=0x7E, _) => char::from(code),
            (0x80..=0x9F, Some("WinAnsiEncoding")) => WIN_ANSI_80_9F[usize::from(code - 0x80)],
            (0xA0..=0xFF, Some("WinAnsiEncoding")) => char::from(code),
            _ => UNMAPPED,
        };
    }
    let differences = encoding
        .and_then(Object::as_dict)
        .and_then(|d| document.get(d, "Differences"))
        .and_then(Object::as_array)
        .unwrap_or_default();
    let mut code = 0;
    for item in differences {
        match document.resolve(item) {
            Object::Number(n) => code = *n as usize,
            Object::Name(glyph) => {
                let slot = table.get_mut(code).ok_or("/Differences beyond code 255")?;
                *slot = glyph_name_to_char(glyph);
                code += 1;
            }
            other => return Err(format!("bad /Differences entry {other:?}")),
        }
    }
    Ok(table)
}

/// Letters and `uniXXXX` names; other names stay unmapped.
fn glyph_name_to_char(name: &str) -> char {
    let mut chars = name.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => c,
        _ => name
            .strip_prefix("uni")
            .and_then(|digits| u32::from_str_radix(digits, 16).ok())
            .and_then(char::from_u32)
            .unwrap_or(UNMAPPED),
    }
}

/// `/DW` and `/W` of a CIDFont (ISO 32000-1, 9.7.4.3).
fn composite_widths(document: &Document, dict: &Dict) -> Result<Widths> {
    let default = document
        .get(dict, "DW")
        .and_then(Object::as_number)
        .unwrap_or(1000.0);
    let mut widths = BTreeMap::new();
    let entries = document
        .get(dict, "W")
        .and_then(Object::as_array)
        .unwrap_or_default();
    let mut rest = entries.iter().map(|o| document.resolve(o));
    while let Some(first) = rest.next() {
        let first = first.as_number().ok_or("malformed /W array")? as u32;
        match rest.next() {
            Some(Object::Array(list)) => {
                for (cid, width) in (first..).zip(list) {
                    let width = document.resolve(width).as_number();
                    widths.insert(cid, width.ok_or("malformed /W array")?);
                }
            }
            Some(Object::Number(last)) => {
                let width = rest
                    .next()
                    .and_then(Object::as_number)
                    .ok_or("malformed /W array")?;
                for cid in first..=(*last as u32).min(0xFFFF) {
                    widths.insert(cid, width);
                }
            }
            _ => return Err("malformed /W array".into()),
        }
    }
    Ok(Widths::Composite { default, widths })
}
