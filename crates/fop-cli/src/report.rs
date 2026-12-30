//! Messages for people and reports for programs.
//!
//! stdout belongs to the document. Everything meant for people (banner,
//! progress, statistics, warnings, errors) goes to stderr. Only a report that
//! was asked for as JSON goes to stdout, unless the document is written there.

use console::style;
use fop_context::Event;
use indicatif::{ProgressBar, ProgressStyle};
use log::{LevelFilter, Log};
use serde_json::{json, Map, Value};
use std::fmt::Display;
use std::io::{self, IsTerminal, Write};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// Print a line on stderr. Unlike `eprintln!`, a closed stderr is no reason to
/// panic: the conversion itself can still succeed.
pub fn message(line: impl Display) {
    let _ = writeln!(io::stderr().lock(), "{line}");
}

/// Print a line on stdout, for output that is not a document.
pub fn result(line: impl Display) {
    let _ = writeln!(io::stdout().lock(), "{line}");
}

static WARNINGS: AtomicUsize = AtomicUsize::new(0);

/// Number of warnings that were logged so far.
pub fn warning_count() -> usize {
    WARNINGS.load(Ordering::Relaxed)
}

/// Passes messages on to `env_logger` and counts the warnings.
struct CountingLogger(env_logger::Logger);

impl Log for CountingLogger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Warn || self.0.enabled(metadata)
    }

    fn log(&self, record: &log::Record) {
        if record.target() == PARSER {
            if let Some(held) = &mut *held() {
                held.push(record.args().to_string());
                return;
            }
        }
        if record.level() == log::Level::Warn && !is_said_otherwise(record.target()) {
            WARNINGS.fetch_add(1, Ordering::Relaxed);
        }
        self.0.log(record);
    }

    fn flush(&self) {
        self.0.flush();
    }
}

/// Whether the warnings of a part of the program are only details for its developers, because
/// events say the same about the document: the reader of SVG and that of PDF.
fn is_said_otherwise(target: &str) -> bool {
    ["usvg", "fop_pdf_renderer"]
        .iter()
        .any(|part| target.starts_with(part))
}

/// The parser writes its warnings to the log under this name, and returns them with
/// the document if there is one.
const PARSER: &str = "fop_types::diagnostics";

/// Warnings of the parser that are not shown yet, while it is running.
static HELD: Mutex<Option<Vec<String>>> = Mutex::new(None);

fn held() -> MutexGuard<'static, Option<Vec<String>>> {
    HELD.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Holds back what the parser writes to the log, because it is reported as events
/// afterwards. If the parser fails, nobody gets its warnings, and dropping this
/// shows them.
pub struct ParserMessages(());

pub fn hold_parser_messages() -> ParserMessages {
    *held() = Some(Vec::new());
    ParserMessages(())
}

impl ParserMessages {
    /// Drop the first messages, which somebody else shows.
    pub fn replace(self, count: usize) {
        if let Some(held) = &mut *held() {
            held.drain(..count.min(held.len()));
        }
    }
}

impl Drop for ParserMessages {
    fn drop(&mut self) {
        // The lock has to end before the log needs it.
        let messages = held().take();
        for message in messages.into_iter().flatten() {
            log::warn!("{message}");
        }
    }
}

/// How much to tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verbosity {
    Quiet,
    Normal,
    Verbose,
    Debug,
}

impl Verbosity {
    fn default_filter(self) -> &'static str {
        match self {
            // Warnings are about the document, so --quiet does not hide them.
            // Of those that `is_said_otherwise` is about, there are events.
            Self::Quiet | Self::Normal => "warn,usvg=error,fop_pdf_renderer=error",
            Self::Verbose => "info",
            Self::Debug => "debug",
        }
    }
}

/// Send log messages to stderr. `RUST_LOG` takes precedence over the options.
pub fn init_logging(verbosity: Verbosity) {
    let env = env_logger::Env::default().default_filter_or(verbosity.default_filter());
    let logger = env_logger::Builder::from_env(env)
        .format_timestamp(None)
        .format_module_path(false)
        .build();
    // Warnings are counted even if RUST_LOG hides them.
    let level = logger.filter().max(LevelFilter::Warn);
    if log::set_boxed_logger(Box::new(CountingLogger(logger))).is_ok() {
        log::set_max_level(level);
    }
}

/// Tells people about the progress of the conversion.
pub struct Reporter {
    quiet: bool,
    progress: bool,
    terminal: bool,
    spinner: Option<ProgressBar>,
}

