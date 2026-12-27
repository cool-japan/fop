//! Cross-reference tables, cross-reference streams and trailers
//! (ISO 32000-1 §7.5.4 to §7.5.8)

use super::lexer::RawParser;
use super::{Objects, PdfDictionary, PdfObject};
use crate::error::{PdfRenderError, Result};
use crate::limits::Limits;
use std::collections::{HashMap, HashSet};

/// Largest object number allowed by ISO 32000-1 Annex C, Table C.1
const MAX_OBJECT_NUMBER: i64 = 8_388_607;

/// Largest number of incremental updates that is followed
const MAX_SECTIONS: usize = 1024;

/// Where an object is stored
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum XrefEntry {
    Free,
    /// Byte offset in the file
    InUse(usize),
    /// Stored in an object stream, which is not supported
    Compressed,
}

/// All cross-reference sections of a file merged, newest first
#[derive(Debug, Default)]
pub(crate) struct Xref {
    pub entries: HashMap<u32, XrefEntry>,
    /// Trailer dictionary of the newest section
    pub trailer: PdfDictionary,
    /// Problems that did not prevent reading
    pub issues: Vec<String>,
}

/// Limits the total work spent on a file to a multiple of its size. Objects of
/// a real file do not overlap, so reading all of them costs about its size;
/// crafted offsets can make the same bytes be read again and again.
pub(crate) struct WorkBudget {
    left: usize,
}

impl WorkBudget {
    pub(crate) fn for_file(len: usize) -> Self {
        Self {
            left: len.saturating_mul(4).saturating_add(64 * 1024),
        }
    }

    pub(crate) fn spend(&mut self, amount: usize) -> Result<()> {
        self.left = self.left.checked_sub(amount).ok_or_else(|| {
            PdfRenderError::LimitExceeded(
                "objects overlap: reading them takes far more work than the file size justifies"
                    .to_string(),
            )
        })?;
        Ok(())
    }
}

/// Limits for all cross-reference streams of a file together
struct StreamBudget {
    /// Decoded bytes
    bytes: usize,
    /// Entries. A few compressed bytes can stand for millions of them.
    rows: usize,
}

struct Section {
    entries: Vec<(u32, XrefEntry)>,
    trailer: PdfDictionary,
}

/// Offset given by the last `startxref`
fn find_startxref(data: &[u8], limits: &Limits) -> Result<usize> {
    let keyword = b"startxref";
    let position = data
        .windows(keyword.len())
        .rposition(|window| window == keyword)
        .ok_or_else(|| PdfRenderError::Parse("startxref not found".to_string()))?;
    let offset = RawParser::new(data, limits)
        .at(position + keyword.len())
        .read_integer()?;
    usize::try_from(offset)
        .ok()
        .filter(|&offset| offset < data.len())
        .ok_or_else(|| {
            PdfRenderError::Parse(format!(
                "xref offset {offset} is out of range (file size {})",
                data.len()
            ))
        })
}

/// Read the newest section and every older one it refers to.
pub(crate) fn read(data: &[u8], limits: &Limits, budget: &mut WorkBudget) -> Result<Xref> {
    let start = find_startxref(data, limits)?;
    let mut xref = Xref::default();
    let mut visited = HashSet::new();
    let mut pending = vec![start];
    let mut streams = StreamBudget {
        bytes: limits.max_decoded_stream_bytes,
        rows: limits.max_object_values,
    };

    while let Some(offset) = pending.pop() {
        if !visited.insert(offset) {
            xref.issues
                .push("cross-reference sections refer to each other in a loop".to_string());
            continue;
        }
        if visited.len() > MAX_SECTIONS {
            return Err(PdfRenderError::LimitExceeded(format!(
                "more than {MAX_SECTIONS} cross-reference sections"
            )));
        }
        let is_newest = offset == start;
        let section =
            match read_section(data, offset, limits, budget, &mut streams, &mut xref.issues) {
                Ok(section) => section,
                Err(e @ PdfRenderError::LimitExceeded(_)) => return Err(e),
                Err(e) if is_newest => return Err(e),
                Err(e) => {
                    xref.issues.push(format!(
                        "the cross-reference section at offset {offset} cannot be read ({e})"
                    ));
                    continue;
                }
            };
        if !matches!(section.trailer.get("Encrypt"), None | Some(PdfObject::Null)) {
            return Err(PdfRenderError::Encrypted);
        }
        for (number, entry) in section.entries {
            xref.entries.entry(number).or_insert(entry);
        }
        // XRefStm is looked up before Prev (§7.5.8.4), so it is pushed last.
        for key in ["Prev", "XRefStm"] {
            match section.trailer.get(key) {
                None => {}
                Some(value) => match value.as_integer().map(usize::try_from) {
                    Some(Ok(offset)) if offset < data.len() => pending.push(offset),
                    _ => xref.issues.push(format!("invalid /{key} in the trailer")),
                },
            }
        }
        if is_newest {
            xref.trailer = section.trailer;
        }
    }
    Ok(xref)
}

