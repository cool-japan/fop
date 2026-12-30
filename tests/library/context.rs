use super::*;
use fop::{
    Action, CancelToken, Clock, ErrorKind, Event, EventSink, Format, Limits, Severity, StopReason,
};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[test]
fn limits() {
    let fo = two_pages();
    let small = Limits::default;
    for (limits, code) in [
        (small().with_max_input_bytes(Some(10)), "input-bytes"),
        (small().with_max_pages(Some(1)), "pages"),
        (small().with_max_output_bytes(Some(500)), "output-bytes"),
    ] {
        let context = Context::new().with_limits(limits);
        let error = convert(Input::text(&fo), Format::Pdf, &context).expect_err("test: limit");
        assert_eq!((error.kind(), error.code()), (ErrorKind::Limit, Some(code)));
    }
}

#[cfg(feature = "xslt")]
#[test]
fn the_memory_of_a_stylesheet_is_limited() {
    let sheet = "<xsl:stylesheet version=\"3.0\" \
                 xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\"><xsl:template match=\"/\">\
                 <xsl:value-of select=\"string-join((1 to 1000000) ! '0123456789')\"/>\
                 </xsl:template></xsl:stylesheet>";
    let limits = Limits::default().with_max_stylesheet_memory(Some(5_000_000));
    let context = Context::new().with_limits(limits);
    let input = Input::text("<a/>").with_stylesheet(fop::Stylesheet::text(sheet));
    let error = convert(input, Format::Pdf, &context).expect_err("test: limit");
    assert_eq!(error.kind(), ErrorKind::Limit);
    assert_eq!(error.code(), Some("stylesheet-memory"));
    assert!(error.explain().contains("(maximum 5000000)"));
}

/// Every look at it is a second later.
struct Ticks(AtomicU64);

impl Clock for Ticks {
    fn now(&self) -> Duration {
        Duration::from_secs(self.0.fetch_add(1, Ordering::Relaxed))
    }
}

#[test]
fn a_timeout() {
    let clock = Arc::new(Ticks(AtomicU64::new(0)));
    let context = Context::new()
        .with_clock(clock)
        .with_timeout(Some(Duration::from_secs(1)));
    let fo = two_pages();
    let error = convert(Input::text(&fo), Format::Pdf, &context).expect_err("test: too late");
    assert_eq!(error.kind(), ErrorKind::Timeout);
    assert_eq!(error.stop_reason(), Some(StopReason::DeadlineExceeded));
    let context = context.with_timeout(None);
    assert!(convert(Input::text(&fo), Format::Pdf, &context).is_ok());
}

#[test]
fn cancelling() {
    let token = CancelToken::default();
    let context = Context::new().with_cancel_token(token.clone());
    let fo = two_pages();
    let mut pages = 0;
    let mut add = |_, _| {
        pages += 1;
        token.cancel();
        Ok(())
    };
    let output = Output::to_pages(Format::Svg, &mut add);
    let error = process(Input::text(&fo), output, &context).expect_err("test: cancelled");
    assert_eq!((error.kind(), pages), (ErrorKind::Cancelled, 1));
}

#[derive(Default)]
struct Receiver {
    events: Mutex<Vec<Event>>,
    ends: bool,
}

impl EventSink for Receiver {
    fn on_event(&self, event: &Event) -> Action {
        self.events.lock().expect("test: lock").push(event.clone());
        if self.ends {
            Action::Abort
        } else {
            Action::Continue
        }
    }
}

#[test]
fn events_reach_the_receiver_and_the_report() {
    let fo = document("<fo:block colour=\"red\">A</fo:block>");
    let receiver = Arc::new(Receiver::default());
    let context = Context::new().with_event_receiver(Arc::clone(&receiver) as _);
    let (_, report) = convert(Input::text(&fo), Format::Pdf, &context).expect("test: PDF");
    assert_eq!(ids(&report), ["fo.unknown-property"]);
    let event = &report.events[0];
    assert_eq!(event.severity, Severity::Warning);
    assert_eq!(event.location.map(|place| place.line), Some(5));
    assert_eq!(*receiver.events.lock().expect("test: lock"), report.events);

    // The receiver, or the severity, can end it.
    let ends = Receiver {
        ends: true,
        ..Receiver::default()
    };
    for context in [
        Context::new().with_event_receiver(Arc::new(ends)),
        Context::new().with_abort_on(Severity::Warning),
        Context::new().with_severity("fo", Severity::Fatal),
        Context::new().with_strict_validation(true),
    ] {
        let error = convert(Input::text(&fo), Format::Pdf, &context).expect_err("test: ended");
        assert_eq!(error.kind(), ErrorKind::Event);
        assert_eq!(error.code(), Some("fo.unknown-property"));
    }
    let context = Context::new().with_severity("fo.unknown-property", Severity::Info);
    let context = context.with_abort_on(Severity::Warning);
    let (_, report) = convert(Input::text(&fo), Format::Pdf, &context).expect("test: PDF");
    assert_eq!(report.events[0].severity, Severity::Info);
}

