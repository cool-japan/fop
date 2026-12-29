//! The session: caches, heights of lines, errors

use super::*;
use fop_context::{CancelToken, Context, StopReason};
use fop_fonts::{FontError, FontFeature, LanguageTag, LineMetrics, ShapeItem, TextShaper};
use support::events;

#[test]
fn a_line_is_shaped_once() {
    let session = session();
    let (ctx, sink) = context();
    let shape = |text, style: &TextStyle| {
        let line = session.shape_line(&ctx, text, style);
        line.expect("test: a line")
    };
    let first = shape("office Ж", &any());
    assert_eq!(first.width().to_mpt(), 22_600 + 2_500 + 5_000);
    assert!(Arc::ptr_eq(&first, &shape("office Ж", &any())));
    assert_eq!(events(&sink, "code").len(), 1);
    let larger = TextStyle {
        size: Length::from_millipoints(20_000),
        ..any()
    };
    assert_eq!(shape("office Ж", &larger).width().to_mpt(), 60_200);
    assert_eq!(shape("", &any()).width(), Length::ZERO);
    assert_eq!(shape("باب", &any()).runs[0].level, 1);
}

/// hhea: 900 above and 300 below. Neither a font for one character nor a missing
/// family changes the result, and nothing is reported.
#[test]
fn heights_of_the_first_font() {
    let font = latin().hhea_line([900, -300, 50]);
    let session = FontSession::new(set(&[font, japanese().hhea_line([1160, -288, 0])]), POLICY);
    let expected = LineMetrics {
        ascent: Length::from_millipoints(9_000),
        descent: Length::from_millipoints(3_000),
        x_height: Length::from_millipoints(4_800),
        cap_height: Length::from_millipoints(6_900),
    };
    let request = FontRequest::new("Nowhere, Latin, Japanese");
    assert_eq!(session.primary_metrics(&request, SIZE), expected);
    // The text still reports what it needs to.
    let (ctx, sink) = context();
    let unknown = style("Nowhere");
    let _ = session.primary_metrics(&unknown.font, SIZE);
    session
        .shape_line(&ctx, "a", &unknown)
        .expect("test: a line");
    assert_eq!(
        events(&sink, "families"),
        [("fonts.family-not-found", "Nowhere".to_owned())]
    );

    let paragraph = shape(&session, "a日", style("Latin, Japanese"));
    let line = line(&session, &paragraph, 0..4);
    let metrics = line.metrics();
    assert_eq!(
        (metrics.ascent.millipoints(), metrics.descent.millipoints()),
        (11_600, 3_000)
    );
}

/// The baseline and the underline of a text come from the first font of its style,
/// also where the glyphs, the hyphen or an object do not.
#[test]
fn every_run_knows_the_first_font_of_its_style() {
    let fonts = [
        latin().hhea_line([900, -300, 50]),
        japanese().hhea_line([1160, -288, 0]),
    ];
    let session = FontSession::new(set(&fonts), POLICY);
    let parts = [
        ("a日\u{FFFC}Ж", style("Nowhere, Latin, Japanese")),
        ("日a本\u{AD}", style("Japanese, Helvetica")),
    ];
    let (paragraph, _) = shape_parts(&session, &parts, BaseDirection::LeftToRight);
    let length = paragraph.text().len() as u32;
    let line = paragraph.line(&session, 0..length, LineEnd::Hyphen);
    let line = line.expect("test: a line");
    let found: Vec<_> = line
        .runs
        .iter()
        .map(|run| {
            let ascent = |font| session.fonts().set().metrics(font).ascent;
            (run.span, ascent(run.font), ascent(run.primary))
        })
        .collect();
    // Helvetica: ascender 718 (Helvetica.afm)
    let expected = [
        (0, 900, 900),
        (0, 1160, 900),
        (0, 900, 900),
        (0, 900, 900),
        (1, 1160, 1160),
        (1, 718, 1160),
        (1, 1160, 1160),
        (1, 718, 1160),
    ];
    assert_eq!(found, expected);
    for run in &line.part(1..5).runs {
        let style = &parts[run.span as usize].1;
        let metrics = session.fonts().set().metrics(run.primary);
        let expected = session.primary_metrics(&style.font, SIZE);
        assert_eq!(metrics.ascent * 10, expected.ascent.millipoints());
    }
}

