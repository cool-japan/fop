//! `examples/oxixml-fop-dag.sh`, run with the program of this build
//!
//! It needs the program `oxixml` of the crate `oxixml-cli`, in the search path or named by the
//! variable `OXI`. Without it there is nothing to test, nor in the published crate, which comes
//! without the script.

#![cfg(all(unix, feature = "xslt"))]

use crate::common::*;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// What `--keep-dir` leaves
const KEPT: [&str; 10] = [
    "audit.hdt",
    "doc.enc.pdf",
    "doc.fo",
    "doc.pdf",
    "doc.pdfa2b.pdf",
    "doc.pdfua.pdf",
    "doc.ps",
    "doc.txt",
    "fop.stats.json",
    "fop_svg.min",
];

/// The script and `oxixml`; says on standard error what is missing.
fn programs() -> Option<(PathBuf, OsString)> {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/oxixml-fop-dag.sh");
    let Ok(script) = script.canonicalize() else {
        eprintln!("SKIPPED: there is no examples/oxixml-fop-dag.sh");
        return None;
    };
    let oxixml = std::env::var_os("OXI").unwrap_or_else(|| "oxixml".into());
    for program in [OsString::from("bash"), oxixml.clone()] {
        let run = Command::new(&program)
            .arg("--version")
            .stdout(Stdio::null())
            .status();
        if run.is_err() {
            let program = program.to_string_lossy();
            eprintln!("SKIPPED: this test needs the program {program}");
            return None;
        }
    }
    Some((script, oxixml))
}

/// Run the script in `dir`, with DejaVu Sans, and with `fop` as its converter.
fn audit_with(dir: &Dir, fop: &Path, args: &[&str]) -> Option<Run> {
    let (script, oxixml) = programs()?;
    if !dir.exists("tmp") {
        std::fs::create_dir(dir.path("tmp")).expect("test: mkdir");
        dir.write("regular.ttf", dejavu::sans::regular());
        dir.write("bold.ttf", dejavu::sans::bold());
    }
    let Output {
        status,
        stdout,
        stderr,
    } = Command::new("bash")
        .arg(script)
        .args(args)
        .current_dir(dir.path(""))
        .env("FOP", fop)
        .env("OXI", oxixml)
        .env("FOP_FONT_REGULAR", dir.path("regular.ttf"))
        .env("FOP_FONT_BOLD", dir.path("bold.ttf"))
        .env("TMPDIR", dir.path("tmp"))
        .env_remove("FOP_FONT_FAMILY")
        .env_remove("RUN_ID")
        .env_remove("RUST_LOG")
        .stdin(Stdio::null())
        .output()
        .expect("test: run bash");
    let left = std::fs::read_dir(dir.path("tmp")).expect("test: read dir");
    assert_eq!(left.count(), 0, "the script leaves nothing behind");
    Some(Run {
        code: status.code(),
        stdout,
        stderr: String::from_utf8_lossy(&stderr).into_owned(),
    })
}

fn audit(dir: &Dir, args: &[&str]) -> Option<Run> {
    audit_with(dir, assert_cmd::cargo::cargo_bin!("fop"), args)
}

/// The values of a line of the report, such as `failed_stages    : 0`
#[track_caller]
fn value<'a>(report: &'a str, name: &str) -> &'a str {
    let line = report
        .lines()
        .find(|line| line.split(' ').next() == Some(name));
    let line = line.unwrap_or_else(|| panic!("no {name}: {report}"));
    line.split_once(": ").map_or("", |(_, value)| value).trim()
}

