//! Groups of computed values
//!
//! Properties that tend to be set together form a group, and styles share the
//! groups in which they do not differ. `Default` is the initial value of every
//! property in a group.

use super::keyword::*;
use super::value::*;
use fop_types::{Color, Gradient, Length};
use std::sync::Arc;

/// 12pt, which `font-size: medium` and several initial values stand for
const TWELVE_POINTS: Length = Length::from_millipoints(12_000);

// ── inherited ───────────────────────────────────────────────────────────────

/// One entry of `font-family`
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum FontFamily {
    /// The name of a family
    Name(Arc<str>),
    /// A generic family, for which the formatter chooses a font
    Generic(GenericFamily),
}

impl FontFamily {
    /// The name as it is written in a document
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Name(name) => name,
            Self::Generic(generic) => generic.as_str(),
        }
    }
}

/// Font properties (XSL-FO 1.1 section 7.9); inherited
#[derive(Debug, Clone, PartialEq)]
pub struct Font {
    /// `font-family`, in order of preference; never empty
    pub family: Arc<[FontFamily]>,
    /// `font-size`
    pub size: Length,
    /// `font-weight`, from 1 to 1000; 400 is normal and 700 is bold
    pub weight: u16,
    /// `font-style`
    pub style: FontStyle,
    /// `font-variant`
    pub variant: FontVariant,
    /// `font-stretch`
    pub stretch: FontStretch,
    /// `font-size-adjust`
    pub size_adjust: Option<f32>,
    /// `font-selection-strategy`
    pub selection_strategy: FontSelectionStrategy,
}

impl Default for Font {
    fn default() -> Self {
        Self {
            family: Arc::new([FontFamily::Generic(GenericFamily::Serif)]),
            size: TWELVE_POINTS,
            weight: 400,
            style: FontStyle::default(),
            variant: FontVariant::default(),
            stretch: FontStretch::default(),
            size_adjust: None,
            selection_strategy: FontSelectionStrategy::default(),
        }
    }
}

/// The decorations of text by an object and its ancestors, each with the color
/// of the object that asks for it
///
/// `text-decoration` is not inherited, but a decoration extends over all the
/// text in an object (XSL-FO 1.1 section 7.17.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TextDecoration {
    /// `underline`
    pub underline: Option<Color>,
    /// `overline`
    pub overline: Option<Color>,
    /// `line-through`
    pub line_through: Option<Color>,
    /// `blink`, which paged media ignore
    pub blink: bool,
}

/// Properties of text and of the lines it is in; inherited
#[derive(Debug, Clone, PartialEq)]
pub struct Text {
    /// `color`
    pub color: Color,
    /// The effect of `text-decoration`, here and on all ancestors
    pub decoration: TextDecoration,
    /// `line-height`
    pub line_height: LineHeight,
    /// `line-height-shift-adjustment`
    pub line_height_shift_adjustment: LineHeightShiftAdjustment,
    /// `line-stacking-strategy`
    pub line_stacking_strategy: LineStackingStrategy,
    /// `text-align`; `start` if [`Self::align_string`] is set
    pub align: TextAlign,
    /// The string that `text-align` aligns the cells of a table column on
    pub align_string: Option<Arc<str>>,
    /// `text-align-last`
    pub align_last: TextAlignLast,
    /// `text-indent`
    pub indent: LengthPercent,
    /// `last-line-end-indent`
    pub last_line_end_indent: LengthPercent,
    /// `letter-spacing`
    pub letter_spacing: Spacing,
    /// `word-spacing`
    pub word_spacing: Spacing,
    /// `text-transform`
    pub transform: TextTransform,
    /// `score-spaces`: whether decorations extend over spaces
    pub score_spaces: bool,
    /// `linefeed-treatment`
    pub linefeed_treatment: LinefeedTreatment,
    /// `white-space-treatment`
    pub white_space_treatment: WhiteSpaceTreatment,
    /// `white-space-collapse`
    pub white_space_collapse: bool,
    /// `wrap-option`: whether lines are broken
    pub wrap: bool,
}

