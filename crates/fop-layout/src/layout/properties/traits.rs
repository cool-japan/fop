//! What areas need to know of a computed style
//!
//! This is the only place that translates computed values into the traits of
//! areas. All of them are final: nothing is looked up in an ancestor, and there
//! are no defaults other than the initial values in the style itself.

use super::types::{BreakValue, Keep, KeepConstraint, OverflowBehavior};
use crate::area::{self, TraitSet};
use crate::layout::engine::{ClearSide, FloatSide};
use crate::layout::TextAlign;
use fop_core::style::{
    AutoLength, BaselineShift, BorderStyle, Break, Clear, ComputedStyle, DisplayAlign, Float,
    FontStretch, FontStyle, FontVariant, KeepStrength, Language, LineHeight, Overflow, Space,
    Spacing, Span, TextAlignLast, TextTransform, WritingMode,
};
use fop_types::{Color, Length};

/// The factor for `line-height="normal"`
///
/// XSL-FO 1.1 section 7.16.4 leaves it to the formatter, and recommends 1.0 to
/// 1.2.
const NORMAL_LINE_HEIGHT: f64 = 1.0;

/// Superscripts are raised, and subscripts lowered, by these parts of the font
/// size.
const SUPERSCRIPT_SHIFT: f64 = 0.5;
const SUBSCRIPT_SHIFT: f64 = -0.3;

/// The height of the lines of a block
pub(crate) fn line_height(style: &ComputedStyle) -> Length {
    let of_font_size = |factor: f64| {
        let millipoints = f64::from(style.font.size.millipoints()) * factor;
        Length::from_millipoints(millipoints as i32)
    };
    match style.text.line_height {
        LineHeight::Normal => of_font_size(NORMAL_LINE_HEIGHT),
        LineHeight::Factor(factor) => of_font_size(f64::from(factor)),
        LineHeight::Space(space) => space.optimum.resolve(style.font.size),
    }
}

/// The size of `space-before` or `space-after`. Percentages, which come from
/// margins, refer to the width of the containing block.
pub(crate) fn space(space: &Space, containing_width: Length) -> Length {
    space.optimum.resolve(containing_width)
}

/// A length that does not depend on layout
pub(crate) fn fixed(length: AutoLength) -> Option<Length> {
    length.given()?.as_length()
}

/// The conditions for keeping an object on a page. The engines have one strength
/// for pages and columns.
pub(crate) fn keep_constraint(style: &ComputedStyle) -> KeepConstraint {
    let keep = |keep: fop_core::style::Keep| match keep.within_page.max(keep.within_column) {
        KeepStrength::Auto => Keep::Auto,
        KeepStrength::Integer(strength) => Keep::Integer(strength),
        KeepStrength::Always => Keep::Always,
    };
    KeepConstraint {
        keep_together: keep(style.stacking.keep_together),
        keep_with_next: keep(style.breaks.keep_with_next),
        keep_with_previous: keep(style.breaks.keep_with_previous),
    }
}

impl From<Break> for BreakValue {
    fn from(value: Break) -> Self {
        match value {
            Break::Auto => Self::Auto,
            Break::Column => Self::Column,
            Break::Page => Self::Page,
            Break::EvenPage => Self::EvenPage,
            Break::OddPage => Self::OddPage,
        }
    }
}

impl From<Overflow> for OverflowBehavior {
    fn from(value: Overflow) -> Self {
        match value {
            // Like `hidden`, with an error message in addition
            Overflow::Hidden | Overflow::ErrorIfOverflow => Self::Hidden,
            Overflow::Scroll => Self::Scroll,
            Overflow::Auto => Self::Auto,
            Overflow::Visible | Overflow::Repeat => Self::Visible,
        }
    }
}

/// Whether lines start at the left
pub(crate) fn is_left_to_right(style: &ComputedStyle) -> bool {
    style.language.writing_mode != WritingMode::RlTb
}

