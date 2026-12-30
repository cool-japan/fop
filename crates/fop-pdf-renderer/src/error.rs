//! Error types for fop-pdf-renderer

use crate::diagnostics::Diagnostic;
use thiserror::Error;

/// Errors that can occur during PDF rendering
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum PdfRenderError {
    /// PDF structure parsing error
    #[error("PDF parse error: {0}")]
    Parse(String),

    /// Unsupported PDF feature
    #[error("Unsupported PDF feature: {0}")]
    Unsupported(String),

    /// The document is encrypted. Its content cannot be checked, because this
    /// crate does not decrypt.
    #[error("Encrypted PDF: the trailer has an /Encrypt entry and decryption is not supported")]
    Encrypted,

    /// A configured limit (see [`crate::Limits`]) was exceeded
    #[error("Limit exceeded: {0}")]
    LimitExceeded(String),

    /// Strict mode only: part of the page could not be interpreted
    #[error("PDF was only partly interpreted: {}", join_diagnostics(.0))]
    Incomplete(Vec<Diagnostic>),

    /// Page index out of bounds
    #[error("Page {0} not found (document has {1} pages)")]
    PageNotFound(usize, usize),

    /// Font error
    #[error("Font error: {0}")]
    Font(String),

    /// Image decoding error
    #[error("Image error: {0}")]
    Image(String),

    /// IO error
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),

    /// Decompression error
    #[error("Decompression error: {0}")]
    Decompress(String),
}

fn join_diagnostics(diagnostics: &[Diagnostic]) -> String {
    let parts: Vec<String> = diagnostics.iter().map(ToString::to_string).collect();
    parts.join("; ")
}

/// Result type for PDF rendering operations
pub type Result<T> = std::result::Result<T, PdfRenderError>;