impl Default for Text {
    fn default() -> Self {
        Self {
            color: Color::BLACK,
            decoration: TextDecoration::default(),
            line_height: LineHeight::default(),
            line_height_shift_adjustment: LineHeightShiftAdjustment::default(),
            line_stacking_strategy: LineStackingStrategy::default(),
            align: TextAlign::default(),
            align_string: None,
            align_last: TextAlignLast::default(),
            indent: LengthPercent::ZERO,
            last_line_end_indent: LengthPercent::ZERO,
            letter_spacing: Spacing::default(),
            word_spacing: Spacing::default(),
            transform: TextTransform::default(),
            score_spaces: true,
            linefeed_treatment: LinefeedTreatment::default(),
            white_space_treatment: WhiteSpaceTreatment::default(),
            white_space_collapse: true,
            wrap: true,
        }
    }
}

/// Language, hyphenation and writing direction; inherited
#[derive(Debug, Clone, PartialEq)]
pub struct Language {
    /// `language`
    pub language: Option<Arc<str>>,
    /// `country`
    pub country: Option<Arc<str>>,
    /// `script`; `None` is `auto`, and `none` is a name like any other
    pub script: Option<Arc<str>>,
    /// The whole value of the `xml:lang` that the three above come from, which can say more, such
    /// as `de-1996`. `None` if one of them is specified by itself.
    pub tag: Option<Arc<str>>,
    /// `hyphenate`
    pub hyphenate: bool,
    /// `hyphenation-character`; `None` is the initial value, U+2010 or what looks like it next
    /// to the text
    pub hyphenation_character: Option<char>,
    /// `hyphenation-remain-character-count`
    pub hyphenation_remain_character_count: u32,
    /// `hyphenation-push-character-count`
    pub hyphenation_push_character_count: u32,
    /// `hyphenation-ladder-count`; `None` is `no-limit`
    pub hyphenation_ladder_count: Option<u32>,
    /// `hyphenation-keep`
    pub hyphenation_keep: HyphenationKeep,
    /// `writing-mode`
    pub writing_mode: WritingMode,
    /// `direction`
    pub direction: Direction,
    /// `glyph-orientation-horizontal`, in degrees
    pub glyph_orientation_horizontal: f32,
    /// `glyph-orientation-vertical`, in degrees; `None` is `auto`
    pub glyph_orientation_vertical: Option<f32>,
}

impl Language {
    /// The language as a tag (BCP 47), such as `de-CH`; `None` if it is not known
    ///
    /// `xml:lang` is a shorthand for `language`, `script` and `country` (XSL-FO 1.1, 7.31.24),
    /// so it does not matter which of them the document has. The parts are as they are there,
    /// and need not make up a valid tag.
    #[must_use = "the result should be used"]
    pub fn to_tag(&self) -> Option<String> {
        if let Some(tag) = &self.tag {
            return Some(tag.to_string());
        }
        let mut tag = self.language.as_deref()?.to_string();
        for part in [&self.script, &self.country].into_iter().flatten() {
            tag.push('-');
            tag.push_str(part);
        }
        Some(tag)
    }
}

impl Default for Language {
    fn default() -> Self {
        Self {
            language: None,
            country: None,
            script: None,
            tag: None,
            hyphenate: false,
            hyphenation_character: None,
            hyphenation_remain_character_count: 2,
            hyphenation_push_character_count: 2,
            hyphenation_ladder_count: None,
            hyphenation_keep: HyphenationKeep::default(),
            writing_mode: WritingMode::default(),
            direction: Direction::default(),
            glyph_orientation_horizontal: 0.0,
            glyph_orientation_vertical: None,
        }
    }
}

