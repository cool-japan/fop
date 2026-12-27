use crate::Severity;
use fop_types::EventId;

/// Which severity events get, and which of them stop the job
///
/// The default leaves the severities alone and stops at [`Severity::Fatal`].
///
/// ```
/// use fop_context::{EventPolicy, Severity};
///
/// // Damaged images do not matter, every other error stops the job
/// let policy = EventPolicy::default()
///     .severity("images", Severity::Info)
///     .abort_from(Severity::Error);
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventPolicy {
    overrides: Vec<(String, Severity)>,
    abort_from: Severity,
}

impl Default for EventPolicy {
    fn default() -> Self {
        Self {
            overrides: Vec::new(),
            abort_from: Severity::Fatal,
        }
    }
}

impl EventPolicy {
    /// Set the severity of the events with this name, or whose name begins with
    /// it and a dot
    ///
    /// A dot at the end of `name` makes no difference, and an empty name fits all
    /// events.
    /// The longest name that fits an event counts, and of equal names the last.
    #[must_use = "this returns a new value without modifying anything"]
    pub fn severity(mut self, name: impl Into<String>, severity: Severity) -> Self {
        let mut name = name.into();
        name.truncate(name.trim_end_matches('.').len());
        self.overrides.push((name, severity));
        self
    }

    /// Stop the job at the first event with this severity or a higher one
    #[must_use = "this returns a new value without modifying anything"]
    pub fn abort_from(mut self, severity: Severity) -> Self {
        self.abort_from = severity;
        self
    }

    /// The severity of an event that was reported with `reported`
    pub(crate) fn effective(&self, id: EventId, reported: Severity) -> Severity {
        self.overrides
            .iter()
            .filter(|(name, _)| {
                name.is_empty()
                    || id
                        .as_str()
                        .strip_prefix(name.as_str())
                        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
            })
            .max_by_key(|(name, _)| name.len())
            .map_or(reported, |&(_, severity)| severity)
    }

    /// Whether an event of this severity stops the job
    pub(crate) fn aborts(&self, severity: Severity) -> bool {
        severity >= self.abort_from
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_longest_name_counts() {
        let policy = EventPolicy::default()
            .severity("fonts.glyph-missing", Severity::Error)
            .severity("fonts", Severity::Fatal)
            .severity("fonts", Severity::Info);
        let effective = |id| policy.effective(EventId::new(id), Severity::Warning);
        assert_eq!(effective("fonts.glyph-missing"), Severity::Error);
        assert_eq!(effective("fonts.unreadable"), Severity::Info);
        assert_eq!(effective("fonts-of-others.missing"), Severity::Warning);
        assert_eq!(effective("fonts.glyph-missing-too"), Severity::Info);
        assert_eq!(effective("images.damaged"), Severity::Warning);
    }

    #[test]
    fn a_name_can_end_with_a_dot_or_be_empty() {
        let policy = EventPolicy::default()
            .severity("fonts.", Severity::Error)
            .severity("", Severity::Info);
        let effective = |id| policy.effective(EventId::new(id), Severity::Warning);
        assert_eq!(effective("fonts.unreadable"), Severity::Error);
        assert_eq!(effective("fonts-of-others.missing"), Severity::Info);
        assert_eq!(effective("images.damaged"), Severity::Info);
    }
}
