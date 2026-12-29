//! Finds corpus documents, converts them and judges the results.

use crate::expect::{self, evaluate, Check, Failure, Kind, Outcome};
use crate::support::probe::Probe;
use crate::widths::build_font::FontBuilder;
use fop_context::Context;
use fop_core::{FoTree, FoTreeBuilder};
use fop_fonts::{FontPolicy, FontSet, FontSetBuilder, StandardFonts};
use fop_layout::area::page::PageSink;
use fop_render::{Conversion, PdfRenderer};
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// A document that needs longer than this is treated as hanging.
const TIME_LIMIT: Duration = Duration::from_secs(120);

const INPUT: &str = "FOP_CORPUS_INPUT";
const OUTPUT: &str = "FOP_CORPUS_OUTPUT";
/// The path of a `fop` program that converts the documents instead of the library
const PROGRAM: &str = "FOP_CORPUS_PROGRAM";

pub fn corpus_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus")
}

/// `family/name` of every document on disk, sorted.
pub fn documents() -> Vec<String> {
    let mut found = Vec::new();
    for family in std::fs::read_dir(corpus_dir()).expect("test: corpus directory") {
        let family = family.expect("test: directory entry").path();
        if !family.is_dir() {
            continue;
        }
        for file in std::fs::read_dir(&family).expect("test: family directory") {
            let file = file.expect("test: directory entry").path();
            if file.extension().is_some_and(|e| e == "fo") {
                let family = family.file_name().expect("test: name").to_string_lossy();
                let name = file.file_stem().expect("test: name").to_string_lossy();
                found.push(format!("{family}/{name}"));
            }
        }
    }
    found.sort();
    found
}

/// A font with the ideographs and kana of a document
fn wide_font(fo: &str) -> Option<Vec<u8>> {
    let is_wide = |c: &char| matches!(c, '\u{3000}'..='\u{9FFF}' | '\u{FF00}'..='\u{FF60}');
    let wide: String = fo.chars().filter(is_wide).collect();
    let font = || FontBuilder::new("Wide").chars(&wide, 1000).build();
    (!wide.is_empty()).then(font)
}

/// The conversion of a document with the standard fonts and, if it has any ideographs or
/// kana, a font with these characters, each 1 em wide. It stands for the one that a
/// computer has for Japanese; the document does not name it.
pub fn conversion_of(fo: &str) -> Conversion {
    let fonts = match wide_font(fo) {
        None => FontSet::standard_only(),
        Some(font) => {
            let fonts = FontSetBuilder::new().add_bytes(font.into());
            fonts.build(&Context::default()).expect("test: fonts")
        }
    };
    let policy = FontPolicy {
        need_embedding: true,
        standard_fonts: StandardFonts::ByName,
    };
    fop_render::Engine::new(fonts).conversion(Context::default(), policy)
}

/// The PDF file for the pages that `fill` hands over, which are written one by one
pub fn write(
    fo: &FoTree,
    conversion: &Conversion,
    fill: impl FnOnce(&mut dyn PageSink) -> fop_types::Result<()>,
) -> Result<Vec<u8>, String> {
    let renderer = PdfRenderer::for_conversion(conversion);
    let sink = renderer.stream(renderer.document(fo), fo, Vec::new());
    let mut sink = sink.map_err(|e| format!("render: {e}"))?;
    fill(&mut sink).map_err(|e| format!("layout: {e}"))?;
    sink.finish().map_err(|e| format!("render: {e}"))
}

pub fn parse(fo: &str) -> Result<FoTree, String> {
    let fo = FoTreeBuilder::new().parse(fo.as_bytes());
    fo.map_err(|e| format!("parse: {e}"))
}