/// How blocks, lists and tables are stacked; inherited
#[derive(Debug, Clone, PartialEq)]
pub struct Stacking {
    /// `start-indent`, measured from the reference area. A `body-start()` is
    /// evaluated already.
    pub start_indent: LengthPercent,
    /// `end-indent`, measured from the reference area. A `label-end()` is 100%
    /// of its inline-progression-dimension plus a negative length.
    pub end_indent: LengthPercent,
    /// `keep-together`
    pub keep_together: Keep,
    /// `orphans`
    pub orphans: u32,
    /// `widows`
    pub widows: u32,
    /// `display-align`
    pub display_align: DisplayAlign,
    /// `relative-align`
    pub relative_align: RelativeAlign,
    /// `intrusion-displace`
    pub intrusion_displace: IntrusionDisplace,
    /// `visibility`
    pub visibility: Visibility,
    /// `provisional-distance-between-starts`
    pub provisional_distance_between_starts: LengthPercent,
    /// `provisional-label-separation`
    pub provisional_label_separation: LengthPercent,
    /// `border-collapse`
    pub border_collapse: BorderCollapse,
    /// `border-separation.block-progression-direction`
    pub border_separation_block: Length,
    /// `border-separation.inline-progression-direction`
    pub border_separation_inline: Length,
    /// `empty-cells`: whether the borders of empty cells are shown
    pub show_empty_cells: bool,
    /// `caption-side`
    pub caption_side: CaptionSide,
}

impl Default for Stacking {
    fn default() -> Self {
        Self {
            start_indent: LengthPercent::ZERO,
            end_indent: LengthPercent::ZERO,
            keep_together: Keep::default(),
            orphans: 2,
            widows: 2,
            display_align: DisplayAlign::default(),
            relative_align: RelativeAlign::default(),
            intrusion_displace: IntrusionDisplace::default(),
            visibility: Visibility::default(),
            provisional_distance_between_starts: LengthPercent::fixed(Length::from_millipoints(
                24_000,
            )),
            provisional_label_separation: LengthPercent::fixed(Length::from_millipoints(6_000)),
            border_collapse: BorderCollapse::default(),
            border_separation_block: Length::ZERO,
            border_separation_inline: Length::ZERO,
            show_empty_cells: true,
            caption_side: CaptionSide::default(),
        }
    }
}

/// Leaders and rules; inherited
#[derive(Debug, Clone, PartialEq)]
pub struct Leader {
    /// `leader-alignment`
    pub alignment: LeaderAlignment,
    /// `leader-pattern`
    pub pattern: LeaderPattern,
    /// `leader-pattern-width`; `Auto` is `use-font-metrics`
    pub pattern_width: AutoLength,
    /// `leader-length`
    pub length: LengthRange,
    /// `rule-style`
    pub rule_style: RuleStyle,
    /// `rule-thickness`
    pub rule_thickness: Length,
}

impl Default for Leader {
    fn default() -> Self {
        Self {
            alignment: LeaderAlignment::default(),
            pattern: LeaderPattern::default(),
            pattern_width: AutoLength::Auto,
            length: LengthRange {
                minimum: AutoLength::Length(LengthPercent::ZERO),
                optimum: AutoLength::Length(LengthPercent::fixed(TWELVE_POINTS)),
                maximum: AutoLength::Length(LengthPercent {
                    length: Length::ZERO,
                    percent: 100.0,
                    base: PercentBase::InlineProgressionDimension,
                }),
            },
            rule_style: RuleStyle::default(),
            rule_thickness: Length::from_millipoints(1_000),
        }
    }
}

/// Inherited properties that few documents use
#[derive(Debug, Clone, PartialEq)]
pub struct Miscellaneous {
    /// `change-bar-color`
    pub change_bar_color: Color,
    /// `change-bar-offset`
    pub change_bar_offset: Length,
    /// `change-bar-placement`
    pub change_bar_placement: ChangeBarPlacement,
    /// `change-bar-style`
    pub change_bar_style: BorderStyle,
    /// `change-bar-width`
    pub change_bar_width: Length,
    /// `allowed-height-scale`, in percent; empty is `any`
    pub allowed_height_scale: Arc<[f32]>,
    /// `allowed-width-scale`, in percent; empty is `any`
    pub allowed_width_scale: Arc<[f32]>,
    /// `intrinsic-scale-value`, in percent
    pub intrinsic_scale_value: f32,
    /// `scale-option`
    pub scale_option: ScaleOption,
    /// `page-number-treatment`
    pub page_number_treatment: PageNumberTreatment,
    /// `merge-pages-across-index-key-references`
    pub merge_pages_across_index_key_references: Merge,
    /// `merge-ranges-across-index-key-references`
    pub merge_ranges_across_index_key_references: Merge,
    /// `merge-sequential-page-numbers`
    pub merge_sequential_page_numbers: Merge,
    /// `auto-restore`
    pub auto_restore: bool,
}

