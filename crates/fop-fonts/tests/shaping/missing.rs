//! Characters without a glyph are reported, seen and kept

use super::*;
use fop_types::font_metrics::StandardFont;
use support::events;

/// Glyph 0 of the test fonts is a box, 500 wide.
#[test]
fn a_mark_and_an_event() {
    let session = session();
    let parts = [("aЖb Ж", any())];
    let (paragraph, sink) = shape_parts(&session, &parts, BaseDirection::LeftToRight);
    let reported = events(&sink, "code");
    assert_eq!(reported, [("fonts.glyph-missing", "U+0416".to_owned())]);
    let line = line(&session, &paragraph, 0..7);
    let marks: Vec<_> = line
        .positions()
        .filter(|glyph| glyph.missing)
        .map(|glyph| (glyph.glyph.0, glyph.cluster_text, glyph.x.to_mpt()))
        .collect();
    assert_eq!(marks, [(0, "Ж", 5_000), (0, "Ж", 17_500)]);
    assert_eq!(line.width().to_mpt(), 22_500);
}

/// The mark of the standard fonts is 500 wide, 1000 for an ideograph.
#[test]
fn a_mark_in_a_standard_font() {
    let session = FontSession::new(FontSet::standard_only(), POLICY);
    let (paragraph, sink) = shape_parts(
        &session,
        &[("aЖ骨", style("Helvetica"))],
        BaseDirection::LeftToRight,
    );
    let codes = [
        ("fonts.glyph-missing", "U+0416".to_owned()),
        ("fonts.glyph-missing", "U+9AA8".to_owned()),
    ];
    assert_eq!(events(&sink, "code"), codes);
    assert_eq!(
        [1, 3, 6].map(|at| paragraph.position(at)),
        [5_560, 10_560, 20_560]
    );
    let line = line(&session, &paragraph, 0..6);
    let missing: Vec<_> = line.positions().map(|glyph| glyph.missing).collect();
    assert_eq!(missing, [false, true, true]);
}

/// A `.notdef` without width would hide the loss.
#[test]
fn a_mark_is_never_without_width() {
    // hmtx: glyph 0 has no width, glyph 1 has 500
    let hmtx = [0u16, 0, 500, 0].iter().flat_map(|v| v.to_be_bytes());
    let font = FontBuilder::new("Latin")
        .char('a', 500)
        .table(b"hmtx", hmtx.collect());
    let session = FontSession::new(set(&[font]), POLICY);
    let paragraph = shape(&session, "Ж", style("Latin"));
    assert_eq!(paragraph.position(2), 5_000);
}

/// Controls, ends of lines and marks of direction are not in any font. They are
/// neither reported nor painted, and stay in the text.
#[test]
fn invisible_characters_are_not_missing() {
    let session = session();
    let text = "a\u{1}\u{200E}\u{2028}\n\r\u{85}\u{AD}\u{2060}b\tc";
    for families in ["Latin", "Helvetica"] {
        let (paragraph, sink) = shape_parts(
            &session,
            &[(text, style(families))],
            BaseDirection::LeftToRight,
        );
        assert_eq!(events(&sink, "code"), [], "{families}");
        let line = line(&session, &paragraph, 0..text.len() as u32);
        // Helvetica: a 556, b 556, c 500, space 278
        let expected = if families == "Latin" { 17_500 } else { 18_900 };
        assert_eq!(line.width().to_mpt(), expected, "{families}");
        assert!(line.positions().all(|glyph| !glyph.missing));
    }
}

/// A font without a space has nothing to put in the place of a joiner.
#[test]
fn text_without_any_glyph() {
    let font = FontBuilder::new("Latin").char('a', 500);
    let session = FontSession::new(set(&[font]), POLICY);
    let paragraph = shape(&session, "\u{200D}\u{200D}", style("Latin"));
    let line = line(&session, &paragraph, 0..6);
    assert_eq!((line.width(), glyphs(&line).len()), (Length::ZERO, 0));
    let paragraph = shape(&session, "\u{200D}a\u{200D}", style("Latin"));
    let line = super::line(&session, &paragraph, 0..7);
    assert_eq!(line.width().to_mpt(), 5_000);
}

/// Helvetica has é, but no accent: eacute 556 (Helvetica.afm).
#[test]
fn accents_in_standard_fonts() {
    let session = session();
    let (paragraph, sink) = shape_parts(
        &session,
        &[("e\u{301}x", style("Helvetica"))],
        BaseDirection::LeftToRight,
    );
    assert_eq!(events(&sink, "code"), []);
    let run = &paragraph.runs()[0];
    assert_eq!(run.font, FontKey::Standard(StandardFont::Helvetica));
    assert_eq!(run.range, 0..4);
    assert_eq!(run.glyphs[0].glyph.0, 0xE9);
    assert_eq!(paragraph.position(3), 5_560);
}
