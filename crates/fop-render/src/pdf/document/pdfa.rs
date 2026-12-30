//! What keeps a document from conforming to PDF/A (ISO 19005-1, -2 and -3)
//!
//! A file that claims a conformance it does not have is worse than none, so output in
//! PDF/A mode fails with a list of everything that stands in the way.

use fop_types::{FopError, Length, Result};
use read_fonts::ps::cff::CffFontRef;
use std::collections::HashMap;

use super::links::ascii_uri;
use super::object::{encode_text_string, PdfValue};
use super::parse::ContentUse;
use super::serialize::{managed_font_name, Prepared};
use super::structure::Structure;
use super::types::{LinkAnnotation, LinkDestination, PdfDocument, PdfOutlineItem};
use super::vector::is_transparency;
use super::xmp::{self, Packet};
use crate::pdf::compliance::PdfALevel;
use crate::pdf::font::{CffWidths, FontObjects, TrueTypeProgram};

/// The limits of a part of ISO 19005 (part 1, 6.1.12, with PDF Reference 1.4, Appendix C;
/// parts 2 and 3, 6.1.13)
#[derive(Clone, Copy)]
struct Limits {
    /// Longest array
    array: usize,
    /// Most entries of a dictionary
    dictionary: usize,
    /// Longest string in bytes
    string: usize,
    /// Largest number that is not an integer
    real: f64,
    /// Smallest side of a page in points
    least_side: f64,
    clause: &'static str,
}

/// Deepest nesting of `q`, in all parts
const MAX_STATES: usize = 28;

/// Longest name in bytes, in all parts
const MAX_NAME: usize = 127;

/// Largest side of a page in points, in all parts
const MAX_PAGE: f64 = 14_400.0;

impl Limits {
    fn of(level: PdfALevel) -> Self {
        level.of_part(
            Self {
                array: 8191,
                dictionary: 4095,
                string: 65_535,
                real: 32_767.0,
                least_side: 0.0,
                clause: "6.1.12",
            },
            Self {
                array: usize::MAX,
                dictionary: usize::MAX,
                string: 32_767,
                real: 3.403e38,
                least_side: 3.0,
                clause: "6.1.13",
            },
        )
    }
}

/// What matters of a page that may be written already
#[derive(Debug)]
pub(super) struct PageFacts {
    /// `None` when the content could not be read
    pub content: Option<ContentUse>,
    /// The larger side in points
    pub side: f64,
    pub smaller_side: f64,
    pub links: usize,
    /// Length of the longest target of a link in bytes
    pub longest_link: usize,
    /// Whether anything on it is put together before it is painted
    pub has_groups: bool,
}

impl PageFacts {
    pub fn new(
        content: Option<ContentUse>,
        (width, height): (Length, Length),
        links: &[LinkAnnotation],
        has_groups: bool,
    ) -> Self {
        let lengths = links.iter().map(|link| match &link.destination {
            LinkDestination::External(target, _) => ascii_uri(target).len(),
            LinkDestination::Attachment(target) => encode_text_string(target).len(),
            LinkDestination::Internal(target) => target.len(),
        });
        Self {
            content,
            side: width.to_pt().max(height.to_pt()),
            smaller_side: width.to_pt().min(height.to_pt()),
            links: links.len(),
            longest_link: lengths.max().unwrap_or(0),
            has_groups,
        }
    }
}

/// Fail when the document cannot conform to a standard. Each comes with its name and what
/// stands in the way. `is_written` tells whether pages are in the output already.
pub(super) fn refuse(standards: Vec<(&str, &str, Vec<String>)>, is_written: bool) -> Result<()> {
    let consequence = if is_written {
        "so the file is not complete and cannot be used"
    } else {
        "so nothing was written"
    };
    let mut message = String::new();
    for (name, standard, obstacles) in standards {
        if obstacles.is_empty() {
            continue;
        }
        if !message.is_empty() {
            message.push('\n');
        }
        message.push_str(&format!(
            "the document cannot conform to {name} ({standard}), {consequence}:"
        ));
        for obstacle in obstacles {
            message.push_str("\n  - ");
            message.push_str(&obstacle);
        }
    }
    if message.is_empty() {
        return Ok(());
    }
    Err(FopError::Conformance(message))
}