/// The alignment of the lines of a block, by the sides of the page
pub(crate) fn text_align(style: &ComputedStyle) -> TextAlign {
    use fop_core::style::TextAlign as A;
    let is_left_to_right = is_left_to_right(style);
    match style.text.align {
        A::Start if is_left_to_right => TextAlign::Left,
        A::Start => TextAlign::Right,
        A::End if is_left_to_right => TextAlign::Right,
        A::End => TextAlign::Left,
        A::Center => TextAlign::Center,
        A::Justify => TextAlign::Justify,
        // The binding edge is on the left of a page that is not part of a
        // double-page spread (XSL-FO 1.1 section 7.16.9); which pages are is not
        // known here.
        A::Inside => TextAlign::Left,
        A::Outside => TextAlign::Right,
    }
}

fn text_align_last(style: &ComputedStyle) -> Option<TextAlign> {
    use TextAlignLast as A;
    let is_left_to_right = is_left_to_right(style);
    match style.text.align_last {
        A::Relative => None,
        A::Start if is_left_to_right => Some(TextAlign::Left),
        A::Start => Some(TextAlign::Right),
        A::End if is_left_to_right => Some(TextAlign::Right),
        A::End => Some(TextAlign::Left),
        A::Center => Some(TextAlign::Center),
        A::Justify => Some(TextAlign::Justify),
        A::Inside => Some(TextAlign::Left),
        A::Outside => Some(TextAlign::Right),
    }
}

/// The language as a tag like `zh-Hant-TW`
fn language_tag(language: &Language) -> Option<String> {
    let code = language.language.as_ref()?;
    let parts = [&language.script, &language.country];
    let parts = parts.into_iter().flatten();
    Some(parts.fold(code.to_string(), |tag, part| format!("{tag}-{part}")))
}

fn border_style(style: BorderStyle) -> area::BorderStyle {
    match style {
        BorderStyle::None => area::BorderStyle::None,
        BorderStyle::Hidden => area::BorderStyle::Hidden,
        BorderStyle::Dotted => area::BorderStyle::Dotted,
        BorderStyle::Dashed => area::BorderStyle::Dashed,
        BorderStyle::Solid => area::BorderStyle::Solid,
        BorderStyle::Double => area::BorderStyle::Double,
        BorderStyle::Groove => area::BorderStyle::Groove,
        BorderStyle::Ridge => area::BorderStyle::Ridge,
        BorderStyle::Inset => area::BorderStyle::Inset,
        BorderStyle::Outset => area::BorderStyle::Outset,
    }
}

/// The radii at the top left, top right, bottom right and bottom left; `None` if
/// no corner is rounded
fn border_radius(style: &ComputedStyle) -> Option<[Length; 4]> {
    let radii = style.border.radii;
    let radii = if is_left_to_right(style) {
        [
            radii.before_start,
            radii.before_end,
            radii.after_end,
            radii.after_start,
        ]
    } else {
        [
            radii.before_end,
            radii.before_start,
            radii.after_start,
            radii.after_end,
        ]
    };
    radii
        .iter()
        .any(|radius| *radius > Length::ZERO)
        .then_some(radii)
}

impl From<Float> for FloatSide {
    fn from(value: Float) -> Self {
        match value {
            Float::Left => Self::Left,
            Float::Right => Self::Right,
            Float::Start => Self::Start,
            Float::End => Self::End,
            Float::Inside => Self::Inside,
            Float::Outside => Self::Outside,
            // The engine has no floats at the top of a page.
            Float::None | Float::Before => Self::None,
        }
    }
}

impl From<Clear> for ClearSide {
    fn from(value: Clear) -> Self {
        match value {
            Clear::None => Self::None,
            Clear::Left => Self::Left,
            Clear::Right => Self::Right,
            Clear::Start | Clear::Inside => Self::Start,
            Clear::End | Clear::Outside => Self::End,
            Clear::Both => Self::Both,
        }
    }
}

/// The background and the borders of a box
pub(crate) fn box_traits(style: &ComputedStyle) -> TraitSet {
    // Whatever the writing mode is, areas have the sides of the page.
    let sides = style.border.sides.physical(style.language.writing_mode);
    TraitSet {
        background_color: Some(style.background.color),
        // A side without a style has the width zero.
        border_width: Some(sides.map(|side| side.width.length.as_length().unwrap_or_default())),
        border_color: Some(sides.map(|side| match side.style {
            BorderStyle::None => Color::BLACK,
            _ => side.color,
        })),
        border_style: Some(sides.map(|side| border_style(side.style))),
        ..TraitSet::default()
    }
}

