//! Random texts against simple computations that share no code with the crate

use super::*;
use fop_fonts::{JustifyRule, RunKind};
use fop_types::font_metrics::is_invisible;
use std::ops::Range;

/// Numbers that look random and are the same each time (xorshift)
pub struct Random(pub u64);

impl Random {
    pub fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 20) as usize % limit
    }

    pub fn text(&mut self, from: &[char], length: usize) -> String {
        (0..length).map(|_| from[self.below(from.len())]).collect()
    }
}

/// What the test fonts do with a character in text from left to right
#[derive(Clone, Copy, PartialEq, Debug)]
struct Letter {
    c: char,
    at: u32,
    span: usize,
    /// Number of the font, and whether the character stands in a Japanese run
    run: (usize, bool),
}

const KANJI: &str = "日本語東京、。「」\u{3000}";

fn is_kanji(c: char) -> bool {
    KANJI.contains(c)
}

/// A line as the specification describes it: glyphs with their places, the width,
/// and the places of the gaps
#[derive(Debug, PartialEq)]
struct Model {
    glyphs: Vec<(u16, i64)>,
    width: i64,
    spaces: Vec<usize>,
    ideographs: Vec<usize>,
    invisible: usize,
}

fn half_away_from_zero(units: i64, size: i64) -> i64 {
    let exact = units as f64 * size as f64 / 1000.0;
    (exact.abs() + 0.5).floor() as i64 * exact.signum() as i64
}

/// One glyph after the other, with ligatures, kerning and halves of the spacing
fn model(letters: &[Letter], styles: &[TextStyle]) -> Model {
    let fonts = [latin(), japanese()];
    let advance = |c: char| match c {
        'f' => 300,
        'i' | ' ' => 250,
        'A' | 'V' => 700,
        c if is_kanji(c) => 1000,
        _ => 500,
    };
    let mut out = Model {
        glyphs: Vec::new(),
        width: 0,
        spaces: Vec::new(),
        ideographs: Vec::new(),
        invisible: letters.iter().filter(|l| l.c == '\u{200B}').count(),
    };
    let visible = |l: &&Letter| l.c != '\u{200B}';
    let first = letters.iter().find(visible).map(|l| l.at);
    let last = letters.iter().rfind(visible).map(|l| l.at);
    let mut before = None;
    let mut start = 0;
    while start < letters.len() {
        let key = |l: &Letter| (l.span, l.run);
        let same = |l: &&Letter| key(l) == key(&letters[start]);
        let run = &letters[start..][..letters[start..].iter().take_while(same).count()];
        let style = &styles[run[0].span];
        let (size, spacing) = (style.size.to_mpt(), style.letter_spacing.to_mpt());
        let font = &fonts[run[0].run.0];
        let (mut units, mut room, mut at) = (0, 0, 0);
        while at < run.len() {
            let c = run[at].c;
            let rest: String = run[at..].iter().map(|l| l.c).collect();
            // Kerning does not see it either.
            let next = rest.chars().skip(1).find(|&c| c != '\u{200B}');
            let (glyph, wide, length) = match &rest[..] {
                r if spacing == 0 && r.starts_with("ffi") => (font.ligature_glyph(1), 760, 3),
                r if spacing == 0 && r.starts_with("fi") => (font.ligature_glyph(0), 480, 2),
                _ if (c, next) == ('A', Some('V')) => (font.glyph(c), 620, 1),
                _ if (c, next) == (' ', Some('V')) => (font.glyph(c), 220, 1),
                r if r.starts_with('\u{200B}') => (font.glyph(' '), 0, 1),
                // The font has no wide space, so HarfBuzz widens another one.
                r if r.starts_with('\u{3000}') => (font.glyph(' '), 1000, 1),
                _ => (font.glyph(c), advance(c), 1),
            };
            let both = match c {
                '\u{200B}' => 0,
                ' ' => style.word_spacing.to_mpt(),
                _ => spacing,
            };
            if both != 0 && Some(run[at].at) != first {
                room += both.div_euclid(2);
            }
            if is_kanji(c) && before.is_some_and(is_kanji) {
                out.ideographs.push(out.glyphs.len());
            }
            let place = out.width + half_away_from_zero(units, size) + room;
            out.glyphs.push((glyph, place));
            units += wide;
            if c == ' ' {
                out.spaces.push(out.glyphs.len());
            }
            if both != 0 && Some(run[at].at) != last {
                room += both - both.div_euclid(2);
            }
            if c != '\u{200B}' {
                before = Some(c);
            }
            at += length;
        }
        out.width += half_away_from_zero(units, size) + room;
        start += run.len();
    }
    out
}