/// Fonts are read once, and their problems are reported once.
#[test]
fn fonts_are_kept() {
    struct Count(AtomicUsize);
    impl EventSink for Count {
        fn on_event(&self, event: &Event) -> Action {
            assert_eq!(event.id.as_str(), "fonts.unreadable");
            self.0.fetch_add(1, Ordering::Relaxed);
            Action::Continue
        }
    }
    let count = Arc::new(Count(AtomicUsize::new(0)));
    let context = Context::new()
        .with_font_bytes(&b"no font"[..])
        .with_event_receiver(Arc::clone(&count) as _);
    let first = context.load_fonts(Format::Pdf).expect("test: fonts");
    let fo = two_pages();
    for format in [Format::Pdf, Format::Svg] {
        convert(Input::text(&fo), format, &context.clone()).expect("test: converted");
    }
    let last = context.load_fonts(Format::Pdf).expect("test: fonts");
    assert!(Arc::ptr_eq(&first, &last));
    assert_eq!(count.0.load(Ordering::Relaxed), 1);
}

/// A setting of the configuration file is weaker than the option.
#[test]
fn a_configuration_file() {
    let directory = directory();
    let file = write(
        &directory,
        "fop.xconf",
        "<fop version=\"1.0\"><renderers><renderer mime=\"application/pdf\">\
         <version>1.5</version></renderer></renderers></fop>",
    );
    let context = Context::new().with_configuration_file(file);
    let fo = two_pages();
    let (pdf, _) = convert(Input::text(&fo), Format::Pdf, &context).expect("test: PDF");
    assert!(pdf.starts_with(b"%PDF-1.5"));
    let options = fop::PdfOptions {
        version: Some(fop::PdfVersion::V1_7),
        ..fop::PdfOptions::default()
    };
    let (pdf, _) = convert(Input::text(&fo), options, &context).expect("test: PDF");
    assert!(pdf.starts_with(b"%PDF-1.7"));
}

/// Everything that a configuration in memory names comes from the resolver.
#[test]
fn a_configuration_in_memory() {
    let uri = |text: &str| fop_resources::Uri::parse(text).expect("test: URI");
    let configuration = "<fop><renderers><renderer mime=\"application/pdf\"><fonts>\
         <font embed-url=\"../fonts/none.ttf\"/><font embed-url=\"../fonts/bad.ttf\"/>\
         <font embed-url=\"../fonts/long.ttf\"/></fonts>\
         <version>1.5</version></renderer></renderers></fop>";
    let mut resolver = fop_resources::MemoryResolver::new();
    resolver.insert(&uri("app:/fonts/bad.ttf"), &b"no font"[..]);
    resolver.insert(&uri("app:/fonts/long.ttf"), &[0; 1001][..]);
    let limits = fop::Limits::default().with_max_resource_bytes(Some(1000));
    let context = Context::new()
        .with_limits(limits)
        .with_configuration_text("mine", configuration.as_bytes(), uri("app:/conf/fop.xconf"))
        .with_resolver(Arc::new(resolver));
    let (pdf, report) =
        convert(Input::text(two_pages()), Format::Pdf, &context).expect("test: PDF");
    assert!(pdf.starts_with(b"%PDF-1.5"));
    let messages: Vec<_> = report.events.iter().map(|event| &event.message).collect();
    assert_eq!(messages.len(), 3, "{messages:?}");
    for (message, part) in messages.into_iter().zip([
        "names no file: ../fonts/none.ttf",
        "names ../fonts/long.ttf, which cannot be used: the resource has more than 1000 bytes",
        "cannot use the font app:/fonts/bad.ttf: ",
    ]) {
        assert!(message.contains(part), "{message}");
    }

    let wrong = Context::new().with_configuration_text(
        "mine",
        &b"<fop>\n<target-resolution>x</target-resolution></fop>"[..],
        uri("app:/conf/fop.xconf"),
    );
    let error = convert(Input::text(two_pages()), Format::Pdf, &wrong).expect_err("test: wrong");
    assert_eq!(error.kind(), ErrorKind::Options);
    assert!(error.to_string().contains("mine:2:1"), "{error}");
}

