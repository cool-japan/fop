//! Collected warnings about a document
//!
//! A problem that does not stop processing, such as an invalid property value,
//! is recorded as a [`Diagnostic`] in a [`Diagnostics`] collector, and written to
//! the [`log`] at the same time. The collector is plain data without ties to any
//! processing stage, so every stage can fill one and callers can merge them.

use crate::{EventId, Location};
use std::fmt;

/// What a diagnostic is about
///
/// The variants are stable identifiers a caller can filter on; the text of a
/// message is not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DiagnosticCode {
    /// A property value is invalid; the initial value is used
    InvalidPropertyValue,
    /// A value is valid XSL-FO, but not evaluated yet; the initial value is used
    UnsupportedPropertyValue,
    /// An attribute is not an XSL-FO property and is ignored
    UnknownProperty,
    /// A property does not apply to the formatting object it is written on
    InapplicableProperty,
    /// An attribute from another namespace is ignored
    UnsupportedExtensionAttribute,
    /// An element of the XSL-FO namespace does not exist in XSL-FO 1.1
    UnknownElement,
    /// A valid formatting object that has no effect on the output yet
    UnsupportedElement,
    /// An element from another namespace is skipped with its content
    UnsupportedExtensionElement,
    /// Content is not allowed where it stands and is dropped
    MisplacedContent,
    /// A formatting object is where its parent does not allow it, or a required
    /// child is missing
    InvalidNesting,
    /// An `id` is used more than once; the first element keeps it
    DuplicateId,
    /// A property that the formatting object needs is not there, so that the object is left
    /// out or gets a value that the document does not have
    MissingProperty,
    /// A link or bookmark says nowhere where it leads
    MissingDestination,
    /// An external entity or DTD subset is not read
    ExternalEntity,
    /// The declared encoding contradicts the bytes of the document
    EncodingMismatch,
}

impl DiagnosticCode {
    /// All codes, in the order of their declaration
    pub const ALL: &'static [Self] = &[
        Self::InvalidPropertyValue,
        Self::UnsupportedPropertyValue,
        Self::UnknownProperty,
        Self::InapplicableProperty,
        Self::UnsupportedExtensionAttribute,
        Self::UnknownElement,
        Self::UnsupportedElement,
        Self::UnsupportedExtensionElement,
        Self::MisplacedContent,
        Self::InvalidNesting,
        Self::DuplicateId,
        Self::MissingProperty,
        Self::MissingDestination,
        Self::ExternalEntity,
        Self::EncodingMismatch,
    ];

    /// The name under which a problem of this kind is reported as an event
    #[must_use = "the result should be used"]
    pub const fn event_id(self) -> EventId {
        EventId::new(match self {
            Self::InvalidPropertyValue => "fo.invalid-property-value",
            Self::UnsupportedPropertyValue => "fo.unsupported-property-value",
            Self::UnknownProperty => "fo.unknown-property",
            Self::InapplicableProperty => "fo.inapplicable-property",
            Self::UnsupportedExtensionAttribute => "fo.unsupported-extension-attribute",
            Self::UnknownElement => "fo.unknown-element",
            Self::UnsupportedElement => "fo.unsupported-element",
            Self::UnsupportedExtensionElement => "fo.unsupported-extension-element",
            Self::MisplacedContent => "fo.misplaced-content",
            Self::InvalidNesting => "fo.invalid-nesting",
            Self::DuplicateId => "fo.duplicate-id",
            Self::MissingProperty => "fo.missing-property",
            Self::MissingDestination => "fo.missing-destination",
            Self::ExternalEntity => "fo.external-entity",
            Self::EncodingMismatch => "fo.encoding-mismatch",
        })
    }

    /// Whether a part of the document is missing from the output or wrong because of it, and
    /// not only different from what the author may want
    #[must_use = "the result should be used"]
    pub const fn is_error(self) -> bool {
        matches!(self, Self::MissingProperty)
    }
}

/// One recorded problem
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    /// The kind of problem
    pub code: DiagnosticCode,
    /// Description for people
    pub message: String,
    /// Where in the source document, or [`Location::unknown`]
    pub location: Location,
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.location == Location::unknown() {
            write!(f, "{}", self.message)
        } else {
            write!(f, "{}: {}", self.location, self.message)
        }
    }
}

/// A collector of [`Diagnostic`]s
///
/// Keeps the first [`Diagnostics::MAX_KEPT`] entries and only counts the rest,
/// so that a hostile document cannot use up memory or flood the log. The first problem of
/// each kind is always kept: an error after many warnings can be the reason to stop.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Diagnostics {
    entries: Vec<Diagnostic>,
    suppressed: usize,
    /// A bit for each [`DiagnosticCode`] of the entries
    kinds: u32,
}

impl Diagnostics {
    /// Number of entries kept and logged; further ones are only counted, unless they are the
    /// first of their kind
    pub const MAX_KEPT: usize = 1000;

    /// Create an empty collector
    #[must_use = "this returns a new value without modifying anything"]
    pub fn new() -> Self {
        Self::default()
    }