/// The tree of the document `family/name`. There is none for the one document that is nested
/// too deeply and that FOP is allowed to refuse, only for that reason.
pub fn tree_of(name: &str) -> Option<FoTree> {
    match parse(&source_of(name)) {
        Ok(fo) => Some(fo),
        Err(error) if name == "robust/deep-nesting" => {
            assert!(error.contains("nesting depth"), "{error}");
            None
        }
        Err(error) => panic!("test: {name}: {error}"),
    }
}

/// Convert a document to PDF.
pub fn convert(fo: &str) -> Result<Vec<u8>, String> {
    let (conversion, tree) = (conversion_of(fo), parse(fo)?);
    write(&tree, &conversion, |sink| {
        conversion.lay_out(&tree, sink).map(|_| ())
    })
}

/// The text of the document `family/name`
pub fn source_of(name: &str) -> String {
    let path = corpus_dir().join(name).with_extension("fo");
    std::fs::read_to_string(path).expect("test: read document")
}

/// Runs in a child process, so that a stack overflow, an abort or a hang fails
/// one document instead of ending the whole run.
#[test]
#[ignore = "helper process of the corpus runner"]
fn convert_in_child_process() {
    let (Some(input), Some(output)) = (std::env::var_os(INPUT), std::env::var_os(OUTPUT)) else {
        println!("nothing to do: started without {INPUT} and {OUTPUT}");
        return;
    };
    let fo = std::fs::read_to_string(input).expect("test: read document");
    let output = PathBuf::from(output);
    match convert(&fo) {
        Ok(pdf) => std::fs::write(output, pdf).expect("test: write PDF"),
        Err(message) => {
            std::fs::write(output.with_extension("error"), message).expect("test: write error");
        }
    }
}

/// Runs a `fop` program on `input` with the fonts of [`conversion_of`].
fn program_command(program: &OsStr, input: &Path, directory: &Path) -> Command {
    let mut command = Command::new(program);
    command.arg(input).arg(directory.join("out.pdf"));
    command.arg("--no-system-fonts");
    let fo = std::fs::read_to_string(input).expect("test: read document");
    if let Some(font) = wide_font(&fo) {
        let fonts = directory.join("fonts");
        std::fs::create_dir(&fonts).expect("test: directory");
        std::fs::write(fonts.join("wide.ttf"), font).expect("test: write font");
        command.arg("--font-dir").arg(fonts);
    }
    command
}