/// The file has the time of the conversion, unless the document has a date of its own.
#[test]
fn the_time_of_the_conversion() {
    let options = fop::PdfOptions {
        // 2001-09-09T01:46:40Z
        produced_at: Some(std::time::UNIX_EPOCH + Duration::from_secs(1_000_000_000)),
        compress: Some(false),
        ..fop::PdfOptions::default()
    };
    let make = || {
        let input = Input::text(two_pages());
        convert(input, options.clone(), &Context::new())
            .expect("test: PDF")
            .0
    };
    let pdf = make();
    let date = b"/CreationDate (D:20010909014640Z)";
    assert!(pdf.windows(date.len()).any(|part| part == date));
    assert_eq!(pdf, make());
}

/// The encryption needs a later version (ISO 32000-1, table 20: `AESV2` is of PDF 1.6). The
/// event says whose version is ignored.
#[test]
fn a_version_that_is_ignored_has_its_origin() {
    let directory = directory();
    let file = write(
        &directory,
        "fop.xconf",
        "<fop version=\"1.0\"><renderers><renderer mime=\"application/pdf\">\
         <version>1.5</version></renderer></renderers></fop>",
    );
    let context = Context::new().with_configuration_file(file);
    let fo = two_pages();
    for (version, origin, message) in [
        (
            None,
            "configuration",
            "so the version 1.5 in the configuration file is ignored",
        ),
        (
            Some(fop::PdfVersion::V1_4),
            "options",
            "so the version 1.4 is ignored",
        ),
    ] {
        let options = fop::PdfOptions {
            version,
            encryption: fop::EncryptionOptions {
                user_password: Some("u".into()),
                algorithm: Some(fop_render::EncryptionAlgorithm::Aes128),
                ..fop::EncryptionOptions::default()
            },
            ..fop::PdfOptions::default()
        };
        let (pdf, report) = convert(Input::text(&fo), options, &context).expect("test: PDF");
        assert!(pdf.starts_with(b"%PDF-1.6"));
        let [event] = &report.events[..] else {
            panic!("{:?}", report.events);
        };
        assert_eq!(event.id, fop::events::VERSION_IGNORED);
        assert_eq!(event.param("origin"), Some(origin));
        assert!(event.message.ends_with(message), "{}", event.message);
    }
}

/// An error is not lost behind 1000 warnings: it is reported, and ends a conversion that has
/// to end at errors.
#[test]
fn an_error_after_many_warnings_is_reported() {
    let mut blocks: String = (0..1003)
        .map(|n| format!("<fo:block odd{n}=\"1\"/>"))
        .collect();
    blocks.push_str("<fo:block><fo:external-graphic/></fo:block>");
    let source = document(&blocks);
    let made = |context: Context| convert(Input::text(&source), Format::Text, &context);
    let (_, report) = made(Context::new()).expect("test: text");
    let last: Vec<_> = report.events[1000..]
        .iter()
        .map(|e| e.id.as_str())
        .collect();
    assert_eq!(last, ["fo.missing-property", "fo.problems-omitted"]);
    let error = made(Context::new().with_abort_on(Severity::Error)).expect_err("test: stopped");
    assert_eq!(error.code(), Some("fo.missing-property"));
}

/// Only 1000 problems of a document are kept; that there are more is an event, too.
#[test]
fn problems_that_are_not_listed_are_counted() {
    let blocks: String = (0..1003)
        .map(|n| format!("<fo:block odd{n}=\"1\"/>"))
        .collect();
    let (_, report) = convert(
        Input::text(document(&blocks)),
        Format::Text,
        &Context::new(),
    )
    .expect("test: text");
    assert_eq!(report.events.len(), 1001);
    let last = report.events.last().expect("test: an event");
    assert_eq!(last.id, fop::events::PROBLEMS_OMITTED);
    assert_eq!(last.param("count"), Some("3"));
}
