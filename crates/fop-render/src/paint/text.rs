//! Lines of text and their place on the page.

use super::glyphs::{items, Item};
use super::{Frame, Segment, Shape};
use crate::engine::Conversion;
use fop_core::style::{self, FontFamily};
use fop_core::ComputedStyle;
#[cfg(feature = "raster")]
use fop_fonts::{FontFeature, TextStyle};
use fop_fonts::{FontMetrics, ShapedLine};
use fop_layout::area::{self, Origin};
use fop_layout::flow::font_request;
#[cfg(feature = "raster")]
use fop_layout::flow::text_style;
use fop_layout::Services;
use fop_types::font_metrics::StandardFont;
use fop_types::{Color, FopError, Length};
use std::borrow::Cow;

/// Families with the same character widths as `font`, best first, and the generic
/// one as the last resort.
pub(crate) fn compatible_families(font: StandardFont) -> (&'static [&'static str], &'static str) {
    match font {
        // Fonts that map its glyphs to Unicode, and then text fonts with Greek
        StandardFont::Symbol => (
            &[
                "Symbol",
                "Standard Symbols PS",
                "Times New Roman",
                "Liberation Serif",
            ],
            "serif",
        ),
        StandardFont::ZapfDingbats => (&["ZapfDingbats", "D050000L"], "sans-serif"),
        _ if font.is_fixed_pitch() => (
            &[
                "Courier",
                "Courier New",
                "Liberation Mono",
                "Nimbus Mono PS",
            ],
            "monospace",
        ),
        _ if font.is_serif() => (
            &[
                "Times",
                "Times New Roman",
                "Liberation Serif",
                "Nimbus Roman",
            ],
            "serif",
        ),
        _ => (
            &["Helvetica", "Arial", "Liberation Sans", "Nimbus Sans"],
            "sans-serif",
        ),
    }
}

/// Layout and the renderer belong to different conversions.
pub(crate) fn other_fonts() -> FopError {
    FopError::Font(
        "the areas were laid out with other fonts than those of the renderer; both have to work \
         with the same conversion"
            .to_string(),
    )
}

/// Where the properties of a text come from; only pixels need more than the text itself
#[cfg(feature = "raster")]
#[derive(Debug, Clone, Copy)]
pub(crate) enum TextSource<'a> {
    /// The style of a text on a [`PageArea`](area::PageArea)
    Style(&'a ComputedStyle),
    /// That of a text in an SVG image
    Shaped(&'a TextStyle),
}

#[cfg(feature = "raster")]
impl TextSource<'_> {
    /// The style for more text of the same kind
    pub fn text_style(self, services: Services<'_>) -> TextStyle {
        match self {
            Self::Style(style) => {
                let mut text = text_style(style);
                if has_small_caps(style, services) {
                    text.features = vec![FontFeature {
                        tag: *b"smcp",
                        value: 1,
                    }];
                }
                text
            }
            Self::Shaped(style) => style.clone(),
        }
    }
}

fn has_small_caps(style: &ComputedStyle, services: Services<'_>) -> bool {
    // As in layout: small capitals are never imitated.
    style.font.variant == style::FontVariant::SmallCaps
        && services.fonts.has_feature(&font_request(style), *b"smcp")
}

/// A text on one line, ready to be painted.
#[derive(Debug)]
pub(crate) struct TextRun<'a> {
    #[cfg(feature = "raster")]
    pub source: TextSource<'a>,
    /// `font-family`, `font-weight` and whether `font-style` is another one than `normal`.
    /// The glyphs can be of other fonts.
    pub families: Cow<'a, str>,
    pub weight: u16,
    pub is_slanted: bool,
    pub decoration: Decoration,
    pub line: &'a ShapedLine,
    /// Where the text comes from; `None` for one of an SVG image
    pub origin: Option<&'a Origin>,
    /// Left end of the line, from which the places of the glyphs count
    pub x: f64,
    /// Distance of the baseline from the top of the page.
    pub baseline: f64,
    /// Font size of the style
    pub size: f64,
    pub color: Color,
    /// Whether small letters are shown as small capitals
    pub is_small_caps: bool,
    pub metrics: FontMetrics,
}

impl<'a> TextRun<'a> {
    /// The text of a finished page that begins at `x`. `None` if there is nothing to see:
    /// an empty text, or one of no size.
    pub fn of_page(conversion: &Conversion, run: &'a area::TextRun, x: f64) -> Option<Self> {
        let first = run.line.runs.first()?;
        let size = first.size.to_pt();
        if size <= 0.0 {
            return None;
        }
        let services = conversion.services();
        let font = &run.style.font;
        Some(Self {
            #[cfg(feature = "raster")]
            source: TextSource::Style(&run.style),
            families: families(&run.style).into(),
            weight: font.weight,
            is_slanted: font.style != style::FontStyle::Normal,
            decoration: Decoration::of_style(&run.style),
            origin: Some(&run.origin),
            line: &run.line,
            x,
            baseline: Length::from_millipoints(run.baseline).to_pt(),
            size,
            color: run.style.text.color,
            is_small_caps: has_small_caps(&run.style, services),
            metrics: services.fonts.fonts().set().metrics(first.primary),
        })
    }

