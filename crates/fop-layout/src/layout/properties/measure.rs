//! The width of text

use crate::area::{Area, AreaContent, FontStretch, FontStyle, FontVariant, TraitSet};
use crate::layout::TextAlign;
use crate::Services;
use fop_context::{Action, Context, Event, EventSink};
use fop_core::ComputedStyle;
use fop_fonts::{
    BaseDirection, FontFeature, FontPolicy, FontRequest, FontSession, FontSet, JustifyRule,
    LanguageTag, LineBreakRule, ParagraphInput, ShapedLine, ShapedParagraph, Slant, StandardFonts,
    Stretch, TextSpan, TextStyle,
};
use fop_resources::{DenyAll, ImageStore, ImageStoreOptions};
use fop_types::{FopError, Length, Result};
use std::sync::Arc;

/// Estimate the pixel width of a text string given font properties.
/// Uses approximate character width metrics. The layout measures with the fonts
/// of the job instead, see [`Services`](crate::Services).
///
/// Returns estimated width in points.
///
/// # Examples
///
/// ```
/// use fop_layout::measure_text_width;
/// use fop_types::Length;
///
/// let width = measure_text_width("Hello", Length::from_pt(12.0), None);
/// assert!(width.to_pt() > 0.0);
/// ```
pub fn measure_text_width(text: &str, font_size: Length, font_weight: Option<u16>) -> Length {
    if text.is_empty() {
        return Length::ZERO;
    }

    // Average character width approximation:
    // - Normal weight: ~0.5 × font-size per character (for Latin)
    // - Bold: ~0.55 × font-size
    // - CJK characters: ~1.0 × font-size (full-width)
    let weight_factor = match font_weight {
        Some(w) if w >= 600 => 0.55,
        _ => 0.50,
    };

    let mut total_width = 0.0_f64;
    for ch in text.chars() {
        let char_factor = if is_cjk(ch) {
            1.0
        } else if ch == ' ' {
            0.25
        } else if r#"iIl1!|.,;'"#.contains(ch) {
            0.3
        } else if "mMwW".contains(ch) {
            0.7
        } else {
            weight_factor
        };
        total_width += char_factor;
    }

    Length::from_pt(total_width * font_size.to_pt())
}

/// Check if a character is a CJK (Chinese/Japanese/Korean) character
fn is_cjk(ch: char) -> bool {
    matches!(ch,
        '\u{3000}'..='\u{9FFF}'   // CJK Unified Ideographs + common CJK
        | '\u{AC00}'..='\u{D7AF}' // Korean Hangul syllables
        | '\u{F900}'..='\u{FAFF}' // CJK Compatibility Ideographs
        | '\u{FF00}'..='\u{FFEF}' // Halfwidth and Fullwidth Forms
    )
}

/// The services that a layout engine or a line breaker works with
#[derive(Debug)]
pub(crate) enum EngineServices<'a> {
    /// Those of the job
    Given(Services<'a>),
    /// Its own, with the standard fonts only
    Own(Box<OwnServices>),
}

#[derive(Debug)]
pub(crate) struct OwnServices {
    ctx: Context,
    fonts: FontSession,
    images: ImageStore,
}

impl EngineServices<'_> {
    /// Services with the standard fonts and without images
    pub(crate) fn standard() -> Self {
        let policy = FontPolicy {
            need_embedding: false,
            standard_fonts: StandardFonts::ByName,
        };
        // Only a deadline without a clock could fail.
        let ctx = Context::builder().sink(Arc::new(DebugSink)).build();
        Self::Own(Box::new(OwnServices {
            ctx: ctx.unwrap_or_default(),
            fonts: FontSession::new(FontSet::standard_only(), policy),
            images: ImageStore::new(Arc::new(DenyAll), ImageStoreOptions::default()),
        }))
    }

    pub(crate) fn get(&self) -> Services<'_> {
        match self {
            Self::Given(services) => *services,
            Self::Own(own) => Services {
                ctx: &own.ctx,
                fonts: &own.fonts,
                images: &own.images,
                base: None,
            },
        }
    }
}

/// Receives the events of an engine without services of a job.
///
/// Such an engine knows the standard fonts only. The renderer that paints its areas
/// may have the fonts that are missing here, and reports those that it lacks, so a
/// warning would be repeated or wrong.
#[derive(Debug)]
struct DebugSink;

