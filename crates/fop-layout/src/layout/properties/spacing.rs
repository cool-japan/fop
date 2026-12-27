//! Spacing and indent property extraction

use fop_core::legacy::{PropertyId, PropertyList};
use fop_types::Length;

use super::extraction::extract_font_size;

/// Extract space-before from properties
pub fn extract_space_before(properties: &PropertyList) -> Length {
    properties
        .get(PropertyId::SpaceBefore)
        .ok()
        .and_then(|v| v.as_length())
        .unwrap_or(Length::ZERO)
}

/// Extract space-after from properties
pub fn extract_space_after(properties: &PropertyList) -> Length {
    properties
        .get(PropertyId::SpaceAfter)
        .ok()
        .and_then(|v| v.as_length())
        .unwrap_or(Length::ZERO)
}

/// Extract start-indent from properties
///
/// start-indent specifies the left margin (in left-to-right writing mode)
/// for a block-level element.
pub fn extract_start_indent(properties: &PropertyList) -> Length {
    properties
        .get(PropertyId::StartIndent)
        .ok()
        .and_then(|v| v.as_length())
        .unwrap_or(Length::ZERO)
}

/// Extract end-indent from properties
///
/// end-indent specifies the right margin (in left-to-right writing mode)
/// for a block-level element.
pub fn extract_end_indent(properties: &PropertyList) -> Length {
    properties
        .get(PropertyId::EndIndent)
        .ok()
        .and_then(|v| v.as_length())
        .unwrap_or(Length::ZERO)
}

/// Extract text-indent from properties
///
/// text-indent specifies the indentation of the first line of text
/// in a block-level element.
pub fn extract_text_indent(properties: &PropertyList) -> Length {
    properties
        .get(PropertyId::TextIndent)
        .ok()
        .and_then(|v| v.as_length())
        .unwrap_or(Length::ZERO)
}

/// Extract line-height from properties
///
/// Line height controls the height of line boxes. It can be specified as:
/// - A length value (e.g., 14pt)
/// - A number multiplied by the font size (e.g., 1.2)
/// - A percentage (or `em`) of the font size of the element that specifies it
/// - "normal" which typically means 1.2 times the font size
///
/// Zero is returned as `Some(Length::ZERO)`, not as "unspecified".
/// Returns None if not specified or set to "normal", allowing default behavior.
pub fn extract_line_height(properties: &PropertyList) -> Option<Length> {
    let value = properties.get(PropertyId::LineHeight).ok()?;
    if let Some(len) = value.as_length() {
        return Some(len);
    }
    // A bare number is inherited as a factor and applied to this element's own
    // font size; `2` and `0` arrive from the parser as integers.
    if let Some(factor) = value.as_number().or(value.as_integer().map(f64::from)) {
        let font_size = computed_font_size(properties);
        return Some(Length::from_millipoints(
            (font_size.millipoints() as f64 * factor) as i32,
        ));
    }
    // A percentage is inherited as the length computed where it was specified.
    let percentage = value.as_percentage()?;
    let mut owner = properties;
    while !owner.is_explicit(PropertyId::LineHeight) {
        match owner.parent() {
            Some(parent) => owner = parent,
            None => break,
        }
    }
    Some(percentage.of(computed_font_size(owner)))
}

/// The element's font size with relative values resolved (12pt by default).
fn computed_font_size(properties: &PropertyList) -> Length {
    properties
        .get(PropertyId::FontSize)
        .ok()
        .and_then(|value| extract_font_size(properties, &value))
        .unwrap_or(Length::from_pt(12.0))
}

/// Extract letter-spacing from properties
///
/// Letter spacing controls the spacing between characters.
/// Positive values increase spacing, negative values decrease it.
/// Returns None if not specified or set to "normal".
pub fn extract_letter_spacing(properties: &PropertyList) -> Option<Length> {
    properties
        .get(PropertyId::LetterSpacing)
        .ok()
        .and_then(|v| v.as_length())
}

/// Extract word-spacing from properties
///
/// Word spacing controls the spacing between words (space characters).
/// Positive values increase spacing, negative values decrease it.
/// Returns None if not specified or set to "normal".
pub fn extract_word_spacing(properties: &PropertyList) -> Option<Length> {
    properties
        .get(PropertyId::WordSpacing)
        .ok()
        .and_then(|v| v.as_length())
}
