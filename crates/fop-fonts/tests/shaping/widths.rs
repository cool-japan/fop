//! Widths and positions against sums of the advances in the fonts

use super::*;
use fop_fonts::{JustifyRule, RunKind};
use std::ops::Range;

fn width(session: &FontSession, paragraph: &ShapedParagraph, range: Range<u32>) -> i64 {
    let width = paragraph.width(session, range, LineEnd::Plain);
    width.expect("test: a width")
}

/// o 500, ffi 760, c 500, e 500
#[test]
fn a_ligature_is_divided_where_a_line_ends() {
    let session = session();
    let paragraph = shape(&session, "office", any());
    let font = latin();
    let [o, f, c, e] = ['o', 'f', 'c', 'e'].map(|c| font.glyph(c));
    let whole = line(&session, &paragraph, 0..6);
    assert_eq!(glyphs(&whole), [o, font.ligature_glyph(1), c, e]);
    assert_eq!(places(&whole), [0, 5_000, 12_600, 17_600]);
    let texts: Vec<_> = whole.positions().map(|g| g.cluster_text).collect();
    assert_eq!(texts, ["o", "ffi", "c", "e"]);
    assert_eq!(whole.width().to_mpt(), 22_600);

    let positions: Vec<_> = (0..=6).map(|at| paragraph.position(at)).collect();
    // Thirds of the ligature: 253 and 506 units
    assert_eq!(positions, [0, 5_000, 7_530, 10_060, 12_600, 17_600, 22_600]);
    // of | fice
    let start = line(&session, &paragraph, 0..2);
    assert_eq!(glyphs(&start), [o, f]);
    assert_eq!(start.width().to_mpt(), 8_000);
    let rest = line(&session, &paragraph, 2..6);
    assert_eq!(glyphs(&rest), [font.ligature_glyph(0), c, e]);
    assert_eq!(rest.width().to_mpt(), 14_800);
}

/// A 700, V 700, 80 closer; space 250, before V 30 less
#[test]
fn kerning_ends_with_the_line() {
    let session = session();
    let paragraph = shape(&session, "AV V", any());
    let safe: Vec<_> = paragraph
        .clusters()
        .iter()
        .map(|c| c.safe_to_break)
        .collect();
    assert_eq!(safe, [true, false, true, false]);
    let positions: Vec<_> = (0..=4).map(|at| paragraph.position(at)).collect();
    assert_eq!(positions, [0, 6_200, 13_200, 15_400, 22_400]);
    for (range, expected) in [
        (0..1, 7_000),
        (0..2, 13_200),
        (0..3, 15_700),
        (1..2, 7_000),
        (3..4, 7_000),
        (2..2, 0),
    ] {
        assert_eq!(
            width(&session, &paragraph, range.clone()),
            expected,
            "{range:?}"
        );
    }
}

/// `V` is 100 closer to a space and 80 closer to `A`. Neither counts where a line ends or
/// begins between them.
#[test]
fn kerning_across_a_break_is_taken_back() {
    let font = FontBuilder::new("Latin").chars("AV", 700).char(' ', 250);
    let font = font.kern('V', ' ', -100).kern('V', 'A', -80);
    let session = FontSession::new(set(&[font]), POLICY);
    let paragraph = shape(&session, "AAV VAA", any());
    let edges = |offset: u32, content_end: u32| {
        let at = fop_fonts::BreakOpportunity {
            offset,
            content_end,
            kind: fop_fonts::BreakKind::Allowed,
        };
        paragraph.edges(&session, &at).expect("test: edges")
    };
    assert_eq!(paragraph.position(3), 21_000 - 1_000);
    assert_eq!(edges(4, 3).before, 1_000);
    // The kerning lies in the advance of the first letter.
    let inside = edges(5, 5);
    assert_eq!((inside.before, inside.after), (800, 0));
}

/// Advances of 333 units at 1.7pt are 566.1 millipoints each.
#[test]
fn rounding_does_not_add_up() {
    let fonts = set(&[FontBuilder::new("Latin").char('a', 333)]);
    let session = FontSession::new(fonts, POLICY);
    let small = TextStyle {
        size: Length::from_millipoints(1_700),
        ..any()
    };
    let text = "a".repeat(1000);
    let paragraph = shape(&session, &text, small.clone());
    assert_eq!(paragraph.position(1000), 566_100);
    assert_eq!(paragraph.position(5), 2_831); // 2830.5
    let line = line(&session, &paragraph, 0..1000);
    assert_eq!(line.width().to_mpt(), 566_100);
    assert_eq!(places(&line)[5], 2_831);
    // The paragraph is longer than the largest `Length`.
    let large = TextStyle {
        size: Length::from_millipoints(1_000_000_000),
        ..small
    };
    let paragraph = shape(&session, &text, large);
    assert_eq!(paragraph.position(1000), 333_000_000_000);
}

