//! Exit codes, and what is left behind when a run fails.

use crate::common::*;

#[test]
fn exit_codes() {
    let dir = Dir::new();
    dir.write("page.html", "<html><body/></html>");
    for (args, code, message) in [
        // Conversion
        (&["bad.fo", "o.pdf"][..], 1, "Failed to parse"),
        (&["page.html", "o.pdf"], 1, "The document has no pages"),
        // Usage
        (&["input.fo"], 2, "Output file is required"),
        (&[], 2, "No input file"),
        (&["input.fo", "o.pdf", "--nonsense"], 2, "--nonsense"),
        (&["input.fo", "o.pdf", "--dpi", "0"], 2, "--dpi"),
        (&["input.fo", "o.pdf", "--strict"], 2, "--validate"),
        (
            &["input.fo", "o.pdf", "--pdf-version", "99.9"],
            2,
            "Invalid PDF version",
        ),
        (&["input.fo", "input.fo"], 2, "overwrite the input"),
        (
            &["--fo", "input.fo", "--pdf", "a.pdf", "--svg", "b.svg"],
            2,
            "Only one output file",
        ),
        // Validation
        (&["bad.fo", "--validate-only"], 3, "Failed to parse"),
        // Files
        (&["missing.fo", "o.pdf"], 4, "Input file does not exist"),
        (&["input.fo", "missing/o.pdf"], 4, "Output directory"),
        (&["input.fo", "."], 4, "Output path is a directory"),
    ] {
        let run = dir.fop(args).expect_code(code).expect_stderr(message);
        assert!(run.stdout.is_empty(), "{args:?}");
    }
    assert_eq!(dir.read("input.fo"), ONE_PAGE.as_bytes());
    assert_eq!(dir.files(), ["bad.fo", "input.fo", "page.html", "two.fo"]);
}

#[test]
fn a_failed_run_removes_the_output_of_an_earlier_one() {
    let dir = Dir::new();
    for input in ["bad.fo", "missing.fo"] {
        dir.write("out.pdf", "yesterday's document");
        assert_ne!(dir.fop(&[input, "out.pdf"]).code, Some(0));
        assert!(!dir.exists("out.pdf"), "{input}");
    }
}

/// Deeply nested documents, a lack of memory or a signal end the program without
/// a chance to clean up, so the old file must be gone before the work starts.
#[cfg(unix)]
#[test]
fn a_killed_run_leaves_no_old_output() {
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};
    let dir = Dir::new();
    dir.write("out.pdf", "yesterday's document");
    // It waits for the document on stdin, which never comes.
    let mut child = Command::new(assert_cmd::cargo::cargo_bin!("fop"))
        .arg("-")
        .arg(dir.path("out.pdf"))
        .stdin(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("test: run fop");
    let start = Instant::now();
    while dir.exists("out.pdf") && start.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(5));
    }
    child.kill().expect("test: kill");
    let status = child.wait().expect("test: wait");
    assert!(!status.success());
    assert_eq!(dir.files(), ["bad.fo", "input.fo", "two.fo"]);
}

#[test]
fn a_mistake_on_the_command_line_changes_nothing() {
    let dir = Dir::new();
    dir.write("out.pdf", "yesterday's document");
    dir.fop(&["input.fo", "out.pdf", "--font-dir", "."])
        .expect_code(2);
    dir.fop(&["input.fo", "out.pdf", "-nonsense"])
        .expect_code(2);
    assert_eq!(dir.read("out.pdf"), b"yesterday's document");
}

#[test]
fn success_replaces_the_file_and_leaves_no_temporary_one() {
    let dir = Dir::new();
    dir.write("out.pdf", "x".repeat(1_000_000));
    dir.fop(&["input.fo", "out.pdf"]).expect_code(0);
    assert_eq!(pdf_text(&dir.read("out.pdf")), ["Hello from page one"]);
    assert_eq!(dir.files(), ["bad.fo", "input.fo", "out.pdf", "two.fo"]);
}

#[cfg(unix)]
#[test]
fn writing_to_a_device_does_not_replace_it() {
    use std::os::unix::fs::FileTypeExt;
    let dir = Dir::new();
    dir.fop(&["input.fo", "--pdf", "/dev/null"]).expect_code(0);
    dir.fop(&["bad.fo", "--pdf", "/dev/null"]).expect_code(1);
    let metadata = std::fs::metadata("/dev/null").expect("test: metadata");
    assert!(metadata.file_type().is_char_device());
}

#[cfg(target_os = "linux")]
#[test]
fn a_full_disk_is_an_input_output_error() {
    let dir = Dir::new();
    dir.fop(&["input.fo", "--pdf", "/dev/full"])
        .expect_code(4)
        .expect_stderr("Failed to write output file: /dev/full");
}

/// Page 2 cannot be written here, so page 1 must not appear either.
#[test]
fn images_are_written_all_or_none() {
    let dir = Dir::new();
    std::fs::create_dir(dir.path("out-page2.png")).expect("test: mkdir");
    dir.write("out.png", "old");
    dir.fop(&["two.fo", "out.png"])
        .expect_code(4)
        .expect_stderr("out-page2.png");
    assert_eq!(
        dir.files(),
        ["bad.fo", "input.fo", "out-page2.png", "two.fo"]
    );
}
