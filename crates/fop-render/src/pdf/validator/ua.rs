//! What a program can check of PDF/UA-1 (ISO 14289-1)
//!
//! Whether the elements have the right meaning, and whether the texts for images say what is in
//! them, only a reader can tell.

use super::file::PdfFile;
use super::pdfa::{self, Rule};
use super::structure::{Structure, TaggedContent, TaggedElement};
use crate::pdf::compliance::PdfALevel;
use crate::pdf::document::info::is_language_tag;
use crate::pdf::document::object::{decode_text_string, PdfDict, PdfValue};
use crate::pdf::document::xmp::Packet;
use std::collections::HashSet;

const PDFUA_ID: &str = "http://www.aiim.org/pdfua/ns/id/";
const DC: &str = "http://purl.org/dc/elements/1.1/";

/// The rules about fonts that PDF/A has as well
const FONT_RULES: [Rule; 5] = [
    Rule::FontEmbedded,
    Rule::Glyph,
    Rule::Widths,
    Rule::CidToGid,
    Rule::Unicode,
];

/// Checks a file. `structure` is `None` if it has none.
pub(super) fn check(
    file: &PdfFile,
    data: &[u8],
    catalog: &PdfDict,
    structure: Option<&Structure>,
) -> Vec<String> {
    let mut found = Vec::new();
    let mut add = |message: &str, clause: &str| {
        found.push(format!("{message} (ISO 14289-1, {clause})"));
    };
    let stream = catalog.get("Metadata").and_then(|value| file.stream(value));
    let packet = stream.and_then(|stream| file.decode(stream).ok().flatten());
    let packet = packet.and_then(|packet| String::from_utf8(packet).ok());
    let packet = packet.and_then(|packet| Packet::parse(&packet).ok());
    let properties = packet.map(|packet| packet.properties());
    let value = |namespace: &str, name: &str| {
        let all = properties.iter().flatten();
        let mut all = all.filter(|p| p.namespace == namespace && p.name == name);
        let (_, value) = all.next()?.values.first()?;
        Some(value.trim().to_string())
    };
    if value(PDFUA_ID, "part").as_deref() != Some("1") {
        add("the XMP packet does not have pdfuaid:part 1", "5");
    }
    if value(DC, "title").is_none_or(|title| title.is_empty()) {
        add("the XMP packet has no dc:title", "7.1");
    }
    let preferences = file.dict(catalog, "ViewerPreferences");
    let shows = preferences.and_then(|dict| file.get(dict, "DisplayDocTitle"));
    if shows != Some(&PdfValue::Boolean(true)) {
        add("/DisplayDocTitle is not true", "7.1");
    }
    let language = file.get(catalog, "Lang").and_then(PdfValue::as_bytes);
    let language = language.map(decode_text_string);
    if !language.is_some_and(|language| is_language_tag(&language)) {
        add("the catalog has no /Lang with a language", "7.2");
    }
    let fonts = pdfa::check(file, data, PdfALevel::A2u).found.into_iter();
    for (_, message) in fonts.filter(|(rule, _)| FONT_RULES.contains(rule)) {
        add(&message, "7.21");
    }
    match structure {
        None => add("the document has no structure", "7.1"),
        Some(structure) => {
            let findings = &structure.findings;
            found.extend(findings.unclear.iter().chain(&findings.accessible).cloned());
            check_ids(file, &mut found);
            check_elements(&structure.elements, &mut found);
        }
    }
    found
}

/// Every note has an identifier that no other element has.
fn check_ids(file: &PdfFile, found: &mut Vec<String>) {
    let mut seen = HashSet::new();
    for (number, object) in &file.objects {
        let super::file::Object::Value(PdfValue::Dictionary(dict)) = object else {
            continue;
        };
        if super::type_of(dict) != Some("StructElem") {
            continue;
        }
        let id = file.get(dict, "ID").and_then(PdfValue::as_bytes);
        let is_note = dict.get("S").and_then(PdfValue::as_name) == Some("Note");
        if is_note && id.is_none() || id.is_some_and(|id| !seen.insert(id)) {
            found.push(format!(
                "the element {number} has no identifier of its own (ISO 14289-1, 7.9)"
            ));
        }
    }
}

