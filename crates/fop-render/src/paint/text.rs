//! Lines of text and their place on the page.

use super::glyphs::{items, Item};
use super::{Frame, Segment, Shape};
use crate::engine::Conversion;
use fop_fonts::{FontKey, FontMetrics, ShapedLine};
use fop_layout::area::{Area, FontVariant, TextDecoration};
use fop_layout::{area_line, text_style, AreaId, AreaTree};
use fop_types::font_metrics::StandardFont;
use fop_types::{Color, FopError, Result};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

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

/// The lines of a document that are painted by a backend other than PDF
///
/// Layout has chosen the fonts and placed the glyphs. Texts of areas that were made
/// without it are shaped here, in the same way.
#[derive(Debug)]
pub(crate) struct Lines {
    conversion: Conversion,
    /// The lines of areas that came with a string
    strings: HashMap<AreaId, Arc<ShapedLine>>,
    /// Sizes of all fonts
    metrics: HashMap<FontKey, FontMetrics>,
    /// The areas whose small capitals are glyphs of the font
    small_caps: HashSet<AreaId>,
}

impl Lines {
    /// # Errors
    ///
    /// Fails if the job is stopped, or if the lines have fonts that the conversion does
    /// not know.
    pub fn collect(conversion: &Conversion, tree: &AreaTree) -> Result<Self> {
        let services = conversion.services();
        let set = services.fonts.fonts().set();
        let mut lines = Self {
            conversion: conversion.clone(),
            strings: HashMap::new(),
            metrics: HashMap::new(),
            small_caps: HashSet::new(),
        };
        for (id, node) in tree.iter() {
            let area = &node.area;
            let Some(line) = area_line(area, services)? else {
                continue;
            };
            services.ctx.checkpoint()?;
            for key in line.runs.iter().flat_map(|run| [run.primary, run.font]) {
                if matches!(key, FontKey::Face(id) if set.record(id).is_none()) {
                    return Err(other_fonts());
                }
                lines.metrics.entry(key).or_insert_with(|| set.metrics(key));
            }
            if area.traits.font_variant == Some(FontVariant::SmallCaps)
                && !text_style(&area.traits, services).features.is_empty()
            {
                lines.small_caps.insert(id);
            }
            if area.shaped_line().is_none() {
                lines.strings.insert(id, line);
            }
        }
        Ok(lines)
    }

    pub fn conversion(&self) -> &Conversion {
        &self.conversion
    }

    /// All lines of the document
    pub fn iter<'a>(
        &'a self,
        tree: &'a AreaTree,
    ) -> impl Iterator<Item = (AreaId, &'a Area, &'a ShapedLine)> {
        tree.iter()
            .filter_map(|(id, node)| Some((id, &node.area, self.line(id, &node.area)?)))
    }

    fn line<'a>(&'a self, id: AreaId, area: &'a Area) -> Option<&'a ShapedLine> {
        let own = area.shaped_line();
        own.or_else(|| self.strings.get(&id)).map(|line| &**line)
    }

    /// The text of an area in this frame. `None` if there is nothing to see: an empty
    /// text, or one of no size.
    pub fn run<'a>(&'a self, id: AreaId, area: &'a Area, frame: Frame) -> Option<TextRun<'a>> {
        let line = self.line(id, area)?;
        let first = line.runs.first()?;
        let metrics = self.metrics.get(&first.primary)?;
        let size = first.size.to_pt();
        if size <= 0.0 {
            return None;
        }
        let traits = &area.traits;
        // XSL-FO 1.1, 4.5: the half-leading is distributed evenly above and below the
        // font box, which reaches from the ascender to the descender. The font is the
        // first one of the style, even if it has none of the characters (7.9.1).
        let units = f64::from(metrics.units_per_em.max(1));
        let extent = (f64::from(metrics.ascent) + f64::from(metrics.descent)) / units;
        let shift = traits.baseline_shift.unwrap_or(0.0) * size;
        Some(TextRun {
            #[cfg(feature = "raster")]
            id,
            area,
            line,
            x: frame.x,
            baseline: frame.y + (frame.height + extent * size) / 2.0 - shift,
            size,
            color: traits.color.unwrap_or(Color::BLACK),
            is_small_caps: self.small_caps.contains(&id),
            metrics,
        })
    }
}

/// The area tree and the renderer belong to different conversions.
pub(crate) fn other_fonts() -> FopError {
    FopError::Font(
        "the areas were laid out with other fonts than those of the renderer; both have to work \
         with the same conversion"
            .to_string(),
    )
}

/// A text on one line, ready to be painted.
#[derive(Debug)]
pub(crate) struct TextRun<'a> {
    /// By which the drawings of an image are found
    #[cfg(feature = "raster")]
    pub id: AreaId,
    pub area: &'a Area,
    pub line: &'a ShapedLine,
    /// Left end of the line, from which the places of the glyphs count
    pub x: f64,
    /// Distance of the baseline from the top of the page.
    pub baseline: f64,
    /// Font size of the style
    pub size: f64,
    pub color: Color,
    /// Whether small letters are shown as small capitals
    pub is_small_caps: bool,
    metrics: &'a FontMetrics,
}

