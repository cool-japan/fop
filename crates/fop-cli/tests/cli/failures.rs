//! Exit codes, and what is left behind when a run fails: no part of the new document, and an
//! older file as it was.

use crate::common::*;

/// `ONE_PAGE` without its page sequence.
fn without_pages() -> String {
    let (before, _) = ONE_PAGE
        .split_once("<fo:page-sequence")
        .expect("test: a page sequence");
    format!("{before}</fo:root>")
}

#[test]
fn exit_codes() {
    let dir = Dir::new();
    dir.write("page.html", "<html><body/></html>");
    dir.write("empty.fo", without_pages());
    for (args, code, message) in [
        // Conversion
        (&["bad.fo", "o.pdf"][..], 1, "Failed to parse"),
        // XSL-FO 1.1, 6.4.2: the root of the tree is fo:root
        (&["page.html", "o.pdf"], 1, "the root element is html"),
        (&["empty.fo", "o.pdf"], 1, "The document has no pages"),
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
    assert_eq!(
        dir.files(),
        ["bad.fo", "empty.fo", "input.fo", "page.html", "two.fo"]
    );
}

#[test]
fn a_failed_run_does_not_touch_the_output_of_an_earlier_one() {
    let dir = Dir::new();
    dir.write("late.fo", late_failure());
    dir.write("out.pdf", "yesterday's document");
    let before = dir.files();
    for input in ["bad.fo", "missing.fo", "late.fo"] {
        assert_ne!(dir.fop(&[input, "out.pdf"]).code, Some(0));
        assert_eq!(dir.read("out.pdf"), b"yesterday's document", "{input}");
        assert_eq!(dir.files(), before, "{input}");
    }
}

/// A document whose first pages can be written, and whose last page master has no room for
/// the text
fn late_failure() -> String {
    let small = r#"<fo:simple-page-master master-name="B" page-width="300pt" page-height="400pt">
      <fo:region-body margin="300pt"/></fo:simple-page-master></fo:layout-master-set>"#;
    let sequence = r#"<fo:page-sequence master-reference="B">
      <fo:flow flow-name="xsl-region-body"><fo:block>x</fo:block></fo:flow>
      </fo:page-sequence></fo:root>"#;
    two_pages()
        .replace("</fo:layout-master-set>", small)
        .replace("</fo:root>", sequence)
}

/// The pages before the failure are finished, but nobody sees them.
#[test]
fn a_failure_after_the_first_pages_leaves_no_file() {
    let dir = Dir::new();
    dir.write("late.fo", late_failure());
    let before = dir.files();
    for (format, _) in FORMATS {
        dir.fop(&["-q", "late.fo", &format!("out.{format}")])
            .expect_code(1)
            .expect_stderr("Error: Failed to process layout");
        assert_eq!(dir.files(), before, "{format}");
    }
}

/// A lack of memory or a signal ends the program without a chance to clean up. The file
/// must not be touched before the new one is complete.
#[cfg(unix)]
#[test]
fn a_killed_run_leaves_the_old_output() {
    use std::io::Read;
    use std::process::{Command, Stdio};
    let dir = Dir::new();
    dir.write("out.pdf", "yesterday's document");
    // It waits for the document on stdin, which never comes.
    let mut child = Command::new(assert_cmd::cargo::cargo_bin!("fop"))
        .arg("-")
        .arg(dir.path("out.pdf"))
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("test: run fop");
    // The banner comes when the work has begun.
    let mut messages = child.stderr.take().expect("test: stderr");
    messages.read_exact(&mut [0]).expect("test: banner");
    child.kill().expect("test: kill");
    let status = child.wait().expect("test: wait");
    assert!(!status.success());
    assert_eq!(dir.read("out.pdf"), b"yesterday's document");
    assert_eq!(dir.files(), ["bad.fo", "input.fo", "out.pdf", "two.fo"]);
}

#[test]
fn a_mistake_on_the_command_line_changes_nothing() {
    let dir = Dir::new();
    dir.write("out.pdf", "yesterday's document");
    dir.fop(&["input.fo", "out.pdf", "--images-dir", "."])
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

/// The document must never be under its final name before it is complete. The
/// limit on the file size stands for a full disk; it is hit while writing.
#[cfg(target_os = "linux")]
#[test]
fn an_interrupted_write_leaves_no_partial_output() {
    let dir = Dir::new();
    let run = |signal: &str| {
        std::process::Command::new("sh")
            // The unit of `ulimit -f` is at most 1024 bytes
            .args([
                "-c",
                &format!("{signal} ulimit -c 0; ulimit -f 1; exec \"$0\" -q long.fo out.svg"),
            ])
            .arg(assert_cmd::cargo::cargo_bin!("fop"))
            .current_dir(dir.path(""))
            .output()
            .expect("test: run sh")
    };
    let blocks = "<fo:block>One more line of text</fo:block>".repeat(100);
    dir.write(
        "long.fo",
        ONE_PAGE.replace("</fo:flow>", &format!("{blocks}</fo:flow>")),
    );

    // Killed by SIGXFSZ in the middle of the write
    assert_eq!(run("").status.code(), None);
    assert!(!dir.exists("out.svg"));

    // The write fails
    for name in dir.files().iter().filter(|name| name.ends_with(".tmp")) {
        std::fs::remove_file(dir.path(name)).expect("test: remove");
    }
    let before = dir.files();
    let output = run("trap '' XFSZ;");
    assert_eq!(output.status.code(), Some(4));
    assert!(String::from_utf8_lossy(&output.stderr).contains("Failed to write output file"));
    assert_eq!(dir.files(), before);
}

/// The link stays, and so does the file behind it if the run fails.
#[cfg(unix)]
#[test]
fn a_symbolic_link_survives_a_failed_run() {
    let dir = Dir::new();
    dir.write("real.pdf", "yesterday's document");
    std::os::unix::fs::symlink("real.pdf", dir.path("out.pdf")).expect("test: symlink");
    dir.fop(&["bad.fo", "out.pdf"]).expect_code(1);
    assert_eq!(dir.read("real.pdf"), b"yesterday's document");
    dir.fop(&["input.fo", "out.pdf"]).expect_code(0);
    assert!(dir.path("out.pdf").is_symlink());
    assert_eq!(pdf_text(&dir.read("real.pdf")), ["Hello from page one"]);
}

/// Page 2 cannot be written here, so page 1 stays as it was.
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
        ["bad.fo", "input.fo", "out-page2.png", "out.png", "two.fo"]
    );
    assert_eq!(dir.read("out.png"), b"old");
}