/// The run of each character: the font that has it, and its script, where spaces
/// and other common characters join the text before
fn letters(parts: &[(&str, TextStyle)]) -> Vec<Letter> {
    let mut out: Vec<Letter> = Vec::new();
    let mut at = 0;
    for (span, (part, _)) in parts.iter().enumerate() {
        for c in part.chars() {
            let font = match c {
                '\u{200B}' => out.last().map_or(0, |l| l.run.0),
                c => usize::from(is_kanji(c) && c != '\u{3000}'),
            };
            let script = match c {
                c if is_kanji(c) => Some(true),
                c if c.is_ascii_alphabetic() => Some(false),
                _ => None,
            };
            let before = out.last().map(|l| l.run.1);
            // At the beginning, the text after decides.
            if let (Some(script), true) = (
                script,
                out.iter().all(|l| !l.c.is_alphabetic() && !is_kanji(l.c)),
            ) {
                out.iter_mut().for_each(|l| l.run.1 = script);
            }
            let script = script.or(before).unwrap_or(false);
            out.push(Letter {
                c,
                at,
                span,
                run: (font, script),
            });
            at += c.len_utf8() as u32;
        }
    }
    out
}

#[test]
fn lines_follow_the_model() {
    let session = session();
    let mut random = Random(0x9E37_79B9_7F4A_7C15);
    let alphabet: Vec<char> = "AVAVffiia  \u{200B}1日本、\u{3000}".chars().collect();
    let sizes = [10_000, 7_777, 333];
    let spacings = [0, 0, 1_001, -333, 500];
    let mut compared = 0;
    for _ in 0..400 {
        let texts: Vec<String> = (0..1 + random.below(3))
            .map(|_| {
                let length = 1 + random.below(7);
                // HarfBuzz makes ligatures across this space, which the model does not.
                random.text(&alphabet, length).replace("f\u{200B}", "f")
            })
            .collect();
        let styles: Vec<TextStyle> = texts
            .iter()
            .map(|_| TextStyle {
                size: Length::from_millipoints(sizes[random.below(3)]),
                letter_spacing: Length::from_millipoints(spacings[random.below(5)]),
                word_spacing: Length::from_millipoints(spacings[random.below(5)]),
                ..any()
            })
            .collect();
        let parts: Vec<(&str, TextStyle)> = texts
            .iter()
            .zip(&styles)
            .map(|(text, style)| (text.as_str(), style.clone()))
            .collect();
        let (paragraph, _) = shape_parts(&session, &parts, BaseDirection::LeftToRight);
        let all = letters(&parts);
        let mut places: Vec<u32> = all.iter().map(|l| l.at).collect();
        places.push(paragraph.text().len() as u32);
        for (number, &start) in places.iter().enumerate() {
            for (after, &end) in places.iter().enumerate().skip(number + 1) {
                let expected = model(&all[number..after], &styles);
                compare(&session, &paragraph, start..end, &expected);
                compared += 1;
            }
        }
    }
    assert!(compared > 10_000, "{compared}");
}

