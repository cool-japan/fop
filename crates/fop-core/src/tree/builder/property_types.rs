//! The datatypes of the properties, as far as parsing depends on them
//!
//! A value like `red` or `0` means something else in every property. The type
//! decides how a value is read; properties without an entry here are read by
//! guessing from the form of the value.

use crate::properties::PropertyId;

/// How the value of a property is read
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PropertyType {
    /// `<color>`
    Color,
    /// One to four `<color>`s
    ColorSides,
    /// `<length>`, `<percentage>` or a keyword
    Length(LengthType),
    /// One to four lengths
    LengthSides(LengthType),
    /// A width, a style and a color in any order, each of them optional
    Border,
    /// The `background` shorthand
    Background,
    /// The `font` shorthand
    Font,
    /// A number of columns or rows
    Count,
    /// Everything else
    Other,
}

/// Restrictions on a length
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct LengthType {
    /// Keywords besides `auto` and `none`
    pub(super) keywords: &'static [&'static str],
    /// Whether the value may be less than zero
    pub(super) negative: bool,
    /// Whether `thin`, `medium` and `thick` are allowed
    pub(super) border_width: bool,
}

const LENGTH: LengthType = LengthType {
    keywords: &[],
    negative: true,
    border_width: false,
};
const EXTENT: LengthType = LengthType {
    negative: false,
    ..LENGTH
};
/// The width of a border
pub(super) const BORDER_WIDTH: LengthType = LengthType {
    border_width: true,
    ..EXTENT
};

const fn keywords(keywords: &'static [&'static str], negative: bool) -> PropertyType {
    PropertyType::Length(LengthType {
        keywords,
        negative,
        border_width: false,
    })
}

/// The type of a property
pub(super) fn property_type(property: PropertyId) -> PropertyType {
    use PropertyId as P;
    match property {
        P::Color
        | P::BackgroundColor
        | P::BorderTopColor
        | P::BorderRightColor
        | P::BorderBottomColor
        | P::BorderLeftColor
        | P::BorderBeforeColor
        | P::BorderAfterColor
        | P::BorderStartColor
        | P::BorderEndColor
        | P::ChangeBarColor => PropertyType::Color,
        P::BorderColor => PropertyType::ColorSides,

        P::BorderTopWidth
        | P::BorderRightWidth
        | P::BorderBottomWidth
        | P::BorderLeftWidth
        | P::BorderBeforeWidth
        | P::BorderAfterWidth
        | P::BorderStartWidth
        | P::BorderEndWidth
        | P::ChangeBarWidth => PropertyType::Length(BORDER_WIDTH),
        P::BorderWidth => PropertyType::LengthSides(BORDER_WIDTH),
        P::Border | P::BorderTop | P::BorderRight | P::BorderBottom | P::BorderLeft => {
            PropertyType::Border
        }
        P::Background => PropertyType::Background,
        P::Font => PropertyType::Font,

        P::Margin => PropertyType::LengthSides(LENGTH),
        P::Padding => PropertyType::LengthSides(EXTENT),
        P::MarginTop
        | P::MarginRight
        | P::MarginBottom
        | P::MarginLeft
        | P::TextIndent
        | P::LastLineEndIndent
        | P::SpaceBefore
        | P::SpaceAfter
        | P::SpaceStart
        | P::SpaceEnd
        | P::Top
        | P::Right
        | P::Bottom
        | P::Left
        | P::ChangeBarOffset
        | P::DestinationPlacementOffset
        | P::ProvisionalDistanceBetweenStarts
        | P::ProvisionalLabelSeparation => PropertyType::Length(LENGTH),
        P::StartIndent => keywords(&["body-start()"], true),
        P::EndIndent => keywords(&["label-end()"], true),
        P::LetterSpacing | P::WordSpacing => keywords(&["normal"], true),
        P::BackgroundPositionHorizontal => keywords(&["left", "center", "right"], true),
        P::BackgroundPositionVertical => keywords(&["top", "center", "bottom"], true),

        P::PaddingTop
        | P::PaddingRight
        | P::PaddingBottom
        | P::PaddingLeft
        | P::PaddingBefore
        | P::PaddingAfter
        | P::PaddingStart
        | P::PaddingEnd
        | P::Width
        | P::Height
        | P::MinWidth
        | P::MinHeight
        | P::MaxWidth
        | P::MaxHeight
        | P::Extent
        | P::ColumnGap
        | P::ColumnWidth
        | P::FontSize
        | P::InlineProgressionDimension
        | P::BlockProgressionDimension
        | P::LeaderLength
        | P::RuleThickness
        | P::XBorderBeforeRadiusStart
        | P::XBorderBeforeRadiusEnd
        | P::XBorderAfterRadiusStart
        | P::XBorderAfterRadiusEnd
        | P::XBorderStartRadiusBefore
        | P::XBorderStartRadiusAfter
        | P::XBorderEndRadiusBefore
        | P::XBorderEndRadiusAfter => PropertyType::Length(EXTENT),
        P::PageWidth | P::PageHeight => keywords(&["indefinite"], false),
        P::LeaderPatternWidth => keywords(&["use-font-metrics"], false),
        P::ContentWidth | P::ContentHeight => keywords(
            &["scale-to-fit", "scale-down-to-fit", "scale-up-to-fit"],
            false,
        ),
        P::ColumnCount
        | P::ColumnNumber
        | P::NumberColumnsRepeated
        | P::NumberColumnsSpanned
        | P::NumberRowsSpanned => PropertyType::Count,
        _ => PropertyType::Other,
    }
}

/// Whether a keyword is a `<border-style>` (XSL-FO 1.1 section 7.8.20)
pub(super) fn is_border_style(keyword: &str) -> bool {
    matches!(
        keyword,
        "none"
            | "hidden"
            | "dotted"
            | "dashed"
            | "solid"
            | "double"
            | "groove"
            | "ridge"
            | "inset"
            | "outset"
    )
}