pub(super) fn obstacles(
    level: PdfALevel,
    document: &PdfDocument,
    prepared: &Prepared,
    structure: Option<&Structure>,
) -> Vec<String> {
    let limits = Limits::of(level);
    let limits_clause = limits.clause;
    let is_part_1 = level.part() == 1;
    let mut found = Vec::new();
    if document.encryption.is_some() || document.security.is_some() {
        found.push("it is encrypted (6.1.3)".to_string());
    }
    let (part, (major, minor)) = (level.part(), level.pdf_version());
    if document.version != format!("{major}.{minor}") {
        found.push(format!(
            "it is PDF {}; PDF/A-{part} is based on PDF {major}.{minor} (clause 5)",
            document.version
        ));
    }
    if document.viewer.required_version() > level.pdf_version() {
        found.push(format!(
            "it has viewer preferences or a page layout that PDF {major}.{minor} does not have \
             (clause 5)"
        ));
    }
    if !document.attachments.is_empty() && part < 3 {
        let clause = level.of_part("6.1.11", "6.8");
        found.push(format!(
            "it has embedded files, which only PDF/A-3 allows for files of any kind ({clause})"
        ));
    }

    let uses = uses(prepared);
    let used_on = |name: &str| uses.get(name).cloned().unwrap_or_default();
    let clause = level.of_part("6.3.4", "6.2.11.4.1");
    let pages = used_on("F1");
    if !pages.is_empty() {
        found.push(not_embedded(clause, "Helvetica", &pages));
    }
    for (index, font) in prepared.fonts.iter().enumerate() {
        let pages = used_on(&managed_font_name(index));
        if pages.is_empty() {
            continue;
        }
        if font.program().is_none() {
            found.push(not_embedded(clause, &font.base_font, &pages));
        }
        for problem in font_problems(level, font) {
            found.push(format!("font {}: {problem}", font.base_font));
        }
    }

    if is_part_1 {
        transparency(document, prepared, used_on, &mut found);
    }
    for (index, image) in document.images.iter().enumerate() {
        if used_on(&format!("Im{index}")).is_empty() {
            continue;
        }
        // An ICC profile says itself what its colours are (6.2.3.2).
        let is_device = image.profile_for(Some(level)).is_none();
        if is_device && !matches!(image.color_space.as_str(), "DeviceRGB" | "DeviceGray") {
            found.push(format!(
                "image {} is in {}, but the output intent is an RGB profile ({})",
                index + 1,
                image.color_space,
                level.of_part("6.2.3.3", "6.2.4.3")
            ));
        }
        if image.soft_mask.is_some() && is_part_1 {
            found.push(format!(
                "image {} has transparent parts (6.4); they can be mixed with white \
                 (--pdfa-transparency flatten), and PDF/A-2 allows them",
                index + 1
            ));
        }
        if image.bits_per_component == 16 && is_part_1 {
            found.push(format!(
                "image {} has 16 bits per component, which PDF 1.4 does not have (clause 5)",
                index + 1
            ));
        }
        if !matches!(image.filter.as_str(), "DCTDecode" | "FlateDecode") {
            found.push(format!(
                "image {} has the filter {}, which PDF {major}.{minor} does not have or \
                 PDF/A-{part} forbids ({})",
                index + 1,
                image.filter,
                level.of_part("6.1.10", "6.1.7.2")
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
                         profile ({})",
                        level.of_part("6.2.3.3", "6.2.4.3")
                    ));
                }
                if content.depth > MAX_STATES {
                    found.push(format!(
                        "page {number} nests {} graphics states; the limit is {MAX_STATES} \
                         ({limits_clause})",
                        content.depth
                    ));
                }
                if content.longest_string > limits.string {
                    found.push(format!(
                        "page {number} has a string of {} bytes; the limit is {} \
                         ({limits_clause})",
                        content.longest_string, limits.string
                    ));
                }
                if content.largest_number > limits.real {
                    found.push(format!(
                        "page {number} has the number {}; the limit is {} ({limits_clause})",
                        content.largest_number, limits.real
                    ));
                }
            }
        }
        if page.side > MAX_PAGE {
            found.push(format!(
                "page {number} is larger than {MAX_PAGE} points ({limits_clause})"
            ));
        }
        if page.smaller_side < limits.least_side {
            found.push(format!(
                "page {number} is smaller than {} points ({limits_clause})",
                limits.least_side
            ));
        }
    }

    for (index, page) in prepared.pages.iter().enumerate() {
        let number = index + 1;
        // Images are the only resources of which a page can have that many.
        let names = page.content.iter().flat_map(|content| &content.names);
        let images = names.filter(|name| name.starts_with("Im")).count();
        if images > limits.dictionary {
            found.push(format!(
                "page {number} has {images} images; the limit is {} ({limits_clause})",
                limits.dictionary
            ));
        }
        if page.links > limits.array {
            found.push(format!(
                "page {number} has {} links; the limit is {} ({limits_clause})",
                page.links, limits.array
            ));
        }
        if page.longest_link > limits.string {
            found.push(format!(
                "a link on page {number} is longer than {} bytes ({limits_clause})",
                limits.string
            ));
        }
    }
    let info = prepared.metadata.to_dict();
    for (key, value) in info.iter() {
        if matches!(value, PdfValue::Text(text) if limits.are_beyond(text)) {
            found.push(format!(
                "/{key} of the document information is longer than {} bytes ({limits_clause})",
                limits.string
            ));
        }
        if key.len() > MAX_NAME {
            found.push(format!(
                "the name {key} in the document information is longer than {MAX_NAME} bytes \
                 ({limits_clause})"
            ));
        }
    }
    let bookmarks = document.outline.as_ref().map_or(&[][..], |o| &o.items);
    if has_long_title(&limits, bookmarks) {
        found.push(format!(
            "the title of a bookmark is longer than {} bytes ({limits_clause})",
            limits.string
        ));
    }

    if let Some(structure) = structure {
        let tests = [
            ("array", structure.longest_array(), limits.array, "elements"),
            ("text", structure.longest_text(), limits.string, "bytes"),
            ("name", structure.longest_name(), MAX_NAME, "bytes"),
        ];
        for (what, length, limit, unit) in tests {
            if length > limit {
                found.push(format!(
                    "the structure needs an {what} of {length} {unit}; the limit is {limit} \
                     ({limits_clause})"
                ));
            }
        }
    }

    if prepared.packet.is_some() {
        found.extend(packet_problems(level, document, prepared));
    }
    found
}

