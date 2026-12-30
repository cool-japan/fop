//! Ctrl-C, `SIGTERM` and `SIGHUP`

use crate::common::{Dir, ONE_PAGE, SOURCE_DATE_EPOCH};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::Duration;

/// How often the tests look whether something has happened that has to happen
const SOON: Duration = Duration::from_millis(5);

fn command(dir: &Dir, args: &[&str]) -> Command {
    let mut command = Command::new(assert_cmd::cargo::cargo_bin!("fop"));
    command
        .args(args)
        .current_dir(dir.path(""))
        .env("SOURCE_DATE_EPOCH", SOURCE_DATE_EPOCH)
        .env_remove("RUST_LOG")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

fn start(dir: &Dir, args: &[&str]) -> Child {
    command(dir, args).spawn().expect("test: start fop")
}

/// With the `kill` of the shell, because a small Linux has no program of that name.
fn send(child: &Child, signal: &str) {
    let mut shell = Command::new("sh");
    let id = child.id().to_string();
    let sent = shell
        .args(["-c", r#"kill "$0" "$1""#, signal, &id])
        .status();
    assert!(sent.expect("test: kill").success());
}

/// The end of the program, and what is left of its messages
fn end(mut child: Child) -> (ExitStatus, String) {
    let mut messages = String::new();
    let mut stderr = child.stderr.take().expect("test: stderr");
    stderr
        .read_to_string(&mut messages)
        .expect("test: messages");
    (child.wait().expect("test: ended"), messages)
}

/// More pages than anybody waits for
fn endless() -> String {
    let page = r#"<fo:block break-before="page">x</fo:block>"#;
    ONE_PAGE.replace("</fo:flow>", &(page.repeat(60_000) + "</fo:flow>"))
}

/// The job stops where it is, the temporary file is gone, and the old output is as it was.
#[test]
fn a_signal_stops_the_job_in_order() {
    let dir = Dir::new();
    dir.write("long.fo", endless());
    dir.write("o.pdf", "old");
    let before = dir.files();
    for (signal, code) in [("-INT", 130), ("-TERM", 143), ("-HUP", 129)] {
        let mut child = start(&dir, &["long.fo", "o.pdf"]);
        while dir.files().len() == before.len() {
            assert_eq!(child.try_wait().expect("test: runs"), None);
            std::thread::sleep(SOON);
        }
        send(&child, signal);
        let (status, messages) = end(child);
        assert_eq!(status.code(), Some(code), "{messages}");
        let reason = "Error: Stopped: the job was cancelled";
        assert!(messages.contains(reason), "{messages}");
        assert_eq!(dir.files(), before);
        assert_eq!(dir.read("o.pdf"), b"old");
    }
}

/// Nobody has to type a document to its end.
#[test]
fn a_signal_ends_a_program_that_waits_for_input() {
    let dir = Dir::new();
    for (signal, code) in [("-INT", 130), ("-TERM", 143)] {
        let mut child = start(&dir, &["-", "o.pdf"]);
        let mut stdin = child.stdin.take().expect("test: stdin");
        stdin.write_all(b"<fo:root").expect("test: write");
        // Before it listens for signals they end it as well, but without a status.
        while !is_listening(&child) {
            std::thread::sleep(SOON);
        }
        send(&child, signal);
        let (status, _) = end(child);
        drop(stdin);
        assert_eq!(status.code(), Some(code));
        assert!(!dir.exists("o.pdf"));
    }
}

/// Whether the process has a thread that waits for signals
fn is_listening(child: &Child) -> bool {
    let threads = std::fs::read_dir(format!("/proc/{}/task", child.id()));
    let threads = threads.expect("test: threads").flatten();
    let names = threads.map(|thread| std::fs::read_to_string(thread.path().join("comm")));
    names.flatten().any(|name| name == "signals\n")
}

/// The program waits for a reader of a pipe, where the job has no checkpoint. The second
/// signal ends it nevertheless, and removes the file that is complete.
#[test]
fn a_second_signal_ends_the_program_at_once() {
    let dir = Dir::new();
    let made = Command::new("mkfifo").arg(dir.path("pipe.svg")).status();
    assert!(made.expect("test: mkfifo").success());
    let mut child = start(&dir, &["input.fo", "pipe.svg"]);
    let messages = child.stderr.take().expect("test: stderr");
    let mut messages = BufReader::new(messages).lines().map_while(Result::ok);
    assert!(messages.any(|line| line.contains("SVG rendered")));
    // It may still be before the last checkpoint, or already behind it.
    std::thread::sleep(20 * SOON);
    let before = dir.files();
    send(&child, "-TERM");
    std::thread::sleep(20 * SOON);
    assert_eq!(child.try_wait().expect("test: waits"), None);
    send(&child, "-TERM");
    let status = child.wait().expect("test: ended");
    assert_eq!(status.code(), Some(143));
    assert_eq!(dir.files(), before);
}

/// A shell lets programs in the background ignore Ctrl-C, and `nohup` the end of the session.
#[test]
fn ignored_signals_stay_ignored() {
    let dir = Dir::new();
    let program = assert_cmd::cargo::cargo_bin!("fop");
    let mut shell = Command::new("sh");
    let script = "trap '' INT HUP; exec \"$0\" - o.pdf";
    let mut child = shell
        .args(["-c", script])
        .arg(program)
        .current_dir(dir.path(""))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("test: start a shell");
    while !is_listening(&child) {
        std::thread::sleep(SOON);
    }
    send(&child, "-INT");
    send(&child, "-HUP");
    let mut stdin = child.stdin.take().expect("test: stdin");
    stdin.write_all(ONE_PAGE.as_bytes()).expect("test: write");
    drop(stdin);
    let (status, messages) = end(child);
    assert_eq!(status.code(), Some(0), "{messages}");
    assert!(dir.read("o.pdf").starts_with(b"%PDF-"));
}

/// The checks of the PDF have no checkpoints and can take longer than all pages. Nothing but
/// the temporary file is there yet, so that the first signal ends the program.
#[test]
fn a_signal_ends_the_checks_of_the_file() {
    let dir = Dir::new();
    let page = r#"<fo:block break-before="page">x</fo:block>"#;
    let long = ONE_PAGE.replace("</fo:flow>", &(page.repeat(3_000) + "</fo:flow>"));
    dir.write("long.fo", long);
    let before = dir.files();
    let mut child = start(
        &dir,
        &["long.fo", "o.pdf", "--render-verify", "--dpi", "300"],
    );
    let messages = child.stderr.take().expect("test: stderr");
    let mut messages = BufReader::new(messages).lines().map_while(Result::ok);
    assert!(messages.any(|line| line.contains("PDF rendered")));
    std::thread::sleep(20 * SOON);
    send(&child, "-TERM");
    let status = child.wait().expect("test: ended");
    assert_eq!(status.code(), Some(143));
    // Without waiting for the pages, there is no message that they are done.
    assert!(!messages.any(|line| line.contains("Render-verify complete")));
    assert_eq!(dir.files(), before);
}
