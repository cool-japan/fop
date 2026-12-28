//! Finds corpus documents, converts them and judges the results.

use crate::expect::{self, evaluate, Check, Engine, Failure, Kind, Outcome};
use crate::support::probe::Probe;
use crate::widths::build_font::FontBuilder;
use fop_context::Context;
use fop_core::{FoTree, FoTreeBuilder};
use fop_fonts::{FontPolicy, FontSession, FontSet, FontSetBuilder, StandardFonts};
use fop_layout::flow::compat::AreaTreeSink;
use fop_layout::flow::DocumentLayout;
use fop_layout::{AreaTree, LayoutEngine, Services};
use fop_render::{Conversion, PdfRenderer};
use fop_resources::{AccessPolicy, ImageStore, ImageStoreOptions, PolicyResolver};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// A document that needs longer than this is treated as hanging.
const TIME_LIMIT: Duration = Duration::from_secs(120);

const INPUT: &str = "FOP_CORPUS_INPUT";
const OUTPUT: &str = "FOP_CORPUS_OUTPUT";
/// `new` for the new engine
const ENGINE: &str = "FOP_CORPUS_ENGINE";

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

/// Call `work` with the services of a job that can use what the shipped engine can:
/// the standard fonts by their names, and images in the document itself.
pub fn with_services<T>(work: impl FnOnce(Services<'_>) -> T) -> T {
    let policy = FontPolicy {
        need_embedding: false,
        standard_fonts: StandardFonts::ByName,
    };
    let resolver = PolicyResolver::new(&AccessPolicy::deny_all(), []);
    let resolver = Arc::new(resolver.expect("test: a policy without directories"));
    work(Services {
        ctx: &Context::default(),
        fonts: &FontSession::new(FontSet::standard_only(), policy),
        images: &ImageStore::new(resolver, ImageStoreOptions::default()),
        base: None,
    })
}

/// Paint an area tree of the document `fo`.
pub fn paint(tree: &AreaTree, fo: &FoTree) -> Result<Vec<u8>, String> {
    PdfRenderer::new()
        .render_with_fo(tree, fo)
        .and_then(|document| document.to_bytes())
        .map_err(|e| format!("render: {e}"))
}

/// The areas of the new engine
fn lay_out_new(fo: &FoTree, services: Services<'_>) -> Result<AreaTree, String> {
    let mut sink = AreaTreeSink::new(fo, services);
    let done = DocumentLayout::new(fo, services).run(&mut sink);
    done.and_then(|_| sink.finish())
        .map_err(|e| format!("layout: {e}"))
}

fn parse(fo: &str) -> Result<FoTree, String> {
    let fo = FoTreeBuilder::new().parse(fo.as_bytes());
    fo.map_err(|e| format!("parse: {e}"))
}

/// The conversion of a document with the standard fonts and, if it has any ideographs or
/// kana, a font with these characters, each 1 em wide. It stands for the one that a
/// computer has for Japanese; the document does not name it.
fn conversion_of(fo: &str) -> Conversion {
    let is_wide = |c: &char| matches!(c, '\u{3000}'..='\u{9FFF}' | '\u{FF00}'..='\u{FF60}');
    let wide: String = fo.chars().filter(is_wide).collect();
    let fonts = if wide.is_empty() {
        FontSet::standard_only()
    } else {
        let font = FontBuilder::new("Wide").chars(&wide, 1000).build();
        let fonts = FontSetBuilder::new().add_bytes(font.into());
        fonts.build(&Context::default()).expect("test: fonts")
    };
    let policy = FontPolicy {
        need_embedding: true,
        standard_fonts: StandardFonts::ByName,
    };
    fop_render::Engine::new(fonts).conversion(Context::default(), policy)
}

/// Convert a document to PDF.
pub fn convert(fo: &str, engine: Engine) -> Result<Vec<u8>, String> {
    let conversion = conversion_of(fo);
    let tree = match engine {
        Engine::Shipped => shipped_with(fo, conversion.services()),
        Engine::New => convert_new_with(fo, conversion.services()),
    };
    PdfRenderer::for_conversion(&conversion)
        .render_with_fo(&tree?, &parse(fo)?)
        .and_then(|document| document.to_bytes())
        .map_err(|e| format!("render: {e}"))
}

/// The areas of the new engine for a document
pub fn convert_new_with(fo: &str, services: Services<'_>) -> Result<AreaTree, String> {
    lay_out_new(&parse(fo)?, services)
}

/// The areas of the shipped engine for a document
pub fn shipped_with(fo: &str, services: Services<'_>) -> Result<AreaTree, String> {
    let tree = LayoutEngine::with_services(services).layout(&parse(fo)?);
    tree.map_err(|e| format!("layout: {e}"))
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
    let result = match std::env::var(ENGINE).as_deref() {
        Ok("new") => convert(&fo, Engine::New),
        Ok("shipped") => convert(&fo, Engine::Shipped),
        other => panic!("test: no such engine: {other:?}"),
    };
    match result {
        Ok(pdf) => std::fs::write(output, pdf).expect("test: write PDF"),
        Err(message) => {
            std::fs::write(output.with_extension("error"), message).expect("test: write error");
        }
    }
}

/// Convert the file at `input` with one of the engines in a child process.
pub fn convert_file(input: &Path, engine: Engine) -> Result<Vec<u8>, Failure> {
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
        .env(
            ENGINE,
            match engine {
                Engine::Shipped => "shipped",
                Engine::New => "new",
            },
        )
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
    pub new_engine: bool,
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
        let expectations =
            expect::parse(&expectations).map_err(|e| format!("{id}.expect.toml: {e}"))?;
        Ok(Self {
            id: id.into(),
            path,
            fo,
            new_engine: expectations.new_engine,
            checks: expectations.checks,
        })
    }

    pub fn convert(&self, engine: Engine) -> Result<Probe, Failure> {
        let pdf = convert_file(&self.path, engine)?;
        Probe::load(&pdf).map_err(Failure::Unreadable)
    }

    /// The engines that this document is for
    pub fn engines(&self) -> impl Iterator<Item = Engine> {
        let new = self.new_engine.then_some(Engine::New);
        std::iter::once(Engine::Shipped).chain(new)
    }

    /// Convert the document and judge the results, with the new engine only if the
    /// expectation file asks for it.
    pub fn run(&self) -> Report {
        let mut whole = Report::default();
        for engine in self.engines() {
            let converted = self.convert(engine);
            let report = judge(&self.id, &self.fo, &self.checks, &converted, engine);
            whole.text.push_str(&report.text);
            whole.problems += report.problems;
        }
        whole
    }
}

/// The result of judging one document.
#[derive(Debug, Default)]
pub struct Report {
    pub text: String,
    /// Checks whose outcome does not agree with the expectation file.
    pub problems: usize,
}

/// Judge every check for one engine. A failure without a finding id is a problem, and
/// so is a known failure that passes: its mark has to be removed.
pub fn judge(
    id: &str,
    fo: &str,
    checks: &[Check],
    converted: &Result<Probe, Failure>,
    engine: Engine,
) -> Report {
    let mut report = Report::default();
    let mut lines = String::new();
    let mut tally = [0usize; 3];
    for check in checks {
        let outcome = evaluate(&check.kind, fo, converted);
        let marks = check.known.of(engine);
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
                    "UNEXPECTED PASS {}: remove {} [{ids}]",
                    check.name,
                    engine.mark()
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
    let by = match engine {
        Engine::Shipped => "",
        Engine::New => " (new engine)",
    };
    let _ = write!(
        report.text,
        "{id}{by}: {passed} passed, {known} known failures, {blocked} blocked, {} problems\n{lines}",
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
