//! The width of text

use crate::area::{FontStyle, TraitSet};
use fop_core::ComputedStyle;
use fop_types::{FontRegistry, Length};

/// Estimate the pixel width of a text string given font properties.
/// Uses approximate character width metrics — a full implementation would
/// use actual TTF glyph advances via `ttf-parser`.
///
/// Returns estimated width in points.
///
/// # Examples
///
/// ```
/// use fop_layout::measure_text_width;
/// use fop_types::Length;
///
/// let width = measure_text_width("Hello", Length::from_pt(12.0), None);
/// assert!(width.to_pt() > 0.0);
/// ```
pub fn measure_text_width(text: &str, font_size: Length, font_weight: Option<u16>) -> Length {
    if text.is_empty() {
        return Length::ZERO;
    }

    // Average character width approximation:
    // - Normal weight: ~0.5 × font-size per character (for Latin)
    // - Bold: ~0.55 × font-size
    // - CJK characters: ~1.0 × font-size (full-width)
    let weight_factor = match font_weight {
        Some(w) if w >= 600 => 0.55,
        _ => 0.50,
    };

    let mut total_width = 0.0_f64;
    for ch in text.chars() {
        let char_factor = if is_cjk(ch) {
            1.0
        } else if ch == ' ' {
            0.25
        } else if r#"iIl1!|.,;'"#.contains(ch) {
            0.3
        } else if "mMwW".contains(ch) {
            0.7
        } else {
            weight_factor
        };
        total_width += char_factor;
    }

    Length::from_pt(total_width * font_size.to_pt())
}

/// Check if a character is a CJK (Chinese/Japanese/Korean) character
fn is_cjk(ch: char) -> bool {
    matches!(ch,
        '\u{3000}'..='\u{9FFF}'   // CJK Unified Ideographs + common CJK
        | '\u{AC00}'..='\u{D7AF}' // Korean Hangul syllables
        | '\u{F900}'..='\u{FAFF}' // CJK Compatibility Ideographs
        | '\u{FF00}'..='\u{FFEF}' // Halfwidth and Fullwidth Forms
    )
}

/// Resolve a set of resolved text traits to one of the 14 Standard PDF font
/// names whose AFM advance-width tables live in [`FontRegistry`].
///
/// The mapping uses three inputs:
/// * `font-family` — a case-insensitive substring match selects the family
///   (`times`/generic `serif` → Times, `courier`/`mono` → Courier, otherwise
///   Helvetica, which is also the fall-back for unknown families).
/// * `font-weight` — a weight of 600 or greater selects the bold face.
/// * `font-style` — `italic`/`oblique` selects the slanted face (Times uses the
///   "Italic"/"BoldItalic" face names, Helvetica and Courier use the
///   "Oblique"/"BoldOblique" names).
///
/// The returned name is guaranteed to exist in [`FontRegistry::new`], so a
/// subsequent [`FontRegistry::get_or_default`] yields the correct per-variant
/// advance widths rather than silently collapsing every face onto Helvetica.
pub(crate) fn resolve_standard_font_name(traits: &TraitSet) -> &'static str {
    let family = traits
        .font_family
        .as_deref()
        .unwrap_or("Helvetica")
        .to_ascii_lowercase();

    let bold = traits.font_weight.map(|w| w >= 600).unwrap_or(false);
    let italic = matches!(
        traits.font_style,
        Some(FontStyle::Italic) | Some(FontStyle::Oblique)
    );

    // Generic `serif` must not match inside `sans-serif`.
    let is_serif =
        family.contains("times") || (family.contains("serif") && !family.contains("sans"));
    let is_mono = family.contains("courier") || family.contains("mono");

    if is_serif {
        match (bold, italic) {
            (false, false) => "Times-Roman",
            (true, false) => "Times-Bold",
            (false, true) => "Times-Italic",
            (true, true) => "Times-BoldItalic",
        }
    } else if is_mono {
        match (bold, italic) {
            (false, false) => "Courier",
            (true, false) => "Courier-Bold",
            (false, true) => "Courier-Oblique",
            (true, true) => "Courier-BoldOblique",
        }
    } else {
        match (bold, italic) {
            (false, false) => "Helvetica",
            (true, false) => "Helvetica-Bold",
            (false, true) => "Helvetica-Oblique",
            (true, true) => "Helvetica-BoldOblique",
        }
    }
}