impl Default for Miscellaneous {
    fn default() -> Self {
        Self {
            change_bar_color: Color::BLACK,
            change_bar_offset: Length::from_millipoints(6_000),
            change_bar_placement: ChangeBarPlacement::default(),
            change_bar_style: BorderStyle::default(),
            // `medium`
            change_bar_width: Length::from_millipoints(1_000),
            allowed_height_scale: Arc::new([]),
            allowed_width_scale: Arc::new([]),
            intrinsic_scale_value: 100.0,
            scale_option: ScaleOption::default(),
            page_number_treatment: PageNumberTreatment::default(),
            merge_pages_across_index_key_references: Merge::default(),
            merge_ranges_across_index_key_references: Merge::default(),
            merge_sequential_page_numbers: Merge::default(),
            auto_restore: false,
        }
    }
}

// ── not inherited ───────────────────────────────────────────────────────────

/// The precedence of a border where the borders of a table meet
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BorderPrecedence {
    /// Wins over every number
    Force,
    /// The higher number wins
    Value(i32),
}

impl Default for BorderPrecedence {
    fn default() -> Self {
        Self::Value(0)
    }
}

/// The border on one side
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BorderSide {
    /// `border-*-style`
    pub style: BorderStyle,
    /// `border-*-width`; zero if there is no style
    pub width: LengthConditional,
    /// `border-*-color`
    pub color: Color,
    /// `border-*-precedence`
    pub precedence: BorderPrecedence,
}

impl Default for BorderSide {
    fn default() -> Self {
        Self {
            style: BorderStyle::default(),
            width: LengthConditional::default(),
            color: Color::BLACK,
            precedence: BorderPrecedence::default(),
        }
    }
}

/// A value for each side, relative to the writing mode
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Sides<T> {
    /// Where the first line is
    pub before: T,
    /// Where the last line is
    pub after: T,
    /// Where lines begin
    pub start: T,
    /// Where lines end
    pub end: T,
}

impl<T: Copy> Sides<T> {
    /// The values at the top, right, bottom and left
    #[must_use]
    pub fn physical(&self, writing_mode: WritingMode) -> [T; 4] {
        use WritingMode as W;
        let Self {
            before,
            after,
            start,
            end,
        } = *self;
        match writing_mode {
            W::LrTb | W::LrAlternatingRlTb | W::LrInvertingRlTb => [before, end, after, start],
            W::RlTb => [before, start, after, end],
            W::LrBt | W::LrAlternatingRlBt | W::LrInvertingRlBt => [after, end, before, start],
            W::RlBt => [after, start, before, end],
            W::TbRl => [start, before, end, after],
            W::TbLr | W::TbLrInLrPairs => [start, after, end, before],
            W::BtRl => [end, before, start, after],
            W::BtLr => [end, after, start, before],
        }
    }
}

/// The two radii of a rounded corner, which is a quarter of an ellipse at the outer edge of
/// the border
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CornerRadius {
    /// In the direction of the lines
    pub inline: Length,
    /// Across the lines
    pub block: Length,
}

impl From<Length> for CornerRadius {
    fn from(radius: Length) -> Self {
        Self {
            inline: radius,
            block: radius,
        }
    }
}

/// The radii of rounded corners, an extension of Apache FOP
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CornerRadii {
    /// `fox:border-before-start-radius` or `x-border-before-start-radius`
    pub before_start: CornerRadius,
    /// `fox:border-before-end-radius` or `x-border-before-end-radius`
    pub before_end: CornerRadius,
    /// `fox:border-after-end-radius` or `x-border-after-end-radius`
    pub after_end: CornerRadius,
    /// `fox:border-after-start-radius` or `x-border-after-start-radius`
    pub after_start: CornerRadius,
}

