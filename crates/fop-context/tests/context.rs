//! Cancellation, deadline, limits and events as a caller sees them.

use fop_context::{
    Action, CancelToken, Clock, CollectSink, Context, Event, EventId, EventPolicy, EventSink,
    Limits, Location, Resource, Severity, StopReason, TeeSink,
};
use fop_types::{Diagnostic, DiagnosticCode};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, OnceLock};
use std::time::{Duration, Instant};

const GLYPH: EventId = EventId::new("fonts.glyph-missing");
const IMAGE: EventId = EventId::new("images.damaged");

/// Shows the time that the test sets, and counts how often it is read.
#[derive(Default)]
struct FakeClock {
    seconds: AtomicU64,
    reads: AtomicU64,
}

impl Clock for FakeClock {
    fn now(&self) -> Duration {
        self.reads.fetch_add(1, Ordering::Relaxed);
        Duration::from_secs(self.seconds.load(Ordering::Relaxed))
    }
}

/// Number of checkpoints passed before the job stops, at most `most`.
fn passed(context: &Context, most: usize) -> usize {
    (0..most)
        .find(|_| context.checkpoint().is_err())
        .unwrap_or(most)
}

fn collecting(policy: EventPolicy) -> (Context, Arc<CollectSink>) {
    let sink = Arc::new(CollectSink::default());
    let context = Context::builder()
        .sink(sink.clone())
        .policy(policy)
        .build()
        .expect("test: context");
    (context, sink)
}

fn missing(character: &str) -> Event {
    Event::new(
        GLYPH,
        Severity::Warning,
        format!("no glyph for {character}"),
    )
    .with_param("character", character)
}

#[test]
fn a_context_can_be_shared_between_threads() {
    fn shared<T: Send + Sync + Clone + 'static>() {}
    shared::<Context>();
    shared::<CancelToken>();
}

#[test]
fn cancelling_from_another_thread_stops_a_loop_of_checkpoints() {
    let token = CancelToken::default();
    let context = Context::builder()
        .cancel_token(token.clone())
        .build()
        .expect("test: context");
    let (started, wait) = mpsc::channel();
    let job = std::thread::spawn(move || {
        context.checkpoint().expect("test: not cancelled yet");
        started.send(()).expect("test: the test waits");
        let end = Instant::now() + Duration::from_secs(60);
        while Instant::now() < end {
            context.checkpoint()?;
        }
        Ok(())
    });
    wait.recv().expect("test: the job has started");
    token.cancel();
    assert_eq!(
        job.join().expect("test: the job does not panic"),
        Err(StopReason::Cancelled)
    );
}

#[test]
fn the_deadline_is_checked_at_every_256th_checkpoint() {
    let clock = Arc::new(FakeClock::default());
    clock.seconds.store(1000, Ordering::Relaxed);
    let context = Context::builder()
        .clock(clock.clone())
        .deadline(Duration::from_secs(30))
        .build()
        .expect("test: context");
    assert_eq!(clock.reads.load(Ordering::Relaxed), 1, "for the start");

    clock.seconds.store(1029, Ordering::Relaxed);
    assert_eq!(passed(&context, 513), 513);
    assert_eq!(clock.reads.load(Ordering::Relaxed), 1 + 3);

    // The calls 0, 256 and 512 have read the clock; 768 is the next one.
    clock.seconds.store(1030, Ordering::Relaxed);
    assert_eq!(passed(&context, 1000), 768 - 513);
    assert_eq!(context.checkpoint(), Err(StopReason::DeadlineExceeded));
}

/// Far fewer than 256 pages or pictures can take longer than the deadline allows.
#[test]
fn large_objects_check_the_deadline_every_time() {
    for resource in [
        Resource::Pages,
        Resource::Fonts,
        Resource::ImagePixels,
        Resource::ResourceBytes,
    ] {
        let clock = Arc::new(FakeClock::default());
        let context = Context::builder()
            .clock(clock.clone())
            .deadline(Duration::from_secs(30))
            .build()
            .expect("test: context");
        assert_eq!(context.checkpoint(), Ok(()));
        clock.seconds.store(29, Ordering::Relaxed);
        assert_eq!(context.charge(resource, 1), Ok(()), "{resource}");
        clock.seconds.store(30, Ordering::Relaxed);
        // The next checkpoint would read the clock 255 calls later.
        assert_eq!(context.checkpoint(), Ok(()));
        assert_eq!(context.charge(Resource::Areas, 1), Ok(()));
        let over = Err(StopReason::DeadlineExceeded);
        assert_eq!(context.charge(resource, 1), over, "{resource}");
        assert_eq!(context.checkpoint(), over);
    }
}

