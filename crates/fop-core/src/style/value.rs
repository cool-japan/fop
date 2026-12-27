//! Datatypes of computed values
//!
//! A value that layout has to finish stays symbolic: a percentage is kept next
//! to the length it is added to, with the name of what it refers to.

use fop_types::Length;

/// What a percentage refers to
///
/// All of these are results of layout. Percentages of the font size, and of
/// other things known before layout, are lengths in a computed style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PercentBase {
    /// There is no percentage, or nothing it could refer to
    #[default]
    None,
    /// The width of the containing block
    ContainingBlockWidth,
    /// The height of the containing block
    ContainingBlockHeight,
    /// The size of the padding rectangle, less the size of the background image
    PaddingRectangle,
    /// The inline-progression-dimension of the reference area or block area that
    /// the definition of the property names
    InlineProgressionDimension,
    /// The block-progression-dimension of that area
    BlockProgressionDimension,
    /// The intrinsic width of a graphic
    IntrinsicWidth,
    /// The intrinsic height of a graphic
    IntrinsicHeight,
    /// The height that `line-height="normal"` gives, a choice of the formatter.
    /// Other line heights are known before layout.
    LineHeight,
    /// The matching dimension of the page
    PageViewport,
}

/// The sum of a length and a percentage of something layout knows
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LengthPercent {
    /// The absolute part
    pub length: Length,
    /// The percentage, where `100.0` is 100%
    pub percent: f32,
    /// What the percentage refers to; `None` if and only if it is zero
    pub base: PercentBase,
}

impl LengthPercent {
    /// No length at all
    pub const ZERO: Self = Self::fixed(Length::ZERO);

    /// A length without a percentage
    #[must_use]
    pub const fn fixed(length: Length) -> Self {
        Self {
            length,
            percent: 0.0,
            base: PercentBase::None,
        }
    }

    /// A length plus a percentage of `base`
    #[must_use]
    pub fn new(length: Length, percent: f32, base: PercentBase) -> Self {
        if percent == 0.0 {
            Self::fixed(length)
        } else {
            Self {
                length,
                percent,
                base,
            }
        }
    }

    /// The length, unless layout has to supply the base of a percentage
    #[must_use]
    pub fn as_length(self) -> Option<Length> {
        (self.percent == 0.0).then_some(self.length)
    }

    /// The length for a given size of [`Self::base`]
    #[must_use]
    pub fn resolve(self, base: Length) -> Length {
        self.length + Length::from_pt(base.to_pt() * f64::from(self.percent) / 100.0)
    }
}

impl From<Length> for LengthPercent {
    fn from(length: Length) -> Self {
        Self::fixed(length)
    }
}

/// A length, or `auto`
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum AutoLength {
    /// Up to layout
    #[default]
    Auto,
    /// A given length
    Length(LengthPercent),
}

impl AutoLength {
    /// The given length, if there is one
    #[must_use]
    pub fn given(self) -> Option<LengthPercent> {
        match self {
            Self::Auto => None,
            Self::Length(length) => Some(length),
        }
    }
}

/// Whether a space or border disappears at the edge of a reference area
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Conditionality {
    /// It disappears
    #[default]
    Discard,
    /// It stays
    Retain,
}

/// The `.precedence` of a space
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SpacePrecedence {
    /// The space is never merged with others
    Force,
    /// Of adjoining spaces, those with the highest precedence count
    Value(i32),
}

impl Default for SpacePrecedence {
    fn default() -> Self {
        Self::Value(0)
    }
}

/// A `<space>` (XSL-FO 1.1 section 5.11)
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Space {
    /// `.minimum`
    pub minimum: LengthPercent,
    /// `.optimum`
    pub optimum: LengthPercent,
    /// `.maximum`
    pub maximum: LengthPercent,
    /// `.precedence`
    pub precedence: SpacePrecedence,
    /// `.conditionality`
    pub conditionality: Conditionality,
}

/// A `<length-range>`
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LengthRange {
    /// `.minimum`
    pub minimum: AutoLength,
    /// `.optimum`
    pub optimum: AutoLength,
    /// `.maximum`
    pub maximum: AutoLength,
}

/// A `<length-conditional>`
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LengthConditional {
    /// `.length`
    pub length: LengthPercent,
    /// `.conditionality`
    pub conditionality: Conditionality,
}

/// The strength of a keep condition
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Ord, Eq, Hash, Default)]
pub enum KeepStrength {
    /// No condition
    #[default]
    Auto,
    /// Given up in favor of stronger conditions
    Integer(i32),
    /// Stronger than any integer
    Always,
}

/// A `<keep>`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Keep {
    /// `.within-line`
    pub within_line: KeepStrength,
    /// `.within-column`
    pub within_column: KeepStrength,
    /// `.within-page`
    pub within_page: KeepStrength,
}

/// The value of `line-height`
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum LineHeight {
    /// `normal`: a factor that the formatter chooses for the font
    #[default]
    Normal,
    /// This many times the font size of the element, not of its ancestor
    Factor(f32),
    /// A given height
    Space(Space),
}

/// The value of `letter-spacing` or `word-spacing`
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Spacing {
    /// `normal`: what the font says, which may be adjusted to justify text
    #[default]
    Normal,
    /// Space in addition to that
    Space(Space),
}

/// The value of `column-width`
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum ColumnWidth {
    /// Not specified
    #[default]
    Auto,
    /// A fixed part and a share of the width that the columns leave over, from
    /// `proportional-column-width()`
    Given {
        /// The fixed part
        fixed: LengthPercent,
        /// The share; zero for a column without a proportional part
        share: f32,
    },
}

/// The offsets of the `rect()` in `clip`; `None` is `auto`
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ClipRect {
    /// From the top edge
    pub top: AutoLength,
    /// From the right edge
    pub right: AutoLength,
    /// From the bottom edge
    pub bottom: AutoLength,
    /// From the left edge
    pub left: AutoLength,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentages_are_added_to_the_length() {
        let width = LengthPercent::new(
            Length::from_pt(-32.0),
            100.0,
            PercentBase::ContainingBlockWidth,
        );
        assert_eq!(width.as_length(), None);
        assert_eq!(
            width.resolve(Length::from_pt(200.0)),
            Length::from_pt(168.0)
        );
    }

    #[test]
    fn a_percentage_of_zero_needs_no_base() {
        let length = LengthPercent::new(Length::from_pt(3.0), 0.0, PercentBase::PageViewport);
        assert_eq!(length, Length::from_pt(3.0).into());
        assert_eq!(length.as_length(), Some(Length::from_pt(3.0)));
    }
}