impl Reporter {
    pub fn new(quiet: bool, no_progress: bool) -> Self {
        Self {
            quiet,
            progress: !quiet && !no_progress,
            terminal: io::stderr().is_terminal(),
            spinner: None,
        }
    }

    pub fn is_quiet(&self) -> bool {
        self.quiet
    }

    /// Print a line unless `--quiet` was given.
    pub fn info(&self, line: impl Display) {
        if !self.quiet {
            message(line);
        }
    }

    pub fn banner(&self) {
        self.info(format_args!(
            "{}",
            style(format!(
                "FOP (Rust) {}: XSL-FO processor",
                env!("CARGO_PKG_VERSION")
            ))
            .for_stderr()
            .cyan()
            .bold()
        ));
    }

    /// Announce a phase of the conversion.
    pub fn start_phase(&mut self, text: &str) {
        if !self.progress || !self.terminal {
            return;
        }
        let spinner = ProgressBar::new_spinner();
        if let Ok(template) = ProgressStyle::default_spinner().template("{spinner:.green} {msg}") {
            spinner.set_style(template);
        }
        spinner.set_message(text.to_string());
        spinner.enable_steady_tick(Duration::from_millis(100));
        self.spinner = Some(spinner);
    }

    /// Report the end of a phase.
    pub fn finish_phase(&mut self, text: &str, duration: Duration) {
        if let Some(spinner) = self.spinner.take() {
            spinner.finish_and_clear();
        }
        if self.progress {
            message(format_args!(
                "{} {text} {}",
                style("✓").for_stderr().green().bold(),
                style(format!("({})", format_duration(duration)))
                    .for_stderr()
                    .dim()
            ));
        }
    }
}

impl Drop for Reporter {
    fn drop(&mut self) {
        if let Some(spinner) = self.spinner.take() {
            spinner.finish_and_clear();
        }
    }
}

/// Outcome of `--validate` and `--validate-only`.
#[derive(Debug, Default)]
pub struct ValidationReport {
    /// `valid`, `warning` or `error`.
    pub status: &'static str,
    pub issues: Vec<String>,
}

/// Numbers for `--stats`.
#[derive(Debug, Default)]
pub struct Stats {
    pub nodes: usize,
    pub areas: usize,
    pub pages: usize,
    pub parse: Duration,
    pub layout: Duration,
    pub render: Duration,
    pub total: Duration,
    /// Unknown if the XSLT processor reads stdin itself.
    pub input_size: Option<u64>,
    pub output_size: u64,
}

impl Stats {
    /// The report for people.
    pub fn to_text(&self) -> String {
        let mut lines = vec![
            "\nStatistics:".to_string(),
            format!("  Parsing:      {}", format_duration(self.parse)),
            format!("  Layout:       {}", format_duration(self.layout)),
            format!("  Rendering:    {}", format_duration(self.render)),
            format!("  Total:        {}", format_duration(self.total)),
            format!("  FO nodes:     {}", self.nodes),
            format!("  Areas:        {}", self.areas),
            format!("  Pages:        {}", self.pages),
            format!("  Warnings:     {}", warning_count()),
        ];
        if let Some(size) = self.input_size {
            lines.push(format!("  Input size:   {}", format_bytes(size)));
        }
        lines.push(format!(
            "  Output size:  {}",
            format_bytes(self.output_size)
        ));
        lines.join("\n")
    }

    fn add_to(&self, report: &mut Map<String, Value>) {
        // Milliseconds always fit into 64 bits.
        let ms = |duration: Duration| duration.as_millis() as u64;
        report.insert(
            "parsing".into(),
            json!({"duration_ms": ms(self.parse), "nodes": self.nodes}),
        );
        report.insert(
            "layout".into(),
            json!({"duration_ms": ms(self.layout), "areas": self.areas}),
        );
        report.insert(
            "rendering".into(),
            json!({"duration_ms": ms(self.render), "pages": self.pages}),
        );
        report.insert(
            "total".into(),
            json!({
                "duration_ms": ms(self.total),
                "input_bytes": self.input_size,
                "output_bytes": self.output_size,
                "warnings": warning_count(),
            }),
        );
    }
}