fn texts() -> Vec<(&'static str, Vec<(&'static str, TextStyle)>)> {
    let spaced = TextStyle {
        letter_spacing: Length::from_millipoints(1_001),
        word_spacing: Length::from_millipoints(-333),
        ..any()
    };
    let small = TextStyle {
        size: Length::from_millipoints(7_777),
        ..any()
    };
    vec![
        (
            "Latin",
            vec![("the office, AVAV fi-ffi\u{AD}fi V x", any())],
        ),
        (
            "Japanese",
            vec![("東京、「大阪」。office日本語 です", any())],
        ),
        ("Arabic", vec![("بابب اب ببب", any())]),
        (
            "mixed",
            vec![
                ("abc AV ", any()),
                ("باب", small.clone()),
                (" بب 12 (ffi) 東京 ", any()),
            ],
        ),
        (
            "spaced",
            vec![
                ("office AV ", spaced.clone()),
                ("\u{FFFC}日本 باب", any()),
                (
                    " ab\u{200B}\u{AD}fi",
                    TextStyle {
                        size: small.size,
                        ..spaced
                    },
                ),
            ],
        ),
    ]
}

/// For every range: the width is that of the line, and that of the difference of
/// positions within 1 millipoint per run.
#[test]
fn widths_are_those_of_the_lines() {
    let session = session();
    for direction in [BaseDirection::LeftToRight, BaseDirection::RightToLeft] {
        for (name, parts) in texts() {
            let (paragraph, _) = shape_parts(&session, &parts, direction);
            check_all_ranges(&session, &paragraph, name);
        }
    }
}

pub fn check_all_ranges(session: &FontSession, paragraph: &ShapedParagraph, name: &str) {
    let compared = check_ranges(session, paragraph, name);
    assert!(compared > 20, "{name}: only {compared} compared");
}

/// Gives the number of ranges whose positions could be compared.
pub fn check_ranges(session: &FontSession, paragraph: &ShapedParagraph, name: &str) -> usize {
    let text = paragraph.text().clone();
    let places: Vec<u32> = (0..=text.len() as u32)
        .filter(|&at| text.is_char_boundary(at as usize))
        .collect();
    let clusters = paragraph.clusters();
    let is_safe = |at: u32| {
        at as usize == text.len()
            || clusters
                .iter()
                .any(|c| c.range.start == at && c.safe_to_break)
    };
    let mut compared = 0;
    for (number, &start) in places.iter().enumerate() {
        for &end in &places[number..] {
            let place = format!("{name}, {start}..{end} of {text:?}");
            let line = line(session, paragraph, start..end);
            let width = width(session, paragraph, start..end);
            let runs = line.runs.len() as i64;
            let difference = (width - line.width().to_mpt()).abs();
            assert!(difference <= runs, "{place}: {width}, {line:?}");
            let sum: i64 = (0..line.runs.len())
                .map(|r| line.run_width(r).to_mpt())
                .sum();
            assert_eq!(sum, line.width().to_mpt(), "{place}");

            // What changes at the start and at the end is known if the line is long enough and
            // does not begin or end inside of a cluster.
            let begins =
                |at| at == text.len() as u32 || clusters.iter().any(|c| c.range.start == at);
            let inside = places[number + 1..].iter().take_while(|&&at| at < end);
            let divided = (is_safe(start) && is_safe(end))
                || begins(start) && begins(end) && inside.filter(|&&at| is_safe(at)).count() > 3;
            if !divided || visible(&text[bytes(&(start..end))]) == 0 {
                continue;
            }
            let edges = |offset| {
                let at = fop_fonts::BreakOpportunity {
                    offset,
                    content_end: offset,
                    kind: fop_fonts::BreakKind::Allowed,
                };
                paragraph.edges(session, &at).expect("test: edges")
            };
            let positions = paragraph.position(end) - paragraph.position(start);
            let measured = edges(start).after + positions + edges(end).before;
            assert!(
                (measured - width).abs() <= runs + 2,
                "{place}: {measured}, {width}"
            );
            compared += 1;

            // Justification finds the gaps that the paragraph has.
            let gaps = paragraph.gaps(start..end);
            let mut line = line;
            let one = Length::from_millipoints(1);
            let rule = JustifyRule {
                space: one,
                ideograph: Length::ZERO,
            };
            let extra = Length::from_millipoints(1000 * gaps.spaces as i32 + 1);
            let left = line.justify(extra, rule);
            assert_eq!(left == extra, gaps.spaces == 0, "{place}");
            let rule = JustifyRule {
                space: Length::ZERO,
                ideograph: one,
            };
            let left = line.justify(extra, rule);
            assert_eq!(left == extra, gaps.ideographs == 0, "{place}");
        }
    }
    compared
}

