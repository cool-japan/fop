//! How long a test has worked, without the time that it has waited for a processor
//!
//! Tests of hostile input look for work without end. The time of a clock on the wall also
//! depends on what else the computer does, and is no measure for that.

use std::time::Duration;

/// Measures the time that the current thread has been on a processor.
pub struct CpuTime(Option<Duration>);

impl CpuTime {
    #[must_use]
    pub fn start() -> Self {
        Self(now())
    }

    /// The time since the start. Only Linux tells it without foreign code; elsewhere it
    /// is zero.
    #[must_use]
    pub fn elapsed(&self) -> Duration {
        let both = self.0.zip(now());
        both.map_or(Duration::ZERO, |(start, end)| end.saturating_sub(start))
    }

    /// Fails if the thread has worked for longer than this.
    #[track_caller]
    pub fn assert_below(&self, seconds: u64) {
        let time = self.elapsed();
        assert!(time < Duration::from_secs(seconds), "test: worked {time:?}");
    }
}

/// The first number is the time on a processor in nanoseconds.
fn now() -> Option<Duration> {
    let numbers = std::fs::read_to_string("/proc/thread-self/schedstat").ok()?;
    let time = numbers.split(' ').next()?.parse().ok()?;
    Some(Duration::from_nanos(time))
}
