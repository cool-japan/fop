//! Memory reserved for hostile fonts. A program of its own, because the numbers
//! of the kernel are for the whole process.

#![cfg(target_os = "linux")]

#[allow(dead_code)]
mod support;

use fop_context::{CollectSink, Context, Limits};
use fop_fonts::{FontRequest, FontSetBuilder, HanForms};
use std::sync::Arc;
use support::build_font::{collection, FontBuilder};
use support::{events, pdf};

/// The largest amount of address space so far, in MiB, whether used or not
fn peak() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").expect("test: /proc");
    let line = status.lines().find_map(|line| line.strip_prefix("VmPeak:"));
    let number = line.and_then(|line| line.split_whitespace().next());
    let kib: u64 = number.and_then(|n| n.parse().ok()).expect("test: VmPeak");
    kib / 1024
}

#[test]
fn hostile_fonts_do_not_reserve_what_they_claim() {
    let dir = tempfile::tempdir().expect("test: temporary directory");
    let font = FontBuilder::new("Test").char('Ж', 500);

    // Every table of 256 faces claims to be as long as the format allows.
    let mut long = collection(&vec![font.clone(); 256]);
    let start = 12 + 4 * 256;
    let step = (long.len() - start) / 256;
    for face in 0..256 {
        for table in 0..10 {
            claim(&mut long, start + face * step, table, u32::MAX);
        }
    }
    // Two files that really are large, but empty: of their 900 MiB one table
    // takes 800.
    let sparse = |name: &str, table| {
        let path = dir.path().join(name);
        let mut head = font.build();
        claim(&mut head, 0, table, 800 << 20);
        std::fs::write(&path, head).expect("test: write");
        let file = std::fs::File::options().write(true).open(&path);
        file.and_then(|file| file.set_len(900 << 20))
            .expect("test: sparse file");
        path
    };
    let (large_cmap, large_name) = (sparse("cmap.ttf", 1), sparse("name.ttf", 8));

    let before = peak();
    let sink = Arc::new(CollectSink::default());
    let limits = Limits::default().with_max_resource_bytes(None);
    let ctx = Context::builder().limits(limits).sink(sink.clone()).build();
    let ctx = ctx.expect("test: context");
    let set = FontSetBuilder::new()
        .add_bytes(long.into())
        .add_file(&large_cmap)
        .add_file(&large_name);
    let set = set.build(&ctx).expect("test: not stopped");
    assert_eq!(set.faces().len(), 1);
    let reasons = [
        "the table \"cmap\" is missing or incomplete",
        "a table is too large",
    ];
    let expected = reasons.map(|reason| ("fonts.unreadable", reason.to_owned()));
    assert_eq!(events(&sink, "reason"), expected);

    let view = pdf(set.clone());
    let fonts = view.choose(&ctx, &FontRequest::new("Test"));
    let fonts = fonts.expect("test: a font");
    let runs = view.font_runs(&ctx, &fonts, "Ж", HanForms::Japanese, None);
    assert!(runs.expect("test: not stopped")[0].missing);
    let metrics = set.metrics(fonts.primary());
    assert_eq!(metrics.ascent, 900);
    let used = peak() - before;
    assert!(used < 100, "{used} MiB");
}

/// Sets the length of a table in the directory at `start`.
fn claim(file: &mut [u8], start: usize, table: usize, length: u32) {
    let at = start + 12 + table * 16 + 12;
    file[at..at + 4].copy_from_slice(&length.to_be_bytes());
}
