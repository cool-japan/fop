use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Cancels a job, also from another thread
///
/// Clones belong together: cancelling one cancels all. A token cannot be reset.
#[derive(Debug, Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    /// Ask the jobs with this token to stop at their next checkpoint
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    /// Whether [`CancelToken::cancel`] has been called
    #[must_use = "the result should be used"]
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}
