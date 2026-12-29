//! What keeps a document from conforming to PDF/UA-1 (ISO 14289-1)
//!
//! Only what a program can find out is here. Whether the texts for images say what is in them,
//! and whether the roles are the right ones, only a reader can tell.

use super::info::is_language_tag;
use super::pdfa::{not_embedded, uses};
use super::serialize::{managed_font_name, Prepared};
use super::structure::Structure;
use super::types::PdfDocument;
use std::collections::BTreeSet;

/// `structure` is `None` as long as it is not complete.
pub(super) fn obstacles(
    document: &PdfDocument,
    prepared: &Prepared,
    structure: Option<&Structure>,
) -> Vec<String> {
    let mut found = Vec::new();
    let title = prepared.metadata.title.as_deref().unwrap_or_default();
    if title.trim().is_empty() {
        found.push(
            "it has no title (7.1); give it one with dc:title in the XMP metadata of \
             fo:declarations, or with the option title (--title)"
                .to_string(),
        );
    }
    if !document.viewer.shows_title() {
        found.push(
            "its viewer preference DisplayDocTitle is false, so that readers show the name of \
             the file instead of the title (7.1)"
                .to_string(),
        );
    }
    let language = document.info.lang.as_deref();
    if !language.is_some_and(is_language_tag) {
        found.push(
            "its language is not known (7.2); give it with xml:lang or language on fo:root, such \
             as xml:lang=\"en\""
                .to_string(),
        );
    }
    let security = document.security.as_ref();
    if security.is_some_and(|security| !security.permissions.allow_accessibility) {
        found.push("the encryption forbids programs to read the text aloud (7.16)".to_string());
    }

    let uses = uses(prepared);
    let used_on = |name: &str| uses.get(name).cloned().unwrap_or_default();
    let pages = used_on("F1");
    if !pages.is_empty() {
        found.push(not_embedded("7.21.4.1", "Helvetica", &pages));
    }
    for (index, font) in prepared.fonts.iter().enumerate() {
        let pages = used_on(&managed_font_name(index));
        if pages.is_empty() {
            continue;
        }
        let name = &font.base_font;
        let Some(program) = font.program() else {
            found.push(not_embedded("7.21.4.1", name, &pages));
            continue;
        };
        if program.widths.iter().any(|(cid, _)| *cid == 0) {
            found.push(format!(
                "font {name}: a text refers to the glyph .notdef, because the font lacks a \
                 character (7.21.8)"
            ));
        }
        if font.has_text_without_meaning() {
            found.push(format!(
                "font {name}: a code stands for U+0000, U+FEFF or U+FFFE, which are no \
                 characters (7.21.7)"
            ));
        }
    }
    if let Some(structure) = structure {
        of_structure(structure, &mut found);
    }
    found
}

fn of_structure(structure: &Structure, found: &mut Vec<String>) {
    let mut without_text = 0_usize;
    let (mut level, mut skipped) = (0, None);
    let (mut has_plain, mut has_numbered) = (false, false);
    let mut misplaced = BTreeSet::new();
    let mut has_unclear_header = false;
    for id in structure.in_order() {
        let kind = structure.kind(id);
        let is_illustration = matches!(kind, "Figure" | "Formula");
        let details = structure.details(id);
        if is_illustration && details.is_none_or(|details| details.alternative_text.is_none()) {
            without_text += 1;
        }
        misplaced.extend(structure.misplaced(id));
        has_unclear_header |= kind == "TH" && details.is_none_or(|d| d.scope.is_none());
        has_plain |= kind == "H";
        let number = kind.strip_prefix('H').and_then(|n| n.parse::<u32>().ok());
        if let Some(number) = number {
            has_numbered = true;
            if number > level + 1 && skipped.is_none() {
                skipped = Some((level, number));
            }
            level = number;
        }
    }
    if without_text > 0 {
        let images = if without_text == 1 {
            "an image has".to_string()
        } else {
            format!("{without_text} images have")
        };
        found.push(format!(
            "{images} no alternative text (7.3); give it with fox:alt-text, or mark an image \
             that is only a decoration with role=\"artifact\""
        ));
    }
    if !misplaced.is_empty() {
        let list: Vec<String> = misplaced.into_iter().collect();
        found.push(format!(
            "the roles that the document gives do not fit into each other (7.1, 7.18.5; ISO \
             32000-1, 14.8.4): {}",
            list.join("; ")
        ));
    }
    if has_unclear_header {
        found.push(
            "the role TH of something else than a cell of a table does not tell what it is the \
             header of (7.5)"
                .to_string(),
        );
    }
    match skipped {
        Some((0, number)) => found.push(format!(
            "the first heading has the level {number} instead of 1 (7.4.2)"
        )),
        Some((before, number)) => found.push(format!(
            "a heading of the level {number} follows one of the level {before} (7.4.2)"
        )),
        None => {}
    }
    if has_plain && has_numbered {
        found.push("it has headings with the role H and others with H1 to H6 (7.4.4)".to_string());
    }
}