/// What is wrong with the packet that comes from that of the user
fn packet_problems(level: PdfALevel, document: &PdfDocument, prepared: &Prepared) -> Vec<String> {
    let (packet, metadata) = (prepared.packet.as_ref(), &prepared.metadata);
    let written = xmp::build(packet, metadata, document.compliance, level.pdf_version());
    let written = match written.and_then(|written| Packet::parse(&written)) {
        Ok(written) => written,
        Err(error) => return vec![error.to_string()],
    };
    let mut found = Vec::new();
    let undefined = written.undefined_properties(level);
    if !undefined.is_empty() {
        found.push(format!(
            "the XMP packet has properties outside the predefined schemas, which would need an \
             extension schema: {} ({})",
            undefined.join(", "),
            level.of_part("6.7.8", "6.6.2.3")
        ));
    }
    let wrong = written.wrong_properties(level);
    if !wrong.is_empty() {
        found.push(format!(
            "the XMP packet has properties whose values are not of the type that their schema \
             says: {} ({})",
            wrong.join(", "),
            level.of_part("6.7.9", "6.6.2.3")
        ));
    }
    found
}

/// What uses transparency, which PDF/A-1 does not allow
fn transparency(
    document: &PdfDocument,
    prepared: &Prepared,
    used_on: impl Fn(&str) -> Vec<usize>,
    found: &mut Vec<String>,
) {
    let mut has_reason = false;
    for (index, opacity) in document.opacities.iter().enumerate() {
        let pages = used_on(&format!("GS{index}"));
        if *opacity < 1.0 && !pages.is_empty() {
            has_reason = true;
            found.push(format!(
                "transparency is used on {} (6.4); that of pictures can be mixed with white \
                 (--pdfa-transparency flatten), and PDF/A-2 allows it",
                list_pages(&pages)
            ));
        }
    }
    let pages_with = |condition: &dyn Fn(&PageFacts) -> bool| -> Vec<usize> {
        let pages = prepared.pages.iter().enumerate();
        let pages = pages.filter(|(_, page)| condition(page));
        pages.map(|(index, _)| index + 1).collect()
    };
    let pages = pages_with(&|page| {
        let content = page.content.as_ref();
        content.is_some_and(|content| content.names.iter().any(|name| is_transparency(name)))
    });
    if !pages.is_empty() {
        has_reason = true;
        found.push(format!(
            "masks or modes of mixing are used on {} (6.4)",
            list_pages(&pages)
        ));
    }
    // Every group of the others belongs to such a state.
    let pages = pages_with(&|page| page.has_groups);
    if !has_reason && !pages.is_empty() {
        found.push(format!(
            "transparency groups are used on {} (6.4)",
            list_pages(&pages)
        ));
    }
}

