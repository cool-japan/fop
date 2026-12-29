use crate::clock::default_clock;
use crate::{Action, CancelToken, Clock, Event, EventPolicy, EventSink, Limits, LogSink, Severity};
use fop_types::{EventId, Location, Resource, StopReason};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;
use thiserror::Error;

/// How often [`Context::checkpoint`] reads the clock: at the first of so many calls.
/// A few hundred steps can take long, so [`Context::charge`] reads it for whatever
/// is large and rare.
const CLOCK_INTERVAL: u32 = 256;

/// Why a [`Context`] cannot be built
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum ContextError {
    /// A deadline is set, but the platform has no clock
    #[error(
        "a deadline needs a clock, and this platform has none; set one with ContextBuilder::clock"
    )]
    NoClock,
}

/// The limits, the cancellation and the receiver of events of one job
///
/// Clones share everything and are cheap, also between threads. Once a job is
/// stopped, except by the limit for a single object, all methods that can fail
/// return the first reason again. So the job stops even where a step has
/// swallowed an error.
///
/// The default context has the default [`Limits`], no deadline, and writes events
/// to the log.
#[derive(Clone)]
pub struct Context {
    inner: Arc<Inner>,
    /// Whether events are left out
    is_quiet: bool,
    /// Where the object is that is being worked on
    place: Option<Location>,
}

struct Inner {
    limits: Limits,
    token: CancelToken,
    deadline: Option<Deadline>,
    policy: EventPolicy,
    sink: Arc<dyn EventSink>,
    stopped: OnceLock<StopReason>,
    totals: Totals,
    events: Mutex<EventState>,
}

struct Deadline {
    clock: Arc<dyn Clock>,
    /// By this clock
    end: Duration,
    checkpoints: AtomicU32,
}

/// What the job has used of the resources that add up
#[derive(Default)]
struct Totals {
    input_bytes: AtomicU64,
    nodes: AtomicU64,
    pages: AtomicU64,
    areas: AtomicU64,
    output_bytes: AtomicU64,
    fonts: AtomicU64,
}

impl Totals {
    /// `None` for a resource whose limit is for each single object
    fn of(&self, resource: Resource) -> Option<&AtomicU64> {
        match resource {
            Resource::InputBytes => Some(&self.input_bytes),
            Resource::Nodes => Some(&self.nodes),
            Resource::Pages => Some(&self.pages),
            Resource::Areas => Some(&self.areas),
            Resource::OutputBytes => Some(&self.output_bytes),
            Resource::Fonts => Some(&self.fonts),
            _ => None,
        }
    }
}

/// Whether one unit of this is so much work that reading the clock costs nothing
/// in comparison
fn is_large(resource: Resource) -> bool {
    matches!(
        resource,
        Resource::Pages | Resource::ImagePixels | Resource::ResourceBytes | Resource::Fonts
    )
}

#[derive(Default)]
struct EventState {
    summary: EventSummary,
    delivered: HashMap<EventId, HashSet<Subject>>,
}

/// What an event is about, to recognise repeats
#[derive(PartialEq, Eq, Hash)]
enum Subject {
    Parameter(String),
    Message(String, Option<(usize, usize)>),
}

impl Subject {
    fn of(event: &Event) -> Self {
        match event.params.first() {
            Some((_, value)) => Self::Parameter(value.clone()),
            None => Self::Message(
                event.message.clone(),
                event
                    .location
                    .map(|Location { line, column }| (line, column)),
            ),
        }
    }
}

/// How many events a job has reported
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EventSummary {
    counts: [u64; 4],
    suppressed: u64,
}

impl EventSummary {
    /// Number of events with this severity, including those that were not delivered
    #[must_use = "the result should be used"]
    pub fn count(&self, severity: Severity) -> u64 {
        self.counts[severity as usize]
    }

    /// Number of events that were counted, but not delivered
    #[must_use = "the result should be used"]
    pub fn suppressed(&self) -> u64 {
        self.suppressed
    }
}

impl Context {
    /// Number of different events of one kind that are delivered; further ones
    /// are only counted, so that a hostile document can neither fill the memory
    /// nor flood the receiver
    pub const MAX_DELIVERED: usize = 1000;

    /// Start to describe a context
    #[must_use = "this returns a new value without modifying anything"]
    pub fn builder() -> ContextBuilder {
        ContextBuilder::default()
    }

    /// The limits of the job
    #[must_use = "the result should be used"]
    pub fn limits(&self) -> &Limits {
        &self.inner.limits
    }