fn compare(session: &FontSession, paragraph: &ShapedParagraph, range: Range<u32>, model: &Model) {
    let place = || {
        format!(
            "{range:?} of {:?}, runs {:?}",
            paragraph.text(),
            paragraph
                .runs()
                .iter()
                .map(|r| (
                    r.font,
                    r.range.clone(),
                    r.size,
                    r.letter_spacing,
                    r.word_spacing
                ))
                .collect::<Vec<_>>()
        )
    };
    let mut line = line(session, paragraph, range.clone());
    let found: Vec<_> = glyphs(&line).into_iter().zip(places(&line)).collect();
    assert_eq!(found, model.glyphs, "{}", place());
    assert_eq!(line.width().to_mpt(), model.width, "{}", place());
    let width = paragraph.width(session, range.clone(), LineEnd::Plain);
    assert_eq!(width, Ok(model.width), "{}", place());
    if model.glyphs.len() > model.invisible {
        let gaps = paragraph.gaps(range.clone());
        let expected = [model.spaces.len(), model.ideographs.len()];
        assert_eq!(
            [gaps.spaces, gaps.ideographs].map(|n| n as usize),
            expected,
            "{}",
            place()
        );
    }
    // Justification: 200 for each space and 100 for each place between ideographs
    let rule = JustifyRule {
        space: Length::from_millipoints(200),
        ideograph: Length::from_millipoints(100),
    };
    let extra = 200 * model.spaces.len() + 100 * model.ideographs.len();
    let left = line.justify(Length::from_millipoints(extra as i32), rule);
    assert_eq!(left, Length::ZERO);
    let expected: Vec<i64> = (0..model.glyphs.len())
        .map(|n| {
            let count = |gaps: &[usize]| gaps.iter().filter(|&&gap| gap <= n).count() as i64;
            model.glyphs[n].1 + 200 * count(&model.spaces) + 100 * count(&model.ideographs)
        })
        .collect();
    assert_eq!(places(&line), expected, "{}", place());
    assert_eq!(line.width().to_mpt(), model.width + extra as i64);
}

fn hebrew() -> FontBuilder {
    FontBuilder::new("Hebrew").chars(HEBREW, 500)
}

const HEBREW: &str = "אבגab12 .-()[]<>";

/// The order of UAX #9 as `unicode-bidi` computes it for a line, with the rules L1,
/// L2 and L4
#[test]
fn lines_are_in_the_order_of_uax_9() {
    let session = FontSession::new(set(&[hebrew()]), POLICY);
    let mut random = Random(0x2545_F491_4F6C_DD1D);
    let alphabet: Vec<char> =
        "אבגאבab12 .-()[]<> \t\n\u{FFFC}\u{200F}\u{2067}\u{2066}\u{2069}\u{202B}\u{202E}\u{202C}"
            .chars()
            .collect();
    for round in 0..3_000 {
        let length = 1 + random.below(14);
        let text = random.text(&alphabet, length);
        let (base, level) = [
            (BaseDirection::LeftToRight, Some(unicode_bidi::Level::ltr())),
            (BaseDirection::RightToLeft, Some(unicode_bidi::Level::rtl())),
            (BaseDirection::Auto, None),
        ][round % 3];
        for family in ["Hebrew", "Helvetica, Hebrew"] {
            let (paragraph, _) = shape_parts(&session, &[(&text, style(family))], base);
            let bidi = unicode_bidi::BidiInfo::new(&text, level);
            for part in &bidi.paragraphs {
                let places: Vec<usize> = text
                    .char_indices()
                    .map(|(at, _)| at)
                    .chain([text.len()])
                    .filter(|at| part.range.contains(at) || *at == part.range.end)
                    .collect();
                let start = random.below(places.len() - 1);
                let end = start + 1 + random.below(places.len() - 1 - start);
                let range = places[start]..places[end];
                let (levels, runs) = bidi.visual_runs(part, range.clone());
                let mut expected = String::new();
                for run in runs {
                    if levels[run.start].is_rtl() {
                        expected.extend(text[run].chars().rev().map(mirrored));
                    } else {
                        expected.push_str(&text[run]);
                    }
                }
                expected.retain(|c| !is_invisible(c) && c != '\n');
                let line = line(&session, &paragraph, range.start as u32..range.end as u32);
                assert_eq!(
                    shown(&line),
                    expected,
                    "{range:?} of {text:?} {base:?} {family} {:?}",
                    line.runs
                        .iter()
                        .map(|r| (r.font, r.range.clone(), r.level))
                        .collect::<Vec<_>>()
                );
            }
        }
    }
}

fn mirrored(c: char) -> char {
    match c {
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '<' => '>',
        '>' => '<',
        c => c,
    }
}

