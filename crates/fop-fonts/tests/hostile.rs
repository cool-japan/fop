//! Damaged and malicious fonts cause neither a panic nor an unlimited use of
//! memory

#[path = "../../../tests/support/cpu_time.rs"]
mod cpu_time;
#[allow(dead_code)]
mod support;

use cpu_time::CpuTime;
use fop_context::{Clock, Context, StopReason};
use fop_fonts::{FontKey, FontRequest, FontSetBuilder, GlyphId, HanForms};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use support::build_font::{collection, sfnt, FontBuilder};
use support::{context, pdf};

/// Uses everything that this crate reads of a font.
fn exercise(bytes: Vec<u8>) -> usize {
    let (ctx, _) = context();
    let set = FontSetBuilder::new().add_bytes(bytes.into());
    let set = set.build(&ctx).expect("test: not stopped");
    let view = pdf(set.clone());
    let fonts = view.choose(&ctx, &FontRequest::new("Test, Helvetica"));
    let fonts = fonts.expect("test: a font");
    view.font_runs(&ctx, &fonts, "aЖ骨 \u{10FFFF}", HanForms::Japanese, None)
        .expect("test: not stopped");
    let mut faces = 0;
    for (id, _) in set.faces() {
        faces += 1;
        let _ = set.metrics(FontKey::Face(id));
        if let Some(face) = set.face(id) {
            let glyph = face.glyph('a').unwrap_or(GlyphId(u16::MAX));
            let _ = (face.advance(glyph), face.advance(GlyphId(0)));
        }
    }
    faces
}

fn sample() -> FontBuilder {
    FontBuilder::new("Test")
        .japanese_family("テスト")
        .chars("aefxH骨", 600)
        .ligature("fe", 800)
        .kern('a', 'e', -10)
}

#[test]
fn every_truncation_of_a_collection() {
    let file = collection(&[sample(), sample().weight(700)]);
    assert_eq!(exercise(file.clone()), 2);
    for length in 0..file.len() {
        exercise(file[..length].to_vec());
    }
}

#[test]
fn random_damage() {
    let file = collection(&[sample(), sample().without(b"OS/2")]);
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut random = |below: usize| {
        // xorshift64
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % below as u64) as usize
    };
    for _ in 0..4000 {
        let mut damaged = file.clone();
        for _ in 0..=random(6) {
            let at = random(damaged.len());
            damaged[at] = [0, 0xFF, 0x7F, 0x80, random(256) as u8][random(5)];
        }
        exercise(damaged);
    }
}

fn number(value: u32) -> [u8; 4] {
    value.to_be_bytes()
}

/// Format 12: first and last character and first glyph of each group
fn cmap_12(claimed: u32, groups: &[[u32; 3]]) -> Vec<u8> {
    let mut table = vec![0, 0, 0, 1, 0, 3, 0, 10, 0, 0, 0, 12, 0, 12, 0, 0];
    for value in [16 + 12 * claimed, 0, claimed] {
        table.extend(number(value));
    }
    table.extend(groups.iter().flatten().flat_map(|&value| number(value)));
    table
}

fn name_table(records: u16, length: u16) -> Vec<u8> {
    let mut table = vec![0, 0];
    table.extend(records.to_be_bytes());
    // The names begin in the header, and all of them overlap.
    table.extend([0, 0]);
    for i in 0..records {
        for value in [3, 1, 0x409, 1, length, i] {
            table.extend(u16::to_be_bytes(value));
        }
    }
    table.resize(table.len() + 0x2_0000, b'A');
    table
}