    /// Calls `each` for the visible parts of the line from left to right.
    pub fn items(&self, each: impl FnMut(Item<'_>)) {
        items(self.line, each);
    }

    /// The lines of `text-decoration` with their colours
    pub fn decoration_frames(&self) -> Vec<(Frame, Color)> {
        let width = self.line.width().to_pt();
        decoration_bars(self.decoration, &self.metrics, self.size)
            .map(|(edge, thickness, color)| {
                let top = self.baseline - edge;
                (Frame::new(self.x, top, width, thickness), color)
            })
            .collect()
    }

    /// The mark for a glyph that no font has: a box like the `.notdef` glyph of most
    /// fonts, as in PDF.
    ///
    /// The place counts from the start of the line and upwards from the baseline.
    pub fn mark(&self, (x, y): (f64, f64), advance: f64, size: f64) -> Shape {
        let (half, margin) = (0.02 * size, 0.08 * advance);
        let left = self.x + x + margin;
        let right = left + advance - 2.0 * margin;
        let bottom = self.baseline - y;
        let top = bottom - 0.7 * size;
        let rectangle = |out: f64| {
            let (left, right) = (left - out, right + out);
            let (top, bottom) = (top - out, bottom + out);
            [
                Segment::Move((left, top)),
                Segment::Line((right, top)),
                Segment::Line((right, bottom)),
                Segment::Line((left, bottom)),
                Segment::Close,
            ]
        };
        Shape::Path {
            segments: [rectangle(half), rectangle(-half)].concat(),
            color: self.color,
        }
    }
}

/// The value of `font-family` as a list with commas
fn families(style: &ComputedStyle) -> String {
    let names: Vec<&str> = style.font.family.iter().map(FontFamily::as_str).collect();
    names.join(", ")
}

/// The colours of the lines of `text-decoration`. They are those of the object that has the
/// property, not of the text (XSL-FO 1.1, 7.17.4).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Decoration {
    underline: Option<Color>,
    overline: Option<Color>,
    line_through: Option<Color>,
}

impl Decoration {
    fn of_style(style: &ComputedStyle) -> Self {
        let given = &style.text.decoration;
        Self {
            underline: given.underline,
            overline: given.overline,
            line_through: given.line_through,
        }
    }
}

/// The upper edge above the baseline and the thickness of each line of
/// `text-decoration` in points (XSL-FO 1.1, 7.17.4), and its colour
pub(crate) fn decoration_bars(
    decoration: Decoration,
    metrics: &FontMetrics,
    size: f64,
) -> impl Iterator<Item = (f64, f64, Color)> {
    let scale = size / f64::from(metrics.units_per_em.max(1));
    let (underline, strikeout) = (metrics.underline, metrics.strikeout);
    // A line above the text is as far from it as it is thick, half of it counted.
    let overline = f64::from(metrics.ascent) + 1.5 * f64::from(underline.thickness);
    [
        (
            decoration.underline,
            f64::from(underline.position),
            underline.thickness,
        ),
        (decoration.overline, overline, underline.thickness),
        (
            decoration.line_through,
            f64::from(strikeout.position),
            strikeout.thickness,
        ),
    ]
    .into_iter()
    .filter_map(move |(color, edge, thickness)| {
        Some((edge * scale, f64::from(thickness) * scale, color?))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sheet::Sheet;
    use fop_fonts::FontKey;
    use std::sync::Arc;

    /// Shows a text at (5, 20) in the style of a block with these properties.
    fn with_run<T>(properties: &str, text: &str, see: impl Fn(TextRun) -> T) -> T {
        let sheet = Sheet::new(&[("s", properties)]);
        let style = sheet.style("s");
        let services = sheet.conversion.services();
        let font = fop_layout::flow::text_style(&style);
        let line = services.fonts.shape_line(services.ctx, text, &font);
        let run = area::TextRun {
            line: line.expect("test: shaped"),
            baseline: 20_000,
            style: Arc::clone(&style),
            origin: area::Origin::default(),
        };
        let run = TextRun::of_page(&sheet.conversion, &run, 5.0);
        see(run.expect("test: run"))
    }

    /// The faces of a run have the widths that layout has measured, for lists of
    /// families, too (XSL-FO 1.1, 7.9.2).
    #[test]
    fn faces_follow_family_weight_and_style() {
        for (font, expected) in [
            ("oblique bold 10pt Arial", "Helvetica-BoldOblique"),
            ("10pt 'Times New Roman'", "Times-Roman"),
            ("italic 600 10pt serif", "Times-BoldItalic"),
            ("10pt Nowhere, Courier, serif", "Courier"),
            ("10pt Symbol", "Symbol"),
        ] {
            let properties = format!(r#"font="{font}""#);
            let found = with_run(&properties, "x", |run| run.line.runs[0].primary);
            assert!(matches!(found, FontKey::Standard(font) if font.name() == expected));
        }
    }

    #[test]
    fn compatible_families_are_of_the_same_kind() {
        let generic = |font| compatible_families(font).1;
        assert_eq!(generic(StandardFont::TimesBold), "serif");
        assert_eq!(generic(StandardFont::CourierOblique), "monospace");
        assert_eq!(generic(StandardFont::Helvetica), "sans-serif");
        assert_eq!(compatible_families(StandardFont::Symbol).0[0], "Symbol");
    }

    #[test]
    fn decoration_lines_have_the_width_of_the_text() {
        let properties =
            r#"font="10pt Courier" letter-spacing="1pt" text-decoration="underline line-through""#;
        let (frames, baseline) = with_run(properties, "abcd", |run| {
            (run.decoration_frames(), run.baseline)
        });
        assert_eq!(baseline, 20.0);
        assert_eq!(frames.len(), 2);
        // Four letters of 6pt and the space between them (XSL-FO 1.1, 7.17.2)
        for (frame, color) in &frames {
            assert_eq!(*color, Color::BLACK);
            assert_eq!(frame.x, 5.0);
            assert!((frame.width - 27.0).abs() < 1e-6, "{frame:?}");
            assert!((frame.height - 0.5).abs() < 1e-6);
        }
        assert!(frames[0].0.y > baseline, "below the baseline");
        assert!(frames[1].0.y < baseline, "through the letters");
    }
}
