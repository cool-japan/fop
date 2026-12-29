//! The date and time for stylesheets

use oxixml_xsd::DateTime;
use std::time::Duration;

/// There is a clock already.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("stylesheets have a clock already")]
pub struct TimeSourceIsSet;

/// Sets what `current-dateTime()` and similar functions read in all transformations of this
/// process: the time since 1970-01-01 in UTC. Only `wasm32-unknown-unknown` needs this,
/// because the standard library has no clock there; without it, every transformation is an
/// error.
///
/// # Errors
///
/// If this was called before, or if a transformation has already used the clock of the
/// system
pub fn set_time_source(now: fn() -> Duration) -> Result<(), TimeSourceIsSet> {
    oxixml_xsd::set_now_provider(now).map_err(|_| TimeSourceIsSet)
}

pub(crate) fn has_time() -> bool {
    DateTime::checked_now().is_some()
}
