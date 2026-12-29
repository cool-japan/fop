//! What a document says about its PDF file in the extension elements of Apache FOP

use crate::engine::Conversion;
use crate::pdf::document::info::{is_trapped, PdfDate};
use crate::pdf::document::{
    is_mime_type, mime_type, FileRelationship, PdfAttachment, PdfDocument, PdfInfo,
};
use fop_context::{Event, EventId, Severity};
use fop_core::tree::{EmbeddedFile, PdfEntry, PdfEntryValue};
use fop_core::FoTree;
use fop_types::{FopError, Location, Result};

/// An entry of `pdf:catalog` or `pdf:info`, or an attribute, that has no effect
const ENTRY_IGNORED: EventId = EventId::new("render.pdf-entry-ignored");

fn ignored(what: &str, why: &str, location: Location) -> Event {
    let message = format!("{what} is ignored: {why}");
    Event::new(ENTRY_IGNORED, Severity::Warning, message).at(location)
}

/// Takes over everything that needs no other files.
pub(super) fn describe(doc: &mut PdfDocument, fo_tree: &FoTree) {
    let extensions = &fo_tree.extensions;
    let ids = extensions.destinations.iter().map(|place| place.id.clone());
    doc.named_destinations.extend(ids);
    for entry in &extensions.catalog {
        catalog_entry(doc, entry);
    }
    for entry in &extensions.info {
        if let Err(why) = info_entry(&mut doc.info, entry) {
            let what = format!("the entry {} of pdf:info", entry.key);
            doc.problems.push(ignored(&what, &why, entry.location));
        }
    }
}

fn catalog_entry(doc: &mut PdfDocument, entry: &PdfEntry) {
    let result = match (entry.key.as_str(), &entry.value) {
        ("ViewerPreferences", PdfEntryValue::Dictionary(preferences)) => {
            for preference in preferences {
                let (key, value) = (&preference.key, &preference.value);
                if let Err(why) = doc.viewer.set_preference(key, value) {
                    let what = format!("the viewer preference {key}");
                    doc.problems.push(ignored(&what, &why, preference.location));
                }
            }
            return;
        }
        ("ViewerPreferences", _) => Err("it has to be a pdf:dictionary".to_string()),
        ("Lang", PdfEntryValue::String(language)) => {
            // The attribute xml:lang of the document is the usual way to say it.
            doc.info.lang.get_or_insert_with(|| language.clone());
            return;
        }
        ("Lang", _) => Err("it has to be a pdf:string".to_string()),
        (key, value) => doc.viewer.set(key, value),
    };
    if let Err(why) = result {
        let what = format!("the entry {} of pdf:catalog", entry.key);
        doc.problems.push(ignored(&what, &why, entry.location));
    }
}

/// An entry of the document information. It counts more than the XMP packet, which is made to
/// agree with it.
fn info_entry(info: &mut PdfInfo, entry: &PdfEntry) -> std::result::Result<(), String> {
    let text = match &entry.value {
        PdfEntryValue::String(text) | PdfEntryValue::Name(text) => text.clone(),
        PdfEntryValue::Number(number) => number.to_string(),
        PdfEntryValue::Boolean(value) => value.to_string(),
        PdfEntryValue::Array(_) | PdfEntryValue::Dictionary(_) => {
            return Err("it has to be a text".to_string())
        }
    };
    let target = match entry.key.as_str() {
        "Title" => &mut info.title,
        "Author" => &mut info.author,
        "Subject" => &mut info.subject,
        "Keywords" => &mut info.keywords,
        "Creator" => &mut info.creator,
        "Producer" => &mut info.producer,
        "CreationDate" | "ModDate" => {
            let date = PdfDate::parse_pdf(&text).or_else(|| PdfDate::parse_xmp(&text));
            let Some(date) = date else {
                return Err(format!(
                    "\"{text}\" is not a date such as D:20260220120000Z or 2026-02-20T12:00:00Z"
                ));
            };
            let target = if entry.key == "ModDate" {
                &mut info.modification_date
            } else {
                &mut info.creation_date
            };
            *target = Some(date.to_pdf());
            return Ok(());
        }
        "Trapped" if !is_trapped(&text) => {
            return Err("it can be True, False or Unknown".to_string())
        }
        "Trapped" => &mut info.trapped,
        key => {
            info.custom.push((key.to_string(), text));
            return Ok(());
        }
    };
    *target = Some(text);
    Ok(())
}

/// Loads the files that become a part of the document, and reports what was wrong in the
/// elements.
///
/// # Errors
///
/// Fails if a file cannot be loaded: a document without it would not be what was asked for.
pub(super) fn complete(
    doc: &mut PdfDocument,
    fo_tree: &FoTree,
    conversion: &Conversion,
) -> Result<()> {
    for problem in std::mem::take(&mut doc.problems) {
        conversion.context().report(problem)?;
    }
    for file in &fo_tree.extensions.embedded_files {
        let attachment = attachment(file, fo_tree, conversion)?;
        doc.attachments.push(attachment);
    }
    Ok(())
}

fn attachment(
    file: &EmbeddedFile,
    fo_tree: &FoTree,
    conversion: &Conversion,
) -> Result<PdfAttachment> {
    let data = conversion
        .load_embedded(fo_tree, file.parent, &file.src)
        .map_err(|error| match error {
            FopError::Stopped(_) => error,
            _ => FopError::Generic(format!(
                "the file {} for pdf:embedded-file at {} cannot be loaded: {error}",
                file.filename, file.location
            )),
        })?;
    let report = |attribute: &str, why: &str| {
        let what = format!("the attribute {attribute} of pdf:embedded-file");
        let event = ignored(&what, why, file.location);
        conversion.context().report(event)
    };
    let given = file.mime_type.clone().or(data.media_type);
    let mime_type = match given {
        Some(given) if is_mime_type(&given) => given,
        given => {
            if given.is_some() && file.mime_type.is_some() {
                report("mime-type", "it has to be a type such as application/xml")?;
            }
            mime_type(&file.filename).to_string()
        }
    };
    let relationship = match file.relationship.as_deref() {
        None => None,
        Some(name) => {
            let known = FileRelationship::ALL.into_iter();
            let relationship = known.into_iter().find(|known| known.name() == name);
            if relationship.is_none() {
                let names = FileRelationship::ALL.map(FileRelationship::name);
                report("relationship", &format!("it can be {}", names.join(", ")))?;
            }
            relationship
        }
    };
    Ok(PdfAttachment {
        name: file.filename.clone(),
        description: file.description.clone(),
        mime_type,
        relationship,
        data: data.bytes,
    })
}
