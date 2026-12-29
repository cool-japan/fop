//! Shaping, itemising, paragraphs and lines, with fonts made by the test

#[path = "../support/mod.rs"]
#[allow(dead_code)]
mod support;

mod bidi;
mod breaks;
mod hostile;
mod justify;
mod missing;
mod random;
mod session;
mod spacing;
mod system;
mod widths;

use fop_context::CollectSink;
use fop_fonts::{
    BaseDirection, FontKey, FontPolicy, FontRequest, FontSession, FontSet, FontSetBuilder,
    LineBreakRule, LineEnd, ParagraphInput, ShapedLine, ShapedParagraph, StandardFonts, TextSpan,
    TextStyle,
};
use fop_types::Length;
use std::sync::Arc;
use support::build_font::{collection, FontBuilder};
use support::context;

/// 10pt: a font unit of the test fonts is 10 millipoints.
pub const SIZE: Length = Length::from_millipoints(10_000);

pub const POLICY: FontPolicy = FontPolicy {
    need_embedding: true,
    standard_fonts: StandardFonts::ByName,
};

/// Latin: small letters 500, except `f` 300 and `i` 250; capitals 700, space 250,
/// hyphens 350. Ligatures `fi` 480 and `ffi` 760. `AV` is 80 closer, and a space
/// before `V` 30 narrower.
pub fn latin() -> FontBuilder {
    FontBuilder::new("Latin")
        .chars("abcdeghjklmnopqrstuvwxyz0123456789.,()“”", 500)
        .chars("ABCDEFGHIJKLMNOPQRSTUVWXYZ", 700)
        .char('f', 300)
        .char('i', 250)
        .char(' ', 250)
        .chars("-\u{2010}", 350)
        .ligature("fi", 480)
        .ligature("ffi", 760)
        .kern('A', 'V', -80)
        .kern(' ', 'V', -30)
}

/// Characters of 1000 each; the space of a Japanese font is narrower.
pub fn japanese() -> FontBuilder {
    FontBuilder::new("Japanese")
        .chars(
            "日本語東京大阪組版漢字のはがですキャッシュー々、。「」・\u{3000}",
            1000,
        )
        .char(' ', 300)
}

/// Letters with their forms for the places in a word: isolated, final, initial and
/// medial. HarfBuzz takes them for a font without rules of its own.
pub fn arabic() -> FontBuilder {
    let forms = [
        ('\u{FE8D}', 210), // alef: isolated and final
        ('\u{FE8E}', 211),
        ('\u{FE8F}', 610), // beh
        ('\u{FE90}', 611),
        ('\u{FE91}', 612),
        ('\u{FE92}', 613),
    ];
    let font = FontBuilder::new("Arabic")
        .char(' ', 200)
        .chars("اب", 900)
        .chars("()", 400);
    forms
        .into_iter()
        .fold(font, |font, (c, width)| font.char(c, width))
}

pub fn set(fonts: &[FontBuilder]) -> Arc<FontSet> {
    let (ctx, _) = context();
    let set = FontSetBuilder::new().add_bytes(collection(fonts).into());
    set.build(&ctx).expect("test: not stopped")
}

pub fn session() -> FontSession {
    FontSession::new(set(&[latin(), japanese(), arabic()]), POLICY)
}

pub fn style(families: &str) -> TextStyle {
    TextStyle::new(FontRequest::new(families), SIZE)
}

/// Without regard to the font that has the character first
pub fn any() -> TextStyle {
    style("Latin, Japanese, Arabic")
}

pub fn spans(parts: &[(&str, TextStyle)]) -> (String, Vec<TextSpan>) {
    let mut text = String::new();
    let mut spans = Vec::new();
    for (part, style) in parts {
        let start = text.len() as u32;
        text.push_str(part);
        spans.push(TextSpan {
            range: start..text.len() as u32,
            style: Arc::new(style.clone()),
        });
    }
    (text, spans)
}

pub fn shape_parts(
    session: &FontSession,
    parts: &[(&str, TextStyle)],
    base_direction: BaseDirection,
) -> (ShapedParagraph, Arc<CollectSink>) {
    let (text, spans) = spans(parts);
    let (ctx, sink) = context();
    let input = ParagraphInput {
        text: &text,
        spans: &spans,
        base_direction,
        line_break: LineBreakRule::Strict,
        word_breaks: &[],
    };
    let shaped = session.shape_paragraph(&ctx, &input);
    (shaped.expect("test: shaped"), sink)
}

pub fn shape(session: &FontSession, text: &str, style: TextStyle) -> ShapedParagraph {
    shape_parts(session, &[(text, style)], BaseDirection::LeftToRight).0
}

/// The line for a range; checks that no text is lost and that its parts add up.
pub fn line(
    session: &FontSession,
    paragraph: &ShapedParagraph,
    range: std::ops::Range<u32>,
) -> ShapedLine {
    let line = paragraph.line(session, range.clone(), LineEnd::Plain);
    let line = line.expect("test: a line");
    assert_eq!(text_of(&line), paragraph.text()[bytes(&range)]);
    line
}

pub fn bytes(range: &std::ops::Range<u32>) -> std::ops::Range<usize> {
    range.start as usize..range.end as usize
}

/// The text of the line in reading order, from its glyphs and objects
pub fn text_of(line: &ShapedLine) -> String {
    let mut parts: Vec<(u32, String)> = Vec::new();
    for number in 0..line.runs.len() {
        let run = &line.runs[number];
        if run.glyphs.is_empty() {
            parts.push((run.range.start, line.text[bytes(&run.range)].into()));
            continue;
        }
        let part = line.part(number..number + 1);
        let glyphs: Vec<_> = part.positions().collect();
        assert_eq!(glyphs.len(), run.glyphs.len());
        for (placed, glyph) in glyphs.iter().zip(run.glyphs.iter()) {
            if placed.first_of_cluster {
                parts.push((glyph.cluster, placed.cluster_text.into()));
            }
        }
    }
    parts.sort();
    parts.into_iter().map(|(_, text)| text).collect()
}

/// The glyphs of a font from left to right, by the numbers of the builder
pub fn glyphs(line: &ShapedLine) -> Vec<u16> {
    line.positions().map(|placed| placed.glyph.0).collect()
}

/// The left edges of the glyphs in millipoints
pub fn places(line: &ShapedLine) -> Vec<i64> {
    line.positions().map(|placed| placed.x.to_mpt()).collect()
}

pub fn position_of(font: FontKey) -> Option<usize> {
    match font {
        FontKey::Face(id) => Some(id.position()),
        FontKey::Standard(_) => None,
    }
}
