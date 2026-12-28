//! What a long page sequence takes at most, in an optimised build

use super::text::Job;
use super::window::{long, Counted, KINDS};
use crate::flow::DocumentLayout;

/// A value of `/proc/self/status` in KiB
#[cfg(target_os = "linux")]
fn status(name: &str) -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").expect("test: status");
    let line = status.lines().find(|line| line.starts_with(name));
    let value = line.and_then(|line| line.split_whitespace().nth(1));
    let value = value.and_then(|value| value.parse().ok());
    value.expect("test: a number")
}

/// The most memory of the process while the document is laid out, less what it had before:
/// the FO tree and the program.
///
/// Every document is parsed by a thread of its own, whose allocator does not give the
/// memory that the parser has freed to the thread that makes the pages.
#[cfg(target_os = "linux")]
fn peak(kind: &str, pages: usize) -> (u64, u64) {
    let tree = std::thread::scope(|scope| {
        let thread = scope.spawn(|| long(kind, pages));
        thread.join().expect("test: a document")
    });
    let job = Job::new();
    // The high-water mark begins again at what there is now.
    std::fs::write("/proc/self/clear_refs", "5").expect("test: reset");
    let before = status("VmRSS:");
    let mut count = Counted::default();
    let layout = DocumentLayout::new(&tree, job.services());
    layout.run(&mut count).expect("test: laid out");
    (count.0, status("VmHWM:").saturating_sub(before))
}

/// The environment variable that tells a process which document to lay out
const DOCUMENT: &str = "FOP_MEMORY_DOCUMENT";

/// Lays out one document in a process that has done nothing else.
#[cfg(target_os = "linux")]
fn peak_in_child(kind: &str, pages: usize) -> (u64, u64) {
    let program = std::env::current_exe().expect("test: a program");
    let mut child = std::process::Command::new(program);
    child.args(["--exact", "--ignored", "--nocapture"]);
    child.arg("flow::tests::memory::long_page_sequences_take_no_more_memory");
    let output = child.env(DOCUMENT, format!("{kind} {pages}")).output();
    let output = output.expect("test: a process");
    assert!(output.status.success(), "{kind}: {output:?}");
    let text = String::from_utf8(output.stdout).expect("test: text");
    let result = text.split_once("peak ").expect("test: a result").1;
    let mut numbers = result.split_whitespace().map(str::parse);
    let mut next = || numbers.next().expect("test: two").expect("test: a number");
    (next(), next())
}

/// Run it in a release build.
#[test]
#[ignore = "measures memory"]
#[cfg(target_os = "linux")]
fn long_page_sequences_take_no_more_memory() {
    if let Ok(document) = std::env::var(DOCUMENT) {
        let (kind, pages) = document.split_once(' ').expect("test: kind and pages");
        // What is made once for each process does not count.
        peak(kind, 20);
        let (pages, peak) = peak(kind, pages.parse().expect("test: a number"));
        println!("peak {pages} {peak}");
        return;
    }
    for kind in KINDS {
        let [(few, small), (many, large)] = [200, 2_000].map(|pages| peak_in_child(kind, pages));
        println!("{kind}: {few} pages {small} KiB, {many} pages {large} KiB");
        // The grid of a table, which has the places of all cells, stays until its end. There
        // are at most ten rows on a page.
        let has_grid = ["table", "tied", "bodies", "measured"].contains(&kind);
        let grid = if has_grid {
            10 * (many - few) * 700 / 1024
        } else {
            0
        };
        assert!(
            large < small + grid + 512,
            "{kind}: {small} and {large} KiB"
        );
    }
}