/// The names of the later pages are known only when they are made.
#[test]
fn a_later_page_does_not_overwrite_the_document() {
    let dir = Dir::new();
    let document = crate::common::two_pages();
    dir.write("out-page2.svg", &document);
    dir.fop(&["-fo", "out-page2.svg", "-svg", "out.svg"])
        .expect_code(2)
        .expect_stderr("overwrite the input file: out-page2.svg");
    assert_eq!(dir.read("out-page2.svg"), document.as_bytes());
    // The first page is not left there either.
    assert_eq!(
        dir.files(),
        ["bad.fo", "input.fo", "out-page2.svg", "two.fo"]
    );
}

/// A directory in which nobody may make files, not even temporary ones
#[cfg(unix)]
#[test]
fn a_directory_without_permission_is_an_input_output_error() {
    use std::os::unix::fs::PermissionsExt;
    let dir = Dir::new();
    let place = dir.path("closed");
    std::fs::create_dir(&place).expect("test: mkdir");
    let allow = |mode| {
        let mode = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(&place, mode).expect("test: chmod");
    };
    allow(0o555);
    // Nothing is forbidden to the administrator.
    if std::fs::write(place.join("probe"), "").is_err() {
        dir.fop(&["input.fo", "closed/out.pdf"])
            .expect_code(4)
            .expect_stderr("Failed to write output file: closed/out.pdf");
    }
    allow(0o755);
    assert!(!dir.exists("closed/out.pdf"));
}

/// Each of them has a temporary file of its own, and the last one to end gives the file its
/// content. There is never half of one or a mixture of both.
#[test]
fn many_processes_can_write_the_same_file() {
    let dir = Dir::new();
    let whole = ["input.fo", "two.fo"].map(|input| {
        dir.fop(&["-q", input, "out.pdf"]).expect_code(0);
        dir.read("out.pdf")
    });
    let mut before = dir.files();
    std::thread::scope(|scope| {
        for at in 0..6 {
            let (dir, whole) = (&dir, &whole);
            scope.spawn(move || {
                for turn in 0..4 {
                    let input = ["input.fo", "two.fo"][(at + turn) % 2];
                    dir.fop(&["-q", input, "out.pdf"]).expect_code(0);
                    assert!(whole.contains(&dir.read("out.pdf")));
                }
            });
        }
    });
    let mut after = dir.files();
    before.sort();
    after.sort();
    assert_eq!(after, before);
}
