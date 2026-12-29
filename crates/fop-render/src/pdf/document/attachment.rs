//! Files in a PDF file (ISO 32000-1, 7.11.4; ISO 19005-3, 6.8)

use super::info::Metadata;
use super::object::{encode_pdf_doc, ObjectRef, ObjectWriter, PdfDict, PdfValue, StreamData};
use super::types::PdfDocument;
use crate::pdf::security::md5;
use fop_types::{FopError, Result};
use std::collections::HashSet;
use std::io::Write;
use std::sync::Arc;

/// How an embedded file belongs to the document (ISO 19005-3, 6.8)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FileRelationship {
    /// The document was made from it.
    Source,
    /// Data that the document shows, for example as a table
    Data,
    /// Another form of the document, for example its sound
    Alternative,
    /// Something in addition
    Supplement,
    /// None of these, or it is not known
    #[default]
    Unspecified,
}

impl FileRelationship {
    /// All of them
    pub const ALL: [Self; 5] = [
        Self::Source,
        Self::Data,
        Self::Alternative,
        Self::Supplement,
        Self::Unspecified,
    ];

    /// The name in the file
    pub const fn name(self) -> &'static str {
        match self {
            Self::Source => "Source",
            Self::Data => "Data",
            Self::Alternative => "Alternative",
            Self::Supplement => "Supplement",
            Self::Unspecified => "Unspecified",
        }
    }
}

/// A file that becomes a part of the PDF file
#[derive(Debug, Clone)]
pub struct PdfAttachment {
    /// The name that readers show, and by which links refer to it
    pub name: String,
    /// What it is, in words
    pub description: Option<String>,
    /// Its type, such as `application/xml`
    pub mime_type: String,
    /// How it belongs to the document. PDF/A-3 needs one; there it is
    /// [`FileRelationship::Unspecified`] unless something else is said.
    pub relationship: Option<FileRelationship>,
    /// The content
    pub data: Arc<[u8]>,
}

impl PdfDocument {
    /// Refuses files that cannot be told apart or whose type is none.
    pub(super) fn check_attachments(&self) -> Result<()> {
        let mut names = HashSet::new();
        for file in &self.attachments {
            let problem = if file.name.trim().is_empty() {
                "an embedded file has no name".to_string()
            } else if !names.insert(&file.name) {
                format!("two embedded files have the name \"{}\"", file.name)
            } else if !is_mime_type(&file.mime_type) {
                let (name, kind) = (&file.name, &file.mime_type);
                format!("\"{kind}\", the type of the embedded file {name}, is not a MIME type")
            } else {
                continue;
            };
            return Err(FopError::Generic(problem));
        }
        Ok(())
    }
}

/// The type of a file by the end of its name
pub(crate) fn mime_type(name: &str) -> &'static str {
    let extension = name.rsplit_once('.').map(|(_, extension)| extension);
    match extension.unwrap_or_default().to_ascii_lowercase().as_str() {
        "csv" => "text/csv",
        "gif" => "image/gif",
        "htm" | "html" => "text/html",
        "jpeg" | "jpg" => "image/jpeg",
        "json" => "application/json",
        "pdf" => "application/pdf",
        "png" => "image/png",
        "svg" => "image/svg+xml",
        "tif" | "tiff" => "image/tiff",
        "txt" => "text/plain",
        "xml" | "fo" | "xsl" | "xslt" => "application/xml",
        "zip" => "application/zip",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "ods" => "application/vnd.oasis.opendocument.spreadsheet",
        "odt" => "application/vnd.oasis.opendocument.text",
        _ => "application/octet-stream",
    }
}

/// Whether a text is a type and a subtype (RFC 6838, 4.2), without parameters
pub(crate) fn is_mime_type(text: &str) -> bool {
    let is_name = |name: &str| {
        let mut bytes = name.bytes();
        let is_allowed = |b: u8| b.is_ascii_alphanumeric() || b"!#$&-^_.+".contains(&b);
        (1..=127).contains(&name.len())
            && bytes.next().is_some_and(|b| b.is_ascii_alphanumeric())
            && bytes.all(is_allowed)
    };
    (text.split_once('/')).is_some_and(|(kind, subtype)| is_name(kind) && is_name(subtype))
}

/// A file specification for a name or a path
pub(super) fn file_specification(name: &str) -> PdfDict {
    // Older readers know only /F, for which there is no encoding (7.11.2).
    let plain = encode_pdf_doc(name).unwrap_or_else(|| {
        let ascii = |c: char| if c.is_ascii() { c as u8 } else { b'_' };
        name.chars().map(ascii).collect()
    });
    PdfDict::of_type("Filespec")
        .with("F", PdfValue::Bytes(plain))
        .with("UF", PdfValue::text(name))
}

/// An embedded file that is written
#[derive(Debug)]
pub(super) struct WrittenFile {
    pub name: String,
    pub specification: ObjectRef,
    /// Whether the catalog has to say how it belongs to the document
    pub is_associated: bool,
}

/// Writes a file with its specification. `needs_relationship` is for PDF/A-3.
pub(super) fn write(
    writer: &mut ObjectWriter<impl Write>,
    file: &PdfAttachment,
    metadata: &Metadata,
    needs_relationship: bool,
) -> Result<WrittenFile> {
    let mut parameters = PdfDict::new()
        .with("Size", file.data.len() as i64)
        .with("CheckSum", PdfValue::Bytes(md5(&[&file.data]).to_vec()));
    if let Some(date) = metadata.modified.or(metadata.created) {
        parameters.insert("ModDate", PdfValue::text(date.to_pdf()));
    }
    let stream = writer.allocate();
    let dict = PdfDict::of_type("EmbeddedFile")
        .with("Subtype", PdfValue::name(&file.mime_type))
        .with("Params", parameters);
    writer.write_stream(stream, dict, &file.data, StreamData::Compressible)?;
    let streams = PdfDict::new().with("F", stream).with("UF", stream);
    let mut dict = file_specification(&file.name).with("EF", streams);
    if let Some(description) = &file.description {
        dict.insert("Desc", PdfValue::text(description));
    }
    let relationship = match file.relationship {
        None if needs_relationship => Some(FileRelationship::default()),
        relationship => relationship,
    };
    if let Some(relationship) = relationship {
        dict.insert("AFRelationship", PdfValue::name(relationship.name()));
    }
    let specification = writer.allocate();
    writer.write_dict(specification, dict)?;
    Ok(WrittenFile {
        name: file.name.clone(),
        specification,
        is_associated: relationship.is_some(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types_of_files() {
        assert_eq!(mime_type("factur-x.XML"), "application/xml");
        assert_eq!(mime_type("a.b/c"), "application/octet-stream");
        assert_eq!(mime_type("xml"), "application/octet-stream");
        for good in ["text/plain", "image/svg+xml", mime_type("a.docx")] {
            assert!(is_mime_type(good), "{good}");
        }
        for bad in [
            "",
            "text",
            "text/",
            "/xml",
            "text/plain; charset=x",
            "a/b/c",
            "+a/b",
        ] {
            assert!(!is_mime_type(bad), "{bad}");
        }
    }

    #[test]
    fn a_name_that_old_readers_cannot_show() {
        let dict = file_specification("見積 1.xml");
        assert_eq!(dict.get("F"), Some(&PdfValue::Bytes(b"__ 1.xml".to_vec())));
        assert_eq!(dict.get("UF"), Some(&PdfValue::text("見積 1.xml")));
    }
}