#[test]
fn a_step_that_only_charges_can_be_cancelled() {
    let token = CancelToken::default();
    let context = Context::builder()
        .cancel_token(token.clone())
        .build()
        .expect("test: context");
    assert_eq!(context.charge(Resource::Areas, 1), Ok(()));
    token.cancel();
    assert_eq!(
        context.charge(Resource::Areas, 1),
        Err(StopReason::Cancelled)
    );
}

#[test]
fn time_that_is_already_over_stops_the_first_checkpoint() {
    let context = Context::builder()
        .deadline(Duration::ZERO)
        .build()
        .expect("test: this platform has a clock");
    assert_eq!(context.checkpoint(), Err(StopReason::DeadlineExceeded));

    let endless = Context::builder()
        .deadline(Duration::MAX)
        .build()
        .expect("test: this platform has a clock");
    assert_eq!(endless.checkpoint(), Ok(()));
}

#[test]
fn a_limit_for_the_job_counts_the_total_of_all_threads() {
    let context = Context::builder()
        .limits(Limits::default().with_max_areas(Some(1000)))
        .build()
        .expect("test: context");
    let granted: usize = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..4)
            .map(|_| {
                scope.spawn(|| {
                    (0..1000)
                        .take_while(|_| context.charge(Resource::Areas, 1).is_ok())
                        .count()
                })
            })
            .collect();
        threads
            .into_iter()
            .map(|t| t.join().expect("test: thread"))
            .sum()
    });
    assert_eq!(granted, 1000);
    let reason = StopReason::LimitExceeded {
        resource: Resource::Areas,
        maximum: 1000,
    };
    assert_eq!(context.checkpoint(), Err(reason));
    assert_eq!(context.charge(Resource::Pages, 1), Err(reason));
}

#[test]
fn a_total_may_reach_its_maximum() {
    let context = Context::builder()
        .limits(Limits::default().with_max_pages(Some(10)))
        .build()
        .expect("test: context");
    assert_eq!(context.charge(Resource::Pages, 4), Ok(()));
    assert_eq!(context.charge(Resource::Pages, 6), Ok(()));
    assert_eq!(context.charge(Resource::Nodes, u64::MAX), Ok(()));
    assert_eq!(
        context.charge(Resource::Pages, 1),
        Err(StopReason::LimitExceeded {
            resource: Resource::Pages,
            maximum: 10
        })
    );
}

#[test]
fn an_object_that_is_too_large_does_not_stop_the_job() {
    let context = Context::builder()
        .limits(Limits::default().with_max_image_pixels(Some(100)))
        .build()
        .expect("test: context");
    assert_eq!(context.charge(Resource::ImagePixels, 100), Ok(()));
    assert_eq!(
        context.charge(Resource::ImagePixels, 101),
        Err(StopReason::LimitExceeded {
            resource: Resource::ImagePixels,
            maximum: 100
        })
    );
    assert_eq!(context.charge(Resource::ImagePixels, 100), Ok(()));
    assert_eq!(context.checkpoint(), Ok(()));
}

#[test]
fn repeats_are_counted_but_not_delivered() {
    let (context, sink) = collecting(EventPolicy::default());
    for character in ["a", "b", "a", "a"] {
        context.report(missing(character)).expect("test: goes on");
    }
    // The same parameter of another event is no repeat.
    let image = Event::new(IMAGE, Severity::Error, "damaged").with_param("uri", "a");
    context.report(image).expect("test: goes on");

    let messages: Vec<_> = sink.take().into_iter().map(|e| e.message).collect();
    assert_eq!(messages, ["no glyph for a", "no glyph for b", "damaged"]);
    let summary = context.summary();
    assert_eq!(summary.count(Severity::Warning), 4);
    assert_eq!(summary.count(Severity::Error), 1);
    assert_eq!(summary.count(Severity::Info), 0);
    assert_eq!(summary.suppressed(), 2);
}

