//! Reporting of problems in the element being built

use crate::style::Problems;
use crate::tree::validation::Violation;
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

    /// Reports that a property is missing without which the object cannot be what it is.
    /// `consequence` says what becomes of it.
    pub(super) fn missing(&mut self, property: &str, consequence: &str) {
        self.warn(
            DiagnosticCode::MissingProperty,
            &format!("the required property {property} is missing; {consequence}"),
        );
    }

    /// Warn about a formatting object in the wrong place, once for each kind.
    pub(super) fn nesting(&mut self, violation: &Violation) {
        self.warn_once(
            DiagnosticCode::InvalidNesting,
            &format!("{} {}", self.element, violation.message),
            &violation.message,
        );
    }
}

impl Problems for Report<'_> {
    fn invalid(&mut self, attribute: &str, value: &str, reason: &str) {
        self.warn(
            DiagnosticCode::InvalidPropertyValue,
            &format!(
                "invalid value \"{}\" for {attribute}: {reason}",
                excerpt(value)
            ),
        );
    }

    fn unsupported(&mut self, attribute: &str, value: &str) {
        self.warn(
            DiagnosticCode::UnsupportedPropertyValue,
            &format!(
                "the value \"{}\" of {attribute} is not supported yet and is ignored",
                excerpt(value)
            ),
        );
    }

    fn unitless(&mut self, attribute: &str, number: &str) {
        self.warn(
            DiagnosticCode::InvalidPropertyValue,
            &format!("{attribute}=\"{number}\" has no unit and is read as {number}px"),
        );
    }

    fn approximated(&mut self, attribute: &str, reason: &str) {
        self.warn(
            DiagnosticCode::UnsupportedPropertyValue,
            &format!("the value of {attribute} is not exact: {reason}"),
        );
    }

    fn unknown(&mut self, attribute: &str) {
        if attribute.contains(':') {
            self.warn_once(
                DiagnosticCode::UnsupportedExtensionAttribute,
                attribute,
                &format!("the extension attribute {attribute} is not supported and is ignored"),
            );
        } else {
            self.warn_once(
                DiagnosticCode::UnknownProperty,
                attribute,
                &format!("{attribute} is not an XSL-FO property and is ignored"),
            );
        }
    }

    fn inapplicable(&mut self, attribute: &str) {
        self.warn_once(
            DiagnosticCode::InapplicableProperty,
            &format!("{} {attribute}", self.element),
            &format!("the property {attribute} does not apply to this object and is ignored"),
        );
    }

    fn aural(&mut self, attribute: &str) {
        self.warn_once(
            DiagnosticCode::UnsupportedPropertyValue,
            attribute,
            &format!("{attribute} has no effect, because no output format has speech"),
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