#[test]
fn no_font_for_an_output_that_must_contain_its_fonts() {
    let policy = FontPolicy {
        standard_fonts: StandardFonts::MustEmbed,
        ..POLICY
    };
    let session = FontSession::new(FontSet::standard_only(), policy);
    let metrics = session.primary_metrics(&FontRequest::new("Helvetica"), SIZE);
    assert_eq!(metrics.ascent.millipoints(), 8_000);
    let (ctx, _) = context();
    let error = session.shape_line(&ctx, "a", &style("Helvetica"));
    let error = error.expect_err("test: an error").to_string();
    assert!(
        error.contains("the output must contain its fonts"),
        "{error}"
    );
}

#[test]
fn spans_have_to_cover_the_text() {
    let session = session();
    let (ctx, _) = context();
    let style = Arc::new(any());
    let shape = |ranges: &[(u32, u32)]| {
        let span = |&(start, end): &(u32, u32)| TextSpan {
            range: start..end,
            style: Arc::clone(&style),
        };
        let spans: Vec<_> = ranges.iter().map(span).collect();
        let input = ParagraphInput {
            text: "日a",
            spans: &spans,
            base_direction: BaseDirection::LeftToRight,
            line_break: LineBreakRule::Strict,
            word_breaks: &[],
        };
        session.shape_paragraph(&ctx, &input).map(|_| ())
    };
    let error = |text: &str| Err(FontError::Other(text.into()));
    assert_eq!(shape(&[(0, 3), (3, 3), (3, 4)]), Ok(()));
    assert_eq!(shape(&[(0, 3)]), error("there are styles for 3 of 4 bytes"));
    let split = "the style for bytes 0..1 does not continue the one that ends at 0";
    assert_eq!(shape(&[(0, 1), (1, 4)]), error(split));
    let gap = "the style for bytes 3..4 does not continue the one that ends at 0";
    assert_eq!(shape(&[(3, 4)]), error(gap));
}

#[test]
fn a_cancelled_job_stops() {
    let session = session();
    let token = CancelToken::default();
    let ctx = Context::builder().cancel_token(token.clone()).build();
    let ctx = ctx.expect("test: context");
    token.cancel();
    let line = session.shape_line(&ctx, "a", &any());
    assert_eq!(
        line.map(|_| ()),
        Err(FontError::Stopped(StopReason::Cancelled))
    );
}

/// What a shaper of the caller is asked for
#[derive(Clone, Default)]
struct Recorder(Arc<std::sync::Mutex<Vec<String>>>);

impl TextShaper for Recorder {
    fn shape(
        &self,
        item: &ShapeItem<'_>,
        out: &mut Vec<fop_fonts::ShapedGlyph>,
    ) -> Result<(), FontError> {
        let seen = format!(
            "{} {:?} {:?} {:?}",
            &item.text[item.range.clone()],
            item.script,
            item.direction,
            item.features
        );
        self.0.lock().expect("test: lock").push(seen);
        fop_fonts::HarfrustShaper::new().shape(item, out)
    }
}

#[test]
fn runs_by_script_and_features() {
    let recorder = Recorder::default();
    let fonts = set(&[latin(), japanese(), arabic()]);
    let session = FontSession::with_shaper(fonts, POLICY, Box::new(recorder.clone()));
    let mut style = any();
    style.font.language = LanguageTag::parse("ja");
    style.features.push(FontFeature {
        tag: *b"palt",
        value: 1,
    });
    shape(&session, "(ab) 漢字のキャ、ب", style);
    let seen = recorder.0.lock().expect("test: lock").clone();
    let expected = [
        "(ab)  Script(Latn) LeftToRight [palt=1]",
        "漢字のキャ、 Script(Hira) LeftToRight [palt=1]",
        "ب Script(Arab) RightToLeft [palt=1]",
    ];
    assert_eq!(seen, expected);
}

