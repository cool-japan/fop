//! What keeps a document from conforming to PDF/A-1b (ISO 19005-1)
//!
//! A file that claims a conformance it does not have is worse than none, so output in
//! PDF/A mode fails with a list of everything that stands in the way.

use std::collections::BTreeMap;

use fop_types::{FopError, Result};

use super::object::{encode_text_string, PdfValue};
use super::serialize::{ascii_uri, embedded_font_name, font_dict, Prepared};
use super::types::{LinkDestination, PdfDocument, PdfOutlineItem};
use crate::pdf::font::{generate_cidfont_dict, PdfFont};
use crate::pdf::simple::BuiltinFont;

/// Longest array (ISO 19005-1, 6.1.12, and PDF Reference 1.4, Appendix C)
const MAX_ARRAY: usize = 8191;

/// Deepest nesting of `q` (the same limits)
const MAX_STATES: usize = 28;

/// Longest string in bytes (the same limits)
const MAX_STRING: usize = 65_535;

/// Largest number that is not an integer (the same limits)
const MAX_REAL: f64 = 32_767.0;

/// Largest side of a page in points (the same limits)
const MAX_PAGE: f64 = 14_400.0;

/// Fail when the document cannot conform to PDF/A-1b
pub(super) fn check(document: &PdfDocument, prepared: &Prepared) -> Result<()> {
    let obstacles = obstacles(document, prepared);
    if obstacles.is_empty() {
        return Ok(());
    }
    let mut message =
        "the document cannot conform to PDF/A-1b (ISO 19005-1), so nothing was written:"
            .to_string();
    for obstacle in obstacles {
        message.push_str("\n  - ");
        message.push_str(&obstacle);
    }
    Err(FopError::Generic(message))
}

