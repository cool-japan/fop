//! From the property engine's values to typed ones

use super::groups::*;
use super::keyword::*;
use super::value::*;
use super::ComputedStyle;
use fop_types::{Color, Length};
use oxixml_fo::property as engine;
use oxixml_fo::property::{Measure, PropertyId as P, Value};
use oxixml_fo::{FoElement, ResolvedProperties};
use std::sync::Arc;

/// The profile name under which a color with an alpha value passes through the
/// engine, whose own colors have none
pub(super) const ALPHA_PROFILE: &str = "fop-alpha";

/// Reads the values of one formatting object
///
/// A property that does not apply to the object is missing, and one can have a
/// value of an unexpected type. Both give the initial value.
struct Reader<'p>(&'p ResolvedProperties);

impl Reader<'_> {
    fn get(&self, id: P) -> &Value {
        self.0.value(id)
    }

    fn keyword<T: Keyword + Default>(&self, id: P) -> T {
        let keyword = self.get(id).as_keyword();
        keyword.and_then(T::from_keyword).unwrap_or_default()
    }

    /// The value of a property that is `true` or `false`, or has two other words
    /// for that.
    fn flag(&self, id: P, yes: &str, initial: bool) -> bool {
        let keyword = self.get(id).as_keyword();
        keyword.map_or(initial, |keyword| keyword == yes)
    }

    fn string(&self, id: P) -> Option<Arc<str>> {
        self.get(id).as_str().map(Arc::from)
    }

    /// A string, unless it is the given keyword.
    fn string_unless(&self, id: P, keyword: &str) -> Option<Arc<str>> {
        let value = self.get(id);
        (!value.is_keyword(keyword))
            .then(|| value.as_str().map(Arc::from))
            .flatten()
    }

    fn color(&self, id: P, initial: Color) -> Color {
        self.get(id).as_color().map_or(initial, color)
    }

    fn percentage(&self, id: P, initial: f32) -> f32 {
        match self.get(id) {
            Value::Percent(percent) => *percent as f32,
            _ => initial,
        }
    }

    fn angle(&self, id: P) -> Option<f32> {
        match self.get(id) {
            Value::Angle(degrees) => Some(*degrees as f32),
            Value::Integer(degrees) => Some(*degrees as f32),
            Value::Number(degrees) => Some(*degrees as f32),
            _ => None,
        }
    }

    /// A number of things of which there is at least one, rounded.
    fn count(&self, id: P, initial: u32) -> u32 {
        let number = self.get(id).as_number();
        number.map_or(initial, |number| number.round().max(1.0) as u32)
    }

    fn natural(&self, id: P) -> Option<u32> {
        let number = self.get(id).as_number();
        number.map(|number| number.round().max(0.0) as u32)
    }

    fn length(&self, id: P) -> Option<Length> {
        self.length_percent(id).map(|length| length.length)
    }

    fn length_percent(&self, id: P) -> Option<LengthPercent> {
        self.get(id)
            .as_measure()
            .and_then(|m| measure(m, id).given())
    }

    fn auto_length(&self, id: P, initial: AutoLength) -> AutoLength {
        let value = self.get(id).as_measure();
        value.map_or(initial, |value| measure(value, id))
    }

    fn space(&self, id: P) -> Option<Space> {
        match self.get(id) {
            Value::Space(value) => Some(space(value, id)),
            value => {
                let length = measure(value.as_measure()?, id).given()?;
                Some(Space {
                    minimum: length,
                    optimum: length,
                    maximum: length,
                    ..Space::default()
                })
            }
        }
    }

    fn range(&self, id: P, initial: LengthRange) -> LengthRange {
        match self.get(id) {
            Value::LengthRange(range) => LengthRange {
                minimum: measure(range.minimum, id),
                optimum: measure(range.optimum, id),
                maximum: measure(range.maximum, id),
            },
            value => value.as_measure().map_or(initial, |value| {
                let length = measure(value, id);
                LengthRange {
                    minimum: length,
                    optimum: length,
                    maximum: length,
                }
            }),
        }
    }

    fn conditional(&self, id: P) -> LengthConditional {
        match self.get(id) {
            Value::LengthConditional(value) => LengthConditional {
                length: measure(value.length, id).given().unwrap_or_default(),
                conditionality: conditionality(value.conditionality),
            },
            _ => LengthConditional {
                length: self.length_percent(id).unwrap_or_default(),
                conditionality: Conditionality::Discard,
            },
        }
    }

    fn keep(&self, id: P) -> Keep {
        let strength = |value: engine::KeepValue| match value {
            engine::KeepValue::Auto => KeepStrength::Auto,
            engine::KeepValue::Always => KeepStrength::Always,
            engine::KeepValue::Strength(strength) => KeepStrength::Integer(strength),
        };
        let uniform = |strength| Keep {
            within_line: strength,
            within_column: strength,
            within_page: strength,
        };
        match self.get(id) {
            Value::Keep(keep) => Keep {
                within_line: strength(keep.within_line),
                within_column: strength(keep.within_column),
                within_page: strength(keep.within_page),
            },
            Value::Integer(strength) => uniform(KeepStrength::Integer(saturate(*strength))),
            value if value.is_keyword("always") => uniform(KeepStrength::Always),
            _ => Keep::default(),
        }
    }

    fn spacing(&self, id: P) -> Spacing {
        self.space(id).map_or(Spacing::Normal, Spacing::Space)
    }

    fn scales(&self, id: P) -> Arc<[f32]> {
        let percent = |value: &Value| match value {
            Value::Percent(percent) => Some(*percent as f32),
            _ => None,
        };
        let value = self.get(id);
        let single = std::slice::from_ref(value);
        let values = value.as_list().unwrap_or(single);
        values.iter().filter_map(percent).collect()
    }
}

