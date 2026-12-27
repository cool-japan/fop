//! WOFF and WOFF2 files

#![cfg(feature = "woff")]

#[allow(dead_code)]
mod support;

use fop_context::{Context, Limits};
use fop_fonts::FontSetBuilder;
use oxifont_webfont::{encode_woff1, encode_woff2};
use support::build_font::FontBuilder;
use support::{context, events};

/// Name of the family and advance of "a", or the reason why the font is not used
fn read(bytes: Vec<u8>) -> Result<(String, i32), String> {
    let (ctx, sink) = context();
    let set = FontSetBuilder::new().add_bytes(bytes.into());
    let set = set.build(&ctx).expect("test: not stopped");
    let Some((id, record)) = set.faces().next() else {
        return Err(events(&sink, "reason").remove(0).1);
    };
    let face = set.face(id).expect("test: a loaded face");
    let glyph = face.glyph('a').expect("test: a glyph");
    Ok((record.families[0].to_string(), face.advance(glyph)))
}

fn font() -> Vec<u8> {
    FontBuilder::new("Web").char('a', 432).build()
}

#[test]
fn both_formats_are_decoded() {
    let expected = Ok(("Web".to_owned(), 432));
    let woff = encode_woff1(&font()).expect("test: WOFF");
    assert_eq!(read(woff), expected);
    let woff2 = encode_woff2(&font()).expect("test: WOFF2");
    assert_eq!(read(woff2), expected);
}

#[test]
fn what_could_become_too_large_is_not_decompressed() {
    let too_large = |maximum: u64| {
        format!("the decompressed font can be larger than the limit of {maximum} bytes")
    };
    // 300,000 bytes of DEFLATE can become 309 MB (1032 for one).
    let mut woff = encode_woff1(&font()).expect("test: WOFF");
    woff.resize(400_000, 0);
    let first = 44;
    woff[first + 8..first + 12].copy_from_slice(&300_000u32.to_be_bytes());
    woff[first + 12..first + 16].copy_from_slice(&300_001u32.to_be_bytes());
    assert_eq!(read(woff), Err(too_large(256 << 20)));

    // The limit of the job counts as well.
    for encoded in [encode_woff1(&font()), encode_woff2(&font())] {
        let bytes = encoded.expect("test: encoded");
        let maximum = bytes.len() as u64;
        let limits = Limits::default().with_max_resource_bytes(Some(maximum));
        let ctx = Context::builder().limits(limits).build();
        let set = FontSetBuilder::new().add_bytes(bytes.into());
        let set = set.build(&ctx.expect("test: context"));
        assert_eq!(set.expect("test: not stopped").faces().len(), 0);
    }

    let mut collection = encode_woff2(&font()).expect("test: WOFF2");
    collection[4..8].copy_from_slice(b"ttcf");
    let reason = "collections in WOFF2 are not supported".to_owned();
    assert_eq!(read(collection), Err(reason));
}

#[test]
fn every_truncation_is_an_error() {
    for encoded in [encode_woff1(&font()), encode_woff2(&font())] {
        let bytes = encoded.expect("test: encoded");
        // The last bytes can be padding, which nobody misses.
        for length in 0..bytes.len() - 3 {
            assert!(read(bytes[..length].to_vec()).is_err(), "{length}");
        }
    }
}