fn obstacles(document: &PdfDocument, prepared: &Prepared) -> Vec<String> {
    let mut found = Vec::new();
    if document.encryption.is_some() || document.security.is_some() {
        found.push("it is encrypted (6.1.3)".to_string());
    }
    if document.version != "1.4" {
        found.push(format!(
            "it is PDF {}; PDF/A-1 is based on PDF 1.4 (clause 5)",
            document.version
        ));
    }
    if document.pages.len() > MAX_ARRAY {
        found.push(format!(
            "it has {} pages in one node of the page tree; the limit is {MAX_ARRAY} (6.1.12)",
            document.pages.len()
        ));
    }

    let used_on = |name: &str| -> Vec<usize> {
        let uses = prepared.content.iter().enumerate();
        uses.filter(|(_, content)| content.as_ref().is_some_and(|c| c.names.contains(name)))
            .map(|(index, _)| index + 1)
            .collect()
    };
    let helvetica = BuiltinFont::Helvetica;
    for font in std::iter::once(&helvetica).chain(&document.standard_fonts) {
        let pages = used_on(font.resource_name());
        if !pages.is_empty() {
            found.push(format!(
                "{} is used on {} but not embedded; map its font family to a font file (6.3.4)",
                font.base_font_name(),
                list_pages(&pages)
            ));
        }
    }
    for (index, font) in prepared.fonts.iter().enumerate() {
        if !used_on(&embedded_font_name(index)).is_empty() {
            for problem in font_problems(font) {
                found.push(format!("font {}: {problem}", font.font_name));
            }
        }
    }

    for (index, state) in document.ext_g_states.iter().enumerate() {
        let opaque = state.fill_opacity >= 1.0 && state.stroke_opacity >= 1.0;
        let pages = used_on(&format!("GS{index}"));
        if !opaque && !pages.is_empty() {
            found.push(format!(
                "transparency is used on {} (6.4)",
                list_pages(&pages)
            ));
        }
    }
    for (index, image) in document.image_xobjects.iter().enumerate() {
        if used_on(&format!("Im{index}")).is_empty() {
            continue;
        }
        if !matches!(image.color_space.as_str(), "DeviceRGB" | "DeviceGray") {
            found.push(format!(
                "image {} is in {}, but the output intent is an RGB profile (6.2.3.3)",
                index + 1,
                image.color_space
            ));
        }
        if !matches!(image.filter.as_str(), "DCTDecode" | "FlateDecode") {
            found.push(format!(
                "image {} has the filter {}, which PDF 1.4 does not have or PDF/A-1 forbids \
                 (6.1.10)",
                index + 1,
                image.filter
            ));
        }
    }
    for (index, (page, content)) in document.pages.iter().zip(&prepared.content).enumerate() {
        let number = index + 1;
        match content {
            None => found.push(format!(
                "the content of page {number} cannot be read and so not checked"
            )),
            Some(content) => {
                if content.cmyk {
                    found.push(format!(
                        "page {number} uses DeviceCMYK, but the output intent is an RGB \
                         profile (6.2.3.3)"
                    ));
                }
                if content.depth > MAX_STATES {
                    found.push(format!(
                        "page {number} nests {} graphics states; the limit is {MAX_STATES} \
                         (6.1.12)",
                        content.depth
                    ));
                }
                if content.longest_string > MAX_STRING {
                    found.push(format!(
                        "page {number} has a string of {} bytes; the limit is {MAX_STRING} \
                         (6.1.12)",
                        content.longest_string
                    ));
                }
                if content.largest_number > MAX_REAL {
                    found.push(format!(
                        "page {number} has the number {}; the limit is {MAX_REAL} (6.1.12)",
                        content.largest_number
                    ));
                }
            }
        }
        if page.width.to_pt().max(page.height.to_pt()) > MAX_PAGE {
            found.push(format!(
                "page {number} is larger than {MAX_PAGE} points (6.1.12)"
            ));
        }
    }

    for (index, page) in document.pages.iter().enumerate() {
        let number = index + 1;
        if page.link_annotations.len() > MAX_ARRAY {
            found.push(format!(
                "page {number} has {} links; the limit is {MAX_ARRAY} (6.1.12)",
                page.link_annotations.len()
            ));
        }
        let is_long = page
            .link_annotations
            .iter()
            .any(|link| match &link.destination {
                LinkDestination::External(target) => ascii_uri(target).len() > MAX_STRING,
                LinkDestination::Internal(target) => target.len() > MAX_STRING,
            });
        if is_long {
            found.push(format!(
                "a link on page {number} is longer than {MAX_STRING} bytes (6.1.12)"
            ));
        }
    }
    let info = prepared.metadata.to_dict();
    for (key, value) in info.iter() {
        if matches!(value, PdfValue::Text(text) if is_long_text(text)) {
            found.push(format!(
                "/{key} of the document information is longer than {MAX_STRING} bytes (6.1.12)"
            ));
        }
    }
    let bookmarks = document.outline.as_ref().map_or(&[][..], |o| &o.items);
    if has_long_title(bookmarks) {
        found.push(format!(
            "the title of a bookmark is longer than {MAX_STRING} bytes (6.1.12)"
        ));
    }

    if let Some(packet) = &prepared.packet {
        let names = packet.undefined_properties();
        if !names.is_empty() {
            found.push(format!(
                "the XMP packet has properties outside the predefined schemas, which would \
                 need an extension schema: {} (6.7.8)",
                names.join(", ")
            ));
        }
    }
    found
}

fn is_long_text(text: &str) -> bool {
    encode_text_string(text).len() > MAX_STRING
}

fn has_long_title(items: &[PdfOutlineItem]) -> bool {
    (items.iter()).any(|item| is_long_text(&item.title) || has_long_title(&item.children))
}

fn list_pages(pages: &[usize]) -> String {
    const SHOWN: usize = 5;
    let numbers: Vec<_> = pages.iter().take(SHOWN).map(usize::to_string).collect();
    let word = if pages.len() == 1 { "page" } else { "pages" };
    let more = pages.len().saturating_sub(SHOWN);
    if more > 0 {
        format!("{word} {} and {more} more", numbers.join(", "))
    } else {
        format!("{word} {}", numbers.join(", "))
    }
}