    /// Whether to go on
    ///
    /// Cheap enough for inner loops. It checks for cancellation every time, and
    /// for the deadline at the first and then at every 256th call. So a step that
    /// takes long between two calls also has to [`charge`](Self::charge) what it
    /// works on.
    ///
    /// # Errors
    ///
    /// Returns why the job has to stop.
    pub fn checkpoint(&self) -> Result<(), StopReason> {
        self.check_flags()?;
        match &self.inner.deadline {
            Some(deadline)
                if deadline.checkpoints.fetch_add(1, Ordering::Relaxed) % CLOCK_INTERVAL == 0 =>
            {
                self.check_clock(deadline)
            }
            _ => Ok(()),
        }
    }

    /// Whether to begin a step that cannot be stopped before its end
    ///
    /// `time` is about how long it takes on a fast computer. If the deadline is nearer than
    /// that, the job stops now instead of after the step.
    ///
    /// # Errors
    ///
    /// Returns why the job has to stop.
    ///
    /// ```
    /// use fop_context::{Context, StopReason};
    /// use std::time::Duration;
    ///
    /// let context = Context::builder().deadline(Duration::from_secs(60)).build()?;
    /// assert_eq!(context.checkpoint_before(Duration::from_secs(1)), Ok(()));
    /// let result = context.checkpoint_before(Duration::from_secs(61));
    /// assert_eq!(result, Err(StopReason::DeadlineExceeded));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn checkpoint_before(&self, time: Duration) -> Result<(), StopReason> {
        self.check_flags()?;
        match self.time_left() {
            Some(left) if left <= time => Err(self.stop(StopReason::DeadlineExceeded)),
            _ => Ok(()),
        }
    }

    /// The time until the deadline, for a step that has a time limit of its own; `None`
    /// without a deadline, and zero after it
    ///
    /// ```
    /// use fop_context::Context;
    /// use std::time::Duration;
    ///
    /// let context = Context::builder().deadline(Duration::from_secs(60)).build()?;
    /// assert!(context.time_left().is_some_and(|left| left <= Duration::from_secs(60)));
    /// assert_eq!(Context::default().time_left(), None);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use = "the result should be used"]
    pub fn time_left(&self) -> Option<Duration> {
        let deadline = self.inner.deadline.as_ref()?;
        Some(deadline.end.saturating_sub(deadline.clock.now()))
    }

    fn check_flags(&self) -> Result<(), StopReason> {
        if let Some(&reason) = self.inner.stopped.get() {
            return Err(reason);
        }
        if self.inner.token.is_cancelled() {
            return Err(self.stop(StopReason::Cancelled));
        }
        Ok(())
    }

    fn check_clock(&self, deadline: &Deadline) -> Result<(), StopReason> {
        if deadline.clock.now() >= deadline.end {
            return Err(self.stop(StopReason::DeadlineExceeded));
        }
        Ok(())
    }

    /// Count something against its limit
    ///
    /// Bytes of the input and the output, nodes, pages, areas and fonts add up
    /// over the job, and the job stops when the total passes the maximum. For
    /// [`Resource::Depth`], [`Resource::ImagePixels`] and
    /// [`Resource::ResourceBytes`], `amount` is the size of one object. Too large
    /// an object fails alone; the caller decides whether the job goes on without
    /// it.
    ///
    /// This checks for cancellation too, and for the deadline at every page, font,
    /// image and external resource. Call it before the work.
    ///
    /// # Errors
    ///
    /// Returns [`StopReason::LimitExceeded`] when the maximum is passed, or why
    /// the job has to stop or has been stopped before.
    pub fn charge(&self, resource: Resource, amount: u64) -> Result<(), StopReason> {
        self.check_flags()?;
        let inner = &*self.inner;
        if let Some(deadline) = inner.deadline.as_ref().filter(|_| is_large(resource)) {
            self.check_clock(deadline)?;
        }
        let total = inner.totals.of(resource);
        let used = total.map_or(amount, |total| add(total, amount));
        match inner.limits.maximum(resource) {
            Some(maximum) if used > maximum => {
                let reason = StopReason::LimitExceeded { resource, maximum };
                Err(match total {
                    Some(_) => self.stop(reason),
                    None => reason,
                })
            }
            _ => Ok(()),
        }
    }

    /// Tell the caller about something in the document
    ///
    /// The policy sets the severity, then the receiver gets the event. An event is
    /// delivered once: a later one with the same name and the same value of its
    /// first parameter is only counted. Without parameters, message and location
    /// have to be the same. Events that stop the job are always delivered.
    ///
    /// # Errors
    ///
    /// Returns [`StopReason::AbortedByEvent`] when the policy or the receiver
    /// stops the job, or why the job has been stopped before.
    pub fn report(&self, mut event: Event) -> Result<(), StopReason> {
        let inner = &*self.inner;
        if self.is_quiet {
            return inner.stopped.get().map_or(Ok(()), |&reason| Err(reason));
        }
        event.severity = inner.policy.effective(event.id, event.severity);
        event.location = event.location.or(self.place);
        let mut abort = inner.policy.aborts(event.severity);

        // The receiver may report events itself, so the lock ends before the call.
        if self.count(&event, abort) && inner.sink.on_event(&event) == Action::Abort {
            abort = true;
        }
        if abort {
            return Err(self.stop(StopReason::AbortedByEvent(event.id)));
        }
        inner.stopped.get().map_or(Ok(()), |&reason| Err(reason))
    }

    /// The same job without events, for a step that is done a second time
    ///
    /// What [`Context::report`] gets is neither counted nor delivered, and does not stop
    /// the job, because it has been reported before. Limits, cancellation and the deadline
    /// are those of the job.
    ///
    /// ```
    /// use fop_context::{Context, Event, EventId, Limits, Resource, Severity};
    ///
    /// let limits = Limits::default().with_max_pages(Some(1));
    /// let context = Context::builder().limits(limits).build()?;
    /// let again = context.without_events();
    /// again.report(Event::new(EventId::new("example.event"), Severity::Error, "text"))?;
    /// assert_eq!(context.summary().count(Severity::Error), 0);
    ///
    /// again.charge(Resource::Pages, 1)?;
    /// assert!(context.charge(Resource::Pages, 1).is_err());
    /// assert!(again.checkpoint().is_err());
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use = "this returns a new value without modifying anything"]
    pub fn without_events(&self) -> Self {
        Self {
            is_quiet: true,
            ..self.clone()
        }
    }

    /// The same job at a place in the document. Events that have no place get this one.
    ///
    /// ```
    /// use fop_context::{CollectSink, Context, Event, EventId, Location, Severity};
    /// use std::sync::Arc;
    ///
    /// let sink = Arc::new(CollectSink::default());
    /// let context = Context::builder().sink(sink.clone()).build()?;
    /// let event = |text: &str| Event::new(EventId::new("example.event"), Severity::Error, text);
    /// let here = context.at(Location::new(7, 3));
    /// here.report(event("one"))?;
    /// here.report(event("two").at(Location::new(8, 1)))?;
    /// context.report(event("three"))?;
    /// let places = sink.take().into_iter().map(|event| event.location);
    /// let expected = [Some(Location::new(7, 3)), Some(Location::new(8, 1)), None];
    /// assert_eq!(places.collect::<Vec<_>>(), expected);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use = "this returns a new value without modifying anything"]
    pub fn at(&self, place: Location) -> Self {
        Self {
            place: Some(place),
            ..self.clone()
        }
    }

    /// The place of [`Context::at`]
    #[must_use = "the result should be used"]
    pub fn place(&self) -> Option<Location> {
        self.place
    }

    /// How many events there were until now
    #[must_use = "the result should be used"]
    pub fn summary(&self) -> EventSummary {
        self.inner
            .events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .summary
    }

    /// Count an event; returns whether to deliver it
    fn count(&self, event: &Event, always: bool) -> bool {
        let mut state = self
            .inner
            .events
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        state.summary.counts[event.severity as usize] += 1;
        let delivered = state.delivered.entry(event.id).or_default();
        let is_new = delivered.len() < Self::MAX_DELIVERED && delivered.insert(Subject::of(event));
        if !(is_new || always) {
            state.summary.suppressed += 1;
        }
        is_new || always
    }

    /// Stop the job; returns the reason of the first stop
    fn stop(&self, reason: StopReason) -> StopReason {
        *self.inner.stopped.get_or_init(|| reason)
    }
}

