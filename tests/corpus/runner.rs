//! Finds corpus documents, converts them and judges the results.

use crate::expect::{self, evaluate, Check, Failure, Kind, Outcome};
use crate::support::pipeline::convert;
use crate::support::probe::Probe;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// A document that needs longer than this is treated as hanging.
const TIME_LIMIT: Duration = Duration::from_secs(120);

const INPUT: &str = "FOP_CORPUS_INPUT";
const OUTPUT: &str = "FOP_CORPUS_OUTPUT";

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

/// Convert the file at `input` in a child process.
pub fn convert_file(input: &Path) -> Result<Vec<u8>, Failure> {
    let directory = tempfile::tempdir().expect("test: temporary directory");
    let output = directory.path().join("out.pdf");
    let log = directory.path().join("log.txt");
    let log_file = std::fs::File::create(&log).expect("test: log file");
    let executable = std::env::current_exe().expect("test: own path");
    let mut child = Command::new(executable)
        .args(["--exact", "--ignored", "--nocapture", "--test-threads=1"])
        .arg("runner::convert_in_child_process")
        .env(INPUT, input)
        .env(OUTPUT, &output)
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
        let path = corpus_dir().join(format!("{id}.fo"));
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
}

/// The result of judging one document.
#[derive(Debug, Default)]
pub struct Report {
    pub text: String,
    /// Checks whose outcome does not agree with the expectation file.
    pub problems: usize,
}

/// Judge every check. A failure without a finding id is a problem, and so is a
/// known failure that passes: its mark has to be removed.
pub fn judge(id: &str, fo: &str, checks: &[Check], converted: &Result<Probe, Failure>) -> Report {
    let mut report = Report::default();
    let mut lines = String::new();
    let mut tally = [0usize; 3];
    for check in checks {
        let outcome = evaluate(&check.kind, fo, converted);
        let ids = check.known_failure.join(", ");
        // A mark stands for a document FOP cannot convert, not for a file that
        // the harness or any other reader rejects.
        let unreadable = matches!(
            (&check.kind, converted),
            (Kind::Output { .. }, Err(Failure::Unreadable(_)))
        );
        let known = !check.known_failure.is_empty() && !unreadable;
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
    let converted = case.convert();
    let report = judge(&case.id, &case.fo, &case.checks, &converted);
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