impl Limits {
    /// Whether a text string has too many bytes
    fn are_beyond(&self, text: &str) -> bool {
        encode_text_string(text).len() > self.string
    }
}

fn has_long_title(limits: &Limits, items: &[PdfOutlineItem]) -> bool {
    (items.iter())
        .any(|item| limits.are_beyond(&item.title) || has_long_title(limits, &item.children))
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

/// The pages that use each resource, by its name
///
/// A look at all pages for each name would take long for many pages with their own images.
pub(super) fn uses(prepared: &Prepared) -> HashMap<&str, Vec<usize>> {
    let mut uses: HashMap<&str, Vec<usize>> = HashMap::new();
    for (index, page) in prepared.pages.iter().enumerate() {
        for name in page.content.iter().flat_map(|content| &content.names) {
            uses.entry(name).or_default().push(index + 1);
        }
    }
    uses
}

pub(super) fn not_embedded(clause: &str, font: &str, pages: &[usize]) -> String {
    format!(
        "{font} is used on {} but not embedded; map its font family to a font file ({})",
        list_pages(pages),
        clause
    )
}

/// What is wrong with an embedded font that is used
fn font_problems(level: PdfALevel, font: &FontObjects) -> Vec<String> {
    let Some(program) = font.program() else {
        return Vec::new();
    };
    let mut problems = Vec::new();
    let entries = program.width_array();
    let lists = entries
        .iter()
        .filter_map(PdfValue::as_array)
        .map(<[_]>::len);
    let limits = Limits::of(level);
    if lists.chain([entries.len()]).any(|len| len > limits.array) {
        problems.push(format!(
            "an array of its widths has more than {} elements ({})",
            limits.array, limits.clause
        ));
    }
    let is_part_1 = level.part() == 1;
    // Codes are CIDs, and there is no other way to the glyph 0 than its own code.
    if !is_part_1 && program.widths.iter().any(|(cid, _)| *cid == 0) {
        problems.push(
            "a text refers to the glyph .notdef, because the font lacks a character (6.2.11.8)"
                .to_string(),
        );
    }
    let of_program: Box<dyn Fn(u16) -> Option<f64>> = if program.is_cff {
        let Some(widths) = CffWidths::new(&program.data) else {
            problems.push(format!(
                "the embedded font program cannot be read ({})",
                level.of_part("6.3.2", "6.2.11.2")
            ));
            return problems;
        };
        Box::new(move |cid| widths.of(cid))
    } else {
        let Ok(file) = TrueTypeProgram::parse(&program.data) else {
            problems.push(format!(
                "the embedded font file cannot be read ({})",
                level.of_part("6.3.2", "6.2.11.2")
            ));
            return problems;
        };
        let scale = 1000.0 / f64::from(file.units_per_em);
        Box::new(move |cid| file.advance(cid).map(|advance| f64::from(advance) * scale))
    };
    // Widths of the dictionary and of the font file have to agree; widths in PDF are in
    // thousandths of the font size.
    let is_wrong = |&&(cid, width): &&(u16, f64)| {
        of_program(cid).is_none_or(|of_program| (of_program - width).abs() > 1.0)
    };
    let wrong = program.widths.iter().filter(is_wrong).count();
    if wrong > 0 {
        problems.push(format!(
            "/W does not give the widths of {wrong} of its glyphs ({})",
            level.of_part("6.3.6", "6.2.11.5")
        ));
    }
    if level.needs_unicode() && font.has_text_without_meaning() {
        problems.push(
            "a code stands for U+0000, U+FEFF or U+FFFE, which are no characters (6.2.11.7.2)"
                .to_string(),
        );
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
