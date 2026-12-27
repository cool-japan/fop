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
