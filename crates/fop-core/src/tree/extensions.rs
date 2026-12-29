//! What a document says in elements of the namespaces of Apache FOP

use super::NodeId;
use fop_types::Location;

/// The extension elements of a document that are not in the text
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Extensions {
    /// `fox:destination`: ids that other documents can refer to
    pub destinations: Vec<NamedDestination>,
    /// `pdf:embedded-file`
    pub embedded_files: Vec<EmbeddedFile>,
    /// The entries of `pdf:catalog`
    pub catalog: Vec<PdfEntry>,
    /// The entries of `pdf:info`
    pub info: Vec<PdfEntry>,
}

/// A name for the place of an element, for references from outside
#[derive(Debug, Clone, PartialEq)]
pub struct NamedDestination {
    /// The `id` of the element, which is also the name
    pub id: String,
    /// Where the extension element is
    pub location: Location,
}

/// A file that becomes a part of the output
#[derive(Debug, Clone, PartialEq)]
pub struct EmbeddedFile {
    /// The name that readers show, and by which links refer to it
    pub filename: String,
    /// Where it comes from: a URI or `url(...)`
    pub src: String,
    /// What it is, in words
    pub description: Option<String>,
    /// Its type, such as `application/xml`
    pub mime_type: Option<String>,
    /// How it belongs to the document (ISO 19005-3, 6.8), such as `Data`
    pub relationship: Option<String>,
    /// The element around it, whose base URI counts
    pub parent: NodeId,
    /// Where the extension element is
    pub location: Location,
}

/// An entry of a dictionary of PDF
#[derive(Debug, Clone, PartialEq)]
pub struct PdfEntry {
    /// The attribute `key`; empty in an array
    pub key: String,
    /// The content of the element
    pub value: PdfEntryValue,
    /// Where the element is
    pub location: Location,
}

/// The value of a [`PdfEntry`]
#[derive(Debug, Clone, PartialEq)]
pub enum PdfEntryValue {
    /// `pdf:boolean`
    Boolean(bool),
    /// `pdf:number`
    Number(f64),
    /// `pdf:name`
    Name(String),
    /// `pdf:string`
    String(String),
    /// `pdf:array`
    Array(Vec<PdfEntry>),
    /// `pdf:dictionary`
    Dictionary(Vec<PdfEntry>),
}
