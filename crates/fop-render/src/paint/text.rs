//! Font, baseline and spacing of a run of text.

use super::Frame;
use fop_layout::area::{FontStyle, TextDecoration, TraitSet};
use fop_layout::layout::TextAlign;
use fop_types::{Color, FontMetrics, FontRegistry, Length};
use std::sync::OnceLock;

/// The families of the standard fonts that text can be set in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Family {
    Helvetica,
    Times,
    Courier,
}

/// One of the twelve standard text fonts. Layout measures with their widths.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct Face {
    family: Family,
    bold: bool,
    slanted: bool,
}

impl Face {
    /// Choose the font for a `font-family` list, a weight and a style.
    ///
    /// The rules are those that layout measures text with: a family that is
    /// not known is replaced with Helvetica, and weights from 600 are bold.
    pub fn select(families: Option<&str>, weight: Option<u16>, slanted: bool) -> Self {
        Self {
            family: families
                .into_iter()
                .flat_map(|list| list.split(','))
                .find_map(known_family)
                .unwrap_or(Family::Helvetica),
            bold: weight.is_some_and(|w| w >= 600),
            slanted,
        }
    }

    pub fn postscript_name(self) -> &'static str {
        match (self.family, self.bold, self.slanted) {
            (Family::Helvetica, false, false) => "Helvetica",
            (Family::Helvetica, true, false) => "Helvetica-Bold",
            (Family::Helvetica, false, true) => "Helvetica-Oblique",
            (Family::Helvetica, true, true) => "Helvetica-BoldOblique",
            (Family::Times, false, false) => "Times-Roman",
            (Family::Times, true, false) => "Times-Bold",
            (Family::Times, false, true) => "Times-Italic",
            (Family::Times, true, true) => "Times-BoldItalic",
            (Family::Courier, false, false) => "Courier",
            (Family::Courier, true, false) => "Courier-Bold",
            (Family::Courier, false, true) => "Courier-Oblique",
            (Family::Courier, true, true) => "Courier-BoldOblique",
        }
    }

    /// Families with the same character widths, best first, and the generic
    /// one as the last resort.
    pub fn compatible_families(self) -> (&'static [&'static str], &'static str) {
        match self.family {
            Family::Helvetica => (
                &["Helvetica", "Arial", "Liberation Sans", "Nimbus Sans"],
                "sans-serif",
            ),
            Family::Times => (
                &[
                    "Times",
                    "Times New Roman",
                    "Liberation Serif",
                    "Nimbus Roman",
                ],
                "serif",
            ),
            Family::Courier => (
                &[
                    "Courier",
                    "Courier New",
                    "Liberation Mono",
                    "Nimbus Mono PS",
                ],
                "monospace",
            ),
        }
    }

    fn metrics(self) -> &'static FontMetrics {
        static REGISTRY: OnceLock<FontRegistry> = OnceLock::new();
        REGISTRY
            .get_or_init(FontRegistry::new)
            .get_or_default(self.postscript_name())
    }
}

fn known_family(name: &str) -> Option<Family> {
    let name = name.to_lowercase();
    let has = |part| name.contains(part);
    if has("times") || (has("serif") && !has("sans")) {
        Some(Family::Times)
    } else if has("courier") || has("mono") {
        Some(Family::Courier)
    } else if has("helvetica") || has("arial") || has("sans") {
        Some(Family::Helvetica)
    } else {
        None
    }
}

/// A text on one line, ready to be painted.
#[derive(Debug)]
pub(crate) struct TextRun<'a> {
    pub text: &'a str,
    pub x: f64,
    /// Distance of the baseline from the top of the page.
    pub baseline: f64,
    pub font_size: f64,
    pub color: Color,
    /// The value of `font-family`.
    pub families: Option<&'a str>,
    pub weight: u16,
    pub slanted: bool,
    /// The standard font for this text.
    pub face: Face,
    /// Extra space after every character.
    pub letter_spacing: f64,
    /// Extra space at every space character, justification included.
    pub word_spacing: f64,
    pub decoration: TextDecoration,
}

impl<'a> TextRun<'a> {
    pub fn new(text: &'a str, traits: &'a TraitSet, frame: Frame) -> Self {
        let font_size = traits.font_size.map_or(12.0, |size| size.to_pt());
        let slanted = matches!(
            traits.font_style,
            Some(FontStyle::Italic | FontStyle::Oblique)
        );
        let families = traits.font_family.as_deref();
        let mut run = Self {
            text,
            x: frame.x,
            baseline: 0.0,
            font_size,
            color: traits.color.unwrap_or(Color::BLACK),
            families,
            weight: traits.font_weight.unwrap_or(400),
            slanted,
            face: Face::select(families, traits.font_weight, slanted),
            letter_spacing: traits.letter_spacing.map_or(0.0, |s| s.to_pt()),
            word_spacing: traits.word_spacing.map_or(0.0, |s| s.to_pt()),
            decoration: traits.text_decoration.unwrap_or(TextDecoration::NONE),
        };

        // XSL-FO 1.1, 4.5: the half-leading is distributed evenly above and
        // below the font box, which reaches from the ascender to the descender.
        let metrics = run.face.metrics();
        let font_box = f64::from(metrics.ascender) + f64::from(metrics.descender);
        run.baseline = frame.y + (frame.height + font_box / 1000.0 * font_size) / 2.0;
        run.baseline -= traits.baseline_shift.unwrap_or(0.0) * font_size;

        if matches!(traits.text_align, Some(TextAlign::Justify)) {
            let spaces = text.matches(' ').count() as f64;
            let missing = frame.width - run.width();
            // The area of an inline is as wide as the whole line, which is not
            // a reason to pull its words apart.
            if spaces > 0.0 && missing > 0.01 && missing / spaces <= font_size {
                run.word_spacing += missing / spaces;
            }
        }
        run
    }

