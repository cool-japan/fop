//! Several jobs of one process at the same time: each has its own limits, deadline, token and
//! events, although all of them use the fonts of one engine

use fop_context::{CancelToken, Clock, CollectSink, ContextBuilder, Limits, Resource, StopReason};
use fop_render::job::{convert, Document, Format};
use fop_render::Engine;
use fop_types::FopError;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Barrier};
use std::time::Duration;

/// `pages` pages with a text, and a property that does not exist
fn document(name: &str, pages: usize) -> String {
    let page = format!(r#"<fo:block break-before="page" {name}="1">{name}</fo:block>"#);
    format!(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"><fo:layout-master-set>
        <fo:simple-page-master master-name="p" page-width="200pt" page-height="100pt">
        <fo:region-body/></fo:simple-page-master></fo:layout-master-set>
        <fo:page-sequence master-reference="p"><fo:flow flow-name="xsl-region-body">{}</fo:flow>
        </fo:page-sequence></fo:root>"#,
        page.repeat(pages)
    )
}

/// One second later at each look
#[derive(Default)]
struct Ticking(AtomicU64);

impl Clock for Ticking {
    fn now(&self) -> Duration {
        Duration::from_secs(self.0.fetch_add(1, Ordering::Relaxed))
    }
}

/// What is special about a job, and why it stops
type Kind = (
    &'static str,
    fn(ContextBuilder) -> ContextBuilder,
    Option<StopReason>,
);

const PAGES: usize = 40;

const KINDS: [Kind; 5] = [
    ("free", |context| context, None),
    (
        "short",
        |context| context.limits(Limits::default().with_max_pages(Some(PAGES as u64 - 1))),
        Some(StopReason::LimitExceeded {
            resource: Resource::Pages,
            maximum: PAGES as u64 - 1,
        }),
    ),
    (
        "small",
        |context| context.limits(Limits::default().with_max_output_bytes(Some(1000))),
        Some(StopReason::LimitExceeded {
            resource: Resource::OutputBytes,
            maximum: 1000,
        }),
    ),
    (
        "late",
        |context| {
            // It is looked at for every page, so that this ends in the middle.
            let context = context.clock(Arc::new(Ticking::default()));
            context.deadline(Duration::from_secs(20))
        },
        Some(StopReason::DeadlineExceeded),
    ),
    (
        "cancelled",
        |context| {
            let token = CancelToken::default();
            token.cancel();
            context.cancel_token(token)
        },
        Some(StopReason::Cancelled),
    ),
];

/// The result of a job, and its messages
fn job(engine: &Engine, (name, context, _): &Kind) -> (Result<Vec<u8>, FopError>, Vec<String>) {
    let events = Arc::new(CollectSink::default());
    let document = document(name, PAGES);
    let made = convert(
        engine,
        context(engine.context()),
        events.clone(),
        Document::Text(&document),
        None,
        (Format::Svg, Vec::new()),
    );
    let messages = events.take().into_iter().map(|event| event.message);
    (made, messages.collect())
}

#[test]
fn jobs_do_not_know_of_each_other() {
    const EACH: usize = 4;
    let engine = Engine::default();
    let alone: Vec<_> = KINDS.iter().map(|kind| job(&engine, kind)).collect();
    for ((name, _, reason), (made, messages)) in KINDS.iter().zip(&alone) {
        match (made, reason) {
            (Ok(svg), None) => assert!(svg.starts_with(b"<?xml"), "{name}"),
            (Err(FopError::Stopped(found)), Some(reason)) => assert_eq!(found, reason, "{name}"),
            _ => panic!("{name}: {:?}", made.as_ref().map(Vec::len)),
        }
        if *name != "cancelled" {
            let about = |message: &&String| message.contains(name);
            assert_eq!(messages.iter().filter(about).count(), 1, "{messages:?}");
        }
    }
    let barrier = Barrier::new(KINDS.len() * EACH);
    std::thread::scope(|scope| {
        let jobs = (0..EACH).flat_map(|_| KINDS.iter().zip(&alone));
        for (kind, (made, messages)) in jobs {
            let (engine, barrier) = (&engine, &barrier);
            scope.spawn(move || {
                barrier.wait();
                for _ in 0..5 {
                    let (now, all) = job(engine, kind);
                    let text = |made: &Result<Vec<u8>, FopError>| match made {
                        Ok(svg) => Ok(svg.clone()),
                        Err(error) => Err(error.to_string()),
                    };
                    assert!(text(&now) == text(made), "{}: {:?}", kind.0, now.err());
                    assert_eq!(&all, messages);
                }
            });
        }
    });
}

/// Nothing stops a filter of an SVG image once it has begun, so that it does not begin if the
/// time that is left is not enough for it.
#[test]
fn a_filter_does_not_begin_shortly_before_the_deadline() {
    struct Standing;
    impl Clock for Standing {
        fn now(&self) -> Duration {
            Duration::ZERO
        }
    }
    let picture = r##"<fo:block><fo:instream-foreign-object><svg xmlns="http://www.w3.org/2000/svg"
        width="200" height="80"><filter id="f"><feGaussianBlur stdDeviation="2"/></filter>
        <rect width="150" height="70" filter="url(#f)"/></svg></fo:instream-foreign-object>
        </fo:block></fo:flow>"##;
    let document = document("x", 1).replace("</fo:flow>", picture);
    let engine = Engine::default();
    let run = |time: Duration| {
        let context = engine.context().clock(Arc::new(Standing)).deadline(time);
        let events = Arc::new(CollectSink::default());
        let output = (Format::Pdf, Vec::new());
        convert(
            &engine,
            context,
            events,
            Document::Text(&document),
            None,
            output,
        )
    };
    assert!(run(Duration::from_secs(1)).is_ok());
    // More than 100,000 pixels, each for more than a nanosecond
    assert!(matches!(
        run(Duration::from_micros(100)),
        Err(FopError::Stopped(StopReason::DeadlineExceeded))
    ));
}