/// The elements of these types that are directly in another one
fn inside<'e>(
    element: &'e TaggedElement,
    kinds: &'static [&str],
) -> impl Iterator<Item = &'e TaggedElement> {
    element.content.iter().filter_map(|content| match content {
        TaggedContent::Element(element) if kinds.contains(&element.kind.as_str()) => Some(element),
        _ => None,
    })
}

/// Whether every place of the grid of a table has one cell, so that a reader can count them
fn is_regular(table: &TaggedElement) -> bool {
    let mut rows = Vec::new();
    for part in inside(table, &["TR", "THead", "TBody", "TFoot"]) {
        if part.kind == "TR" {
            rows.push(part);
        } else {
            rows.extend(inside(part, &["TR"]));
        }
    }
    let span = |cell: &TaggedElement, name: &str| {
        let value = cell.attributes.iter().find(|(key, _)| key == name);
        value.map_or(1, |(_, value)| value.parse::<usize>().unwrap_or(1).max(1))
    };
    // For every column the first row in which it is free
    let mut free: Vec<usize> = Vec::new();
    let mut width = None;
    for (at, row) in rows.iter().enumerate() {
        let mut column = 0;
        for cell in inside(row, &["TH", "TD"]) {
            while free.get(column).is_some_and(|free| *free > at) {
                column += 1;
            }
            // Not even a file with mistakes can ask for all memory.
            let end = column + span(cell, "ColSpan").min(100_000);
            if free.len() < end {
                free.resize(end, 0);
            }
            if free[column..end].iter().any(|free| *free > at) {
                return false;
            }
            free[column..end].fill(at.saturating_add(span(cell, "RowSpan")));
            column = end;
        }
        if free.iter().any(|free| *free <= at) || *width.get_or_insert(free.len()) != free.len() {
            return false;
        }
    }
    free.iter().all(|free| *free <= rows.len())
}

fn check_elements(elements: &[TaggedElement], found: &mut Vec<String>) {
    let mut add = |message: String, clause: &str| {
        found.push(format!("{message} (ISO 14289-1, {clause})"));
    };
    let mut level = 0;
    let (mut has_plain, mut has_numbered) = (false, false);
    let mut open: Vec<&TaggedElement> = elements.iter().rev().collect();
    while let Some(element) = open.pop() {
        let has_words = element.alternative_text.is_some();
        let kind = element.kind.as_str();
        match kind {
            "Figure" | "Formula" if !has_words => {
                let clause = if kind == "Figure" { "7.3" } else { "7.7" };
                add(format!("a {kind} has no alternative text"), clause);
            }
            "TH" if !element.attributes.iter().any(|(key, _)| key == "Scope") => {
                add("a header cell has no /Scope".to_string(), "7.5");
            }
            "Table" if !is_regular(element) => {
                let message = "the rows of a table do not have the same columns, or its cells \
                               overlap";
                add(message.to_string(), "7.5");
            }
            _ => {}
        }
        if let Some(language) = element.language.as_ref().filter(|l| !is_language_tag(l)) {
            add(format!("{language:?} is not a language"), "7.2");
        }
        has_plain |= kind == "H";
        let number = kind.strip_prefix('H').and_then(|n| n.parse::<u32>().ok());
        if let Some(number) = number {
            has_numbered = true;
            if number > level + 1 {
                let message = format!("a heading of the level {number} follows the level {level}");
                add(message, "7.4.2");
            }
            level = number;
        }
        let inner = element.content.iter().rev();
        open.extend(inner.filter_map(|content| match content {
            TaggedContent::Element(element) => Some(element),
            _ => None,
        }));
    }
    if has_plain && has_numbered {
        add("there are headings H and H1 to H6".to_string(), "7.4.4");
    }
}
