//! PDF
//!
//! [`PdfRenderer`] writes documents, and [`PdfValidator`] checks files.

mod cidfont;
mod compliance;
mod document;
mod font;
mod image;
mod outline;
mod security;
mod validator;
mod writer;

pub use compliance::{PdfALevel, PdfCompliance};
pub(crate) use document::info::is_language_tag;
pub use document::{
    FileRelationship, PdfAttachment, PdfDocument, PdfInfo, PdfOutline, PdfOutlineItem,
    TransparentImages, ViewerSettings,
};
pub use security::{EncryptionAlgorithm, EncryptionDict, PdfPermissions, PdfSecurity};
pub use validator::{PdfValidator, TaggedContent, TaggedElement, ValidationResult};
pub use writer::{PdfPageSink, PdfRenderer};