/// All traits of an object
pub(crate) fn traits(style: &ComputedStyle) -> TraitSet {
    let ComputedStyle {
        font,
        text,
        language,
        ..
    } = style;
    let families: Vec<&str> = font.family.iter().map(|family| family.as_str()).collect();
    let spacing = |spacing| match spacing {
        Spacing::Normal => None,
        Spacing::Space(space) => space.optimum.as_length(),
    };
    let decoration = area::TextDecoration {
        underline: text.decoration.underline.is_some(),
        overline: text.decoration.overline.is_some(),
        line_through: text.decoration.line_through.is_some(),
    };
    let overflow = OverflowBehavior::from(style.dimensions.overflow);
    let opacity = f64::from(style.background.opacity);
    let padding = style.border.padding.physical(language.writing_mode);
    TraitSet {
        color: Some(text.color),
        font_family: Some(families.join(", ")),
        font_size: Some(font.size),
        font_weight: Some(font.weight),
        font_style: Some(match font.style {
            FontStyle::Normal => area::FontStyle::Normal,
            FontStyle::Italic => area::FontStyle::Italic,
            FontStyle::Oblique | FontStyle::Backslant => area::FontStyle::Oblique,
        }),
        font_variant: match font.variant {
            FontVariant::Normal => None,
            FontVariant::SmallCaps => Some(area::FontVariant::SmallCaps),
        },
        font_stretch: font_stretch(font.stretch),
        text_decoration: (decoration != area::TextDecoration::NONE).then_some(decoration),
        padding: Some(padding.map(|side| side.length.as_length().unwrap_or_default())),
        text_align: Some(text_align(style)),
        text_align_last: text_align_last(style),
        line_height: Some(line_height(style)),
        letter_spacing: spacing(text.letter_spacing),
        word_spacing: spacing(text.word_spacing),
        text_transform: match text.transform {
            TextTransform::None => None,
            TextTransform::Uppercase => Some(area::TextTransform::Uppercase),
            TextTransform::Lowercase => Some(area::TextTransform::Lowercase),
            TextTransform::Capitalize => Some(area::TextTransform::Capitalize),
        },
        border_radius: border_radius(style),
        overflow: overflow.clips_content().then_some(overflow),
        opacity: (opacity < 1.0).then_some(opacity),
        display_align: match style.stacking.display_align {
            DisplayAlign::Auto => None,
            DisplayAlign::Before => Some(area::DisplayAlign::Before),
            DisplayAlign::Center => Some(area::DisplayAlign::Center),
            DisplayAlign::After => Some(area::DisplayAlign::After),
        },
        baseline_shift: baseline_shift(style, line_height(style)),
        hyphenate: Some(language.hyphenate),
        hyphenation_push_chars: Some(language.hyphenation_push_character_count),
        hyphenation_remain_chars: Some(language.hyphenation_remain_character_count),
        span: match style.breaks.span {
            Span::None => area::Span::None,
            Span::All => area::Span::All,
        },
        role: style.semantics.role.as_deref().map(str::to_string),
        xml_lang: language_tag(language),
        writing_mode: match language.writing_mode {
            WritingMode::RlTb => area::WritingMode::RlTb,
            WritingMode::TbRl => area::WritingMode::TbRl,
            WritingMode::TbLr => area::WritingMode::TbLr,
            _ => area::WritingMode::LrTb,
        },
        direction: match language.direction {
            fop_core::style::Direction::Ltr => area::Direction::Ltr,
            fop_core::style::Direction::Rtl => area::Direction::Rtl,
        },
        ..box_traits(style)
    }
}

/// The shift as a part of the font size of the element itself
///
/// Percentages refer to the line height of the parent (XSL-FO 1.1 section
/// 7.14.3).
pub(crate) fn baseline_shift(style: &ComputedStyle, parent_line_height: Length) -> Option<f64> {
    match style.inline.baseline_shift {
        BaselineShift::Baseline => None,
        BaselineShift::Super => Some(SUPERSCRIPT_SHIFT),
        BaselineShift::Sub => Some(SUBSCRIPT_SHIFT),
        BaselineShift::Length(shift) => {
            let size = style.font.size.to_pt();
            (size > 0.0).then(|| shift.resolve(parent_line_height).to_pt() / size)
        }
    }
}

