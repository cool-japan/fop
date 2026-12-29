//! Long texts: the work grows with the length and not faster

use super::*;
use fop_fonts::{FontError, HarfrustShaper, ShapeItem, ShapedGlyph, TextShaper};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Counts the bytes that are shaped, and the calls.
struct Counter {
    shaper: HarfrustShaper,
    bytes: Arc<AtomicUsize>,
}

impl TextShaper for Counter {
    fn shape(&self, item: &ShapeItem<'_>, out: &mut Vec<ShapedGlyph>) -> Result<(), FontError> {
        self.bytes.fetch_add(item.range.len(), Ordering::Relaxed);
        self.shaper.shape(item, out)
    }
}

fn counting() -> (FontSession, Arc<AtomicUsize>) {
    let bytes = Arc::new(AtomicUsize::new(0));
    let counter = Counter {
        shaper: HarfrustShaper::new(),
        bytes: Arc::clone(&bytes),
    };
    let font = latin().kern('V', 'A', -40);
    let fonts = set(&[font]);
    (
        FontSession::with_shaper(fonts, POLICY, Box::new(counter)),
        bytes,
    )
}

/// The bytes that are shaped for the paragraph, and then for a line up to each of
/// the breaks
fn work(text: &str) -> (usize, usize) {
    let (session, bytes) = counting();
    let paragraph = shape(&session, text, any());
    assert_eq!(paragraph.runs().len(), 1);
    let first = bytes.swap(0, Ordering::Relaxed);
    let mut start = 0;
    for at in paragraph.breaks() {
        let is_safe = |offset| {
            let clusters = paragraph.clusters();
            let next = clusters.partition_point(|c| c.range.start < offset);
            clusters.get(next).is_none_or(|c| c.safe_to_break)
        };
        assert!(at.offset as usize == text.len() || !is_safe(at.offset));
        let range = start..at.content_end;
        let width = paragraph.width(&session, range.clone(), LineEnd::Plain);
        let line = paragraph.line(&session, range, LineEnd::Plain);
        let line = line.expect("test: a line");
        assert_eq!(width, Ok(line.width().to_mpt()));
        start = at.offset;
    }
    (first, bytes.load(Ordering::Relaxed))
}

/// The word begins with V, which the space before it is kerned with, so no line can
/// begin without shaping again. It ends before the first letter that is safe.
#[test]
fn one_megabyte_with_unsafe_breaks() {
    let word = "Vabcdefgh ";
    let (small, reshaped_small) = work(&word.repeat(25_000));
    let (large, reshaped) = work(&word.repeat(100_000));
    assert_eq!((small, large), (250_000, 1_000_000));
    // `V`, and `a` to see that nothing changes behind it, once for the width and once
    // for the line, for each word but the first
    assert_eq!(reshaped_small, 2 * 2 * (25_000 - 1));
    assert_eq!(reshaped, 2 * 2 * (100_000 - 1));
}

/// Without any safe place, a line is shaped again as a whole, but nothing else.
#[test]
fn a_long_word_without_safe_places() {
    let (session, bytes) = counting();
    let text = "AV".repeat(50_000);
    let paragraph = shape(&session, &text, any());
    assert_eq!(bytes.swap(0, Ordering::Relaxed), text.len());
    let mut start = 0;
    for at in paragraph
        .emergency_breaks(0..text.len() as u32)
        .skip(39)
        .step_by(40)
    {
        let line = paragraph.line(&session, start..at, LineEnd::Plain);
        // 40 letters of 700, 20 pairs `AV` and 19 pairs `VA`
        let expected = 10 * (40 * 700 - 20 * 80 - 19 * 40);
        assert_eq!(line.expect("test: a line").width().to_mpt(), expected);
        start = at;
    }
    assert!(bytes.load(Ordering::Relaxed) <= text.len());
}

/// 10,000 spans of 40 characters, more than a `Length` can hold
#[test]
fn many_spans() {
    let session = session();
    let style = Arc::new(TextStyle {
        size: Length::from_millipoints(12_000),
        ..any()
    });
    let part = "abcdeghjklmnopqrstuvwxyzabcdeghjklmnopqr";
    let text = part.repeat(10_000);
    let spans: Vec<TextSpan> = (0..10_000)
        .map(|n| TextSpan {
            range: n * 40..(n + 1) * 40,
            style: Arc::clone(&style),
        })
        .collect();
    let (ctx, _) = context();
    let input = ParagraphInput {
        text: &text,
        spans: &spans,
        base_direction: BaseDirection::LeftToRight,
        line_break: LineBreakRule::Strict,
        word_breaks: &[],
    };
    let paragraph = session.shape_paragraph(&ctx, &input).expect("test: shaped");
    assert_eq!(paragraph.runs().len(), 10_000);
    // 40 letters of 500 units at 12pt
    let width = 10_000_i64 * 240_000;
    assert!(width > i64::from(i32::MAX));
    assert_eq!(paragraph.position(text.len() as u32), width);
    let all = paragraph.width(&session, 20..text.len() as u32 - 20, LineEnd::Plain);
    assert_eq!(all, Ok(width - 240_000));
}

/// Characters that could cost time for each of their neighbours
#[test]
fn a_hundred_thousand_of_a_kind() {
    let session = session();
    for c in [
        "\u{AD}",
        "\u{301}",
        "\u{2067}",
        "\u{202B}",
        "\u{200D}",
        "(",
        "\n",
        "\u{1F1E6}",
        "\u{FFFC}",
    ] {
        let text = format!("a{}", c.repeat(100_000));
        let paragraph = shape(&session, &text, any());
        let end = text.len() as u32;
        let line = paragraph.line(&session, 0..end, LineEnd::Plain);
        let line = line.expect("test: a line");
        assert!(line.width().to_mpt() >= 5_000, "{c:?}");
        assert_eq!(paragraph.clusters().last().map(|c| c.range.end), Some(end));
    }
}