/// Borders and padding; not inherited
///
/// The properties of absolute sides, like `border-left-width`, are mapped to
/// relative ones according to the writing mode.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Border {
    /// `border-*`
    pub sides: Sides<BorderSide>,
    /// `padding-*`
    pub padding: Sides<LengthConditional>,
    /// `fox:border-*-radius` or `x-border-*-radius`
    pub radii: CornerRadii,
}

/// The value of `background-image`
#[derive(Debug, Clone, PartialEq, Default)]
pub enum BackgroundImage {
    /// `none`
    #[default]
    None,
    /// An image
    Uri(Arc<str>),
    /// `linear-gradient()` or `radial-gradient()`, an extension
    Gradient(Arc<Gradient>),
}

/// Background and opacity; not inherited
#[derive(Debug, Clone, PartialEq)]
pub struct Background {
    /// `background-color`
    pub color: Color,
    /// `background-image`
    pub image: BackgroundImage,
    /// `background-repeat`
    pub repeat: BackgroundRepeat,
    /// `background-attachment`
    pub attachment: BackgroundAttachment,
    /// `background-position-horizontal`
    pub position_horizontal: LengthPercent,
    /// `background-position-vertical`
    pub position_vertical: LengthPercent,
    /// `opacity`, an extension, from 0 to 1
    pub opacity: f32,
}

impl Default for Background {
    fn default() -> Self {
        Self {
            color: Color::TRANSPARENT,
            image: BackgroundImage::default(),
            repeat: BackgroundRepeat::default(),
            attachment: BackgroundAttachment::default(),
            position_horizontal: LengthPercent::ZERO,
            position_vertical: LengthPercent::ZERO,
            opacity: 1.0,
        }
    }
}

/// Spaces and margins; not inherited
///
/// On block-level objects, `margin-*` is contained in the spaces and in
/// [`Stacking::start_indent`] and [`Stacking::end_indent`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Margin {
    /// `space-before`
    pub space_before: Space,
    /// `space-after`
    pub space_after: Space,
    /// `space-start`
    pub space_start: Space,
    /// `space-end`
    pub space_end: Space,
    /// `margin-top`, for page masters and regions
    pub top: AutoLength,
    /// `margin-right`, for page masters and regions
    pub right: AutoLength,
    /// `margin-bottom`, for page masters and regions
    pub bottom: AutoLength,
    /// `margin-left`, for page masters and regions
    pub left: AutoLength,
}

impl Default for Margin {
    fn default() -> Self {
        let zero = AutoLength::Length(LengthPercent::ZERO);
        Self {
            space_before: Space::default(),
            space_after: Space::default(),
            space_start: Space::default(),
            space_end: Space::default(),
            top: zero,
            right: zero,
            bottom: zero,
            left: zero,
        }
    }
}

/// Size and overflow; not inherited
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Dimensions {
    /// `inline-progression-dimension`, or whichever of `width` and `height` with
    /// their minima and maxima stands for it in the writing mode
    pub inline_progression: LengthRange,
    /// `block-progression-dimension`, likewise
    pub block_progression: LengthRange,
    /// `reference-orientation`, in degrees from 0 to 270
    pub reference_orientation: u16,
    /// `overflow`
    pub overflow: Overflow,
    /// `clip`; `None` is `auto`
    pub clip: Option<ClipRect>,
}

/// Positioning, floats and stacking order; not inherited
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Position {
    /// `absolute-position`
    pub absolute: AbsolutePosition,
    /// `relative-position`
    pub relative: RelativePosition,
    /// `top`
    pub top: AutoLength,
    /// `right`
    pub right: AutoLength,
    /// `bottom`
    pub bottom: AutoLength,
    /// `left`
    pub left: AutoLength,
    /// `z-index`; `None` is `auto`
    pub z_index: Option<i32>,
    /// `float`
    pub float: Float,
    /// `clear`
    pub clear: Clear,
}