fn saturate(number: i64) -> i32 {
    number.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

fn length(value: engine::Length) -> Length {
    Length::from_pt(value.points())
}

fn conditionality(value: engine::Conditionality) -> Conditionality {
    match value {
        engine::Conditionality::Discard => Conditionality::Discard,
        engine::Conditionality::Retain => Conditionality::Retain,
    }
}

fn percent_base(base: engine::PercentBase) -> PercentBase {
    use engine::PercentBase as B;
    match base {
        B::ContainingBlockHeight => PercentBase::ContainingBlockHeight,
        B::PaddingRectangle => PercentBase::PaddingRectangle,
        B::InlineProgressionDimension => PercentBase::InlineProgressionDimension,
        B::BlockProgressionDimension => PercentBase::BlockProgressionDimension,
        B::IntrinsicWidth => PercentBase::IntrinsicWidth,
        B::IntrinsicHeight => PercentBase::IntrinsicHeight,
        B::PageViewport => PercentBase::PageViewport,
        // Percentages of the font are lengths already. What is left are
        // percentages that XSL does not define, in `space-before` for example;
        // they get the meaning that they have in the margins of CSS.
        B::ContainingBlockWidth | B::FontSize | B::LineHeight | B::InheritedValue | B::None | _ => {
            PercentBase::ContainingBlockWidth
        }
    }
}

fn measure(value: Measure, id: P) -> AutoLength {
    let base = id.spec().percent_base;
    AutoLength::Length(match value {
        Measure::Auto => return AutoLength::Auto,
        Measure::Length(value) => LengthPercent::fixed(length(value)),
        Measure::Percent(percent) => {
            LengthPercent::new(Length::ZERO, percent as f32, percent_base(base))
        }
        Measure::Linear(sum) => linear(sum),
        // The property engine has no other forms today, and `check` reports a value in
        // a form that is new to FOP.
        _ => return AutoLength::Auto,
    })
}

fn linear(sum: engine::Linear) -> LengthPercent {
    LengthPercent::new(length(sum.length), sum.percent, percent_base(sum.base))
}

fn space(value: &engine::Space, id: P) -> Space {
    let part = |value| measure(value, id).given().unwrap_or_default();
    Space {
        minimum: part(value.minimum),
        optimum: part(value.optimum),
        maximum: part(value.maximum),
        precedence: match value.precedence {
            engine::Precedence::Force => SpacePrecedence::Force,
            engine::Precedence::Value(precedence) => SpacePrecedence::Value(precedence),
        },
        conditionality: conditionality(value.conditionality),
    }
}

fn color(value: &engine::Color) -> Color {
    match value {
        engine::Color::Rgb { red, green, blue } => Color::rgb(*red, *green, *blue),
        engine::Color::RgbIcc {
            red,
            green,
            blue,
            profile,
            components,
        } => {
            let alpha = components.first().filter(|_| profile == ALPHA_PROFILE);
            let alpha = alpha.map_or(255, |alpha| alpha.round() as u8);
            Color::rgba(*red, *green, *blue, alpha)
        }
        engine::Color::Transparent => Color::TRANSPARENT,
        // Such values are rejected before they get here.
        engine::Color::System(_) => Color::BLACK,
    }
}

/// Evaluates the properties of one formatting object.
///
/// `parent` supplies what is passed on without being inherited in the sense of
/// XSL-FO: the decoration of text.
pub(super) fn computed_style(
    element: FoElement,
    properties: &ResolvedProperties,
    parent: Option<&ComputedStyle>,
    extensions: &Extensions,
) -> StyleParts {
    let p = &Reader(properties);
    StyleParts {
        font: font(p),
        text: text(p, parent),
        language: Language {
            tag: extensions.language_tag.clone(),
            ..language(p)
        },
        stacking: stacking(p),
        leader: leader(p),
        miscellaneous: miscellaneous(p),
        border: border(p, extensions),
        background: background(p, extensions),
        margin: margin(p),
        dimensions: dimensions(p),
        position: position(p),
        breaks: breaks(p),
        inline: inline(p, element),
        table: table(p),
        graphic: graphic(p),
        page: page(p),
        semantics: semantics(p),
    }
}

/// The groups of a style before equal ones are shared
pub(super) struct StyleParts {
    pub(super) font: Font,
    pub(super) text: Text,
    pub(super) language: Language,
    pub(super) stacking: Stacking,
    pub(super) leader: Leader,
    pub(super) miscellaneous: Miscellaneous,
    pub(super) border: Border,
    pub(super) background: Background,
    pub(super) margin: Margin,
    pub(super) dimensions: Dimensions,
    pub(super) position: Position,
    pub(super) breaks: Breaks,
    pub(super) inline: Inline,
    pub(super) table: Table,
    pub(super) graphic: Graphic,
    pub(super) page: Page,
    pub(super) semantics: Semantics,
}

/// Properties that are not part of XSL-FO and that the engine does not know
#[derive(Debug, Clone, PartialEq, Default)]
pub(super) struct Extensions {
    /// The language tag of this element or that it inherits
    pub(super) language_tag: Option<Arc<str>>,
    pub(super) opacity: Option<f32>,
    pub(super) radii: CornerRadii,
}

fn font(p: &Reader<'_>) -> Font {
    let initial = Font::default();
    let family = |value: &Value| {
        let name = value.as_str()?;
        let generic = value.as_keyword().and_then(GenericFamily::from_keyword);
        Some(generic.map_or_else(|| FontFamily::Name(name.into()), FontFamily::Generic))
    };
    let value = p.get(P::FontFamily);
    let single = std::slice::from_ref(value);
    let families: Arc<[FontFamily]> = value
        .as_list()
        .unwrap_or(single)
        .iter()
        .filter_map(family)
        .collect();
    let weight = match p.get(P::FontWeight) {
        value if value.is_keyword("bold") => 700,
        value => value.as_number().map_or(400, |weight| weight as u16),
    };
    Font {
        family: if families.is_empty() {
            initial.family
        } else {
            families
        },
        size: p.length(P::FontSize).unwrap_or(initial.size),
        weight,
        style: p.keyword(P::FontStyle),
        variant: p.keyword(P::FontVariant),
        stretch: p.keyword(P::FontStretch),
        size_adjust: p
            .get(P::FontSizeAdjust)
            .as_number()
            .map(|aspect| aspect as f32),
        selection_strategy: p.keyword(P::FontSelectionStrategy),
    }
}

fn text(p: &Reader<'_>, parent: Option<&ComputedStyle>) -> Text {
    let color = p.color(P::Color, Color::BLACK);
    let align = p.get(P::TextAlign);
    let align_string = match align {
        Value::Text(string) => Some(Arc::from(&**string)),
        _ => None,
    };
    let initial = Text::default();
    Text {
        color,
        decoration: decoration(p, color, parent),
        line_height: line_height(p),
        line_height_shift_adjustment: p.keyword(P::LineHeightShiftAdjustment),
        line_stacking_strategy: p.keyword(P::LineStackingStrategy),
        align: p.keyword(P::TextAlign),
        align_string,
        align_last: p.keyword(P::TextAlignLast),
        indent: p.length_percent(P::TextIndent).unwrap_or(initial.indent),
        last_line_end_indent: p
            .length_percent(P::LastLineEndIndent)
            .unwrap_or(initial.last_line_end_indent),
        letter_spacing: p.spacing(P::LetterSpacing),
        word_spacing: p.spacing(P::WordSpacing),
        transform: p.keyword(P::TextTransform),
        score_spaces: p.flag(P::ScoreSpaces, "true", true),
        linefeed_treatment: p.keyword(P::LinefeedTreatment),
        white_space_treatment: p.keyword(P::WhiteSpaceTreatment),
        white_space_collapse: p.flag(P::WhiteSpaceCollapse, "true", true),
        wrap: p.flag(P::WrapOption, "wrap", true),
    }
}

fn decoration(p: &Reader<'_>, color: Color, parent: Option<&ComputedStyle>) -> TextDecoration {
    let mut decoration = parent.map_or_else(TextDecoration::default, |style| style.text.decoration);
    let value = p.get(P::TextDecoration);
    let single = std::slice::from_ref(value);
    for value in value.as_list().unwrap_or(single) {
        match value.as_keyword() {
            Some("underline") => decoration.underline = Some(color),
            Some("no-underline") => decoration.underline = None,
            Some("overline") => decoration.overline = Some(color),
            Some("no-overline") => decoration.overline = None,
            Some("line-through") => decoration.line_through = Some(color),
            Some("no-line-through") => decoration.line_through = None,
            Some("blink") => decoration.blink = true,
            Some("no-blink") => decoration.blink = false,
            _ => {}
        }
    }
    decoration
}

/// Replaces a percentage of a line height that is known before layout.
pub(super) fn percent_of_line_height(
    length: LengthPercent,
    line_height: LineHeight,
    font_size: Length,
) -> LengthPercent {
    if length.percent == 0.0 {
        return length;
    }
    let height = match line_height {
        LineHeight::Normal => None,
        LineHeight::Factor(factor) => Some(Length::from_pt(font_size.to_pt() * f64::from(factor))),
        LineHeight::Space(space) => space.optimum.as_length(),
    };
    match height {
        Some(height) => length.resolve(height).into(),
        None => LengthPercent {
            base: PercentBase::LineHeight,
            ..length
        },
    }
}

/// The short forms of `line-height` have a precedence of `force` and a
/// conditionality of `retain` (XSL-FO 1.1 section 7.16.4).
fn line_height(p: &Reader<'_>) -> LineHeight {
    let value = p.get(P::LineHeight);
    if let Value::Space(value) = value {
        return LineHeight::Space(space(value, P::LineHeight));
    }
    if let Some(factor) = value.as_number() {
        return LineHeight::Factor(factor as f32);
    }
    p.space(P::LineHeight).map_or(LineHeight::Normal, |space| {
        LineHeight::Space(Space {
            precedence: SpacePrecedence::Force,
            conditionality: Conditionality::Retain,
            ..space
        })
    })
}

fn language(p: &Reader<'_>) -> Language {
    let (script, country) = subtags(
        p.string_unless(P::Script, "auto"),
        p.string_unless(P::Country, "none"),
    );
    let hyphenation_character = match p.get(P::HyphenationCharacter) {
        Value::Character(character) => Some(*character),
        // The resolver has marked it as not specified.
        _ => None,
    };
    Language {
        language: p.string_unless(P::Language, "none"),
        country,
        script,
        tag: None,
        hyphenate: p.flag(P::Hyphenate, "true", false),
        hyphenation_character,
        hyphenation_remain_character_count: p.count(P::HyphenationRemainCharacterCount, 2),
        hyphenation_push_character_count: p.count(P::HyphenationPushCharacterCount, 2),
        hyphenation_ladder_count: p
            .get(P::HyphenationLadderCount)
            .as_number()
            .map(|_| p.count(P::HyphenationLadderCount, 1)),
        hyphenation_keep: p.keyword(P::HyphenationKeep),
        writing_mode: writing_mode(p),
        direction: p.keyword(P::Direction),
        glyph_orientation_horizontal: p.angle(P::GlyphOrientationHorizontal).unwrap_or(0.0),
        glyph_orientation_vertical: p.angle(P::GlyphOrientationVertical),
    }
}

/// Takes a script out of what follows the language in `xml:lang`, which the
/// engine keeps in one piece: `Hant-TW` in `zh-Hant-TW`. Scripts are the only
/// subtags with four letters (RFC 5646 section 2.1).
fn subtags(
    script: Option<Arc<str>>,
    country: Option<Arc<str>>,
) -> (Option<Arc<str>>, Option<Arc<str>>) {
    let Some(tag) = &country else {
        return (script, country);
    };
    let (first, rest) = match tag.split_once('-') {
        Some((first, rest)) => (first, Some(rest)),
        None => (&**tag, None),
    };
    if first.len() != 4 || !first.chars().all(|c| c.is_ascii_alphabetic()) {
        return (script, country);
    }
    let script = script.unwrap_or_else(|| first.into());
    (Some(script), rest.map(Arc::from))
}

fn writing_mode(p: &Reader<'_>) -> WritingMode {
    match p.get(P::WritingMode).as_keyword() {
        Some("lr") => WritingMode::LrTb,
        Some("rl") => WritingMode::RlTb,
        Some("tb") => WritingMode::TbRl,
        _ => p.keyword(P::WritingMode),
    }
}

fn stacking(p: &Reader<'_>) -> Stacking {
    let initial = Stacking::default();
    let (border_separation_block, border_separation_inline) = match p.get(P::BorderSeparation) {
        Value::LengthBpIp(value) => (
            value.block_progression_direction.length().map(length),
            value.inline_progression_direction.length().map(length),
        ),
        value => {
            let both = value.as_length().map(length);
            (both, both)
        }
    };
    Stacking {
        start_indent: p.length_percent(P::StartIndent).unwrap_or_default(),
        end_indent: p.length_percent(P::EndIndent).unwrap_or_default(),
        keep_together: p.keep(P::KeepTogether),
        orphans: p.count(P::Orphans, initial.orphans),
        widows: p.count(P::Widows, initial.widows),
        display_align: p.keyword(P::DisplayAlign),
        relative_align: p.keyword(P::RelativeAlign),
        intrusion_displace: p.keyword(P::IntrusionDisplace),
        visibility: p.keyword(P::Visibility),
        provisional_distance_between_starts: p
            .length_percent(P::ProvisionalDistanceBetweenStarts)
            .unwrap_or(initial.provisional_distance_between_starts),
        provisional_label_separation: p
            .length_percent(P::ProvisionalLabelSeparation)
            .unwrap_or(initial.provisional_label_separation),
        border_collapse: p.keyword(P::BorderCollapse),
        border_separation_block: border_separation_block.unwrap_or_default(),
        border_separation_inline: border_separation_inline.unwrap_or_default(),
        show_empty_cells: p.flag(P::EmptyCells, "show", true),
        caption_side: p.keyword(P::CaptionSide),
    }
}

fn leader(p: &Reader<'_>) -> Leader {
    let initial = Leader::default();
    Leader {
        alignment: p.keyword(P::LeaderAlignment),
        pattern: p.keyword(P::LeaderPattern),
        pattern_width: p.auto_length(P::LeaderPatternWidth, AutoLength::Auto),
        length: p.range(P::LeaderLength, initial.length),
        rule_style: p.keyword(P::RuleStyle),
        rule_thickness: p.length(P::RuleThickness).unwrap_or(initial.rule_thickness),
    }
}

fn miscellaneous(p: &Reader<'_>) -> Miscellaneous {
    let initial = Miscellaneous::default();
    let change_bar_width = match p.get(P::ChangeBarWidth).as_keyword() {
        Some("thin") => Length::from_millipoints(500),
        Some("thick") => Length::from_millipoints(2_000),
        _ => p
            .length(P::ChangeBarWidth)
            .unwrap_or(initial.change_bar_width),
    };
    Miscellaneous {
        change_bar_color: p.color(P::ChangeBarColor, p.color(P::Color, Color::BLACK)),
        change_bar_offset: p
            .length(P::ChangeBarOffset)
            .unwrap_or(initial.change_bar_offset),
        change_bar_placement: p.keyword(P::ChangeBarPlacement),
        change_bar_style: p.keyword(P::ChangeBarStyle),
        change_bar_width,
        allowed_height_scale: p.scales(P::AllowedHeightScale),
        allowed_width_scale: p.scales(P::AllowedWidthScale),
        intrinsic_scale_value: p.percentage(P::IntrinsicScaleValue, initial.intrinsic_scale_value),
        scale_option: p.keyword(P::ScaleOption),
        page_number_treatment: p.keyword(P::PageNumberTreatment),
        merge_pages_across_index_key_references: p.keyword(P::MergePagesAcrossIndexKeyReferences),
        merge_ranges_across_index_key_references: p.keyword(P::MergeRangesAcrossIndexKeyReferences),
        merge_sequential_page_numbers: p.keyword(P::MergeSequentialPageNumbers),
        auto_restore: p.flag(P::AutoRestore, "true", false),
    }
}

fn border(p: &Reader<'_>, extensions: &Extensions) -> Border {
    let current = p.color(P::Color, Color::BLACK);
    let side = |style, width, color, precedence| {
        let style = p.keyword(style);
        let visible = !matches!(style, BorderStyle::None | BorderStyle::Hidden);
        BorderSide {
            style,
            width: if visible {
                p.conditional(width)
            } else {
                LengthConditional::default()
            },
            // Without a line there is no color, and equal borders can be shared.
            color: if visible {
                p.color(color, current)
            } else {
                Color::BLACK
            },
            precedence: match p.get(precedence) {
                value if value.is_keyword("force") => BorderPrecedence::Force,
                value => BorderPrecedence::Value(value.as_integer().map_or(0, saturate)),
            },
        }
    };
    Border {
        sides: Sides {
            before: side(
                P::BorderBeforeStyle,
                P::BorderBeforeWidth,
                P::BorderBeforeColor,
                P::BorderBeforePrecedence,
            ),
            after: side(
                P::BorderAfterStyle,
                P::BorderAfterWidth,
                P::BorderAfterColor,
                P::BorderAfterPrecedence,
            ),
            start: side(
                P::BorderStartStyle,
                P::BorderStartWidth,
                P::BorderStartColor,
                P::BorderStartPrecedence,
            ),
            end: side(
                P::BorderEndStyle,
                P::BorderEndWidth,
                P::BorderEndColor,
                P::BorderEndPrecedence,
            ),
        },
        padding: Sides {
            before: p.conditional(P::PaddingBefore),
            after: p.conditional(P::PaddingAfter),
            start: p.conditional(P::PaddingStart),
            end: p.conditional(P::PaddingEnd),
        },
        radii: extensions.radii,
    }
}

fn background(p: &Reader<'_>, extensions: &Extensions) -> Background {
    let image = match p.get(P::BackgroundImage) {
        Value::Uri(uri) => match super::gradient::parse(uri) {
            Some(gradient) => BackgroundImage::Gradient(Arc::new(gradient)),
            None => BackgroundImage::Uri(Arc::from(&**uri)),
        },
        _ => BackgroundImage::None,
    };
    Background {
        color: p.color(P::BackgroundColor, Color::TRANSPARENT),
        image,
        repeat: p.keyword(P::BackgroundRepeat),
        attachment: p.keyword(P::BackgroundAttachment),
        position_horizontal: p
            .length_percent(P::BackgroundPositionHorizontal)
            .unwrap_or_default(),
        position_vertical: p
            .length_percent(P::BackgroundPositionVertical)
            .unwrap_or_default(),
        opacity: extensions.opacity.unwrap_or(1.0),
    }
}

fn margin(p: &Reader<'_>) -> Margin {
    let zero = AutoLength::Length(LengthPercent::ZERO);
    // Elsewhere the margins are part of the spaces and indents.
    let absolute = |id| p.auto_length(id, zero);
    Margin {
        space_before: p.space(P::SpaceBefore).unwrap_or_default(),
        space_after: p.space(P::SpaceAfter).unwrap_or_default(),
        space_start: p.space(P::SpaceStart).unwrap_or_default(),
        space_end: p.space(P::SpaceEnd).unwrap_or_default(),
        top: absolute(P::MarginTop),
        right: absolute(P::MarginRight),
        bottom: absolute(P::MarginBottom),
        left: absolute(P::MarginLeft),
    }
}

fn dimensions(p: &Reader<'_>) -> Dimensions {
    let orientation = p.get(P::ReferenceOrientation).as_number();
    let clip = match p.get(P::Clip) {
        Value::Shape(shape) => Some(ClipRect {
            top: measure(shape.top, P::Clip),
            right: measure(shape.right, P::Clip),
            bottom: measure(shape.bottom, P::Clip),
            left: measure(shape.left, P::Clip),
        }),
        _ => None,
    };
    Dimensions {
        inline_progression: p.range(P::InlineProgressionDimension, LengthRange::default()),
        block_progression: p.range(P::BlockProgressionDimension, LengthRange::default()),
        reference_orientation: orientation.map_or(0, |degrees| degrees.rem_euclid(360.0) as u16),
        overflow: p.keyword(P::Overflow),
        clip,
    }
}

fn position(p: &Reader<'_>) -> Position {
    let offset = |id| p.auto_length(id, AutoLength::Auto);
    Position {
        absolute: p.keyword(P::AbsolutePosition),
        relative: p.keyword(P::RelativePosition),
        top: offset(P::Top),
        right: offset(P::Right),
        bottom: offset(P::Bottom),
        left: offset(P::Left),
        z_index: p.get(P::ZIndex).as_integer().map(saturate),
        float: p.keyword(P::Float),
        clear: p.keyword(P::Clear),
    }
}

fn breaks(p: &Reader<'_>) -> Breaks {
    Breaks {
        before: p.keyword(P::BreakBefore),
        after: p.keyword(P::BreakAfter),
        keep_with_next: p.keep(P::KeepWithNext),
        keep_with_previous: p.keep(P::KeepWithPrevious),
        span: p.keyword(P::Span),
    }
}

fn inline(p: &Reader<'_>, element: FoElement) -> Inline {
    let alignment_adjust = match p.length_percent(P::AlignmentAdjust) {
        // XSL-FO 1.1 section 7.14.1: what a percentage refers to depends on the
        // object.
        Some(length) => {
            let font_size = p.length(P::FontSize).unwrap_or(Font::default().size);
            AlignmentAdjust::Length(match element {
                FoElement::ExternalGraphic | FoElement::InstreamForeignObject => {
                    let base = PercentBase::BlockProgressionDimension;
                    LengthPercent::new(length.length, length.percent, base)
                }
                FoElement::Character => length.resolve(font_size).into(),
                _ => percent_of_line_height(length, line_height(p), font_size),
            })
        }
        None => AlignmentAdjust::Baseline(p.keyword(P::AlignmentAdjust)),
    };
    let baseline_shift = match p.get(P::BaselineShift).as_keyword() {
        Some("sub") => BaselineShift::Sub,
        Some("super") => BaselineShift::Super,
        // Percentages of a known line height have been replaced already.
        _ => p.length_percent(P::BaselineShift).map_or(
            BaselineShift::Baseline,
            |LengthPercent {
                 length, percent, ..
             }| {
                let base = PercentBase::LineHeight;
                BaselineShift::Length(LengthPercent::new(length, percent, base))
            },
        ),
    };
    Inline {
        alignment_adjust,
        alignment_baseline: p.keyword(P::AlignmentBaseline),
        baseline_shift,
        dominant_baseline: p.keyword(P::DominantBaseline),
        text_altitude: p.length(P::TextAltitude),
        text_depth: p.length(P::TextDepth),
        text_shadow: text_shadow(p.get(P::TextShadow)),
        treat_as_word_space: p.keyword(P::TreatAsWordSpace),
        suppress_at_line_break: p.keyword(P::SuppressAtLineBreak),
        unicode_bidi: p.keyword(P::UnicodeBidi),
    }
}

/// Reads the list that [`super::normalize::normalize`] makes of the shadows: for
/// each of them the color, if it has one, and three lengths.
fn text_shadow(value: &Value) -> Vec<TextShadow> {
    let mut parts = value.as_list().unwrap_or_default().iter().peekable();
    let mut shadows = Vec::new();
    while parts.peek().is_some() {
        let own_color = parts.next_if(|part| part.as_color().is_some());
        let mut next = || parts.next().and_then(Value::as_length).map(length);
        let (Some(horizontal), Some(vertical), Some(blur)) = (next(), next(), next()) else {
            break;
        };
        shadows.push(TextShadow {
            color: own_color.and_then(Value::as_color).map(color),
            horizontal,
            vertical,
            blur,
        });
    }
    shadows
}

fn table(p: &Reader<'_>) -> Table {
    let column_width = match p.get(P::ColumnWidth) {
        Value::ProportionalColumnWidth(share) => ColumnWidth::Given {
            fixed: LengthPercent::ZERO,
            share: *share as f32,
        },
        Value::ColumnWidth { fixed, share } => ColumnWidth::Given {
            fixed: linear(*fixed),
            share: *share as f32,
        },
        _ => p
            .length_percent(P::ColumnWidth)
            .map_or(ColumnWidth::Auto, |fixed| ColumnWidth::Given {
                fixed,
                share: 0.0,
            }),
    };
    Table {
        layout: p.keyword(P::TableLayout),
        column_number: p.count(P::ColumnNumber, 1),
        column_width,
        number_columns_repeated: p.count(P::NumberColumnsRepeated, 1),
        number_columns_spanned: p.count(P::NumberColumnsSpanned, 1),
        number_rows_spanned: p.count(P::NumberRowsSpanned, 1),
        starts_row: p.flag(P::StartsRow, "true", false),
        ends_row: p.flag(P::EndsRow, "true", false),
        omit_header_at_break: p.flag(P::TableOmitHeaderAtBreak, "true", false),
        omit_footer_at_break: p.flag(P::TableOmitFooterAtBreak, "true", false),
    }
}

fn graphic(p: &Reader<'_>) -> Graphic {
    let size = |id| match p.get(id).as_keyword() {
        Some("scale-to-fit") => ContentSize::ScaleToFit,
        Some("scale-down-to-fit") => ContentSize::ScaleDownToFit,
        Some("scale-up-to-fit") => ContentSize::ScaleUpToFit,
        _ => p
            .length_percent(id)
            .map_or(ContentSize::Auto, ContentSize::Length),
    };
    Graphic {
        content_width: size(P::ContentWidth),
        content_height: size(P::ContentHeight),
        scaling: p.keyword(P::Scaling),
        scaling_method: p.keyword(P::ScalingMethod),
        content_type: p.string_unless(P::ContentType, "auto"),
    }
}

fn page(p: &Reader<'_>) -> Page {
    let initial = Page::default();
    let size = |id| match p.get(id).as_keyword() {
        Some("indefinite") => PageSize::Indefinite,
        _ => p.length(id).map_or(PageSize::Auto, PageSize::Length),
    };
    let initial_page_number = match p.get(P::InitialPageNumber).as_keyword() {
        Some("auto-odd") => InitialPageNumber::AutoOdd,
        Some("auto-even") => InitialPageNumber::AutoEven,
        Some(_) => InitialPageNumber::Auto,
        None => match p.get(P::InitialPageNumber).as_number() {
            Some(_) => InitialPageNumber::Number(p.count(P::InitialPageNumber, 1)),
            None => InitialPageNumber::Auto,
        },
    };
    let grouping_separator = match p.get(P::GroupingSeparator) {
        Value::Character(character) => Some(*character),
        _ => None,
    };
    Page {
        width: size(P::PageWidth),
        height: size(P::PageHeight),
        media_usage: p.keyword(P::MediaUsage),
        extent: p.length_percent(P::Extent).unwrap_or(initial.extent),
        precedence: p.flag(P::Precedence, "true", false),
        column_count: p.count(P::ColumnCount, 1),
        column_gap: p.length_percent(P::ColumnGap).unwrap_or(initial.column_gap),
        initial_page_number,
        force_page_count: p.keyword(P::ForcePageCount),
        format: p.string(P::Format).unwrap_or(initial.format),
        letter_value: p.keyword(P::LetterValue),
        grouping_separator,
        grouping_size: p.natural(P::GroupingSize).filter(|size| *size > 0),
        citation_strategy: p.keyword(P::PageCitationStrategy),
    }
}

fn semantics(p: &Reader<'_>) -> Semantics {
    Semantics {
        role: p.string_unless(P::Role, "none"),
        source_document: match p.get(P::SourceDocument) {
            // Several documents: the first one is the most important.
            Value::List(documents) => documents.first().and_then(Value::as_str).map(Arc::from),
            _ => p.string_unless(P::SourceDocument, "none"),
        },
        show_destination: p.keyword(P::ShowDestination),
        indicate_destination: p.flag(P::IndicateDestination, "true", false),
        destination_placement_offset: p.length(P::DestinationPlacementOffset).unwrap_or_default(),
        target_processing_context: p.string_unless(P::TargetProcessingContext, "document-root"),
        target_presentation_context: p.string_unless(
            P::TargetPresentationContext,
            "use-target-processing-context",
        ),
        target_stylesheet: p.string_unless(P::TargetStylesheet, "use-normal-stylesheet"),
        rendering_intent: p.keyword(P::RenderingIntent),
    }
}
