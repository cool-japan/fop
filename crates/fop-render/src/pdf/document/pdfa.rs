//! What keeps a document from conforming to PDF/A-1b (ISO 19005-1)
//!
//! A file that claims a conformance it does not have is worse than none, so output in
//! PDF/A mode fails with a list of everything that stands in the way.

use fop_types::{FopError, Result};

use super::object::{encode_text_string, PdfValue};
use super::serialize::{ascii_uri, managed_font_name, Prepared};
use super::types::{LinkDestination, PdfDocument, PdfOutlineItem};
use crate::pdf::font::FontObjects;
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
            found.push(not_embedded(font.base_font_name(), &pages));
        }
    }
    for (index, font) in prepared.fonts.iter().enumerate() {
        let pages = used_on(&managed_font_name(index));
        if pages.is_empty() {
            continue;
        }
        if font.program().is_none() {
            found.push(not_embedded(&font.base_font, &pages));
        }
        for problem in font_problems(font) {
            found.push(format!("font {}: {problem}", font.base_font));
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
        // An ICC profile says itself what its colours are (6.2.3.2).
        let is_device = image.profile_for(true).is_none();
        if is_device && !matches!(image.color_space.as_str(), "DeviceRGB" | "DeviceGray") {
            found.push(format!(
                "image {} is in {}, but the output intent is an RGB profile (6.2.3.3)",
                index + 1,
                image.color_space
            ));
        }
        if image.soft_mask.is_some() {
            found.push(format!("image {} has transparent parts (6.4)", index + 1));
        }
        if image.bits_per_component == 16 {
            found.push(format!(
                "image {} has 16 bits per component, which PDF 1.4 does not have (clause 5)",
                index + 1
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

fn not_embedded(font: &str, pages: &[usize]) -> String {
    format!(
        "{font} is used on {} but not embedded; map its font family to a font file (6.3.4)",
        list_pages(pages)
    )
}

/// What is wrong with an embedded font that is used
fn font_problems(font: &FontObjects) -> Vec<String> {
    let Some(program) = font.program() else {
        return Vec::new();
    };
    let mut problems = Vec::new();
    let entries = program.width_array();
    let lists = entries
        .iter()
        .filter_map(PdfValue::as_array)
        .map(<[_]>::len);
    if lists.chain([entries.len()]).any(|len| len > MAX_ARRAY) {
        problems.push(format!(
            "an array of its widths has more than {MAX_ARRAY} elements (6.1.12)"
        ));
    }
    if program.is_cff {
        // The widths in the outlines of a CID-keyed CFF font are not read here.
        problems.push(
            "it has CFF outlines, whose widths cannot be checked against /W; use a font with \
             TrueType outlines (6.3.6)"
                .to_string(),
        );
        return problems;
    }
    let Ok(face) = ttf_parser::Face::parse(&program.data, 0) else {
        problems.push("the embedded font file cannot be read (6.3.2)".to_string());
        return problems;
    };
    // Widths of the dictionary and of the font file have to agree (6.3.6); widths in
    // PDF are in thousandths of the font size. CIDs are glyph numbers.
    let scale = 1000.0 / f64::from(face.units_per_em().max(1));
    let is_wrong = |&&(cid, width): &&(u16, u16)| {
        let advance = face.glyph_hor_advance(ttf_parser::GlyphId(cid));
        advance.is_none_or(|a| (f64::from(a) * scale - f64::from(width)).abs() > 1.0)
    };
    let wrong = program.widths.iter().filter(is_wrong).count();
    if wrong > 0 {
        problems.push(format!(
            "/W does not give the widths of {wrong} of its glyphs (6.3.6)"
        ));
    }
    problems
}

/// The `/CIDSet` stream of a subset: a bit for each CID that the embedded program has,
/// from the high bit of the first byte on (ISO 19005-1, 6.3.5; ISO 32000-1, table 124).
///
/// CIDs are glyph numbers there, so it has all of them without gaps, with those of
/// the components of composite glyphs. A complete font needs no such stream.
pub(super) fn cid_set(font: &FontObjects) -> Option<Vec<u8>> {
    let program = font.program().filter(|program| program.is_subset)?;
    let count = if program.is_cff {
        ttf_parser::cff::Table::parse(&program.data)?.number_of_glyphs()
    } else {
        ttf_parser::Face::parse(&program.data, 0)
            .ok()?
            .number_of_glyphs()
    };
    let count = usize::from(count);
    let mut bits = vec![0xFF; count / 8];
    if count % 8 > 0 {
        bits.push(!(0xFF >> (count % 8)));
    }
    Some(bits)
}
