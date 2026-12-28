//! What keeps a document from conforming to PDF/A-1b (ISO 19005-1)
//!
//! A file that claims a conformance it does not have is worse than none, so output in
//! PDF/A mode fails with a list of everything that stands in the way.

use fop_types::{FopError, Length, Result};
use read_fonts::ps::cff::CffFontRef;

use super::object::{encode_text_string, PdfValue};
use super::parse::ContentUse;
use super::serialize::{ascii_uri, managed_font_name, Prepared};
use super::types::{LinkAnnotation, LinkDestination, PdfDocument, PdfOutlineItem, PdfPage};
use super::vector::is_transparency;
use crate::pdf::font::{FontObjects, TrueTypeProgram};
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

/// What matters of a page that may be written already
#[derive(Debug)]
pub(super) struct PageFacts {
    /// `None` when the content could not be read
    pub content: Option<ContentUse>,
    /// The larger side in points
    pub side: f64,
    pub links: usize,
    /// Length of the longest target of a link in bytes
    pub longest_link: usize,
}

impl PageFacts {
    pub fn of(page: &PdfPage) -> Self {
        let content = ContentUse::of(&page.content);
        Self::new(content, (page.width, page.height), &page.link_annotations)
    }

    pub fn new(
        content: Option<ContentUse>,
        (width, height): (Length, Length),
        links: &[LinkAnnotation],
    ) -> Self {
        let lengths = links.iter().map(|link| match &link.destination {
            LinkDestination::External(target) => ascii_uri(target).len(),
            LinkDestination::Internal(target) => target.len(),
        });
        Self {
            content,
            side: width.to_pt().max(height.to_pt()),
            links: links.len(),
            longest_link: lengths.max().unwrap_or(0),
        }
    }
}

/// Fail when the document cannot conform to PDF/A-1b. `is_written` tells whether pages are
/// in the output already.
pub(super) fn check(document: &PdfDocument, prepared: &Prepared, is_written: bool) -> Result<()> {
    let obstacles = obstacles(document, prepared);
    if obstacles.is_empty() {
        return Ok(());
    }
    let consequence = if is_written {
        "so the file is not complete and cannot be used"
    } else {
        "so nothing was written"
    };
    let mut message =
        format!("the document cannot conform to PDF/A-1b (ISO 19005-1), {consequence}:");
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
    if prepared.pages.len() > MAX_ARRAY {
        found.push(format!(
            "it has {} pages in one node of the page tree; the limit is {MAX_ARRAY} (6.1.12)",
            prepared.pages.len()
        ));
    }

    let used_on = |name: &str| -> Vec<usize> {
        let uses = prepared.pages.iter().enumerate();
        uses.filter(|(_, page)| {
            page.content
                .as_ref()
                .is_some_and(|c| c.names.contains(name))
        })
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
    let is_mixed = |page: &PageFacts| {
        let content = page.content.as_ref();
        content.is_some_and(|content| content.names.iter().any(|name| is_transparency(name)))
    };
    let pages = prepared.pages.iter().enumerate();
    let pages: Vec<usize> = pages
        .filter(|(_, page)| is_mixed(page))
        .map(|(index, _)| index + 1)
        .collect();
    if !pages.is_empty() {
        found.push(format!(
            "masks or modes of mixing are used on {} (6.4)",
            list_pages(&pages)
        ));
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
    for (index, page) in prepared.pages.iter().enumerate() {
        let number = index + 1;
        match &page.content {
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
        if page.side > MAX_PAGE {
            found.push(format!(
                "page {number} is larger than {MAX_PAGE} points (6.1.12)"
            ));
        }
    }

    for (index, page) in prepared.pages.iter().enumerate() {
        let number = index + 1;
        if page.links > MAX_ARRAY {
            found.push(format!(
                "page {number} has {} links; the limit is {MAX_ARRAY} (6.1.12)",
                page.links
            ));
        }
        if page.longest_link > MAX_STRING {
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
    let Ok(file) = TrueTypeProgram::parse(&program.data) else {
        problems.push("the embedded font file cannot be read (6.3.2)".to_string());
        return problems;
    };
    // Widths of the dictionary and of the font file have to agree (6.3.6); widths in
    // PDF are in thousandths of the font size. CIDs are glyph numbers.
    let scale = 1000.0 / f64::from(file.units_per_em);
    let is_wrong = |&&(cid, width): &&(u16, f64)| {
        let advance = file.advance(cid);
        advance.is_none_or(|a| (f64::from(a) * scale - width).abs() > 1.0)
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
        let cff = CffFontRef::new_cff(&program.data, 0, None).ok()?;
        usize::try_from(cff.num_glyphs()).ok()?
    } else {
        usize::from(TrueTypeProgram::parse(&program.data).ok()?.glyph_count)
    };
    let mut bits = vec![0xFF; count / 8];
    if count % 8 > 0 {
        bits.push(!(0xFF >> (count % 8)));
    }
    Some(bits)
}