    /// The width of the text with all extra spaces.
    pub fn width(&self) -> f64 {
        let size = Length::from_pt(self.font_size);
        self.face.metrics().measure_text(self.text, size).to_pt()
            + self.text.chars().count() as f64 * self.letter_spacing
            + self.text.matches(' ').count() as f64 * self.word_spacing
    }

    /// The lines of `text-decoration` for formats that have no such feature.
    pub fn decoration_frames(&self) -> Vec<Frame> {
        let metrics = self.face.metrics();
        let em = |units: f64| units / 1000.0 * self.font_size;
        // UnderlinePosition and UnderlineThickness of all standard text fonts
        const POSITION: f64 = 100.0;
        const THICKNESS: f64 = 50.0;
        [
            (self.decoration.underline, -POSITION),
            (self.decoration.overline, f64::from(metrics.ascender)),
            (
                self.decoration.line_through,
                f64::from(metrics.x_height) / 2.0,
            ),
        ]
        .into_iter()
        .filter(|(wanted, _)| *wanted)
        .map(|(_, height)| {
            let top = self.baseline - em(height) - em(THICKNESS) / 2.0;
            Frame::new(self.x, top, self.width(), em(THICKNESS))
        })
        .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(families: &str, weight: u16, slanted: bool) -> &'static str {
        Face::select(Some(families), Some(weight), slanted).postscript_name()
    }

    #[test]
    fn faces_follow_family_weight_and_style() {
        assert_eq!(name("Helvetica", 400, false), "Helvetica");
        assert_eq!(name("Arial", 700, true), "Helvetica-BoldOblique");
        assert_eq!(name("sans-serif", 400, true), "Helvetica-Oblique");
        assert_eq!(name("'Times New Roman'", 400, false), "Times-Roman");
        assert_eq!(name("serif", 600, false), "Times-Bold");
        assert_eq!(name("Times", 400, true), "Times-Italic");
        assert_eq!(name("Times", 900, true), "Times-BoldItalic");
        assert_eq!(name("monospace", 500, false), "Courier");
        assert_eq!(name("Courier New", 700, false), "Courier-Bold");
        // XSL-FO 1.1, 7.9.2: the first available family of the list
        assert_eq!(name("Nowhere, Courier, serif", 400, false), "Courier");
        assert_eq!(name("Nowhere", 400, false), "Helvetica");
        assert_eq!(
            Face::select(None, None, false).postscript_name(),
            "Helvetica"
        );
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
        let run = TextRun::new("x", &traits, frame);
        assert!((run.baseline - 108.555).abs() < 1e-6, "{}", run.baseline);
        // A superscript is half an em higher
        let raised = TraitSet {
            baseline_shift: Some(0.5),
            ..traits.clone()
        };
        let run = TextRun::new("x", &raised, frame);
        assert!((run.baseline - 103.555).abs() < 1e-6, "{}", run.baseline);
    }

    #[test]
    fn justified_lines_are_filled_with_word_spacing() {
        let mut traits = traits("Courier", 10.0);
        traits.text_align = Some(TextAlign::Justify);
        // 11 characters of 6pt are 66pt wide; two spaces share the other 4pt
        let run = TextRun::new("aaa bbb ccc", &traits, Frame::new(0.0, 0.0, 70.0, 12.0));
        assert!((run.word_spacing - 2.0).abs() < 1e-6);
        assert!((run.width() - 70.0).abs() < 1e-6);
        // Far too wide: not a line that was justified
        let run = TextRun::new("aaa bbb ccc", &traits, Frame::new(0.0, 0.0, 300.0, 12.0));
        assert_eq!(run.word_spacing, 0.0);
        traits.text_align = Some(TextAlign::Left);
        let run = TextRun::new("aaa bbb ccc", &traits, Frame::new(0.0, 0.0, 70.0, 12.0));
        assert_eq!(run.word_spacing, 0.0);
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
        let run = TextRun::new("abcd", &traits, Frame::new(5.0, 0.0, 99.0, 10.0));
        let frames = run.decoration_frames();
        assert_eq!(frames.len(), 2);
        for frame in &frames {
            assert!((frame.width - 28.0).abs() < 1e-6, "{frame:?}");
            assert!((frame.height - 0.5).abs() < 1e-6);
        }
        assert!(frames[0].y > run.baseline, "below the baseline");
        assert!(frames[1].y < run.baseline, "through the letters");
    }
}