/// What is wrong with an embedded font that is used
fn font_problems(font: &PdfFont) -> Vec<String> {
    let mut problems = Vec::new();
    if font.font_data.starts_with(b"OTTO") {
        problems.push(
            "its outlines are CFF, but the file is embedded as a TrueType font (6.3.2)".to_string(),
        );
    }
    let Ok(face) = ttf_parser::Face::parse(&font.font_data, 0) else {
        problems.push("the embedded font file cannot be read (6.3.2)".to_string());
        return problems;
    };
    let widths = match font_widths(font) {
        Ok(widths) => widths,
        Err(error) => {
            problems.push(error.to_string());
            return problems;
        }
    };
    if widths.explicit.len() * 2 > MAX_ARRAY {
        problems.push(format!(
            "the array of its widths has more than {MAX_ARRAY} elements (6.1.12)"
        ));
    }
    // Widths of the dictionary and of the font file have to agree (6.3.6); widths in
    // PDF are in thousandths of the font size.
    let scale = 1000.0 / f64::from(font.units_per_em.max(1));
    let mut wrong: Vec<char> = (font.char_to_orig_glyph.iter())
        .filter(|(c, cid)| {
            let glyph = font.char_to_glyph.get(c).copied().unwrap_or(0);
            let advance = face.glyph_hor_advance(ttf_parser::GlyphId(glyph));
            let width = widths.explicit.get(cid).copied().unwrap_or(widths.default);
            advance.is_none_or(|a| (f64::from(a) * scale - width).abs() > 1.0)
        })
        .map(|(&c, _)| c)
        .collect();
    if !wrong.is_empty() {
        wrong.sort_unstable();
        problems.push(format!(
            "/W does not give the widths of {} of its glyphs, the first for {:?} (6.3.6)",
            wrong.len(),
            wrong[0]
        ));
    }
    problems
}

struct Widths {
    default: f64,
    explicit: BTreeMap<u16, f64>,
}

/// Read `/DW` and `/W` of the dictionary that will be written (9.7.4.3)
fn font_widths(font: &PdfFont) -> Result<Widths> {
    let renamed = PdfFont {
        font_name: "Font".to_string(),
        ..font.clone()
    };
    let dict = font_dict(&generate_cidfont_dict(&renamed, 1, 1))?;
    let default = dict.get("DW").and_then(PdfValue::as_number);
    let mut explicit = BTreeMap::new();
    let mut entries = dict
        .get("W")
        .and_then(PdfValue::as_array)
        .unwrap_or_default();
    let cid = |value: i64| u16::try_from(value).unwrap_or(u16::MAX);
    loop {
        entries = match entries {
            [PdfValue::Integer(first), PdfValue::Array(widths), rest @ ..] => {
                for (cid_value, width) in (*first..).zip(widths) {
                    explicit.insert(cid(cid_value), width.as_number().unwrap_or(0.0));
                }
                rest
            }
            [PdfValue::Integer(first), PdfValue::Integer(last), width, rest @ ..] => {
                for cid_value in *first..=(*last).min(i64::from(u16::MAX)) {
                    explicit.insert(cid(cid_value), width.as_number().unwrap_or(0.0));
                }
                rest
            }
            _ => break,
        };
    }
    Ok(Widths {
        default: default.unwrap_or(1000.0),
        explicit,
    })
}

/// The `/CIDSet` stream: a bit for each CID that the embedded subset has, from the high
/// bit of the first byte on (ISO 19005-1, 6.3.5; ISO 32000-1, table 124)
pub(super) fn cid_set(font: &PdfFont) -> Vec<u8> {
    let cids = std::iter::once(0).chain(font.char_to_orig_glyph.values().copied());
    let mut bits = Vec::new();
    for cid in cids.map(usize::from) {
        if bits.len() <= cid / 8 {
            bits.resize(cid / 8 + 1, 0u8);
        }
        bits[cid / 8] |= 0x80 >> (cid % 8);
    }
    bits
}
