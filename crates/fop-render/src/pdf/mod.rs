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

pub use compliance::PdfCompliance;
pub use document::{PdfDocument, PdfInfo, PdfOutline, PdfOutlineItem};
pub use security::{EncryptionAlgorithm, EncryptionDict, PdfPermissions, PdfSecurity};
pub use validator::{PdfValidator, ValidationResult};
pub use writer::{PdfPageSink, PdfRenderer};