#[test]
fn files_that_claim_too_much() {
    // A collection with four thousand million faces
    let mut many_faces = b"ttcf\0\x01\0\0".to_vec();
    many_faces.extend(number(u32::MAX));
    assert_eq!(exercise(many_faces), 0);
    // All faces are the header of the collection.
    let mut in_itself = b"ttcf\0\x01\0\0".to_vec();
    in_itself.extend(number(256));
    in_itself.extend([0; 1024]);
    assert_eq!(exercise(in_itself), 0);
    // 65535 tables, none of them there
    assert_eq!(exercise(vec![0, 1, 0, 0, 0xFF, 0xFF, 0, 0, 0, 0, 0, 0]), 0);

    // A table with a length of 4 GB
    let mut long_table = sample().build();
    long_table[12 + 12..12 + 16].copy_from_slice(&number(u32::MAX));
    exercise(long_table);

    // Groups that cover everything, again and again
    let groups = vec![[0, u32::MAX, 0]; 5000];
    assert_eq!(
        exercise(sample().table(b"cmap", cmap_12(5000, &groups)).build()),
        1
    );
    let claims = cmap_12(u32::MAX / 16, &groups[..1]);
    assert_eq!(exercise(sample().table(b"cmap", claims).build()), 1);
    assert_eq!(exercise(sample().table(b"cmap", vec![0xFF; 64]).build()), 1);

    // 65535 long names, each a little different
    let names = sample()
        .table(b"name", name_table(u16::MAX, 0xFFFF))
        .build();
    assert_eq!(exercise(names), 1);
    let short = sample().table(b"name", name_table(u16::MAX, 300)).build();
    assert_eq!(exercise(short), 1);

    // Tables of the wrong size
    for tag in [b"head", b"hhea", b"maxp", b"hmtx", b"OS/2", b"post"] {
        exercise(sample().table(tag, vec![0xFF; 70]).build());
        exercise(sample().table(tag, vec![0; 1]).build());
    }
    let empty = sfnt(&[(*b"cmap", Vec::new())]);
    assert_eq!(exercise(empty), 0);
}

#[test]
fn a_name_that_is_too_long_is_left_out() {
    let (ctx, _) = context();
    let (long, longest) = ("n".repeat(201), "m".repeat(200));
    let font = FontBuilder::new("Test").name(16, &long).name(21, &longest);
    let set = FontSetBuilder::new().add_bytes(font.build().into());
    let set = set.build(&ctx).expect("test: not stopped");
    assert_eq!(set.families().collect::<Vec<_>>(), [&longest, "Test"]);
}

/// A collection whose 256 faces are all the same one
fn one_face_256_times(font: &FontBuilder) -> Vec<u8> {
    let mut file = b"ttcf\0\x01\0\0".to_vec();
    file.extend(number(256));
    let start = 12 + 4 * 256;
    file.extend((0..256).flat_map(|_| number(start)));
    let mut body = font.build();
    let tables = usize::from(u16::from_be_bytes([body[4], body[5]]));
    for entry in body[12..12 + 16 * tables].chunks_exact_mut(16) {
        let offset = u32::from_be_bytes([entry[8], entry[9], entry[10], entry[11]]);
        entry[8..12].copy_from_slice(&number(offset + start));
    }
    file.extend(body);
    file
}

/// 65535 names with the same 200 letters, in each of 256 faces. Reading all of
/// them took minutes.
#[test]
fn the_same_name_again_and_again() {
    let mut names = name_table(u16::MAX, 400);
    for record in names[6..6 + 12 * 65535].chunks_exact_mut(12) {
        record[10..12].fill(0);
    }
    let file = one_face_256_times(&FontBuilder::new("Test").table(b"name", names));
    let start = CpuTime::start();
    assert_eq!(exercise(file), 256);
    start.assert_below(60);
}

/// Shows one second more at every look.
struct Ticking(AtomicU64);

impl Clock for Ticking {
    fn now(&self) -> Duration {
        Duration::from_secs(self.0.fetch_add(1, Ordering::Relaxed))
    }
}

#[test]
fn the_deadline_counts_for_each_face() {
    let file: Arc<[u8]> = one_face_256_times(&FontBuilder::new("Test")).into();
    let build = |seconds| {
        let ctx = Context::builder()
            .clock(Arc::new(Ticking(AtomicU64::new(0))))
            .deadline(Duration::from_secs(seconds))
            .build();
        let set = FontSetBuilder::new().add_bytes(Arc::clone(&file));
        set.build(&ctx.expect("test: a clock"))
            .map(|set| set.faces().len())
    };
    assert_eq!(build(100), Err(StopReason::DeadlineExceeded));
    assert_eq!(build(1000), Ok(256));
}