impl EventSink for DebugSink {
    fn on_event(&self, event: &Event) -> Action {
        log::debug!("{event} [{}]", event.id);
        Action::Continue
    }
}

/// The style in which text with these traits is shaped
pub fn text_style(traits: &TraitSet, services: Services<'_>) -> TextStyle {
    let font = FontRequest {
        weight: traits.font_weight.unwrap_or(400),
        slant: match traits.font_style {
            None | Some(FontStyle::Normal) => Slant::Normal,
            Some(FontStyle::Italic) => Slant::Italic,
            Some(FontStyle::Oblique) => Slant::Oblique,
        },
        stretch: match traits.font_stretch.unwrap_or_default() {
            FontStretch::UltraCondensed => Stretch::UltraCondensed,
            FontStretch::ExtraCondensed => Stretch::ExtraCondensed,
            FontStretch::Condensed => Stretch::Condensed,
            FontStretch::SemiCondensed => Stretch::SemiCondensed,
            FontStretch::Normal => Stretch::Normal,
            FontStretch::SemiExpanded => Stretch::SemiExpanded,
            FontStretch::Expanded => Stretch::Expanded,
            FontStretch::ExtraExpanded => Stretch::ExtraExpanded,
            FontStretch::UltraExpanded => Stretch::UltraExpanded,
        },
        language: traits.xml_lang.as_deref().and_then(LanguageTag::parse),
        ..FontRequest::new(traits.font_family.as_deref().unwrap_or_default())
    };
    // Without the feature, small capitals would have to be imitated, which neither
    // this engine nor the renderers do.
    let small_caps = traits.font_variant == Some(FontVariant::SmallCaps)
        && services.fonts.has_feature(&font, *b"smcp");
    TextStyle {
        font,
        size: traits
            .font_size
            .unwrap_or(ComputedStyle::initial().font.size),
        letter_spacing: traits.letter_spacing.unwrap_or_default(),
        word_spacing: traits.word_spacing.unwrap_or_default(),
        features: small_caps
            .then_some(FontFeature {
                tag: *b"smcp",
                value: 1,
            })
            .into_iter()
            .collect(),
    }
}

/// `text` as one line in the font of `traits`, with its natural width
///
/// This is the only way in which the engine measures text. The areas get the same
/// lines, so what is painted is what was measured.
pub(crate) fn shape_text(
    text: &str,
    traits: &TraitSet,
    services: Services<'_>,
) -> Result<Arc<ShapedLine>> {
    let style = text_style(traits, services);
    Ok(services.fonts.shape_line(services.ctx, text, &style)?)
}

/// The width of `text` on one line, with kerning and spacing
///
/// The sum over the words of a line can differ from the width of the line, because
/// there is kerning next to spaces, too, and letter-spacing. Measure the line.
pub(crate) fn measure_text_metrics(
    text: &str,
    traits: &TraitSet,
    services: Services<'_>,
) -> Result<Length> {
    if text.is_empty() {
        return Ok(Length::ZERO);
    }
    Ok(shape_text(text, traits, services)?.width())
}

/// `text`, which has no white space other than single spaces, as a paragraph.
/// Its positions are the widths that the line breaker judges by.
pub(crate) fn shape_words(
    text: &str,
    traits: &TraitSet,
    services: Services<'_>,
) -> Result<ShapedParagraph> {
    let length = u32::try_from(text.len())
        .map_err(|_| FopError::Font("a paragraph has over 4 GiB".to_string()))?;
    let spans = [TextSpan {
        range: 0..length,
        style: Arc::new(text_style(traits, services)),
    }];
    let input = ParagraphInput {
        text,
        spans: &spans,
        base_direction: BaseDirection::Auto,
        line_break: LineBreakRule::Strict,
    };
    Ok(services.fonts.shape_paragraph(services.ctx, &input)?)
}

