//! `LogSink` in a program of its own, because there is one logger per process.

use fop_context::{Context, Event, EventId, Location, Severity};
use std::sync::Mutex;

struct Lines(Mutex<Vec<String>>);

impl log::Log for Lines {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }
    fn log(&self, record: &log::Record<'_>) {
        let line = format!("{} {}", record.level(), record.args());
        self.0.lock().expect("test: lock").push(line);
    }
    fn flush(&self) {}
}

static LINES: Lines = Lines(Mutex::new(Vec::new()));

#[test]
fn events_are_logged_by_default_and_paths_only_if_they_are_parameters() {
    log::set_logger(&LINES).expect("test: the only logger");
    log::set_max_level(log::LevelFilter::Trace);
    let context = Context::default();
    let events = [
        Event::new(EventId::new("a.info"), Severity::Info, "one"),
        Event::new(EventId::new("a.warning"), Severity::Warning, "two").at(Location::new(3, 7)),
        Event::new(EventId::new("a.error"), Severity::Error, "three")
            .with_param("family", "Example")
            .with_param("path", "fonts/a.ttf"),
    ];
    for event in events {
        context.report(event).expect("test: goes on");
    }
    assert_eq!(
        *LINES.0.lock().expect("test: lock"),
        [
            "INFO one [a.info]",
            "WARN line 3, column 7: two [a.warning]",
            "ERROR three (fonts/a.ttf) [a.error]",
        ]
    );
}
