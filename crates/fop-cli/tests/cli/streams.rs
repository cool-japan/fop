//! stdin and stdout. stdout must contain the document and nothing else.

use crate::common::*;

/// The file and stdout must be the same, byte for byte, with every combination
/// of message options.
#[test]
fn stdout_is_identical_to_the_file_in_every_format() {
    let dir = Dir::new();
    for (format, magic) in FORMATS {
        let file = format!("out.{format}");
        let option = format!("--{format}");
        let apache = format!("-{format}");
        dir.fop(&["input.fo", &file]).expect_code(0);
        let expected = dir.read(&file);
        assert!(expected.starts_with(magic) && expected.len() > 10);

        for args in [
            &["input.fo", &option, "-"][..],
            &["-fo", "input.fo", &apache, "-"],
            &["-q", "input.fo", &option, "-"],
            &["-d", "--stats", "input.fo", &option, "-"],
            &[
                "--stats",
                "--output-format",
                "json",
                "input.fo",
                &option,
                "-",
            ],
        ] {
            let run = dir.fop(args).expect_code(0);
            assert!(run.stdout == expected, "{args:?}: stdout differs");
        }
    }
    assert!(!dir.exists("-"), "no file named '-' may appear");
}

#[test]
fn stdin_to_stdout() {
    let dir = Dir::new();
    let run = dir.fop_with_stdin(&["-", "-"], ONE_PAGE).expect_code(0);
    assert_eq!(pdf_text(&run.stdout), ["Hello from page one"]);
    let run = dir
        .fop_with_stdin(&["-q", "-fo", "-", "-pdf", "-"], ONE_PAGE)
        .expect_code(0);
    assert_eq!(pdf_text(&run.stdout), ["Hello from page one"]);
    assert_eq!(run.stderr, "");
}

#[test]
fn reports_go_to_stderr_when_the_document_is_on_stdout() {
    let dir = Dir::new();
    let run = dir
        .fop(&[
            "-q",
            "input.fo",
            "-",
            "--stats",
            "--output-format",
            "json",
            "--validate",
        ])
        .expect_code(0);
    assert_eq!(pdf_text(&run.stdout), ["Hello from page one"]);
    let report: serde_json::Value =
        serde_json::from_str(&run.stderr).expect("stderr must be the JSON report");
    assert_eq!(report["total"]["output_bytes"], run.stdout.len());
}

#[test]
fn stdout_stays_empty_when_the_run_fails() {
    let dir = Dir::new();
    let run = dir.fop(&["bad.fo", "-"]).expect_code(1);
    assert!(run.stdout.is_empty());
    // One stream cannot hold several images, but pages of SVG can be stacked
    let run = dir.fop(&["two.fo", "--svg", "-"]).expect_code(0);
    assert!(contains(&run.stdout, r#"viewBox="0 0 300 810""#));
    assert!(contains(&run.stdout, r#"<svg id="page-2" x="0" y="410""#));
    let run = dir
        .fop(&["two.fo", "--png", "-"])
        .expect_code(1)
        .expect_stderr("2 pages");
    assert!(run.stdout.is_empty());
}

#[cfg(unix)]
#[test]
fn a_closed_pipe_is_not_a_panic() {
    use std::process::{Command, Stdio};
    let dir = Dir::new();
    let (reader, writer) = std::io::pipe().expect("test: pipe");
    drop(reader);
    let output = Command::new(assert_cmd::cargo::cargo_bin!("fop"))
        .arg("-q")
        .arg(dir.path("input.fo"))
        .arg("-")
        .stdout(writer)
        .stderr(Stdio::piped())
        .output()
        .expect("test: run fop");
    assert_eq!(output.status.code(), Some(4));
    assert_eq!(String::from_utf8_lossy(&output.stderr), "");
}
