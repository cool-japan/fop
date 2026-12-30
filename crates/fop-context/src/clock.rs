use std::sync::Arc;
use std::time::Duration;

/// A clock for the deadline of a job
///
/// It must not go backwards; its rate should be that of real time.
pub trait Clock: Send + Sync {
    /// The time since an arbitrary start that does not change
    fn now(&self) -> Duration;
}

/// The clock of the standard library. `Instant` panics where it has no source
/// of time, so there the caller has to supply a clock.
pub(crate) fn default_clock() -> Option<Arc<dyn Clock>> {
    #[cfg(all(target_family = "wasm", target_os = "unknown"))]
    return None;
    #[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
    Some(Arc::new(MonotonicClock(std::time::Instant::now())))
}

#[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
struct MonotonicClock(std::time::Instant);

#[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
impl Clock for MonotonicClock {
    fn now(&self) -> Duration {
        self.0.elapsed()
    }
}