fn read_section(
    data: &[u8],
    offset: usize,
    limits: &Limits,
    budget: &mut WorkBudget,
    streams: &mut StreamBudget,
    issues: &mut Vec<String>,
) -> Result<Section> {
    let mut parser = RawParser::new(data, limits).at(offset);
    parser.skip_whitespace();
    if parser.consume_keyword(b"xref") {
        let entries = read_table(&mut parser);
        budget.spend(parser.pos().saturating_sub(offset))?;
        let entries = entries?;
        let trailer = read_trailer(&mut parser);
        budget.spend(parser.pos().saturating_sub(offset))?;
        issues.append(&mut parser.take_issues());
        return Ok(Section {
            entries,
            trailer: trailer?,
        });
    }

    let object = parser.parse_indirect_object();
    budget.spend(parser.pos().saturating_sub(offset) + parser.scanned())?;
    issues.append(&mut parser.take_issues());
    let (_, PdfObject::Stream(dict, raw)) = object? else {
        return Err(PdfRenderError::Parse(format!(
            "no cross-reference section at offset {offset}"
        )));
    };
    let entries = read_stream(&dict, &raw, streams, issues)?;
    Ok(Section {
        entries,
        trailer: dict,
    })
}

fn object_number(first: i64, index: i64) -> Result<u32> {
    first
        .checked_add(index)
        .filter(|n| (0..=MAX_OBJECT_NUMBER).contains(n))
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| {
            PdfRenderError::Parse(format!(
                "object number {first}+{index} in the cross-reference section is out of range"
            ))
        })
}

fn read_table(parser: &mut RawParser<'_>) -> Result<Vec<(u32, XrefEntry)>> {
    let mut entries = Vec::new();
    loop {
        parser.skip_whitespace();
        if parser.starts_with(b"trailer") {
            return Ok(entries);
        }
        let first = parser.read_integer()?;
        let count = parser.read_integer()?;
        if count < 0 {
            return Err(PdfRenderError::Parse(
                "negative entry count in the cross-reference table".to_string(),
            ));
        }
        // Every round reads at least one digit, so this ends with the data.
        for index in 0..count {
            let number = object_number(first, index)?;
            let offset = parser.read_integer()?;
            parser.read_integer()?;
            parser.skip_whitespace();
            let entry = if parser.consume_keyword(b"n") {
                XrefEntry::InUse(usize::try_from(offset).unwrap_or(usize::MAX))
            } else if parser.consume_keyword(b"f") {
                XrefEntry::Free
            } else {
                return Err(PdfRenderError::Parse(format!(
                    "malformed cross-reference entry for object {number}"
                )));
            };
            entries.push((number, entry));
        }
    }
}

fn read_trailer(parser: &mut RawParser<'_>) -> Result<PdfDictionary> {
    parser.consume_keyword(b"trailer");
    parser.skip_whitespace();
    if !parser.starts_with(b"<<") {
        return Err(PdfRenderError::Parse(
            "the trailer has no dictionary".to_string(),
        ));
    }
    parser.parse_dictionary()
}

/// Decode a cross-reference stream (§7.5.8.2 and §7.5.8.3)
fn read_stream(
    dict: &PdfDictionary,
    raw: &[u8],
    budget: &mut StreamBudget,
    issues: &mut Vec<String>,
) -> Result<Vec<(u32, XrefEntry)>> {
    let malformed = |what: &str| PdfRenderError::Parse(format!("cross-reference stream: {what}"));
    if dict.get_name("Type") != Some("XRef") {
        return Err(malformed("/Type is not /XRef"));
    }
    let specs = Objects::default().filter_specs(dict)?;
    let data = crate::filters::decode(&specs, raw, budget.bytes, &mut 0)?.data;
    budget.bytes = budget.bytes.saturating_sub(data.len());

    let widths: Vec<usize> = dict
        .get_array("W")
        .unwrap_or(&[])
        .iter()
        .map(|w| w.as_integer().and_then(|w| usize::try_from(w).ok()))
        .collect::<Option<_>>()
        .ok_or_else(|| malformed("invalid /W"))?;
    let &[type_width, field2_width, field3_width] = widths.as_slice() else {
        return Err(malformed("/W does not have three elements"));
    };
    if widths.iter().any(|&w| w > 8) || widths.iter().sum::<usize>() == 0 {
        return Err(malformed("invalid field width in /W"));
    }
    let row_len = type_width + field2_width + field3_width;

    let ranges: Vec<i64> = match dict.get_array("Index") {
        Some(index) => index
            .iter()
            .map(PdfObject::as_integer)
            .collect::<Option<_>>()
            .ok_or_else(|| malformed("invalid /Index"))?,
        None => vec![0, dict.get_integer("Size").unwrap_or(i64::MAX)],
    };

    let mut rows = data.chunks_exact(row_len);
    let mut entries = Vec::new();
    'ranges: for range in ranges.chunks(2) {
        let &[first, count] = range else {
            return Err(malformed("/Index has an odd number of elements"));
        };
        for index in 0..count {
            let Some(row) = rows.next() else {
                if dict.get("Size").is_some() {
                    issues.push("cross-reference stream is shorter than declared".to_string());
                }
                break 'ranges;
            };
            budget.rows = budget.rows.checked_sub(1).ok_or_else(|| {
                PdfRenderError::LimitExceeded(
                    "the cross-reference streams have too many entries".to_string(),
                )
            })?;
            let number = object_number(first, index)?;
            // Without a type field every entry is of type 1.
            let kind = match type_width {
                0 => 1,
                _ => big_endian(&row[..type_width]),
            };
            let field2 = big_endian(&row[type_width..type_width + field2_width]);
            entries.push((
                number,
                match kind {
                    0 => XrefEntry::Free,
                    1 => XrefEntry::InUse(usize::try_from(field2).unwrap_or(usize::MAX)),
                    2 => XrefEntry::Compressed,
                    // Unknown types stand for the null object (Table 18).
                    _ => XrefEntry::Free,
                },
            ));
        }
    }
    Ok(entries)
}

/// Value of at most eight bytes
fn big_endian(bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .fold(0, |value, &b| (value << 8) | u64::from(b))
}