/// `dots` full stops that fill `width`, as the pattern of a leader: each has the
/// same part of it (XSL-FO 1.1 section 7.22.5).
pub(crate) fn shape_dots(
    dots: usize,
    width: Length,
    traits: &TraitSet,
    services: Services<'_>,
) -> Result<Arc<ShapedLine>> {
    let mut style = text_style(traits, services);
    style.letter_spacing = Length::ZERO;
    // Kerning between two of them would make the row shorter.
    style.features.push(FontFeature {
        tag: *b"kern",
        value: 0,
    });
    let shape = |text: &str, style: &TextStyle| {
        let line = services.fonts.shape_line(services.ctx, text, style);
        line.map_err(FopError::from)
    };
    let dot = shape(".", &style)?.width();
    let pitch = width / i32::try_from(dots).unwrap_or(i32::MAX).max(1);
    style.letter_spacing = (pitch - dot).max(Length::ZERO);
    shape(&".".repeat(dots), &style)
}

/// The line that is painted for the text of an area of this width: [`shape_text`],
/// and in justified text its spaces fill the area
///
/// The traits do not tell whether a line was set justified or is just in an area as
/// wide as the block, such as text in an inline or a page number. The limits are
/// those of the PDF renderer, which has to answer the same question.
pub(crate) fn painted_line(
    text: &str,
    traits: &TraitSet,
    width: Length,
    services: Services<'_>,
) -> Result<Arc<ShapedLine>> {
    let line = shape_text(text, traits, services)?;
    let spaces = text.chars().filter(|c| matches!(c, ' ' | '\u{A0}')).count();
    let spaces = i32::try_from(spaces).unwrap_or(i32::MAX);
    let extra = width - line.width();
    let is_leader = traits.is_leader.is_some();
    if traits.text_align != Some(TextAlign::Justify)
        || is_leader
        || spaces == 0
        || extra == Length::ZERO
    {
        return Ok(line);
    }
    let space = shape_text(" ", traits, services)?.width();
    let size = traits
        .font_size
        .unwrap_or(ComputedStyle::initial().font.size);
    let each = extra / spaces;
    // An area that needs more than 1 em at a space is not a full line. The line
    // breaker takes at most a third of a space away.
    if each > size || each < Length::from_pt(-0.34 * space.to_pt()) {
        return Ok(line);
    }
    let mut line = Arc::unwrap_or_clone(line);
    // Lines are broken at spaces only, so there is no room between ideographs.
    line.justify(
        extra,
        JustifyRule {
            space: Length::from_pt(1.0),
            ideograph: Length::ZERO,
        },
    );
    Ok(Arc::new(line))
}

