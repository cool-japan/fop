//! Reporting of content that could not be interpreted
//!
//! The renderer supports a subset of PDF. Whatever it skips, approximates or
//! fails to read is recorded as a [`Diagnostic`], so that a caller can tell a
//! faithful rendering from a partial one.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fmt;

/// Largest number of distinct diagnostics kept per page or document.
const MAX_DISTINCT: usize = 200;

/// What kind of problem a [`Diagnostic`] describes
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DiagnosticKind {
    /// Valid PDF that this crate does not implement; it was skipped or
    /// approximated.
    Unsupported,
    /// The file violates the PDF specification.
    Malformed,
    /// A font or one of its glyphs could not be used.
    Font,
    /// An image could not be decoded.
    Image,
}

impl fmt::Display for DiagnosticKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unsupported => "unsupported",
            Self::Malformed => "malformed",
            Self::Font => "font",
            Self::Image => "image",
        })
    }
}

/// Something in the PDF that is missing from, or approximated in, the result
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    /// Kind of problem
    pub kind: DiagnosticKind,
    /// Human-readable description
    pub message: String,
    /// How often the same problem occurred
    pub count: usize,
}

impl Diagnostic {
    /// Create a diagnostic for a single occurrence
    pub fn new(kind: DiagnosticKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            count: 1,
        }
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.kind, self.message)?;
        if self.count > 1 {
            write!(f, " ({} times)", self.count)?;
        }
        Ok(())
    }
}

/// Collects diagnostics; repeated ones are counted instead of stored again.
#[derive(Debug, Default)]
pub struct Diagnostics {
    entries: RefCell<Vec<Diagnostic>>,
    index: RefCell<HashMap<(DiagnosticKind, String), usize>>,
    dropped: Cell<usize>,
}

impl Diagnostics {
    /// A collector that starts with problems which were logged before
    pub(crate) fn continuing(earlier: &[Diagnostic]) -> Self {
        let diagnostics = Self::default();
        for diagnostic in earlier {
            diagnostics.merge(diagnostic.clone(), false);
        }
        diagnostics
    }

    /// Record a problem and log its first occurrence as a warning
    pub fn report(&self, kind: DiagnosticKind, message: impl Into<String>) {
        self.add(Diagnostic::new(kind, message));
    }

    /// Record a feature that is skipped or approximated
    pub fn unsupported(&self, message: impl Into<String>) {
        self.report(DiagnosticKind::Unsupported, message);
    }

    /// Record a violation of the PDF specification
    pub fn malformed(&self, message: impl Into<String>) {
        self.report(DiagnosticKind::Malformed, message);
    }

    /// Record a font problem
    pub fn font(&self, message: impl Into<String>) {
        self.report(DiagnosticKind::Font, message);
    }

    /// Record an image problem
    pub fn image(&self, message: impl Into<String>) {
        self.report(DiagnosticKind::Image, message);
    }

    /// Add a diagnostic, merging it with an equal one
    pub fn add(&self, diagnostic: Diagnostic) {
        self.merge(diagnostic, true);
    }

    fn merge(&self, diagnostic: Diagnostic, log_first: bool) {
        let mut entries = self.entries.borrow_mut();
        let mut index = self.index.borrow_mut();
        let key = (diagnostic.kind, diagnostic.message.clone());
        if let Some(entry) = index.get(&key).and_then(|&i| entries.get_mut(i)) {
            entry.count = entry.count.saturating_add(diagnostic.count);
        } else if entries.len() >= MAX_DISTINCT {
            self.dropped.set(self.dropped.get().saturating_add(1));
        } else {
            if log_first {
                log::warn!("PDF renderer: {}", diagnostic);
            }
            index.insert(key, entries.len());
            entries.push(diagnostic);
        }
    }

    /// Whether nothing was reported
    pub fn is_empty(&self) -> bool {
        self.entries.borrow().is_empty()
    }

    /// The recorded diagnostics, in order of first occurrence
    pub fn into_vec(self) -> Vec<Diagnostic> {
        let mut entries = self.entries.into_inner();
        let dropped = self.dropped.get();
        if dropped > 0 {
            entries.push(Diagnostic {
                kind: DiagnosticKind::Malformed,
                message: "further problems are not listed".to_string(),
                count: dropped,
            });
        }
        entries
    }
}

/// Make a name taken from the file safe and short enough for a message
pub(crate) fn printable(name: &str) -> String {
    const MAX_CHARS: usize = 40;
    let mut out: String = name
        .chars()
        .take(MAX_CHARS)
        .flat_map(char::escape_debug)
        .collect();
    if name.chars().nth(MAX_CHARS).is_some() {
        out.push_str("...");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_equal_diagnostics_are_counted() {
        let diagnostics = Diagnostics::default();
        diagnostics.unsupported("shading");
        diagnostics.unsupported("shading");
        diagnostics.malformed("shading");
        let list = diagnostics.into_vec();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].count, 2);
        assert_eq!(list[0].to_string(), "unsupported: shading (2 times)");
        assert_eq!(list[1].to_string(), "malformed: shading");
    }

    #[test]
    fn test_number_of_distinct_diagnostics_is_bounded() {
        let diagnostics = Diagnostics::default();
        for i in 0..MAX_DISTINCT + 7 {
            diagnostics.malformed(format!("problem {i}"));
        }
        let list = diagnostics.into_vec();
        assert_eq!(list.len(), MAX_DISTINCT + 1);
        assert_eq!(list.last().map(|d| d.count), Some(7));
    }

    #[test]
    fn test_printable_escapes_and_truncates() {
        assert_eq!(printable("a\u{0}b"), "a\\0b");
        assert_eq!(
            printable(&"x".repeat(100)),
            format!("{}...", "x".repeat(40))
        );
    }
}
