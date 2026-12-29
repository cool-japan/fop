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

fn with_breaks(session: &FontSession, text: &str, style: TextStyle, at: &[u32]) -> ShapedParagraph {
    let input = ParagraphInput {
        text,
        spans: &[TextSpan {
            range: 0..text.len() as u32,
            style: Arc::new(style),
        }],
        base_direction: BaseDirection::Auto,
        line_break: LineBreakRule::Strict,
        word_breaks: at,
    };
    let paragraph = session.shape_paragraph(&fop_context::Context::default(), &input);
    paragraph.expect("test: a paragraph")
}

/// The place is inside of the ligature of the three letters. It stays whole if the line does
/// not end there; if it does, the line ends with f 300 and the hyphen 350, as if the word had
/// been written like that.
#[test]
fn a_place_inside_of_a_ligature() {
    let session = session();
    let paragraph = with_breaks(&session, "affi", any(), &[2]);
    let plain = shape(&session, "affi", any());
    let whole = |paragraph: &ShapedParagraph| glyphs(&line(&session, paragraph, 0..4));
    assert_eq!(whole(&paragraph), whole(&plain));
    assert_eq!(whole(&paragraph).len(), 2, "a and the ligature");
    let at = paragraph.breaks()[0];
    let expected = BreakOpportunity {
        offset: 2,
        content_end: 2,
        kind: BreakKind::Hyphen,
    };
    assert_eq!(at, expected);
    assert_eq!(paragraph.breaks().len(), 2);
    let place = |c| latin().glyph(c);
    let first = paragraph.line(&session, 0..2, LineEnd::Hyphen);
    let first = first.expect("test: a line");
    assert_eq!(glyphs(&first), [place('a'), place('f'), place('\u{2010}')]);
    assert_eq!(first.width().to_mpt(), 5_000 + 3_000 + 3_500);
    let edges = paragraph.edges(&session, &at).expect("test: edges");
    assert_eq!(paragraph.position(2) + edges.before, 11_500);
    let rest = shape(&session, "fi", any());
    let rest = line(&session, &rest, 0..2);
    let second = line(&session, &paragraph, 2..4);
    assert_eq!(glyphs(&second), glyphs(&rest));
    let length = paragraph.position(4) - paragraph.position(2) + edges.after;
    assert_eq!(length, rest.width().to_mpt());
}

/// A place that is one between words anyway gets no hyphen.
#[test]
fn places_that_are_known_already() {
    let session = session();
    let paragraph = with_breaks(&session, "ab cd-ef", any(), &[1, 3, 6, 7]);
    let kinds: Vec<_> = paragraph
        .breaks()
        .iter()
        .map(|at| (at.offset, at.kind))
        .collect();
    let expected = [
        (1, BreakKind::Hyphen),
        (3, BreakKind::Allowed),
        (6, BreakKind::Allowed),
        (7, BreakKind::Hyphen),
        (8, BreakKind::Mandatory),
    ];
    assert_eq!(kinds, expected);
}

/// `hyphenation-character`: any character, from the font that has it. One that no font has is
/// reported with its own code.
#[test]
fn another_character_for_the_hyphen() {
    let session = session();
    let end = |hyphen: char| {
        let style = TextStyle {
            hyphen: Some(hyphen),
            ..any()
        };
        let paragraph = with_breaks(&session, "abcd", style, &[2]);
        let line = paragraph.line(&session, 0..2, LineEnd::Hyphen);
        let line = line.expect("test: a line");
        let last = line.runs.last().expect("test: a run");
        (last.hyphen, last.glyphs[0].glyph.0)
    };
    assert_eq!(end('x'), (Some('x'), latin().glyph('x')));
    assert_eq!(end('-').0, Some('-'));
    assert_ne!(end('-').1, 0);
    assert_eq!(end('✂'), (Some('✂'), 0));
}

/// The U+2010 of fonts such as Noto Sans CJK is 1000 wide, with a short line in the middle, and
/// their "-" 347. A word needs the latter. One that is asked for is what it is.
#[test]
fn the_hyphen_suits_the_letters() {
    let width = |wide: u16, hyphen: Option<char>| {
        let font = FontBuilder::new("Both")
            .chars("ab", 500)
            .char('-', 340)
            .char('\u{2010}', wide);
        let session = FontSession::new(set(&[font]), POLICY);
        let style = TextStyle {
            hyphen,
            ..style("Both")
        };
        let paragraph = with_breaks(&session, "ab", style, &[1]);
        let line = paragraph.line(&session, 0..1, LineEnd::Hyphen);
        let line = line.expect("test: a line");
        let measured = paragraph.width(&session, 0..1, LineEnd::Hyphen);
        assert_eq!(measured.expect("test: a width"), line.width().to_mpt());
        let last = line.runs.last().expect("test: a run");
        assert_eq!(last.hyphen, Some(hyphen.unwrap_or('\u{2010}')));
        // Without the 500 of `a`, in 10 millipoints for each unit
        line.width().to_mpt() / 10 - 500
    };
    assert_eq!(width(1000, None), 340);
    assert_eq!(width(1000, Some('\u{2010}')), 1000);
    assert_eq!(width(1000, Some('-')), 340);
    // A typeface can have one that is somewhat longer or shorter than "-".
    assert_eq!(width(510, None), 510);
    assert_eq!(width(511, None), 340);
    assert_eq!(width(300, None), 300);
}

/// Vowels that are written in front of their consonant and signs after it: `เ|ท` and `ก|ำ` are
/// no places for a line end, in Thai or in Lao.
#[test]
fn emergency_places_in_thai_and_lao() {
    let session = session();
    for (text, expected) in [("กาเทกำ", &[6, 12][..]), ("ກາເທກຳ", &[6, 12])]
    {
        let paragraph = shape(&session, text, any());
        let found: Vec<u32> = paragraph.emergency_breaks(0..text.len() as u32).collect();
        assert_eq!(found, expected, "{text}");
    }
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
