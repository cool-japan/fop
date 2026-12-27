//! Hyphens and words that are longer than a line

use super::*;
use fop_fonts::{BreakKind, BreakOpportunity};

const SPACED: Length = Length::from_millipoints(1_000);

/// i 250, f 300, f 300, i 250; U+2010 has 350. The soft hyphen is between the two f,
/// where shaping would make a ligature of the three.
#[test]
fn a_soft_hyphen_shows_at_the_end_of_a_line() {
    let session = session();
    let paragraph = shape(&session, "if\u{AD}fi", any());
    let at = paragraph.breaks()[0];
    let expected = BreakOpportunity {
        offset: 4,
        content_end: 4,
        kind: BreakKind::Hyphen,
    };
    assert_eq!(at, expected);
    let hyphen = latin().glyph('\u{2010}');
    let first = paragraph.line(&session, 0..4, LineEnd::Hyphen);
    let first = first.expect("test: a line");
    assert_eq!(glyphs(&first)[2], hyphen);
    assert_eq!(first.width().to_mpt(), 9_000);
    assert_eq!(paragraph.width(&session, 0..4, LineEnd::Hyphen), Ok(9_000));
    let last = first
        .positions()
        .last()
        .map(|g| (g.cluster_text, g.x.to_mpt()));
    assert_eq!(last, Some(("\u{AD}", 5_500)));
    assert_eq!(first.runs.last().map(|run| run.range.clone()), Some(2..4));
    // Without a break it is invisible.
    let whole = line(&session, &paragraph, 0..6);
    let place = |c| latin().glyph(c);
    assert!(!glyphs(&whole).contains(&place('\u{2010}')));

    // A hyphen that a dictionary asks for
    let added = paragraph.line(&session, 0..1, LineEnd::Hyphen);
    let added = added.expect("test: a line");
    assert_eq!(glyphs(&added), [place('i'), hyphen]);
    let run = &added.runs[1];
    assert_eq!((run.range.clone(), run.span), (1..1, 0));
    assert_eq!(
        added.positions().last().map(|g| g.cluster_text),
        Some("\u{AD}")
    );
}

/// The room between the last letter and the hyphen stays, that after it does not.
#[test]
fn letter_spacing_before_a_hyphen() {
    let session = session();
    let style = TextStyle {
        letter_spacing: SPACED,
        ..any()
    };
    let paragraph = shape(&session, "ab\u{AD}cd", style);
    let at = paragraph.breaks()[0];
    // a, b, hyphen and two times the letter-spacing
    let expected = 5_000 + 5_000 + 3_500 + 2_000;
    let line = paragraph.line(&session, 0..4, LineEnd::Hyphen);
    assert_eq!(line.expect("test: a line").width().to_mpt(), expected);
    assert_eq!(
        paragraph.width(&session, 0..4, LineEnd::Hyphen),
        Ok(expected)
    );
    let edges = paragraph.edges(&session, &at).expect("test: edges");
    assert_eq!(paragraph.position(at.content_end) + edges.before, expected);
    let rest = paragraph.position(6) - paragraph.position(at.offset) + edges.after;
    assert_eq!(rest, 11_000);
}

/// The standard fonts have only the hyphen of the keyboard: 333 in Helvetica.
#[test]
fn hyphens_from_other_fonts() {
    let session = FontSession::new(set(&[japanese()]), POLICY);
    for (families, before) in [("Helvetica", 556), ("Japanese, Helvetica", 1000)] {
        let text = if before == 556 {
            "a\u{AD}b"
        } else {
            "日\u{AD}本"
        };
        let paragraph = shape(&session, text, style(families));
        let end = text.find('\u{AD}').expect("test: a soft hyphen") as u32 + 2;
        let line = paragraph.line(&session, 0..end, LineEnd::Hyphen);
        let line = line.expect("test: a line");
        assert_eq!(line.width().to_mpt(), 10 * (before + 333), "{families}");
        assert_eq!(position_of(line.runs[line.runs.len() - 1].font), None);
        assert_eq!(glyphs(&line).last(), Some(&u16::from(b'-')));
    }
}

#[test]
fn places_in_a_long_word() {
    let session = session();
    let paragraph = shape(&session, "aoffice\u{AD}xe", any());
    // Not inside of the ligature, and not before an invisible character
    assert!(paragraph.emergency_breaks(1..11).eq([2, 5, 6, 9, 10]));
    assert_eq!(paragraph.emergency_breaks(2..2).count(), 0);
}

#[test]
fn places_that_are_not_in_the_text() {
    let session = session();
    let paragraph = shape(&session, "日本", any());
    for (start, end) in [(0, 1), (1, 3), (3, 0), (0, 7)] {
        #[allow(clippy::reversed_empty_ranges)]
        let line = paragraph.line(&session, start..end, LineEnd::Plain);
        let error = line.expect_err("test: an error").to_string();
        let expected = format!("bytes {start}..{end} are not a part of a paragraph of 6 bytes");
        assert_eq!(error, expected);
        let width = paragraph.width(&session, start..end, LineEnd::Plain);
        assert_eq!(width.expect_err("test: an error").to_string(), expected);
    }
}
