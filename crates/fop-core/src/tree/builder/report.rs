//! Reporting of problems in the element being built

use fop_types::{DiagnosticCode, Diagnostics, Location};
use std::collections::HashSet;

/// Records warnings about one element
pub(super) struct Report<'r> {
    pub(super) diagnostics: &'r mut Diagnostics,
    /// Subjects reported by [`Self::warn_once`] in the whole document
    pub(super) reported: &'r mut HashSet<String>,
    /// Local name of the element
    pub(super) element: &'r str,
    pub(super) location: Location,
}

impl Report<'_> {
    pub(super) fn warn(&mut self, code: DiagnosticCode, message: &str) {
        self.diagnostics.warn(
            code,
            format!("fo:{}: {message}", self.element),
            self.location,
        );
    }

    /// Warn unless there has been a warning about `subject` in this document.
    pub(super) fn warn_once(&mut self, code: DiagnosticCode, subject: &str, message: &str) {
        if self.reported.insert(format!("{code:?} {subject}")) {
            self.warn(code, message);
        }
    }

    /// Warn that an attribute has an invalid value.
    pub(super) fn invalid(&mut self, attribute: &str, value: &str, reason: &str) {
        self.warn(
            DiagnosticCode::InvalidPropertyValue,
            &format!(
                "invalid value \"{}\" for {attribute}: {reason}",
                excerpt(value)
            ),
        );
    }

    /// Warn that an attribute has a value that cannot be evaluated yet.
    pub(super) fn unsupported(&mut self, attribute: &str, value: &str) {
        self.warn(
            DiagnosticCode::UnsupportedPropertyValue,
            &format!(
                "the value \"{}\" of {attribute} is not supported yet; the initial value is used",
                excerpt(value)
            ),
        );
    }
}

/// The beginning of a text that comes from the document, for use in a message.
pub(super) fn excerpt(text: &str) -> String {
    const LENGTH: usize = 60;
    let text = text.trim();
    let mut characters = text.chars();
    let mut excerpt: String = characters.by_ref().take(LENGTH).collect();
    if characters.next().is_some() {
        excerpt.push_str("...");
    }
    excerpt
}