/// The JSON report of a run: one object, whatever was asked for.
pub fn json_report(
    error: Option<&crate::error::CliError>,
    validation: Option<&ValidationReport>,
    stats: Option<&Stats>,
    events: &[Event],
) -> String {
    let mut report = Map::new();
    report.insert(
        "status".into(),
        json!(if error.is_some() { "error" } else { "success" }),
    );
    report.insert(
        "exit_code".into(),
        json!(error.map_or(0, |e| e.kind.exit_code())),
    );
    if let Some(error) = error {
        report.insert("message".into(), json!(error.message()));
        report.insert("causes".into(), json!(error.causes()));
        report.insert("kind".into(), json!(error.kind_name()));
        // Like the place of an event, the others are there only if they are known.
        let details = &error.details;
        if let Some(code) = &details.code {
            report.insert("code".into(), json!(code));
        }
        if let Some(file) = &details.file {
            report.insert("file".into(), json!(file));
        }
        if let Some(place) = details.place {
            report.insert("line".into(), json!(place.line));
            report.insert("column".into(), json!(place.column));
        }
    }
    if let Some(validation) = validation {
        report.insert(
            "validation".into(),
            json!({"status": validation.status, "issues": validation.issues}),
        );
    }
    report.insert("events".into(), events.iter().map(event_report).collect());
    if let Some(stats) = stats {
        stats.add_to(&mut report);
    }
    format!("{:#}", Value::Object(report))
}

/// What the JSON report says about an event. The place is there only if it is known.
fn event_report(event: &Event) -> Value {
    let mut report = json!({
        "id": event.id.as_str(),
        "severity": event.severity.to_string(),
        "message": event.message,
        "params": event
            .params
            .iter()
            .map(|(name, value)| ((*name).to_string(), json!(value)))
            .collect::<Map<_, _>>(),
    });
    if let Some(place) = event.location {
        report["line"] = json!(place.line);
        report["column"] = json!(place.column);
    }
    report
}

/// Format a duration for people.
pub fn format_duration(duration: Duration) -> String {
    let millis = duration.as_millis();
    if millis < 1000 {
        format!("{millis}ms")
    } else if millis < 60_000 {
        format!("{:.2}s", duration.as_secs_f64())
    } else {
        let seconds = duration.as_secs();
        format!("{}m {}s", seconds / 60, seconds % 60)
    }
}

/// Format a number of bytes for people.
pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 3] = ["KB", "MB", "GB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.2} {}", UNITS[unit])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::CliError;
    use fop_context::{EventId, Location, Severity};

    #[test]
    fn durations() {
        for (millis, text) in [
            (100, "100ms"),
            (999, "999ms"),
            (1000, "1.00s"),
            (1500, "1.50s"),
            (65_000, "1m 5s"),
            (125_000, "2m 5s"),
        ] {
            assert_eq!(format_duration(Duration::from_millis(millis)), text);
        }
    }

    #[test]
    fn sizes() {
        for (bytes, text) in [
            (0, "0 B"),
            (512, "512 B"),
            (1536, "1.50 KB"),
            (1_572_864, "1.50 MB"),
            (1_610_612_736, "1.50 GB"),
            (1 << 42, "4096.00 GB"),
        ] {
            assert_eq!(format_bytes(bytes), text);
        }
    }

    #[test]
    fn json_reports() {
        let stats = Stats {
            nodes: 7,
            pages: 2,
            input_size: Some(10),
            ..Stats::default()
        };
        let validation = ValidationReport {
            status: "valid",
            issues: vec![],
        };
        let report: Value =
            serde_json::from_str(&json_report(None, Some(&validation), Some(&stats), &[]))
                .expect("must be JSON");
        assert_eq!(report["status"], "success");
        assert_eq!(report["exit_code"], 0);
        assert_eq!(report["validation"]["status"], "valid");
        assert_eq!(report["parsing"]["nodes"], 7);
        assert_eq!(report["rendering"]["pages"], 2);
        assert_eq!(report["total"]["input_bytes"], 10);

        let error = CliError::validation("say \"no\"");
        let event = Event::new(EventId::new("a.b"), Severity::Error, "gone")
            .with_param("path", "x.png")
            .at(Location::new(3, 4));
        let report: Value = serde_json::from_str(&json_report(Some(&error), None, None, &[event]))
            .expect("must be JSON");
        assert_eq!(report["status"], "error");
        assert_eq!(report["exit_code"], 3);
        assert_eq!(report["message"], "say \"no\"");
        assert_eq!(report["kind"], "validation");
        for unknown in ["code", "file", "line", "column"] {
            assert_eq!(report.get(unknown), None, "{unknown}");
        }
        assert_eq!(
            report["events"],
            json!([{"id": "a.b", "severity": "error", "message": "gone",
                    "params": {"path": "x.png"}, "line": 3, "column": 4}])
        );
    }
}
