//! Letter-spacing and word-spacing (XSL-FO 1.1, 7.17.2 and 7.17.8)

use super::*;
use fop_fonts::{BreakEdges, BreakOpportunity};

fn spaced(letters: i32, words: i32) -> TextStyle {
    TextStyle {
        letter_spacing: Length::from_millipoints(letters),
        word_spacing: Length::from_millipoints(words),
        ..any()
    }
}

fn width_of(session: &FontSession, parts: &[(&str, TextStyle)]) -> i64 {
    let (paragraph, _) = shape_parts(session, parts, BaseDirection::LeftToRight);
    let end = paragraph.text().len() as u32;
    let line = line(session, &paragraph, 0..end);
    let width = paragraph.width(session, 0..end, LineEnd::Plain);
    assert_eq!(width, Ok(line.width().to_mpt()));
    assert_eq!(paragraph.position(end), line.width().to_mpt());
    line.width().to_mpt()
}

/// Letters 5000 wide, the space 2500; one letter-spacing between two letters, and
/// one word-spacing in place of a second letter-spacing at a space
#[test]
fn halves_on_both_sides() {
    let session = session();
    let style = || spaced(1_000, 3_000);
    assert_eq!(width_of(&session, &[("a", style())]), 5_000);
    assert_eq!(width_of(&session, &[("ab", style())]), 11_000);
    assert_eq!(
        width_of(&session, &[("a b", style())]),
        12_500 + 1_000 + 3_000
    );
    assert_eq!(width_of(&session, &[("a\u{A0}b", style())]), 16_500);
    // Between two spans there is the mean of both.
    let parts = [("a", spaced(1_000, 0)), ("b", spaced(3_000, 0))];
    assert_eq!(width_of(&session, &parts), 12_000);
    assert_eq!(width_of(&session, &[("abc", spaced(-301, 0))]), 14_398);
    // Not at an image, and only once at what is invisible
    assert_eq!(width_of(&session, &[("a\u{FFFC}b", style())]), 11_000);
    assert_eq!(width_of(&session, &[("\u{FFFC}b", style())]), 5_500);
    assert_eq!(width_of(&session, &[("a\u{AD}\u{200B}b", style())]), 11_000);

    let paragraph = shape(&session, "a bc", style());
    let positions: Vec<_> = (0..=4).map(|at| paragraph.position(at)).collect();
    // 500 + 1500 on each side of the space; 500 before and after the place `b|c`
    assert_eq!(positions, [0, 5_000, 11_500, 17_000, 22_500]);
    let glyphs = line(&session, &paragraph, 0..4);
    assert_eq!(places(&glyphs), [0, 7_000, 11_500, 17_500]);
}

#[test]
fn spaced_letters_form_no_ligature() {
    let session = session();
    // f 300 and i 250 in place of 480
    assert_eq!(width_of(&session, &[("fi", spaced(1_000, 0))]), 6_500);
    assert_eq!(width_of(&session, &[("fi", spaced(0, 1_000))]), 4_800);
    let mut style = spaced(1_000, 0);
    style.features.push(fop_fonts::FontFeature {
        tag: *b"liga",
        value: 1,
    });
    assert_eq!(width_of(&session, &[("fi", style)]), 4_800);
}

/// An accent is no letter of its own, with or without a font that has rules for it.
#[test]
fn no_spacing_before_an_accent() {
    let font = FontBuilder::new("Latin")
        .chars("qx", 500)
        .char('\u{301}', 0);
    let session = FontSession::new(set(&[font]), POLICY);
    let text = "q\u{301}x";
    assert_eq!(width_of(&session, &[(text, spaced(1_000, 0))]), 11_000);
    let paragraph = shape(&session, text, any());
    let clusters: Vec<_> = paragraph
        .clusters()
        .iter()
        .map(|c| c.range.clone())
        .collect();
    assert_eq!(clusters, [0..3, 3..4]);
    let line = line(&session, &paragraph, 0..4);
    let texts: Vec<_> = line.positions().map(|g| g.cluster_text).collect();
    assert_eq!(texts, ["q", "\u{301}", "x"]);
}

/// The room at the ends of a line vanishes. A Japanese line can end between any two
/// characters, so the difference of positions has a half too much at both ends.
#[test]
fn edges_of_lines() {
    let session = session();
    let style = spaced(1_000, 3_000);
    let paragraph = shape(&session, "日本語 a b", style);
    let breaks = paragraph.breaks();
    let offsets: Vec<_> = breaks.iter().map(|b| (b.content_end, b.offset)).collect();
    assert_eq!(offsets, [(3, 3), (6, 6), (9, 10), (11, 12), (13, 13)]);
    let edges: Vec<BreakEdges> = breaks
        .iter()
        .map(|at| paragraph.edges(&session, at).expect("test: edges"))
        .collect();
    let half = BreakEdges {
        before: -500,
        after: -500,
    };
    let nothing = BreakEdges::default();
    assert_eq!(edges, [half, half, nothing, nothing, nothing]);
    // The formula of the documentation for the line `本語`
    let (a, b): (&BreakOpportunity, &BreakOpportunity) = (&breaks[0], &breaks[2]);
    let width = edges[0].after + paragraph.position(b.content_end) - paragraph.position(a.offset)
        + edges[2].before;
    assert_eq!(width, 21_000);
    assert_eq!(
        paragraph.width(&session, a.offset..b.content_end, LineEnd::Plain),
        Ok(21_000)
    );
}

/// What a renderer needs to correct the widths of a font program, and to paint a
/// mark for a missing glyph: the advance without the rooms that are added.
#[test]
fn the_advance_of_a_glyph_has_no_spacing() {
    let session = session();
    let paragraph = shape(&session, "AV aЖ", spaced(1_000, 2_000));
    let mut line = line(&session, &paragraph, 0..6);
    let rule = fop_fonts::JustifyRule {
        space: Length::from_millipoints(1_000),
        ideograph: Length::ZERO,
    };
    assert_eq!(
        line.justify(Length::from_millipoints(500), rule),
        Length::ZERO
    );
    let advances = |line: &ShapedLine| -> Vec<i64> {
        let glyphs = line.positions();
        glyphs.map(|glyph| glyph.advance.to_mpt()).collect()
    };
    // A is 700 wide and 80 closer to V; the mark is the box of glyph 0.
    assert_eq!(advances(&line), [6_200, 7_000, 2_500, 5_000, 5_000]);
    // Letter-spacing A|V and a|Ж, word-spacing around the space, a half of the
    // letter-spacing of V and a, and justification
    let rooms = 2 * 1_000 + 2_000 + 1_000 + 500;
    assert_eq!(line.width().to_mpt(), 25_700 + rooms);

    // Rounding: the advances add up at any size.
    let odd = TextStyle::new(any().font, Length::from_millipoints(3_337));
    let paragraph = shape(&session, "AV office 東京", odd);
    let line = super::line(&session, &paragraph, 0..16);
    let sum: i64 = advances(&line).iter().sum();
    assert_eq!(sum, line.width().to_mpt());
}
