//! Enumerated property values

/// A property value that is one of a fixed set of words
pub trait Keyword: Copy + 'static {
    /// The value a word stands for
    fn from_keyword(keyword: &str) -> Option<Self>;

    /// The word, as it is written in a document
    fn as_str(self) -> &'static str;
}

/// Defines enums whose variants are words. The variant marked `#[default]` is
/// the initial value of the property.
macro_rules! keywords {
    ($(
        $(#[$meta:meta])*
        $name:ident { $($(#[$variant_meta:meta])* $variant:ident = $keyword:literal,)+ }
    )+) => {$(
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
        pub enum $name {
            $(
                #[doc = concat!("`", $keyword, "`")]
                $(#[$variant_meta])*
                $variant,
            )+
        }

        impl Keyword for $name {
            fn from_keyword(keyword: &str) -> Option<Self> {
                match keyword {
                    $($keyword => Some(Self::$variant),)+
                    _ => None,
                }
            }

            fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $keyword,)+
                }
            }
        }
    )+};
}

keywords! {
    /// `absolute-position`
    AbsolutePosition {
        #[default]
        Auto = "auto",
        Absolute = "absolute",
        Fixed = "fixed",
    }

    /// A baseline or edge, of `alignment-adjust` and `alignment-baseline`
    AlignmentBaseline {
        #[default]
        Auto = "auto",
        Baseline = "baseline",
        BeforeEdge = "before-edge",
        TextBeforeEdge = "text-before-edge",
        Middle = "middle",
        Central = "central",
        AfterEdge = "after-edge",
        TextAfterEdge = "text-after-edge",
        Ideographic = "ideographic",
        Alphabetic = "alphabetic",
        Hanging = "hanging",
        Mathematical = "mathematical",
    }

    /// `background-attachment`
    BackgroundAttachment {
        #[default]
        Scroll = "scroll",
        Fixed = "fixed",
    }

    /// `background-repeat`
    BackgroundRepeat {
        #[default]
        Repeat = "repeat",
        RepeatX = "repeat-x",
        RepeatY = "repeat-y",
        NoRepeat = "no-repeat",
    }

    /// `border-collapse`
    BorderCollapse {
        #[default]
        Collapse = "collapse",
        CollapseWithPrecedence = "collapse-with-precedence",
        Separate = "separate",
    }

    /// A line style, of borders, change bars and rules
    BorderStyle {
        #[default]
        None = "none",
        Hidden = "hidden",
        Dotted = "dotted",
        Dashed = "dashed",
        Solid = "solid",
        Double = "double",
        Groove = "groove",
        Ridge = "ridge",
        Inset = "inset",
        Outset = "outset",
    }

    /// `break-before` and `break-after`
    Break {
        #[default]
        Auto = "auto",
        Column = "column",
        Page = "page",
        EvenPage = "even-page",
        OddPage = "odd-page",
    }

    /// `caption-side`
    CaptionSide {
        #[default]
        Before = "before",
        After = "after",
        Start = "start",
        End = "end",
        Top = "top",
        Bottom = "bottom",
        Left = "left",
        Right = "right",
    }

    /// `change-bar-placement`
    ChangeBarPlacement {
        #[default]
        Start = "start",
        End = "end",
        Left = "left",
        Right = "right",
        Inside = "inside",
        Outside = "outside",
        Alternate = "alternate",
    }

    /// `clear`
    Clear {
        #[default]
        None = "none",
        Start = "start",
        End = "end",
        Left = "left",
        Right = "right",
        Inside = "inside",
        Outside = "outside",
        Both = "both",
    }

    /// `direction`
    Direction {
        #[default]
        Ltr = "ltr",
        Rtl = "rtl",
    }

    /// `display-align`
    DisplayAlign {
        #[default]
        Auto = "auto",
        Before = "before",
        Center = "center",
        After = "after",
    }

    /// `dominant-baseline`
    DominantBaseline {
        #[default]
        Auto = "auto",
        UseScript = "use-script",
        NoChange = "no-change",
        ResetSize = "reset-size",
        Ideographic = "ideographic",
        Alphabetic = "alphabetic",
        Hanging = "hanging",
        Mathematical = "mathematical",
        Central = "central",
        Middle = "middle",
        TextAfterEdge = "text-after-edge",
        TextBeforeEdge = "text-before-edge",
    }

    /// `float`
    Float {
        #[default]
        None = "none",
        Before = "before",
        Start = "start",
        End = "end",
        Left = "left",
        Right = "right",
        Inside = "inside",
        Outside = "outside",
    }

    /// `font-selection-strategy`
    FontSelectionStrategy {
        #[default]
        Auto = "auto",
        CharacterByCharacter = "character-by-character",
    }

    /// `font-stretch`, with `wider` and `narrower` replaced by what they mean
    FontStretch {
        UltraCondensed = "ultra-condensed",
        ExtraCondensed = "extra-condensed",
        Condensed = "condensed",
        SemiCondensed = "semi-condensed",
        #[default]
        Normal = "normal",
        SemiExpanded = "semi-expanded",
        Expanded = "expanded",
        ExtraExpanded = "extra-expanded",
        UltraExpanded = "ultra-expanded",
    }

    /// `font-style`
    FontStyle {
        #[default]
        Normal = "normal",
        Italic = "italic",
        Oblique = "oblique",
        Backslant = "backslant",
    }

    /// `font-variant`
    FontVariant {
        #[default]
        Normal = "normal",
        SmallCaps = "small-caps",
    }

    /// `force-page-count`
    ForcePageCount {
        #[default]
        Auto = "auto",
        Even = "even",
        Odd = "odd",
        EndOnEven = "end-on-even",
        EndOnOdd = "end-on-odd",
        NoForce = "no-force",
    }

    /// A generic font family
    GenericFamily {
        #[default]
        Serif = "serif",
        SansSerif = "sans-serif",
        Cursive = "cursive",
        Fantasy = "fantasy",
        Monospace = "monospace",
    }

    /// `hyphenation-keep`
    HyphenationKeep {
        #[default]
        Auto = "auto",
        Column = "column",
        Page = "page",
    }

    /// `intrusion-displace`
    IntrusionDisplace {
        #[default]
        Auto = "auto",
        None = "none",
        Line = "line",
        Indent = "indent",
        Block = "block",
    }

    /// `leader-alignment`
    LeaderAlignment {
        #[default]
        None = "none",
        ReferenceArea = "reference-area",
        Page = "page",
    }

    /// `leader-pattern`
    LeaderPattern {
        #[default]
        Space = "space",
        Rule = "rule",
        Dots = "dots",
        UseContent = "use-content",
    }

    /// `letter-value`
    LetterValue {
        #[default]
        Auto = "auto",
        Alphabetic = "alphabetic",
        Traditional = "traditional",
    }

    /// `line-height-shift-adjustment`
    LineHeightShiftAdjustment {
        #[default]
        ConsiderShifts = "consider-shifts",
        DisregardShifts = "disregard-shifts",
    }

    /// `line-stacking-strategy`
    LineStackingStrategy {
        LineHeight = "line-height",
        FontHeight = "font-height",
        #[default]
        MaxHeight = "max-height",
    }

    /// `linefeed-treatment`
    LinefeedTreatment {
        Ignore = "ignore",
        Preserve = "preserve",
        #[default]
        TreatAsSpace = "treat-as-space",
        TreatAsZeroWidthSpace = "treat-as-zero-width-space",
    }

    /// `media-usage`
    MediaUsage {
        #[default]
        Auto = "auto",
        Paginate = "paginate",
        BoundedInOneDimension = "bounded-in-one-dimension",
        Unbounded = "unbounded",
    }

    /// The `merge-*` properties of index references
    Merge {
        #[default]
        Merge = "merge",
        LeaveSeparate = "leave-separate",
    }

    /// `overflow`
    Overflow {
        #[default]
        Auto = "auto",
        Visible = "visible",
        Hidden = "hidden",
        Scroll = "scroll",
        ErrorIfOverflow = "error-if-overflow",
        Repeat = "repeat",
    }

    /// `page-citation-strategy`
    PageCitationStrategy {
        #[default]
        All = "all",
        Normal = "normal",
        NonBlank = "non-blank",
    }

    /// `page-number-treatment`
    PageNumberTreatment {
        #[default]
        NoLink = "no-link",
        Link = "link",
    }

    /// `relative-align`
    RelativeAlign {
        #[default]
        Before = "before",
        Baseline = "baseline",
    }

    /// `relative-position`
    RelativePosition {
        #[default]
        Static = "static",
        Relative = "relative",
    }

    /// `rendering-intent`
    RenderingIntent {
        #[default]
        Auto = "auto",
        Perceptual = "perceptual",
        RelativeColorimetric = "relative-colorimetric",
        Saturation = "saturation",
        AbsoluteColorimetric = "absolute-colorimetric",
    }

    /// `rule-style`
    RuleStyle {
        None = "none",
        Dotted = "dotted",
        Dashed = "dashed",
        #[default]
        Solid = "solid",
        Double = "double",
        Groove = "groove",
        Ridge = "ridge",
    }

    /// `scale-option`
    ScaleOption {
        #[default]
        Width = "width",
        Height = "height",
    }

    /// `scaling`
    Scaling {
        #[default]
        Uniform = "uniform",
        NonUniform = "non-uniform",
    }

    /// `scaling-method`
    ScalingMethod {
        #[default]
        Auto = "auto",
        IntegerPixels = "integer-pixels",
        ResampleAnyMethod = "resample-any-method",
    }

    /// `show-destination`
    ShowDestination {
        #[default]
        Replace = "replace",
        New = "new",
    }

    /// `span`
    Span {
        #[default]
        None = "none",
        All = "all",
    }

    /// `suppress-at-line-break`
    SuppressAtLineBreak {
        #[default]
        Auto = "auto",
        Suppress = "suppress",
        Retain = "retain",
    }

    /// `table-layout`
    TableLayout {
        #[default]
        Auto = "auto",
        Fixed = "fixed",
    }

    /// `text-align`; `left` is `start`, and `right` is `end` (7.16.9)
    TextAlign {
        #[default]
        Start = "start",
        Center = "center",
        End = "end",
        Justify = "justify",
        Inside = "inside",
        Outside = "outside",
    }

    /// `text-align-last`, likewise
    TextAlignLast {
        #[default]
        Relative = "relative",
        Start = "start",
        Center = "center",
        End = "end",
        Justify = "justify",
        Inside = "inside",
        Outside = "outside",
    }

    /// `text-transform`
    TextTransform {
        #[default]
        None = "none",
        Capitalize = "capitalize",
        Uppercase = "uppercase",
        Lowercase = "lowercase",
    }

    /// `treat-as-word-space`
    TreatAsWordSpace {
        #[default]
        Auto = "auto",
        True = "true",
        False = "false",
    }

    /// `unicode-bidi`
    UnicodeBidi {
        #[default]
        Normal = "normal",
        Embed = "embed",
        BidiOverride = "bidi-override",
    }

    /// `visibility`
    Visibility {
        #[default]
        Visible = "visible",
        Hidden = "hidden",
        Collapse = "collapse",
    }

    /// `white-space-treatment`
    WhiteSpaceTreatment {
        Ignore = "ignore",
        Preserve = "preserve",
        IgnoreIfBeforeLinefeed = "ignore-if-before-linefeed",
        IgnoreIfAfterLinefeed = "ignore-if-after-linefeed",
        #[default]
        IgnoreIfSurroundingLinefeed = "ignore-if-surrounding-linefeed",
    }

    /// `writing-mode`, with the abbreviations `lr`, `rl` and `tb` written out
    WritingMode {
        #[default]
        LrTb = "lr-tb",
        RlTb = "rl-tb",
        TbRl = "tb-rl",
        TbLr = "tb-lr",
        BtLr = "bt-lr",
        BtRl = "bt-rl",
        LrBt = "lr-bt",
        RlBt = "rl-bt",
        LrAlternatingRlBt = "lr-alternating-rl-bt",
        LrAlternatingRlTb = "lr-alternating-rl-tb",
        LrInvertingRlBt = "lr-inverting-rl-bt",
        LrInvertingRlTb = "lr-inverting-rl-tb",
        TbLrInLrPairs = "tb-lr-in-lr-pairs",
    }
}

impl WritingMode {
    /// Whether the direction changes from line to line, as in
    /// `lr-alternating-rl-tb` and `lr-inverting-rl-tb` (7.29.7)
    #[must_use]
    pub fn is_alternating(self) -> bool {
        matches!(
            self,
            Self::LrAlternatingRlBt
                | Self::LrAlternatingRlTb
                | Self::LrInvertingRlBt
                | Self::LrInvertingRlTb
        )
    }

    /// Whether lines follow each other from top to bottom, so that the
    /// inline-progression-dimension is a width
    #[must_use]
    pub fn is_horizontal(self) -> bool {
        matches!(
            self,
            Self::LrTb
                | Self::RlTb
                | Self::LrBt
                | Self::RlBt
                | Self::LrAlternatingRlBt
                | Self::LrAlternatingRlTb
                | Self::LrInvertingRlBt
                | Self::LrInvertingRlTb
        )
    }
}

impl FontStretch {
    const ORDER: [Self; 9] = [
        Self::UltraCondensed,
        Self::ExtraCondensed,
        Self::Condensed,
        Self::SemiCondensed,
        Self::Normal,
        Self::SemiExpanded,
        Self::Expanded,
        Self::ExtraExpanded,
        Self::UltraExpanded,
    ];

    /// The next wider or narrower value, or the same one at the end of the scale
    pub(super) fn step(self, wider: bool) -> Self {
        let position = self as usize;
        let next = if wider {
            position + 1
        } else {
            position.saturating_sub(1)
        };
        Self::ORDER.get(next).copied().unwrap_or(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_and_values_correspond() {
        assert_eq!(TextAlign::from_keyword("justify"), Some(TextAlign::Justify));
        assert_eq!(TextAlign::from_keyword("Justify"), None);
        assert_eq!(WritingMode::TbRl.as_str(), "tb-rl");
    }

    #[test]
    fn font_stretch_steps_stop_at_the_ends() {
        assert_eq!(FontStretch::Normal.step(true), FontStretch::SemiExpanded);
        assert_eq!(FontStretch::Normal.step(false), FontStretch::SemiCondensed);
        assert_eq!(
            FontStretch::UltraExpanded.step(true),
            FontStretch::UltraExpanded
        );
        assert_eq!(
            FontStretch::UltraCondensed.step(false),
            FontStretch::UltraCondensed
        );
    }
}