fn visible(text: &str) -> usize {
    text.chars()
        .filter(|&c| c != '\n' && !fop_types::font_metrics::is_invisible(c))
        .count()
}

/// A part of the text shaped as a paragraph of its own is an independent
/// computation of the line. Not for Arabic, whose letters keep their forms.
#[test]
fn a_line_is_like_a_paragraph_of_its_own() {
    let session = session();
    for text in [
        "the office, AVAV fi-ffi\u{AD}fi V x",
        "東京、「大阪」。です",
    ] {
        let paragraph = shape(&session, text, any());
        check_parts(&session, &paragraph, &any());
    }
}

/// `offf`: the ligatures are `ff` and `f` here, and `f` and `ff` in a line that
/// begins with the second `f`. `Afi`: `A` is closer to an `f`, not to the ligature
/// `fi`, so a line that ends between `f` and `i` has the pair.
#[test]
fn a_safe_place_is_not_always_the_end_of_a_change() {
    let font = FontBuilder::new("Latin")
        .chars("oAx", 500)
        .chars("fi", 300)
        .char('\u{AD}', 0)
        .ligature("ff", 550)
        .ligature("fi", 480)
        .kern('A', 'f', -100);
    let session = FontSession::new(set(&[font]), POLICY);
    let paragraph = shape(&session, "offfx", any());
    assert_eq!(width(&session, &paragraph, 2..5), 10_500); // ff x
    let paragraph = shape(&session, "xAfi", any());
    assert_eq!(width(&session, &paragraph, 0..3), 12_000); // x A f, 100 closer
    let letters: Vec<char> = "offAix\u{AD}".chars().collect();
    let mut random = super::random::Random(4711);
    for _ in 0..150 {
        let text = random.text(&letters, 9);
        let paragraph = shape(&session, &text, any());
        check_parts(&session, &paragraph, &any());
    }
}

/// Compares each part of a paragraph in one style with a paragraph of its own.
pub fn check_parts(session: &FontSession, paragraph: &ShapedParagraph, style: &TextStyle) {
    let text = paragraph.text();
    let places: Vec<usize> = (0..=text.len())
        .filter(|&at| text.is_char_boundary(at))
        .collect();
    for (number, &start) in places.iter().enumerate() {
        for &end in &places[number + 1..] {
            let cut = line(session, paragraph, start as u32..end as u32);
            let alone = shape(session, &text[start..end], style.clone());
            let alone = line(session, &alone, 0..(end - start) as u32);
            let place = format!("{start}..{end} of {text:?}");
            assert_eq!(glyphs(&cut), glyphs(&alone), "{place}");
            assert_eq!(places_and_width(&cut), places_and_width(&alone), "{place}");
        }
    }
}

fn places_and_width(line: &ShapedLine) -> (Vec<i64>, Length) {
    (super::places(line), line.width())
}

#[test]
fn whole_runs_share_their_glyphs() {
    let session = session();
    let parts = [("ab ", any()), ("cd", any()), (" ef", any())];
    let (paragraph, _) = shape_parts(&session, &parts, BaseDirection::LeftToRight);
    let runs = paragraph.runs();
    assert_eq!(runs.len(), 3, "one run per span");
    assert_eq!(
        runs.iter().map(|run| run.span).collect::<Vec<_>>(),
        [0, 1, 2]
    );
    let line = line(&session, &paragraph, 1..8);
    assert!(Arc::ptr_eq(&line.runs[1].glyphs, &runs[1].glyphs));
    let part = line.part(1..2);
    assert!(Arc::ptr_eq(&part.runs[0].glyphs, &runs[1].glyphs));
    assert_eq!(part.width().to_mpt(), 10_000);
    assert_eq!(places(&part), [0, 5_000]);
    assert!(runs.iter().all(|run| run.kind == RunKind::Text));
}

/// Ligatures do not go across a span: another colour, or a link.
#[test]
fn no_ligature_across_spans() {
    let session = session();
    let parts = [("of", any()), ("fice", any())];
    let (paragraph, _) = shape_parts(&session, &parts, BaseDirection::LeftToRight);
    // o 500, f 300, fi 480, c 500, e 500
    assert_eq!(paragraph.position(6), 22_800);
}