#[test]
fn problems_of_the_parser_differ_by_message_and_location() {
    let (context, sink) = collecting(EventPolicy::default());
    for (message, line) in [("a", 1), ("b", 1), ("a", 2), ("a", 1)] {
        let diagnostic = Diagnostic {
            code: DiagnosticCode::InvalidPropertyValue,
            message: message.into(),
            location: Location::new(line, 5),
        };
        context
            .report(Event::from(&diagnostic))
            .expect("test: goes on");
    }
    let texts: Vec<_> = sink.take().iter().map(ToString::to_string).collect();
    assert_eq!(
        texts,
        [
            "line 1, column 5: a",
            "line 1, column 5: b",
            "line 2, column 5: a"
        ]
    );
}

#[test]
fn a_flood_of_different_events_is_cut_off_for_its_kind() {
    let (context, sink) = collecting(EventPolicy::default());
    for i in 0..Context::MAX_DELIVERED + 7 {
        context
            .report(missing(&i.to_string()))
            .expect("test: goes on");
    }
    let image = Event::new(IMAGE, Severity::Error, "damaged").with_param("uri", "a");
    context.report(image).expect("test: goes on");
    assert_eq!(sink.take().len(), Context::MAX_DELIVERED + 1);
    assert_eq!(context.summary().suppressed(), 7);
}

#[test]
fn a_policy_that_aborts_on_warnings_stops_the_job() {
    let policy = EventPolicy::default()
        .severity("images", Severity::Info)
        .abort_from(Severity::Warning);
    let (context, sink) = collecting(policy);
    let image = Event::new(IMAGE, Severity::Error, "damaged").with_param("uri", "a");
    assert_eq!(context.report(image), Ok(()));
    assert_eq!(context.checkpoint(), Ok(()));

    let reason = StopReason::AbortedByEvent(GLYPH);
    assert_eq!(context.report(missing("a")), Err(reason));
    assert_eq!(context.checkpoint(), Err(reason));
    assert_eq!(context.charge(Resource::Pages, 1), Err(reason));

    let severities: Vec<_> = sink.take().iter().map(|e| e.severity).collect();
    assert_eq!(severities, [Severity::Info, Severity::Warning]);
}

#[test]
fn a_fatal_event_stops_the_job_by_default() {
    let (context, sink) = collecting(EventPolicy::default());
    let error = |severity| Event::new(IMAGE, severity, "damaged").with_param("uri", "a");
    assert_eq!(context.report(error(Severity::Error)), Ok(()));
    assert_eq!(
        context.report(error(Severity::Fatal)),
        Err(StopReason::AbortedByEvent(IMAGE))
    );
    assert_eq!(sink.take().len(), 2, "not suppressed as a repeat");
}

#[test]
fn a_receiver_can_abort_and_the_others_still_get_the_event() {
    struct Abort;
    impl EventSink for Abort {
        fn on_event(&self, _: &Event) -> Action {
            Action::Abort
        }
    }
    let collected = Arc::new(CollectSink::default());
    let tee = TeeSink::new(vec![Arc::new(Abort), collected.clone()]);
    let context = Context::builder()
        .sink(Arc::new(tee))
        .build()
        .expect("test: context");
    assert_eq!(
        context.report(missing("a")),
        Err(StopReason::AbortedByEvent(GLYPH))
    );
    assert_eq!(collected.take(), [missing("a")]);
}

#[test]
fn a_receiver_can_use_the_context() {
    #[derive(Default)]
    struct Nested(OnceLock<Context>, AtomicU64);
    impl EventSink for Nested {
        fn on_event(&self, event: &Event) -> Action {
            self.1.fetch_add(1, Ordering::Relaxed);
            if event.id == GLYPH {
                let context = self.0.get().expect("test: context is set");
                let image = Event::new(IMAGE, Severity::Info, "nested");
                context.report(image).expect("test: goes on");
            }
            Action::Continue
        }
    }
    let sink = Arc::new(Nested::default());
    let context = Context::builder()
        .sink(sink.clone())
        .build()
        .expect("test: context");
    assert!(sink.0.set(context.clone()).is_ok());
    assert_eq!(context.report(missing("a")), Ok(()));
    assert_eq!(sink.1.load(Ordering::Relaxed), 2);
}