/// Breaks and keeps; not inherited, unlike [`Stacking::keep_together`]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Breaks {
    /// `break-before`
    pub before: Break,
    /// `break-after`
    pub after: Break,
    /// `keep-with-next`
    pub keep_with_next: Keep,
    /// `keep-with-previous`
    pub keep_with_previous: Keep,
    /// `span`
    pub span: Span,
}

/// The value of `alignment-adjust`
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AlignmentAdjust {
    /// A baseline or edge, or `auto`
    Baseline(AlignmentBaseline),
    /// A distance from the dominant baseline. What is left of percentages refers
    /// to the block-progression-dimension of a graphic, or to the line height of
    /// another object if that is `normal`.
    Length(LengthPercent),
}

impl Default for AlignmentAdjust {
    fn default() -> Self {
        Self::Baseline(AlignmentBaseline::Auto)
    }
}

/// The value of `baseline-shift`
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum BaselineShift {
    /// `baseline`
    #[default]
    Baseline,
    /// `sub`
    Sub,
    /// `super`
    Super,
    /// A distance, upwards if positive. A percentage of the line height of the
    /// parent is left only if that is `normal`.
    Length(LengthPercent),
}

/// One shadow of `text-shadow`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextShadow {
    /// The color, if it is not that of the text
    pub color: Option<Color>,
    /// The distance to the right
    pub horizontal: Length,
    /// The distance downwards
    pub vertical: Length,
    /// The blur radius
    pub blur: Length,
}

/// Placement within a line; not inherited
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Inline {
    /// `alignment-adjust`
    pub alignment_adjust: AlignmentAdjust,
    /// `alignment-baseline`
    pub alignment_baseline: AlignmentBaseline,
    /// `baseline-shift`
    pub baseline_shift: BaselineShift,
    /// `dominant-baseline`
    pub dominant_baseline: DominantBaseline,
    /// `text-altitude`; `None` is `use-font-metrics`
    pub text_altitude: Option<Length>,
    /// `text-depth`; `None` is `use-font-metrics`
    pub text_depth: Option<Length>,
    /// `text-shadow`
    pub text_shadow: Vec<TextShadow>,
    /// `treat-as-word-space`
    pub treat_as_word_space: TreatAsWordSpace,
    /// `suppress-at-line-break`
    pub suppress_at_line_break: SuppressAtLineBreak,
    /// `unicode-bidi`
    pub unicode_bidi: UnicodeBidi,
}

/// Tables and their parts; not inherited
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Table {
    /// `table-layout`
    pub layout: TableLayout,
    /// `column-number`, counted from one. For a cell without one it is the first
    /// column after the previous cell that no cell of a row above extends into.
    pub column_number: u32,
    /// `column-width`
    pub column_width: ColumnWidth,
    /// `number-columns-repeated`
    pub number_columns_repeated: u32,
    /// `number-columns-spanned`
    pub number_columns_spanned: u32,
    /// `number-rows-spanned`
    pub number_rows_spanned: u32,
    /// `starts-row`
    pub starts_row: bool,
    /// `ends-row`
    pub ends_row: bool,
    /// `table-omit-header-at-break`
    pub omit_header_at_break: bool,
    /// `table-omit-footer-at-break`
    pub omit_footer_at_break: bool,
}

impl Default for Table {
    fn default() -> Self {
        Self {
            layout: TableLayout::default(),
            column_number: 1,
            column_width: ColumnWidth::default(),
            number_columns_repeated: 1,
            number_columns_spanned: 1,
            number_rows_spanned: 1,
            starts_row: false,
            ends_row: false,
            omit_header_at_break: false,
            omit_footer_at_break: false,
        }
    }
}

/// The value of `content-width` or `content-height`
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum ContentSize {
    /// `auto`
    #[default]
    Auto,
    /// `scale-to-fit`
    ScaleToFit,
    /// `scale-down-to-fit`
    ScaleDownToFit,
    /// `scale-up-to-fit`
    ScaleUpToFit,
    /// A size, where percentages refer to the intrinsic one
    Length(LengthPercent),
}