/// Add to a total, which stays at the greatest number instead of starting again.
/// No other thread ever sees a total that has started again.
fn add(total: &AtomicU64, amount: u64) -> u64 {
    let mut before = total.load(Ordering::Relaxed);
    loop {
        let after = before.saturating_add(amount);
        match total.compare_exchange_weak(before, after, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return after,
            Err(current) => before = current,
        }
    }
}

impl Default for Context {
    fn default() -> Self {
        ContextBuilder::default().finish(None)
    }
}

impl fmt::Debug for Context {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Context")
            .field("limits", &self.inner.limits)
            .field("policy", &self.inner.policy)
            .field("stopped", &self.inner.stopped.get())
            .finish_non_exhaustive()
    }
}

/// Describes a [`Context`]
#[derive(Default)]
pub struct ContextBuilder {
    limits: Limits,
    token: CancelToken,
    deadline: Option<Duration>,
    clock: Option<Arc<dyn Clock>>,
    sink: Option<Arc<dyn EventSink>>,
    policy: EventPolicy,
}

impl ContextBuilder {
    /// Set the limits
    #[must_use = "this returns a new value without modifying anything"]
    pub fn limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    /// Set the token that cancels the job
    #[must_use = "this returns a new value without modifying anything"]
    pub fn cancel_token(mut self, token: CancelToken) -> Self {
        self.token = token;
        self
    }