/// Measure the advance width of `text` using the **real** per-variant font
/// metrics held by `registry`.
///
/// Unlike [`measure_text_width`] (a coarse average-character-width estimator
/// kept for backwards compatibility), this resolves the concrete Standard-14
/// face from `traits` via [`resolve_standard_font_name`] and sums the exact AFM
/// advance widths for every character at the resolved `font-size` (the
/// initial one when unset).  This is the measurement used by the Knuth-Plass line
/// breaker and by per-line alignment in the block layout engine, so that line
/// breaking and area geometry agree on glyph widths.
pub(crate) fn measure_text_metrics(
    text: &str,
    traits: &TraitSet,
    registry: &FontRegistry,
) -> Length {
    if text.is_empty() {
        return Length::ZERO;
    }
    let font_size = traits
        .font_size
        .unwrap_or(ComputedStyle::initial().font.size);
    let name = resolve_standard_font_name(traits);
    registry.get_or_default(name).measure_text(text, font_size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_measure_text_width_empty() {
        let width = measure_text_width("", Length::from_pt(12.0), None);
        assert_eq!(width, Length::ZERO);
    }

    #[test]
    fn test_measure_text_width_single_latin_char() {
        let w = measure_text_width("A", Length::from_pt(12.0), None);
        // 'A' is a normal char -> factor 0.5, so 0.5 * 12 = 6pt
        assert!((w.to_pt() - 6.0).abs() < 0.01);
    }

    #[test]
    fn test_measure_text_width_cjk_wider_than_latin() {
        let w_latin = measure_text_width("A", Length::from_pt(12.0), None);
        let w_cjk = measure_text_width("\u{5b57}", Length::from_pt(12.0), None);
        // CJK factor = 1.0 vs latin factor = 0.5
        assert!(w_cjk > w_latin, "CJK char should be wider than Latin");
    }

    #[test]
    fn test_measure_text_width_bold_wider() {
        let w_normal = measure_text_width("Hello", Length::from_pt(12.0), None);
        let w_bold = measure_text_width("Hello", Length::from_pt(12.0), Some(700));
        assert!(
            w_bold >= w_normal,
            "Bold should be wider or equal to normal"
        );
    }

    #[test]
    fn test_measure_text_width_scales_with_font_size() {
        let w_12 = measure_text_width("Hello", Length::from_pt(12.0), None);
        let w_24 = measure_text_width("Hello", Length::from_pt(24.0), None);
        let ratio = w_24.to_pt() / w_12.to_pt();
        assert!(
            (ratio - 2.0).abs() < 0.01,
            "Width should scale linearly with font size, got ratio {}",
            ratio
        );
    }

    #[test]
    fn test_measure_text_width_spaces_narrower_than_chars() {
        let w_spaces = measure_text_width("   ", Length::from_pt(12.0), None);
        let w_chars = measure_text_width("AAA", Length::from_pt(12.0), None);
        assert!(
            w_spaces < w_chars,
            "Spaces should be narrower than regular chars"
        );
    }

    #[test]
    fn test_measure_text_width_narrow_chars() {
        // 'i', 'I', 'l', '1' have factor 0.3
        let w_narrow = measure_text_width("i", Length::from_pt(12.0), None);
        let w_normal = measure_text_width("A", Length::from_pt(12.0), None);
        assert!(w_narrow < w_normal, "Narrow chars should be narrower");
    }

    #[test]
    fn test_measure_text_width_wide_chars() {
        // 'm', 'M', 'w', 'W' have factor 0.7
        let w_wide = measure_text_width("M", Length::from_pt(12.0), None);
        let w_normal = measure_text_width("A", Length::from_pt(12.0), None);
        assert!(w_wide > w_normal, "Wide chars should be wider than normal");
    }

    #[test]
    fn test_measure_text_width_proportional_to_length() {
        let w_one = measure_text_width("A", Length::from_pt(12.0), None);
        let w_three = measure_text_width("AAA", Length::from_pt(12.0), None);
        // Exactly 3x since all same char
        assert!(
            (w_three.to_pt() - 3.0 * w_one.to_pt()).abs() < 0.01,
            "Width should be proportional to text length for same chars"
        );
    }

    #[test]
    fn test_measure_text_width_weight_below_600_normal() {
        // Font weight < 600 uses factor 0.5 (same as None)
        let w_no_weight = measure_text_width("Test", Length::from_pt(12.0), None);
        let w_weight_400 = measure_text_width("Test", Length::from_pt(12.0), Some(400));
        assert_eq!(w_no_weight, w_weight_400);
    }

    #[test]
    fn test_measure_text_width_empty_string() {
        let w = measure_text_width("", Length::from_pt(12.0), None);
        assert_eq!(w, Length::ZERO);
    }

    #[test]
    fn test_measure_text_width_digits() {
        // digits (0-9) are typically 0.5 factor
        let w = measure_text_width("5", Length::from_pt(12.0), None);
        assert!(w.to_pt() > 0.0);
    }

    #[test]
    fn test_measure_text_width_punctuation() {
        // punctuation (. , ; :) typically has smaller factor
        let w_punct = measure_text_width(".", Length::from_pt(12.0), None);
        let w_normal = measure_text_width("A", Length::from_pt(12.0), None);
        assert!(w_punct.to_pt() > 0.0);
        assert!(w_punct <= w_normal);
    }
}