#[test]
fn a_session_is_shared_between_threads() {
    fn shared<T: Send + Sync>() {}
    shared::<FontSession>();
    shared::<ShapedParagraph>();
    shared::<ShapedLine>();
}

/// GSUB of the Latin test font has `liga`, and GPOS has `kern`.
#[test]
fn features_of_the_first_font() {
    let session = session();
    let has = |families: &str, tag: &[u8; 4]| {
        let request = FontRequest::new(families);
        session.has_feature(&request, *tag)
    };
    assert!(has("Latin", b"liga"));
    assert!(has("Nowhere, Latin", b"kern"));
    assert!(!has("Latin", b"smcp"));
    assert!(!has("Japanese, Latin", b"liga"));
    assert!(!has("Helvetica, Latin", b"liga"));
}

/// Returns clusters that a paragraph cannot use.
struct Broken(fn(&mut Vec<fop_fonts::ShapedGlyph>));

impl TextShaper for Broken {
    fn shape(
        &self,
        item: &ShapeItem<'_>,
        out: &mut Vec<fop_fonts::ShapedGlyph>,
    ) -> Result<(), FontError> {
        fop_fonts::HarfrustShaper::new().shape(item, out)?;
        (self.0)(out);
        Ok(())
    }
}

#[test]
fn wrong_clusters_are_an_error() {
    let damages: [fn(&mut Vec<fop_fonts::ShapedGlyph>); 4] = [
        |glyphs| glyphs.reverse(),
        |glyphs| glyphs[0].cluster = 1,
        |glyphs| glyphs[2].cluster = 1000,
        // Inside of the second character
        |glyphs| glyphs[2].cluster = 2,
    ];
    let (ctx, _) = context();
    for damage in damages {
        let fonts = set(&[latin().char('\u{E9}', 500)]);
        let session = FontSession::with_shaper(fonts, POLICY, Box::new(Broken(damage)));
        let error = session.shape_line(&ctx, "a\u{E9}b", &any()).map(|_| ());
        let expected = "the shaper returned clusters that do not divide the bytes 0..4";
        assert_eq!(error, Err(FontError::Other(expected.into())));
    }
}

/// A hostile font at a hostile size: 16 units per em and advances of 65535. The sum
/// is beyond an `i64`, so the places of the runs stay at a bound.
#[test]
fn sums_beyond_all_measure() {
    let head = {
        let font = latin().build();
        let count = u16::from_be_bytes([font[4], font[5]]) as usize;
        let entry = (0..count)
            .map(|n| 12 + 16 * n)
            .find(|&at| &font[at..at + 4] == b"head");
        let entry = entry.expect("test: head");
        let number = |at: usize| {
            u32::from_be_bytes([font[at], font[at + 1], font[at + 2], font[at + 3]]) as usize
        };
        let mut head = font[number(entry + 8)..][..number(entry + 12)].to_vec();
        head[18..20].copy_from_slice(&16u16.to_be_bytes());
        head
    };
    let font = FontBuilder::new("Latin")
        .char('a', u16::MAX)
        .table(b"head", head);
    let session = FontSession::new(set(&[font]), POLICY);
    let huge = TextStyle {
        size: Length::MAX,
        ..any()
    };
    let part = "a".repeat(100_000);
    let parts: Vec<_> = (0..12).map(|_| (part.as_str(), huge.clone())).collect();
    let (paragraph, _) = shape_parts(&session, &parts, BaseDirection::LeftToRight);
    let end = paragraph.text().len() as u32;
    // The start of the last run is at the bound.
    let run = 100_000 * 65_535 * (Length::MAX.to_mpt() / 16 + 1) - 100_000 * 65_535 / 16;
    let difference = paragraph.position(end) - i64::MAX / 4 - run;
    assert!(difference.abs() <= 1, "{difference}");
    let line = paragraph.line(&session, 0..end, LineEnd::Plain);
    let line = line.expect("test: a line");
    assert_eq!(line.width(), Length::MAX);
    assert_eq!(
        line.positions().last().map(|glyph| glyph.x),
        Some(Length::MAX)
    );
}