impl TextRun<'_> {
    /// Calls `each` for the visible parts of the line from left to right.
    pub fn items(&self, each: impl FnMut(Item<'_>)) {
        items(self.line, self.area, each);
    }

    /// The lines of `text-decoration`.
    pub fn decoration_frames(&self) -> Vec<Frame> {
        let decoration = self.area.traits.text_decoration;
        let decoration = decoration.unwrap_or(TextDecoration::NONE);
        let width = self.line.width().to_pt();
        decoration_bars(decoration, self.metrics, self.size)
            .map(|(edge, thickness)| Frame::new(self.x, self.baseline - edge, width, thickness))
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

/// The upper edge above the baseline and the thickness of each line of
/// `text-decoration` in points (XSL-FO 1.1, 7.17.4)
pub(crate) fn decoration_bars(
    decoration: TextDecoration,
    metrics: &FontMetrics,
    size: f64,
) -> impl Iterator<Item = (f64, f64)> {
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
    .filter(|(is_set, ..)| *is_set)
    .map(move |(_, edge, thickness)| (edge * scale, f64::from(thickness) * scale))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fop_layout::area::{FontStyle, TraitSet};
    use fop_layout::layout::TextAlign;
    use fop_types::{Length, Rect};

    /// Shows a text of these traits in a frame.
    fn with_run<T>(text: &str, traits: &TraitSet, frame: Frame, see: impl Fn(TextRun) -> T) -> T {
        let [x, y, width, height] =
            [frame.x, frame.y, frame.width, frame.height].map(Length::from_pt);
        let area = Area::text(Rect::new(x, y, width, height), text.to_string());
        let mut tree = AreaTree::new();
        let id = tree.add_area(area.with_traits(traits.clone()));
        let lines = Lines::collect(&Conversion::standard(), &tree).expect("test: lines");
        let area = &tree.get(id).expect("test: area").area;
        see(lines.run(id, area, frame).expect("test: run"))
    }

    fn end_of(text: &str, traits: &TraitSet, width: f64) -> f64 {
        let frame = Frame::new(0.0, 0.0, width, 12.0);
        with_run(text, traits, frame, |run| run.line.width().to_pt())
    }

    /// The faces of a run have the widths that layout has measured, for lists of
    /// families, too (XSL-FO 1.1, 7.9.2).
    #[test]
    fn faces_follow_family_weight_and_style() {
        for (families, weight, style, expected) in [
            ("Arial", 700, FontStyle::Oblique, "Helvetica-BoldOblique"),
            ("'Times New Roman'", 400, FontStyle::Normal, "Times-Roman"),
            ("serif", 600, FontStyle::Italic, "Times-BoldItalic"),
            ("Nowhere, Courier, serif", 400, FontStyle::Normal, "Courier"),
            ("Symbol", 400, FontStyle::Normal, "Symbol"),
        ] {
            let mut traits = traits(families, 10.0);
            traits.font_weight = Some(weight);
            traits.font_style = Some(style);
            let font = with_run("x", &traits, Frame::new(0.0, 0.0, 9.0, 9.0), |run| {
                run.line.runs[0].primary
            });
            assert!(matches!(font, FontKey::Standard(font) if font.name() == expected));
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

    fn traits(family: &str, size: f64) -> TraitSet {
        TraitSet {
            font_family: Some(family.to_string()),
            font_size: Some(Length::from_pt(size)),
            ..TraitSet::default()
        }
    }

    #[test]
    fn the_baseline_leaves_half_the_leading_on_both_sides() {
        // Helvetica 10pt in a 12pt line: (12 + 7.18 - 2.07) / 2 = 8.555
        let frame = Frame::new(0.0, 100.0, 50.0, 12.0);
        let traits = traits("Helvetica", 10.0);
        let baseline = with_run("x", &traits, frame, |run| run.baseline);
        assert!((baseline - 108.555).abs() < 1e-6, "{baseline}");
        // A superscript is half an em higher
        let raised = TraitSet {
            baseline_shift: Some(0.5),
            ..traits.clone()
        };
        let baseline = with_run("x", &raised, frame, |run| run.baseline);
        assert!((baseline - 103.555).abs() < 1e-6, "{baseline}");
    }

    #[test]
    fn justified_lines_are_filled_with_word_spacing() {
        let mut traits = traits("Courier", 10.0);
        traits.text_align = Some(TextAlign::Justify);
        // 11 characters of 6pt are 66pt wide; two spaces share the other 4pt
        assert_eq!(end_of("aaa bbb ccc", &traits, 70.0), 70.0);
        // Far too wide: not a line that was justified
        assert_eq!(end_of("aaa bbb ccc", &traits, 300.0), 66.0);
        traits.text_align = Some(TextAlign::Left);
        assert_eq!(end_of("aaa bbb ccc", &traits, 70.0), 66.0);
    }

    #[test]
    fn decoration_lines_have_the_width_of_the_text() {
        let mut traits = traits("Courier", 10.0);
        traits.letter_spacing = Some(Length::from_pt(1.0));
        traits.text_decoration = Some(TextDecoration {
            underline: true,
            overline: false,
            line_through: true,
        });
        let frame = Frame::new(5.0, 0.0, 99.0, 10.0);
        let (frames, baseline) = with_run("abcd", &traits, frame, |run| {
            (run.decoration_frames(), run.baseline)
        });
        assert_eq!(frames.len(), 2);
        // Four letters of 6pt and the space between them (XSL-FO 1.1, 7.17.2)
        for frame in &frames {
            assert!((frame.width - 27.0).abs() < 1e-6, "{frame:?}");
            assert!((frame.height - 0.5).abs() < 1e-6);
        }
        assert!(frames[0].y > baseline, "below the baseline");
        assert!(frames[1].y < baseline, "through the letters");
    }
}