/// What a reader sees from left to right
fn shown(line: &ShapedLine) -> String {
    let font = hebrew();
    let mut out = String::new();
    for (number, run) in line.runs.iter().enumerate() {
        if run.kind == RunKind::Object {
            out.push('\u{FFFC}');
        }
        for glyph in line.part(number..number + 1).positions() {
            let c = glyph
                .cluster_text
                .chars()
                .find(|&c| !is_invisible(c) && c != '\n');
            let Some(c) = c else { continue };
            assert!(!glyph.missing, "{c:?}");
            out.push(match run.font {
                _ if c == '\t' => c,
                FontKey::Standard(_) => char::from(glyph.glyph.0 as u8),
                FontKey::Face(_) => HEBREW
                    .chars()
                    .find(|&c| font.glyph(c) == glyph.glyph.0)
                    .unwrap_or('?'),
            });
        }
    }
    out
}

/// Every character that no font has gives a mark, except for the invisible ones,
/// which take no room. Checked with the invisible ones and a sample of the others.
#[test]
fn every_character_is_seen_or_invisible() {
    let session = session();
    let is_hidden =
        |c| is_invisible(c) || matches!(c, '\n'..='\r' | '\u{85}' | '\u{2028}' | '\u{2029}');
    let all = ('\0'..=char::MAX).filter(|&c| c != '\u{FFFC}');
    let some = all.filter(|&c| {
        // Tags and selectors are in the plane U+E0000.
        let number = u32::from(c);
        is_hidden(c) && number < 0xE0000 || number % 211 == 0 || (0x2000..0x2100).contains(&number)
    });
    let all: Vec<char> = some.collect();
    for family in ["Latin", "Helvetica"] {
        for part in all.chunks(500) {
            let text: String = part.iter().flat_map(|&c| ['a', c]).collect();
            let paragraph = shape(&session, &text, style(family));
            let line = line(&session, &paragraph, 0..text.len() as u32);
            let mut glyphs = line.positions().peekable();
            while let Some(glyph) = glyphs.next() {
                let next = glyphs.peek().map_or(line.width(), |next| next.x);
                let c = glyph.cluster_text.chars().next();
                let c = c.expect("test: a character");
                assert_eq!(next > glyph.x, !is_hidden(c), "{family} {c:?}");
                // Glyph 0 is the mark.
                assert_eq!(glyph.missing, glyph.glyph.0 == 0, "{family} {c:?}");
            }
        }
    }
}

/// Widths, positions, gaps and the text itself, for each range of texts with several
/// styles in both directions
#[test]
fn widths_of_mixed_text() {
    let session = session();
    let mut random = Random(0xDA94_2042_E4DD_58B5);
    let alphabet: Vec<char> =
        "AVffi  1(باب日本、\u{3000}\u{200B}\u{AD}\u{200D}\u{301}\u{FFFC}\u{202B}\u{202C}\nЖ"
            .chars()
            .collect();
    let spacings = [0, 0, 1_001, -333, 500];
    for round in 0..150 {
        let texts: Vec<String> = (0..1 + random.below(3))
            .map(|_| {
                let length = 3 + random.below(8);
                random.text(&alphabet, length)
            })
            .collect();
        let mut parts = Vec::new();
        for text in &texts {
            let mut style = any();
            style.letter_spacing = Length::from_millipoints(spacings[random.below(5)]);
            style.word_spacing = Length::from_millipoints(spacings[random.below(5)]);
            parts.push((text.as_str(), style));
        }
        let base = [BaseDirection::LeftToRight, BaseDirection::RightToLeft][round % 2];
        let (paragraph, _) = shape_parts(&session, &parts, base);
        super::widths::check_ranges(&session, &paragraph, "random");
    }
}

/// A font without a space has nothing to put in the place of an invisible character.
#[test]
fn no_text_is_lost_in_a_font_without_a_space() {
    let font = FontBuilder::new("Hebrew").chars("אבab", 500);
    let session = FontSession::new(set(&[font]), POLICY);
    let mut random = Random(0x9FB2_1C65_1E98_DF25);
    let alphabet: Vec<char> = "אבab\u{200D}\u{200B}\u{AD}\u{202B}\u{202C}\u{1}\n"
        .chars()
        .collect();
    for round in 0..500 {
        let length = 1 + random.below(8);
        let text = random.text(&alphabet, length);
        let base = [BaseDirection::LeftToRight, BaseDirection::RightToLeft][round % 2];
        let (paragraph, _) = shape_parts(&session, &[(&text, style("Hebrew"))], base);
        super::widths::check_ranges(&session, &paragraph, "without a space");
    }
}