/// Convert the file at `input` in a child process.
pub fn convert_file(input: &Path) -> Result<Vec<u8>, Failure> {
    let directory = tempfile::tempdir().expect("test: temporary directory");
    let output = directory.path().join("out.pdf");
    let log = directory.path().join("log.txt");
    let log_file = std::fs::File::create(&log).expect("test: log file");
    let mut command = match std::env::var_os(PROGRAM) {
        Some(program) => program_command(&program, input, directory.path()),
        None => {
            let mut command = Command::new(std::env::current_exe().expect("test: own path"));
            command
                .args(["--exact", "--ignored", "--nocapture", "--test-threads=1"])
                .arg("runner::convert_in_child_process")
                .env(INPUT, input)
                .env(OUTPUT, &output);
            command
        }
    };
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(log_file)
        .spawn()
        .expect("test: start child process");
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().expect("test: wait for child process") {
            break status;
        }
        if started.elapsed() > TIME_LIMIT {
            child.kill().expect("test: kill child process");
            child.wait().expect("test: reap child process");
            return Err(Failure::Crashed(format!("no result after {TIME_LIMIT:?}")));
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    if let Ok(pdf) = std::fs::read(&output) {
        return Ok(pdf);
    }
    if let Ok(message) = std::fs::read_to_string(output.with_extension("error")) {
        return Err(Failure::Rejected(message));
    }
    let log = std::fs::read_to_string(&log).unwrap_or_default();
    // Exit code 1 of the program is a regular error.
    if std::env::var_os(PROGRAM).is_some() && status.code() == Some(1) {
        return Err(Failure::Rejected(log));
    }
    let reason = log
        .lines()
        .find(|l| l.contains("panicked") || l.contains("overflow"))
        .unwrap_or("no message");
    Err(Failure::Crashed(format!("{status}, {reason}")))
}

/// A corpus document with its expectations.
pub struct Case {
    pub id: String,
    pub path: PathBuf,
    pub fo: String,
    pub checks: Vec<Check>,
}

impl Case {
    pub fn load(id: &str) -> Result<Self, String> {
        Self::read(id, corpus_dir().join(format!("{id}.fo")))
    }

    /// The document at `path`, with its expectations beside it
    pub fn read(id: &str, path: PathBuf) -> Result<Self, String> {
        let read = |path: &Path| {
            std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
        };
        let fo = read(&path)?;
        let expectations = read(&path.with_extension("expect.toml"))?;
        let checks = expect::parse(&expectations).map_err(|e| format!("{id}.expect.toml: {e}"))?;
        Ok(Self {
            id: id.into(),
            path,
            fo,
            checks,
        })
    }

    pub fn convert(&self) -> Result<Probe, Failure> {
        let pdf = convert_file(&self.path)?;
        Probe::load(&pdf).map_err(Failure::Unreadable)
    }

    /// Convert the document and judge the result.
    pub fn run(&self) -> Report {
        judge(&self.id, &self.fo, &self.checks, &self.convert())
    }
}

/// The result of judging one document.
#[derive(Debug, Default)]
pub struct Report {
    pub text: String,
    /// Checks whose outcome does not agree with the expectation file.
    pub problems: usize,
}

/// Judge every check. A failure without a finding id is a problem, and
/// so is a known failure that passes: its mark has to be removed.
pub fn judge(id: &str, fo: &str, checks: &[Check], converted: &Result<Probe, Failure>) -> Report {
    let mut report = Report::default();
    let mut lines = String::new();
    let mut tally = [0usize; 3];
    for check in checks {
        let outcome = evaluate(&check.kind, fo, converted);
        let marks = &check.known;
        let ids = marks.join(", ");
        // A mark stands for a document FOP cannot convert, not for a file that
        // the harness or any other reader rejects.
        let unreadable = matches!(
            (&check.kind, converted),
            (Kind::Output { .. }, Err(Failure::Unreadable(_)))
        );
        let known = !marks.is_empty() && !unreadable;
        let line = match (outcome, known) {
            (Outcome::Pass, false) => {
                tally[0] += 1;
                continue;
            }
            (Outcome::Pass, true) => {
                report.problems += 1;
                format!(
                    "UNEXPECTED PASS {}: remove known_failure [{ids}]",
                    check.name
                )
            }
            (Outcome::Fail(message), false) => {
                report.problems += 1;
                format!("FAIL {}: {message}", check.name)
            }
            (Outcome::Fail(message), true) => {
                tally[1] += 1;
                format!("known {} [{ids}]: {message}", check.name)
            }
            (Outcome::Blocked, _) => {
                tally[2] += 1;
                format!("blocked {} [{ids}]", check.name)
            }
        };
        let _ = writeln!(lines, "  {line}");
    }
    let [passed, known, blocked] = tally;
    let _ = write!(
        report.text,
        "{id}: {passed} passed, {known} known failures, {blocked} blocked, {} problems\n{lines}",
        report.problems
    );
    report
}

/// Run one document and panic if its outcome differs from the expectations.
pub fn check_document(id: &str) {
    let case = Case::load(id).unwrap_or_else(|e| panic!("{e}"));
    let report = case.run();
    println!("{}", report.text);
    assert_eq!(report.problems, 0, "{}", report.text);
}

/// Whether a check judges the document as a whole rather than one position.
pub fn is_implicit(check: &Check) -> bool {
    matches!(
        check.kind,
        Kind::Output { .. } | Kind::Recall { .. } | Kind::Overprint { .. } | Kind::OnPage
    )
}