#[test]
fn the_self_test_passes_all_stages() {
    let dir = Dir::new();
    let Some(run) = audit(&dir, &["--keep-dir", "out"]) else {
        return;
    };
    let run = run.expect_code(0);
    assert_eq!(run.stderr, "");
    let report = run.stdout_text();
    assert_eq!(value(report, "failed_stages"), "0");
    let stages: Vec<&str> = value(report, "stage_rcs").split(' ').collect();
    assert_eq!(stages.len(), 19, "{stages:?}");
    assert!(stages.iter().all(|stage| stage.ends_with("=0")));
    assert!(value(report, "rdfc10_proof").starts_with("MATCH "));
    let version = format!("| fop {}", env!("CARGO_PKG_VERSION"));
    assert!(value(report, "versions").ends_with(&version), "{report}");

    let kept = std::fs::read_dir(dir.path("out")).expect("test: read dir");
    let mut kept: Vec<_> = kept
        .map(|entry| entry.expect("test: dir entry").file_name())
        .collect();
    kept.sort();
    assert_eq!(kept, KEPT);
    let stats: serde_json::Value =
        serde_json::from_slice(&dir.read("out/fop.stats.json")).expect("the report is JSON");
    assert_eq!(stats["status"], "success");
    assert_eq!(stats["total"]["warnings"], 0, "{stats}");
    for name in ["doc.pdf", "doc.pdfa2b.pdf", "doc.pdfua.pdf"] {
        let text = pdf_text(&dir.read(&format!("out/{name}"))).concat();
        for expected in ["Amount", "L-002", "1500 USD", "4000 USD"] {
            assert!(text.contains(expected), "{name}: no {expected}: {text}");
        }
    }
}

/// The path of the document has to be escaped in the address that its include starts from.
#[test]
fn a_document_with_an_include_next_to_it() {
    let dir = Dir::new();
    std::fs::create_dir(dir.path("a b 100% Ü")).expect("test: mkdir");
    dir.write("a b 100% Ü/part.xml", "<part><x/><y z='1'/></part>");
    let include = "<xi:include xmlns:xi='http://www.w3.org/2001/XInclude' href='part.xml'/>";
    // Ten rows at the most, however the elements are nested
    let many = "<list><entry/><entry/><entry/></list>".repeat(9);
    dir.write(
        "a b 100% Ü/doc.xml",
        format!("<book>{include}{many}</book>"),
    );
    let args = ["a b 100% Ü/doc.xml", "--keep-dir", "out"];
    let Some(run) = audit(&dir, &args) else {
        return;
    };
    let run = run.expect_code(0);
    // Without schemas there are two stages less.
    assert_eq!(value(run.stdout_text(), "stage_rcs").split(' ').count(), 17);
    let text = pdf_text(&dir.read("out/doc.pdf")).concat();
    assert!(text.contains("Elements: 40"), "{text}");
    assert!(text.contains("Position") && !text.contains("Amount"));
    assert_eq!(text.matches("attrs=").count(), 10, "{text}");
}

/// Two graphs that cannot be read are not the same graph.
#[test]
fn a_failure_is_reported_and_proves_nothing() {
    let dir = Dir::new();
    dir.write(
        "doc.xml",
        "<r xmlns:xi='http://www.w3.org/2001/XInclude'><xi:include href='missing.xml'/></r>",
    );
    let Some(run) = audit(&dir, &["doc.xml"]) else {
        return;
    };
    let run = run.expect_code(1).expect_stderr("XInclude processing");
    assert!(!run.stderr.contains("oxixml-fop-dag.sh: line"));
    let report = run.stdout_text();
    assert_ne!(value(report, "failed_stages"), "0");
    assert!(value(report, "rdfc10_proof").starts_with("FAILED"));

    dir.write("malformed.xml", "<r><a></r>");
    if let Some(run) = audit(&dir, &["malformed.xml"]) {
        assert_eq!(run.expect_code(3).stdout, b"");
    }
}

#[test]
fn command_lines_that_convert_nothing() {
    let dir = Dir::new();
    let Some(run) = audit(&dir, &["--help"]) else {
        return;
    };
    let run = run.expect_code(0);
    assert!(run.stdout.starts_with(b"Usage: "));
    assert_eq!(run.stderr, "");
    for args in [&["--keep-dir"][..], &["--unknown"], &["a.xml", "b.xml"]] {
        if let Some(run) = audit(&dir, args) {
            run.expect_code(1).expect_stderr("Usage: ");
        }
    }
    // The program of Apache FOP is a `fop` as well, but not this one.
    let other = Path::new("/bin/echo");
    if let Some(run) = audit_with(&dir, other, &[]) {
        run.expect_code(2).expect_stderr("is not FOP Rust");
    }
}