fn font_stretch(stretch: FontStretch) -> Option<area::FontStretch> {
    Some(match stretch {
        FontStretch::Normal => return None,
        FontStretch::UltraCondensed => area::FontStretch::UltraCondensed,
        FontStretch::ExtraCondensed => area::FontStretch::ExtraCondensed,
        FontStretch::Condensed => area::FontStretch::Condensed,
        FontStretch::SemiCondensed => area::FontStretch::SemiCondensed,
        FontStretch::SemiExpanded => area::FontStretch::SemiExpanded,
        FontStretch::Expanded => area::FontStretch::Expanded,
        FontStretch::ExtraExpanded => area::FontStretch::ExtraExpanded,
        FontStretch::UltraExpanded => area::FontStretch::UltraExpanded,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::test_support::{flow, node};
    use fop_types::Color;
    use std::sync::Arc;

    /// The style of a block with these attributes in a block with those in `outer`
    fn nested(outer: &str, attributes: &str) -> Arc<ComputedStyle> {
        let tree = flow(&format!(
            r#"<fo:block {outer}><fo:block id="b" {attributes}/></fo:block>"#
        ));
        let block = tree.get(node(&tree, "b")).expect("test: the block");
        Arc::clone(&block.style)
    }

    fn style(attributes: &str) -> Arc<ComputedStyle> {
        nested("", attributes)
    }

    fn of(attributes: &str) -> TraitSet {
        traits(&style(attributes))
    }

    fn pt(points: f64) -> Length {
        Length::from_pt(points)
    }

    #[test]
    fn initial_traits() {
        let traits = of("");
        assert_eq!(traits.color, Some(Color::BLACK));
        assert_eq!(traits.background_color, Some(Color::TRANSPARENT));
        assert_eq!(traits.font_size, Some(pt(12.0)));
        assert_eq!(traits.font_weight, Some(400));
        assert_eq!(traits.font_style, Some(area::FontStyle::Normal));
        assert_eq!(traits.line_height, Some(pt(12.0)));
        assert_eq!(traits.text_align, Some(TextAlign::Left));
        assert_eq!(traits.padding, Some([Length::ZERO; 4]));
        assert_eq!(traits.border_width, Some([Length::ZERO; 4]));
        assert_eq!(traits.hyphenate, Some(false));
        assert_eq!(traits.hyphenation_push_chars, Some(2));
        assert_eq!(traits.hyphenation_remain_chars, Some(2));
        assert_eq!(traits.span, area::Span::None);
        assert_eq!(traits.writing_mode, area::WritingMode::LrTb);
        assert_eq!(traits.direction, area::Direction::Ltr);
        // Values without an effect are left out.
        assert_eq!(traits.letter_spacing, None);
        assert_eq!(traits.word_spacing, None);
        assert_eq!(traits.text_transform, None);
        assert_eq!(traits.font_variant, None);
        assert_eq!(traits.font_stretch, None);
        assert_eq!(traits.text_decoration, None);
        assert_eq!(traits.text_align_last, None);
        assert_eq!(traits.display_align, None);
        assert_eq!(traits.baseline_shift, None);
        assert_eq!(traits.border_radius, None);
        assert_eq!(traits.opacity, None);
        assert_eq!(traits.overflow, None);
        assert_eq!(traits.xml_lang, None);
        assert_eq!(traits.role, None);
    }

    #[test]
    fn colors_and_fonts() {
        let traits = of(
            r##"color="red" background-color="#0080ff" font-family="Arial, 'Noto Sans'" font-size="14pt" font-weight="bold" font-style="italic" font-variant="small-caps" font-stretch="condensed""##,
        );
        assert_eq!(traits.color, Some(Color::RED));
        assert_eq!(traits.background_color, Some(Color::rgba(0, 128, 255, 255)));
        assert_eq!(traits.font_family.as_deref(), Some("Arial, Noto Sans"));
        assert_eq!(traits.font_size, Some(pt(14.0)));
        assert_eq!(traits.font_weight, Some(700));
        assert_eq!(traits.font_style, Some(area::FontStyle::Italic));
        assert_eq!(traits.font_variant, Some(area::FontVariant::SmallCaps));
        assert_eq!(traits.font_stretch, Some(area::FontStretch::Condensed));
        let oblique = of(r#"font-style="oblique""#);
        assert_eq!(oblique.font_style, Some(area::FontStyle::Oblique));
    }

    /// XSL-FO 1.1 section 7.9.4: `larger` and `smaller` are steps of 1.2, and
    /// `medium` is 12pt, from which the other keywords are derived. They used to
    /// be derived from 16px without the conversion to points.
    #[test]
    fn font_sizes_relative_to_the_parent_or_medium() {
        for (outer, size, expected) in [
            ("12pt", "larger", 14.4),
            ("12pt", "smaller", 10.0),
            ("10pt", "1.5em", 15.0),
            ("10pt", "0.8em", 8.0),
            ("10pt", "80%", 8.0),
            ("medium", "1.5em", 18.0),
            ("30pt", "medium", 12.0),
        ] {
            let outer = format!(r#"font-size="{outer}""#);
            let size = format!(r#"font-size="{size}""#);
            let font_size = traits(&nested(&outer, &size)).font_size;
            let points = font_size.expect("test: a font size").to_pt();
            assert!((points - expected).abs() < 0.01, "{outer} {size}: {points}");
        }
        let keywords = "xx-small x-small small medium large x-large xx-large";
        let sizes = keywords
            .split(' ')
            .map(|size| of(&format!(r#"font-size="{size}""#)).font_size);
        let sizes: Vec<_> = sizes.collect();
        assert!(sizes.is_sorted_by(|a, b| a < b), "{sizes:?}");
    }

    #[test]
    fn text_properties() {
        for (value, expected) in [
            ("uppercase", area::TextTransform::Uppercase),
            ("lowercase", area::TextTransform::Lowercase),
            ("capitalize", area::TextTransform::Capitalize),
        ] {
            let traits = of(&format!(r#"text-transform="{value}""#));
            assert_eq!(traits.text_transform, Some(expected));
        }
        let traits = of(
            r#"letter-spacing="2pt" word-spacing="5pt" text-decoration="underline line-through" hyphenate="true" hyphenation-push-character-count="3" hyphenation-remain-character-count="4" xml:lang="de-CH" role="H1" opacity="0.5" span="all""#,
        );
        assert_eq!(traits.letter_spacing, Some(pt(2.0)));
        assert_eq!(traits.word_spacing, Some(pt(5.0)));
        let decoration = area::TextDecoration {
            underline: true,
            overline: false,
            line_through: true,
        };
        assert_eq!(traits.text_decoration, Some(decoration));
        assert_eq!(traits.hyphenate, Some(true));
        assert_eq!(traits.hyphenation_push_chars, Some(3));
        assert_eq!(traits.hyphenation_remain_chars, Some(4));
        assert_eq!(traits.xml_lang.as_deref(), Some("de-CH"));
        assert_eq!(traits.role.as_deref(), Some("H1"));
        assert_eq!(traits.opacity, Some(0.5));
        assert_eq!(traits.span, area::Span::All);
    }

    #[test]
    fn baseline_shifts_are_parts_of_the_font_size() {
        let shift = |size: &str, shift: &str| {
            let tree = flow(&format!(
                r#"<fo:block><fo:inline id="i" font-size="{size}" baseline-shift="{shift}"/></fo:block>"#
            ));
            let inline = tree.get(node(&tree, "i")).expect("test: the inline");
            traits(&inline.style).baseline_shift
        };
        assert_eq!(shift("20pt", "super"), Some(0.5));
        assert_eq!(shift("20pt", "sub"), Some(-0.3));
        assert_eq!(shift("20pt", "5pt"), Some(0.25));
        assert_eq!(shift("20pt", "-5pt"), Some(-0.25));
        assert_eq!(shift("0pt", "5pt"), None);
    }

    /// XSL-FO 1.1 section 7.14.3: `normal` lines of the parent, not of the element
    #[test]
    fn baseline_shifts_can_depend_on_normal_lines() {
        let tree = flow(
            r#"<fo:block id="b" font-size="10pt"><fo:inline id="i" font-size="20pt" baseline-shift="50% + 1pt"/></fo:block>"#,
        );
        let style = |id| &tree.get(node(&tree, id)).expect("test: a node").style;
        let parent = line_height(style("b"));
        assert_eq!(parent, Length::from_pt(10.0));
        // (5pt + 1pt) / 20pt
        assert_eq!(baseline_shift(style("i"), parent), Some(0.3));
    }

    /// `start` and `end` depend on the writing mode, not on the direction of text.
    #[test]
    fn alignments_are_by_the_sides_of_the_page() {
        for (align, left_to_right, right_to_left) in [
            ("start", TextAlign::Left, TextAlign::Right),
            ("end", TextAlign::Right, TextAlign::Left),
            ("center", TextAlign::Center, TextAlign::Center),
            ("justify", TextAlign::Justify, TextAlign::Justify),
        ] {
            for (mode, expected) in [("lr-tb", left_to_right), ("rl-tb", right_to_left)] {
                let tree = flow(&format!(
                    r#"<fo:block-container writing-mode="{mode}"><fo:block id="b" text-align="{align}" text-align-last="{align}"/></fo:block-container>"#
                ));
                let block = tree.get(node(&tree, "b")).expect("test: the block");
                let traits = traits(&block.style);
                assert_eq!(traits.text_align, Some(expected), "{mode} {align}");
                assert_eq!(traits.text_align_last, Some(expected), "{mode} {align}");
            }
        }
        // XSL-FO 1.1 section 7.16.9: these stand for `start` and `end`.
        assert_eq!(of(r#"text-align="left""#).text_align, Some(TextAlign::Left));
        let right = of(r#"text-align="right""#).text_align;
        assert_eq!(right, Some(TextAlign::Right));
    }

    #[test]
    fn writing_modes_and_directions() {
        let tree = flow(
            r#"<fo:block-container id="b" writing-mode="rl-tb"/><fo:block><fo:bidi-override id="o" direction="rtl"/></fo:block>"#,
        );
        let traits = |id| traits(&tree.get(node(&tree, id)).expect("test: a node").style);
        assert_eq!(traits("b").writing_mode, area::WritingMode::RlTb);
        assert_eq!(traits("o").direction, area::Direction::Rtl);
    }

    /// The sides are top, right, bottom and left.
    #[test]
    fn borders_and_padding_by_the_sides_of_the_page() {
        let traits = of(
            r#"border-style="solid dashed" border-width="1pt 2pt 3pt 4pt" border-color="red blue" padding="5pt 6pt 7pt 8pt""#,
        );
        assert_eq!(traits.border_width, Some([1.0, 2.0, 3.0, 4.0].map(pt)));
        assert_eq!(traits.padding, Some([5.0, 6.0, 7.0, 8.0].map(pt)));
        let (solid, dashed) = (area::BorderStyle::Solid, area::BorderStyle::Dashed);
        assert_eq!(traits.border_style, Some([solid, dashed, solid, dashed]));
        let (red, blue) = (Color::RED, Color::BLUE);
        assert_eq!(traits.border_color, Some([red, blue, red, blue]));
        // XSL-FO 1.1 section 7.8.20: a border without a style has no width.
        let traits = of(r#"border-width="1pt 2pt 3pt 4pt""#);
        assert_eq!(traits.border_width, Some([Length::ZERO; 4]));
        // `start` is on the right here.
        let tree = flow(
            r#"<fo:block-container writing-mode="rl-tb"><fo:block id="b" border-start-style="solid" border-start-width="2pt" padding-end="3pt"/></fo:block-container>"#,
        );
        let block = tree.get(node(&tree, "b")).expect("test: the block");
        let traits = super::traits(&block.style);
        assert_eq!(traits.border_width, Some([0.0, 2.0, 0.0, 0.0].map(pt)));
        assert_eq!(traits.padding, Some([0.0, 0.0, 0.0, 3.0].map(pt)));
    }

    #[test]
    fn alignment_and_overflow_of_containers() {
        for (value, expected) in [
            ("before", area::DisplayAlign::Before),
            ("center", area::DisplayAlign::Center),
            ("after", area::DisplayAlign::After),
        ] {
            let traits = of(&format!(r#"display-align="{value}""#));
            assert_eq!(traits.display_align, Some(expected));
        }
        for (value, expected) in [
            ("hidden", Some(OverflowBehavior::Hidden)),
            ("error-if-overflow", Some(OverflowBehavior::Hidden)),
            ("scroll", Some(OverflowBehavior::Scroll)),
            ("visible", None),
        ] {
            let tree = flow(&format!(
                r#"<fo:block-container id="b" overflow="{value}"/>"#
            ));
            let container = tree.get(node(&tree, "b")).expect("test: the container");
            assert_eq!(traits(&container.style).overflow, expected, "{value}");
        }
    }

    #[test]
    fn line_heights() {
        for (attributes, expected) in [
            (r#"line-height="18pt""#, 18.0),
            (r#"font-size="10pt" line-height="1.5""#, 15.0),
            (r#"font-size="10pt" line-height="120%""#, 12.0),
            (r#"font-size="10pt" line-height="normal""#, 10.0),
            (r#"font-size="10pt""#, 10.0),
        ] {
            let height = line_height(&style(attributes)).to_pt();
            assert!((height - expected).abs() < 0.01, "{attributes}: {height}");
        }
    }

    #[test]
    fn spaces_and_indents() {
        let initial = style("");
        assert_eq!(space(&initial.margin.space_before, pt(400.0)), Length::ZERO);
        assert_eq!(space(&initial.margin.space_after, pt(400.0)), Length::ZERO);
        assert_eq!(
            initial.stacking.start_indent.as_length(),
            Some(Length::ZERO)
        );
        let style = style(
            r#"space-before="15pt" space-after.optimum="20pt" start-indent="36pt" end-indent="18pt" text-indent="24pt""#,
        );
        assert_eq!(space(&style.margin.space_before, pt(400.0)), pt(15.0));
        assert_eq!(space(&style.margin.space_after, pt(400.0)), pt(20.0));
        assert_eq!(style.stacking.start_indent.as_length(), Some(pt(36.0)));
        assert_eq!(style.stacking.end_indent.as_length(), Some(pt(18.0)));
        assert_eq!(style.text.indent.as_length(), Some(pt(24.0)));
    }

    #[test]
    fn keeps() {
        assert!(!keep_constraint(&style("")).has_constraint());
        assert!(!keep_constraint(&style(r#"keep-together="auto""#)).has_constraint());
        let keep = keep_constraint(&style(
            r#"keep-together="always" keep-with-next.within-column="always""#,
        ));
        assert!(keep.must_keep_together());
        assert!(keep.must_keep_with_next());
        assert!(!keep.must_keep_with_previous());
        let keep = keep_constraint(&style(r#"keep-with-previous="always""#));
        assert!(keep.must_keep_with_previous());
        let keep = keep_constraint(&style(r#"keep-together="5""#));
        assert_eq!(keep.keep_together, Keep::Integer(5));
        assert_eq!(keep.keep_together.strength(), 5);
        // A line is kept together, not a page or column.
        let line = keep_constraint(&style(r#"keep-together.within-line="always""#));
        assert!(!line.has_constraint());
    }

    #[test]
    fn breaks_floats_and_clears() {
        for (value, expected) in [
            ("auto", BreakValue::Auto),
            ("column", BreakValue::Column),
            ("page", BreakValue::Page),
            ("even-page", BreakValue::EvenPage),
            ("odd-page", BreakValue::OddPage),
        ] {
            let style = style(&format!(r#"break-before="{value}""#));
            assert_eq!(BreakValue::from(style.breaks.before), expected);
        }
        for (value, expected) in [
            ("none", ClearSide::None),
            ("left", ClearSide::Left),
            ("right", ClearSide::Right),
            ("start", ClearSide::Start),
            ("end", ClearSide::End),
            ("both", ClearSide::Both),
        ] {
            let style = style(&format!(r#"clear="{value}""#));
            assert_eq!(ClearSide::from(style.position.clear), expected);
        }
        for (value, expected) in [
            ("left", FloatSide::Left),
            ("right", FloatSide::Right),
            ("start", FloatSide::Start),
            ("end", FloatSide::End),
            ("none", FloatSide::None),
        ] {
            let tree = flow(&format!(
                r#"<fo:float id="f" float="{value}"><fo:block/></fo:float>"#
            ));
            let float = tree.get(node(&tree, "f")).expect("test: the float");
            assert_eq!(FloatSide::from(float.style.position.float), expected);
        }
    }
}