    /// Stop the job when this time has passed since [`ContextBuilder::build`]
    #[must_use = "this returns a new value without modifying anything"]
    pub fn deadline(mut self, after: Duration) -> Self {
        self.deadline = Some(after);
        self
    }

    /// Set the clock for the deadline, instead of that of the standard library
    ///
    /// `wasm32-unknown-unknown` has no clock, so a deadline needs this there.
    #[must_use = "this returns a new value without modifying anything"]
    pub fn clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = Some(clock);
        self
    }

    /// Set the receiver of events, instead of [`LogSink`]
    #[must_use = "this returns a new value without modifying anything"]
    pub fn sink(mut self, sink: Arc<dyn EventSink>) -> Self {
        self.sink = Some(sink);
        self
    }

    /// Set the severities of events, and which of them stop the job
    #[must_use = "this returns a new value without modifying anything"]
    pub fn policy(mut self, policy: EventPolicy) -> Self {
        self.policy = policy;
        self
    }

    /// Make the context; a deadline counts from now
    ///
    /// # Errors
    ///
    /// Returns [`ContextError::NoClock`] for a deadline without a clock.
    pub fn build(self) -> Result<Context, ContextError> {
        self.build_with(default_clock)
    }

    fn build_with(
        mut self,
        default_clock: fn() -> Option<Arc<dyn Clock>>,
    ) -> Result<Context, ContextError> {
        let deadline = match self.deadline {
            Some(after) => {
                let clock = self
                    .clock
                    .take()
                    .or_else(default_clock)
                    .ok_or(ContextError::NoClock)?;
                Some(Deadline {
                    end: clock.now().saturating_add(after),
                    clock,
                    checkpoints: AtomicU32::new(0),
                })
            }
            None => None,
        };
        Ok(self.finish(deadline))
    }

    fn finish(self, deadline: Option<Deadline>) -> Context {
        let inner = Arc::new(Inner {
            limits: self.limits,
            token: self.token,
            deadline,
            policy: self.policy,
            sink: self.sink.unwrap_or_else(|| Arc::new(LogSink)),
            stopped: OnceLock::new(),
            totals: Totals::default(),
            events: Mutex::default(),
        });
        Context {
            inner,
            is_quiet: false,
            place: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_deadline_needs_a_clock_where_the_platform_has_none() {
        let result = Context::builder()
            .deadline(Duration::from_secs(1))
            .build_with(|| None);
        assert_eq!(result.err(), Some(ContextError::NoClock));
        assert!(Context::builder().build_with(|| None).is_ok());
    }

    #[test]
    fn totals_do_not_start_again_after_an_overflow() {
        let total = AtomicU64::new(u64::MAX - 1);
        assert_eq!(add(&total, 1), u64::MAX);
        assert_eq!(add(&total, 5), u64::MAX);
        assert_eq!(add(&total, 0), u64::MAX);
    }

    #[test]
    fn no_thread_sees_a_total_that_has_started_again() {
        let total = AtomicU64::new(u64::MAX);
        let least = std::thread::scope(|scope| {
            let threads: Vec<_> = (0..4)
                .map(|_| scope.spawn(|| (0..100_000).map(|_| add(&total, 1)).min()))
                .collect();
            threads
                .into_iter()
                .filter_map(|thread| thread.join().expect("test: thread"))
                .min()
        });
        assert_eq!(least, Some(u64::MAX));
    }
}