/// Graphics; not inherited
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Graphic {
    /// `content-width`
    pub content_width: ContentSize,
    /// `content-height`
    pub content_height: ContentSize,
    /// `scaling`
    pub scaling: Scaling,
    /// `scaling-method`
    pub scaling_method: ScalingMethod,
    /// `content-type`; `None` is `auto`
    pub content_type: Option<Arc<str>>,
}

/// The value of `page-width` or `page-height`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PageSize {
    /// The size of the sheet the formatter takes
    #[default]
    Auto,
    /// As long as the content
    Indefinite,
    /// A given size
    Length(Length),
}

/// The value of `initial-page-number`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InitialPageNumber {
    /// The number after the last page of the previous page sequence, or 1
    #[default]
    Auto,
    /// The same, plus one if that is even
    AutoOdd,
    /// The same, plus one if that is odd
    AutoEven,
    /// A given number
    Number(u32),
}

/// Pages, regions and page numbers; not inherited
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    /// `page-width`
    pub width: PageSize,
    /// `page-height`
    pub height: PageSize,
    /// `media-usage`
    pub media_usage: MediaUsage,
    /// `extent`
    pub extent: LengthPercent,
    /// `precedence`
    pub precedence: bool,
    /// `column-count`
    pub column_count: u32,
    /// `column-gap`
    pub column_gap: LengthPercent,
    /// `initial-page-number`
    pub initial_page_number: InitialPageNumber,
    /// `force-page-count`
    pub force_page_count: ForcePageCount,
    /// `format`
    pub format: Arc<str>,
    /// `letter-value`
    pub letter_value: LetterValue,
    /// `grouping-separator`
    pub grouping_separator: Option<char>,
    /// `grouping-size`
    pub grouping_size: Option<u32>,
    /// `page-citation-strategy`
    pub citation_strategy: PageCitationStrategy,
}

impl Default for Page {
    fn default() -> Self {
        Self {
            width: PageSize::default(),
            height: PageSize::default(),
            media_usage: MediaUsage::default(),
            extent: LengthPercent::ZERO,
            precedence: false,
            column_count: 1,
            column_gap: LengthPercent::fixed(TWELVE_POINTS),
            initial_page_number: InitialPageNumber::default(),
            force_page_count: ForcePageCount::default(),
            format: Arc::from("1"),
            letter_value: LetterValue::default(),
            grouping_separator: None,
            grouping_size: None,
            citation_strategy: PageCitationStrategy::default(),
        }
    }
}

/// Meaning and links; not inherited
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Semantics {
    /// `role`
    pub role: Option<Arc<str>>,
    /// `source-document`
    pub source_document: Option<Arc<str>>,
    /// `show-destination`
    pub show_destination: ShowDestination,
    /// `indicate-destination`
    pub indicate_destination: bool,
    /// `destination-placement-offset`
    pub destination_placement_offset: Length,
    /// `target-processing-context`; `None` is `document-root`
    pub target_processing_context: Option<Arc<str>>,
    /// `target-presentation-context`; `None` is `use-target-processing-context`
    pub target_presentation_context: Option<Arc<str>>,
    /// `target-stylesheet`; `None` is `use-normal-stylesheet`
    pub target_stylesheet: Option<Arc<str>>,
    /// `rendering-intent`
    pub rendering_intent: RenderingIntent,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// XSL-FO 1.1 section 7.29.7 says where each edge is.
    #[test]
    fn sides_follow_the_writing_mode() {
        let sides = Sides {
            before: 'b',
            after: 'a',
            start: 's',
            end: 'e',
        };
        for (writing_mode, expected) in [
            (WritingMode::LrTb, ['b', 'e', 'a', 's']),
            (WritingMode::RlTb, ['b', 's', 'a', 'e']),
            (WritingMode::TbRl, ['s', 'b', 'e', 'a']),
            (WritingMode::TbLr, ['s', 'a', 'e', 'b']),
            (WritingMode::LrBt, ['a', 'e', 'b', 's']),
        ] {
            assert_eq!(sides.physical(writing_mode), expected, "{writing_mode:?}");
        }
    }
}