    /// Record a problem and log it, as a warning unless it [is an error](DiagnosticCode::is_error)
    pub fn warn(&mut self, code: DiagnosticCode, message: impl Into<String>, location: Location) {
        if !self.has_room(code) {
            if self.suppressed == 0 {
                log::warn!(
                    "more than {} problems; of the rest, only new kinds are reported",
                    Self::MAX_KEPT
                );
            }
            self.suppressed += 1;
            return;
        }
        let diagnostic = Diagnostic {
            code,
            message: message.into(),
            location,
        };
        let level = if code.is_error() {
            log::Level::Error
        } else {
            log::Level::Warn
        };
        log::log!(level, "{diagnostic}");
        self.keep(diagnostic);
    }

    fn has_room(&self, code: DiagnosticCode) -> bool {
        self.entries.len() < Self::MAX_KEPT || self.kinds & bit(code) == 0
    }

    fn keep(&mut self, diagnostic: Diagnostic) {
        self.kinds |= bit(diagnostic.code);
        self.entries.push(diagnostic);
    }

    /// Iterate over the kept entries, in the order they were recorded
    pub fn iter(&self) -> std::slice::Iter<'_, Diagnostic> {
        self.entries.iter()
    }

    /// Number of recorded problems, including those that were not kept
    #[must_use = "the result should be used"]
    pub fn len(&self) -> usize {
        self.entries.len() + self.suppressed
    }

    /// Whether nothing has been recorded
    #[must_use = "the result should be used"]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Number of problems that were counted but not kept
    #[must_use = "the result should be used"]
    pub fn suppressed(&self) -> usize {
        self.suppressed
    }

    /// Append the entries of another collector, without logging them again
    pub fn merge(&mut self, other: Self) {
        self.suppressed += other.suppressed;
        for diagnostic in other.entries {
            if self.has_room(diagnostic.code) {
                self.keep(diagnostic);
            } else {
                self.suppressed += 1;
            }
        }
    }
}

/// The place of a code in a set of them
const fn bit(code: DiagnosticCode) -> u32 {
    1 << code as u32
}

const _: () = assert!(DiagnosticCode::ALL.len() <= u32::BITS as usize);

impl<'d> IntoIterator for &'d Diagnostics {
    type Item = &'d Diagnostic;
    type IntoIter = std::slice::Iter<'d, Diagnostic>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    /// The name is `fo.` and the words of the code, so the list is checked
    /// against the names of the variants.
    #[test]
    fn every_code_has_an_event_id() {
        let mut ids = BTreeSet::new();
        for (index, code) in DiagnosticCode::ALL.iter().copied().enumerate() {
            assert_eq!(code as usize, index, "{code:?} is in the wrong place");
            let mut expected = String::from("fo.");
            for c in format!("{code:?}").chars() {
                if c.is_uppercase() && !expected.ends_with('.') {
                    expected.push('-');
                }
                expected.push(c.to_ascii_lowercase());
            }
            assert_eq!(code.event_id().as_str(), expected);
            ids.insert(code.event_id());
        }
        assert_eq!(ids.len(), DiagnosticCode::ALL.len(), "an id is used twice");
    }

    #[test]
    fn keeps_order_and_formats_the_location() {
        let mut diagnostics = Diagnostics::new();
        diagnostics.warn(
            DiagnosticCode::InvalidPropertyValue,
            "bad value",
            Location::new(3, 7),
        );
        diagnostics.warn(DiagnosticCode::DuplicateId, "twice", Location::unknown());
        let text: Vec<String> = diagnostics.iter().map(ToString::to_string).collect();
        assert_eq!(text, ["line 3, column 7: bad value", "twice"]);
    }

    #[test]
    fn counts_but_does_not_keep_entries_beyond_the_limit() {
        let fill = |count: usize| {
            let mut diagnostics = Diagnostics::new();
            for i in 0..count {
                diagnostics.warn(
                    DiagnosticCode::UnknownElement,
                    i.to_string(),
                    Location::unknown(),
                );
            }
            diagnostics
        };
        let mut all = fill(Diagnostics::MAX_KEPT + 5);
        assert_eq!(all.iter().count(), Diagnostics::MAX_KEPT);
        assert_eq!(
            (all.len(), all.suppressed()),
            (Diagnostics::MAX_KEPT + 5, 5)
        );

        all.merge(fill(2));
        assert_eq!(all.iter().count(), Diagnostics::MAX_KEPT);
        assert_eq!(all.suppressed(), 7);
    }

    #[test]
    fn keeps_the_first_of_each_kind_beyond_the_limit() {
        let warnings = |count: usize| {
            let mut found = Diagnostics::new();
            for _ in 0..count {
                found.warn(DiagnosticCode::UnknownElement, "a", Location::unknown());
            }
            found
        };
        let mut all = warnings(Diagnostics::MAX_KEPT + 1);
        for line in [7, 8] {
            all.warn(DiagnosticCode::MissingProperty, "b", Location::new(line, 1));
        }
        assert_eq!((all.iter().count(), all.suppressed()), (1001, 2));
        let last = all.iter().last().map(|d| (d.code, d.location.line));
        assert_eq!(last, Some((DiagnosticCode::MissingProperty, 7)));

        let mut merged = warnings(Diagnostics::MAX_KEPT);
        merged.merge(all);
        assert_eq!((merged.iter().count(), merged.suppressed()), (1001, 1002));
        let last = merged.iter().last().map(|d| d.code);
        assert_eq!(last, Some(DiagnosticCode::MissingProperty));
    }
}