/// The line that a text area shows; `None` if it is no text
///
/// An area that comes from layout has its line. This is for renderers, which also
/// get areas that somebody has made by hand with a string: such a text is shaped in
/// the way of the layout engine. The dots of a leader fill the area then, as many of
/// them as fit.
///
/// # Errors
///
/// Those of [`FontSession::shape_line`].
pub fn area_line(area: &Area, services: Services<'_>) -> Result<Option<Arc<ShapedLine>>> {
    let text = match &area.content {
        Some(AreaContent::Line(line)) => return Ok(Some(Arc::clone(line.shaped()))),
        Some(AreaContent::Text(text)) => text,
        _ => return Ok(None),
    };
    let (traits, width) = (&area.traits, area.width());
    if traits.is_leader.as_deref() != Some("dots") {
        return painted_line(text, traits, width, services).map(Some);
    }
    let dot = shape_dots(1, Length::ZERO, traits, services)?.width();
    let fitting = width.to_mpt().max(0) / dot.to_mpt().max(1);
    let fitting = usize::try_from(fitting).unwrap_or(usize::MAX);
    let dots = text.chars().take(fitting).count();
    shape_dots(dots, width, traits, services).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fop_types::font_metrics::StandardFont;
    use fop_types::FontMetrics;

    /// The renderers choose the face with [`StandardFont::resolve`], and advance by
    /// the widths of [`StandardFont::glyph`]. This is the independent measure.
    #[test]
    fn standard_fonts_are_measured_as_they_are_painted() {
        let texts = [
            "Hello, world",
            "\u{c4}rger \u{20ac} 5 \u{201c}x\u{201d} \u{2014} fi AVA",
            "\u{3b1}\u{2264}\u{3b2} \u{2713}",
            "\u{65e5}\u{672c} \u{416} so\u{ad}ft",
        ];
        let families = [
            None,
            Some("Helvetica"),
            Some("'Arial'"),
            Some("serif"),
            Some("monospace, serif"),
            Some("cursive"),
            Some("Times-Bold"),
            Some("Nowhere, Courier, serif"),
            Some("DejaVu Serif"),
            Some("Symbol"),
            Some("ZapfDingbats"),
        ];
        let services = EngineServices::standard();
        for family in families {
            for weight in [None, Some(100), Some(500), Some(600), Some(900)] {
                for (style, slanted) in [
                    (None, false),
                    (Some(FontStyle::Italic), true),
                    (Some(FontStyle::Oblique), true),
                ] {
                    let traits = TraitSet {
                        font_family: family.map(str::to_string),
                        font_weight: weight,
                        font_style: style,
                        font_size: Some(Length::from_pt(10.0)),
                        ..TraitSet::default()
                    };
                    let font = StandardFont::resolve(family, weight, slanted);
                    let metrics = FontMetrics::of(font);
                    for text in texts {
                        let expected = metrics.measure_text(text, Length::from_pt(10.0));
                        let width = measure_text_metrics(text, &traits, services.get());
                        let width = width.expect("test: width");
                        assert_eq!(width, expected, "{family:?} {weight:?} {style:?} {text}");
                    }
                }
            }
        }
    }

    /// The limits between a line of a justified block and other text in it
    #[test]
    fn only_full_lines_are_justified() {
        let services = EngineServices::standard();
        let traits = |text_align, is_leader: Option<&str>| TraitSet {
            font_family: Some("Courier".to_string()),
            font_size: Some(Length::from_pt(10.0)),
            text_align: Some(text_align),
            is_leader: is_leader.map(str::to_string),
            ..TraitSet::default()
        };
        // 5 characters of 6pt with one space
        for (align, leader, width, expected) in [
            (TextAlign::Justify, None, 40.0, 40.0),
            (TextAlign::Justify, None, 40.1, 30.0),
            // A third of the space
            (TextAlign::Justify, None, 28.0, 28.0),
            (TextAlign::Justify, None, 27.9, 30.0),
            (TextAlign::Left, None, 32.0, 30.0),
            (TextAlign::Justify, Some("dots"), 32.0, 30.0),
        ] {
            let traits = traits(align, leader);
            let width = Length::from_pt(width);
            let line = painted_line("ab cd", &traits, width, services.get());
            let line = line.expect("test: line");
            assert_eq!(line.width(), Length::from_pt(expected), "{align} {width}");
        }
        let traits = traits(TextAlign::Justify, None);
        let word = painted_line("abcde", &traits, Length::from_pt(32.0), services.get());
        assert_eq!(word.expect("test: line").width(), Length::from_pt(30.0));
    }

    /// Areas made by hand: Courier 10pt has 6pt for each character. The dots of a
    /// leader share the width equally (XSL-FO 1.1, 7.22.5).
    #[test]
    fn lines_of_areas_with_a_string() {
        let services = EngineServices::standard();
        let area = |text: &str, leader: Option<&str>, width: f64| {
            let width = Length::from_pt(width);
            let rect = fop_types::Rect::new(Length::ZERO, Length::ZERO, width, Length::ZERO);
            Area::text(rect, text.to_string()).with_traits(TraitSet {
                font_family: Some("Courier".to_string()),
                font_size: Some(Length::from_pt(10.0)),
                is_leader: leader.map(str::to_string),
                ..TraitSet::default()
            })
        };
        let line = |area: &Area| {
            let line = area_line(area, services.get()).expect("test: line");
            line.map(|line| (line.positions().count(), line.width()))
        };
        let pt = Length::from_pt;
        assert_eq!(line(&area("abc", None, 99.0)), Some((3, pt(18.0))));
        let (dots, width) = line(&area(&".".repeat(9), Some("dots"), 32.0)).expect("test: dots");
        assert_eq!(dots, 5);
        // The halves of the spacing at both ends are not part of a line.
        assert_eq!(width, pt(32.0 - 0.4));
        let (dots, _) = line(&area(&".".repeat(9), Some("dots"), 5.0)).expect("test: dots");
        assert_eq!(dots, 0);
        let block = Area::new(crate::AreaType::Block, area("", None, 9.0).geometry);
        assert_eq!(line(&block), None);
    }

    #[test]
    fn test_measure_text_width_empty() {
        let width = measure_text_width("", Length::from_pt(12.0), None);
        assert_eq!(width, Length::ZERO);
    }

    #[test]
    fn test_measure_text_width_single_latin_char() {
        let w = measure_text_width("A", Length::from_pt(12.0), None);
        // 'A' is a normal char -> factor 0.5, so 0.5 * 12 = 6pt
        assert!((w.to_pt() - 6.0).abs() < 0.01);
    }

    #[test]
    fn test_measure_text_width_cjk_wider_than_latin() {
        let w_latin = measure_text_width("A", Length::from_pt(12.0), None);
        let w_cjk = measure_text_width("\u{5b57}", Length::from_pt(12.0), None);
        // CJK factor = 1.0 vs latin factor = 0.5
        assert!(w_cjk > w_latin, "CJK char should be wider than Latin");
    }

    #[test]
    fn test_measure_text_width_bold_wider() {
        let w_normal = measure_text_width("Hello", Length::from_pt(12.0), None);
        let w_bold = measure_text_width("Hello", Length::from_pt(12.0), Some(700));
        assert!(
            w_bold >= w_normal,
            "Bold should be wider or equal to normal"
        );
    }

    #[test]
    fn test_measure_text_width_scales_with_font_size() {
        let w_12 = measure_text_width("Hello", Length::from_pt(12.0), None);
        let w_24 = measure_text_width("Hello", Length::from_pt(24.0), None);
        let ratio = w_24.to_pt() / w_12.to_pt();
        assert!(
            (ratio - 2.0).abs() < 0.01,
            "Width should scale linearly with font size, got ratio {}",
            ratio
        );
    }

    #[test]
    fn test_measure_text_width_spaces_narrower_than_chars() {
        let w_spaces = measure_text_width("   ", Length::from_pt(12.0), None);
        let w_chars = measure_text_width("AAA", Length::from_pt(12.0), None);
        assert!(
            w_spaces < w_chars,
            "Spaces should be narrower than regular chars"
        );
    }

    #[test]
    fn test_measure_text_width_narrow_chars() {
        // 'i', 'I', 'l', '1' have factor 0.3
        let w_narrow = measure_text_width("i", Length::from_pt(12.0), None);
        let w_normal = measure_text_width("A", Length::from_pt(12.0), None);
        assert!(w_narrow < w_normal, "Narrow chars should be narrower");
    }

    #[test]
    fn test_measure_text_width_wide_chars() {
        // 'm', 'M', 'w', 'W' have factor 0.7
        let w_wide = measure_text_width("M", Length::from_pt(12.0), None);
        let w_normal = measure_text_width("A", Length::from_pt(12.0), None);
        assert!(w_wide > w_normal, "Wide chars should be wider than normal");
    }

    #[test]
    fn test_measure_text_width_proportional_to_length() {
        let w_one = measure_text_width("A", Length::from_pt(12.0), None);
        let w_three = measure_text_width("AAA", Length::from_pt(12.0), None);
        // Exactly 3x since all same char
        assert!(
            (w_three.to_pt() - 3.0 * w_one.to_pt()).abs() < 0.01,
            "Width should be proportional to text length for same chars"
        );
    }

    #[test]
    fn test_measure_text_width_weight_below_600_normal() {
        // Font weight < 600 uses factor 0.5 (same as None)
        let w_no_weight = measure_text_width("Test", Length::from_pt(12.0), None);
        let w_weight_400 = measure_text_width("Test", Length::from_pt(12.0), Some(400));
        assert_eq!(w_no_weight, w_weight_400);
    }

    #[test]
    fn test_measure_text_width_empty_string() {
        let w = measure_text_width("", Length::from_pt(12.0), None);
        assert_eq!(w, Length::ZERO);
    }

    #[test]
    fn test_measure_text_width_digits() {
        // digits (0-9) are typically 0.5 factor
        let w = measure_text_width("5", Length::from_pt(12.0), None);
        assert!(w.to_pt() > 0.0);
    }

    #[test]
    fn test_measure_text_width_punctuation() {
        // punctuation (. , ; :) typically has smaller factor
        let w_punct = measure_text_width(".", Length::from_pt(12.0), None);
        let w_normal = measure_text_width("A", Length::from_pt(12.0), None);
        assert!(w_punct.to_pt() > 0.0);
        assert!(w_punct <= w_normal);
    }
}
