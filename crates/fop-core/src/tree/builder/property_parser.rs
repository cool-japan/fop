//! Property parsing for the FO tree builder
//!
//! Provides methods for parsing property key/value pairs from XML attributes
//! into typed `PropertyValue` instances, including length, color, gradient,
//! and expression parsing.

use super::property_types::{
    is_border_style, property_type, LengthType, PropertyType, BORDER_WIDTH,
};
use super::report::Report;
use crate::properties::{
    PropertyId, PropertyList, PropertyValue, RelativeFontSize, ShorthandExpander,
};
use crate::Result;
use fop_types::{Color, DiagnosticCode, Expression, Length, Percentage};
use std::borrow::Cow;

/// Why a value cannot be used
#[derive(Debug, PartialEq)]
pub(super) enum Rejection {
    /// Not a value of the property, with the reason
    Invalid(String),
    /// Legal, but it takes the expression language to evaluate it
    Unsupported,
}

fn invalid<T>(reason: impl Into<String>) -> std::result::Result<T, Rejection> {
    Err(Rejection::Invalid(reason.into()))
}

type Parsed<T> = std::result::Result<T, Rejection>;

/// Parse a property from an attribute key/value pair into a `PropertyList`.
///
/// Attributes that are not properties of the formatting object itself (id,
/// master-name, etc.) are skipped silently. Values that cannot be used are
/// reported and leave the property unset.
pub(super) fn parse_property(
    properties: &mut PropertyList<'_>,
    key: &str,
    value: &str,
    report: &mut Report<'_>,
) -> Result<()> {
    // Skip attributes the node factory reads
    if matches!(
        key,
        "id" | "master-name"
            | "master-reference"
            | "maximum-repeats"
            | "page-position"
            | "odd-or-even"
            | "blank-or-not-blank"
            | "flow-name"
            | "src"
            | "internal-destination"
            | "external-destination"
            | "ref-id"
            | "marker-class-name"
            | "retrieve-class-name"
            | "retrieve-position"
    ) {
        return Ok(());
    }

    let Some(property) = PropertyId::from_name(key) else {
        report_unknown(key, report);
        return Ok(());
    };
    let value: &str = &match report.element {
        "simple-page-master" | "region-body" | "region-before" | "region-after"
        | "region-start" | "region-end" => resolve_page_em(property, value),
        _ => Cow::Borrowed(value),
    };
    match parse_property_value(property, value) {
        Ok(parsed) => match ShorthandExpander::expand(properties, key, &parsed) {
            Ok(true) => {}
            Ok(false) => properties.set(property, parsed),
            Err(error) => {
                report.invalid(key, value, &error.to_string());
                return Ok(());
            }
        },
        Err(rejection) => {
            match rejection {
                Rejection::Invalid(reason) => report.invalid(key, value, &reason),
                Rejection::Unsupported => report.unsupported(key, value),
            }
            return Ok(());
        }
    }
    for number in unitless_lengths(property, value) {
        report.warn(
            DiagnosticCode::InvalidPropertyValue,
            &format!("{key}=\"{number}\" has no unit and is read as {number}px"),
        );
    }
    Ok(())
}

/// Replace the unit em in the lengths of a page master.
///
/// Elsewhere, em is kept as a multiple for layout to resolve. Layout cannot tell
/// that from a percentage of the page. A page master has no font of its own, so
/// this takes the initial font size, 12pt.
fn resolve_page_em(property: PropertyId, value: &str) -> Cow<'_, str> {
    let is_length = matches!(
        property_type(property),
        PropertyType::Length(_) | PropertyType::LengthSides(_)
    );
    if !is_length || property == PropertyId::FontSize || !value.contains("em") {
        return Cow::Borrowed(value);
    }
    let tokens: Vec<Cow<'_, str>> = tokenize(value)
        .into_iter()
        .map(|token| {
            match token
                .strip_suffix("em")
                .and_then(|em| em.parse::<f64>().ok())
            {
                Some(em) if em.is_finite() => Cow::Owned(format!("{}pt", em * 12.0)),
                _ => Cow::Borrowed(token),
            }
        })
        .collect();
    Cow::Owned(tokens.join(" "))
}

/// Report an attribute that is not a known property, once per document.
fn report_unknown(key: &str, report: &mut Report<'_>) {
    if let Some((prefix, _)) = key.split_once(':') {
        if prefix != "xml" {
            report.warn_once(
                DiagnosticCode::UnsupportedExtensionAttribute,
                key,
                &format!("the extension attribute {key} is not supported and is ignored"),
            );
        }
        return;
    }
    let component_of = key.split_once('.').map(|(base, _)| base);
    let is_known = component_of.is_some_and(|base| PropertyId::from_name(base).is_some())
        || matches!(key, "allowed-height-scale" | "allowed-width-scale");
    if is_known {
        report.warn_once(
            DiagnosticCode::UnsupportedPropertyValue,
            key,
            &format!("the property {key} is not supported yet and is ignored"),
        );
    } else {
        report.warn_once(
            DiagnosticCode::UnknownProperty,
            key,
            &format!("{key} is not an XSL-FO property and is ignored"),
        );
    }
}

/// Parse a property value from string for the given property ID.
pub(super) fn parse_property_value(property: PropertyId, value: &str) -> Parsed<PropertyValue> {
    let value = value.trim();
    match value {
        "inherit" => return Ok(PropertyValue::Inherit),
        "auto" => return Ok(PropertyValue::Auto),
        "none" => return Ok(PropertyValue::None),
        _ => {}
    }
    if refers_to_parent(property, value) {
        return Ok(PropertyValue::Inherit);
    }

    // For font-size, try relative/absolute keyword values first
    if property == PropertyId::FontSize {
        if let Some(size) = RelativeFontSize::parse(value) {
            return Ok(PropertyValue::RelativeFontSize(size));
        }
    }

    // Stylesheets write 0 to allow a break anywhere, which asks for no more than
    // the least number of lines there is: one.
    if matches!(property, PropertyId::Orphans | PropertyId::Widows) && value == "0" {
        return Ok(PropertyValue::Integer(1));
    }

    let tokens = tokenize(value);
    match property_type(property) {
        PropertyType::Color => parse_color_value(value),
        PropertyType::ColorSides => sides(&tokens, parse_color_value),
        PropertyType::Length(length) => {
            if is_expression(value, &tokens) {
                return Err(Rejection::Unsupported);
            }
            parse_length_value(value, length)
        }
        PropertyType::LengthSides(length) => {
            if is_expression(value, &tokens) {
                return Err(Rejection::Unsupported);
            }
            sides(&tokens, |token| parse_length_value(token, length))
        }
        PropertyType::Border => border(&tokens),
        PropertyType::Count => parse_count(value),
        PropertyType::Background => list(&tokens, |token| match parse_color(token) {
            Some(color) => Ok(PropertyValue::Color(color)),
            None => parse_single_value(token),
        }),
        // The shorthand has a grammar of its own.
        PropertyType::Font => Ok(PropertyValue::String(Cow::Owned(value.to_string()))),
        PropertyType::Other => {
            let is_numeric = property == PropertyId::LineHeight;
            if is_numeric && is_expression(value, &tokens) {
                return Err(Rejection::Unsupported);
            }
            // XSL-FO 1.1 section 7.16.9: a string to align on, in table cells
            if property == PropertyId::TextAlign && value.starts_with(['"', '\'']) {
                return Err(Rejection::Unsupported);
            }
            list(&tokens, parse_single_value)
        }
    }
}

/// Whether a value is a function that stands for the value of the parent.
fn refers_to_parent(property: PropertyId, value: &str) -> bool {
    let Some((function, argument)) = value
        .strip_suffix(')')
        .and_then(|value| value.split_once('('))
    else {
        return false;
    };
    let argument = argument.trim().trim_matches(['"', '\'']);
    // Without an argument, the functions refer to the property itself
    // (XSL-FO 1.1 section 5.10.4).
    matches!(
        function.trim(),
        "from-parent" | "from-nearest-specified-value" | "inherited-property-value"
    ) && (argument.is_empty() || argument == property.name())
}

/// Split a value at white space outside of parentheses and quotes.
fn tokenize(value: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let mut start = None;
    let mut depth = 0_usize;
    let mut quote = None;
    for (position, c) in value.char_indices() {
        match (quote, c) {
            (Some(open), c) if c == open => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(') => depth += 1,
            (None, ')') => depth = depth.saturating_sub(1),
            (None, c) if c.is_ascii_whitespace() && depth == 0 => {
                if let Some(start) = start.take() {
                    tokens.push(&value[start..position]);
                }
                continue;
            }
            _ => {}
        }
        start.get_or_insert(position);
    }
    tokens.extend(start.map(|start| &value[start..]));
    tokens
}

/// Whether a numeric value uses the expression language of XSL-FO 1.1 section
/// 5.9: operators, or functions other than the ones that are read as values.
fn is_expression(value: &str, tokens: &[&str]) -> bool {
    const FUNCTIONS: [&str; 14] = [
        "abs",
        "ceiling",
        "floor",
        "from-nearest-specified-value",
        "from-page-master-region",
        "from-parent",
        "from-table-column",
        "inherited-property-value",
        "max",
        "merge-property-values",
        "min",
        "round",
        "body-start",
        "label-end",
    ];
    if tokens
        .iter()
        .any(|t| matches!(*t, "+" | "-" | "*" | "div" | "mod"))
    {
        return true;
    }
    if value.starts_with("calc(") {
        return false;
    }
    if let Some((function, rest)) = value.split_once('(') {
        let is_call = rest == ")" && matches!(function, "body-start" | "label-end");
        return function.is_empty() || (FUNCTIONS.contains(&function) && !is_call);
    }
    // "100%+4pt"; a sign after "e" belongs to a number.
    let numeric = value.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '.' | '-' | '+'));
    numeric
        && value
            .as_bytes()
            .windows(2)
            .any(|pair| pair[1] == b'*' || pair[1] == b'+' && !matches!(pair[0], b'e' | b'E'))
}

/// Parse each token of a value; several make a list.
fn list(tokens: &[&str], parse: impl Fn(&str) -> Parsed<PropertyValue>) -> Parsed<PropertyValue> {
    match tokens {
        [] => Ok(PropertyValue::String(Cow::Borrowed(""))),
        [token] => parse(token),
        tokens => tokens
            .iter()
            .map(|token| parse(token))
            .collect::<Parsed<Vec<_>>>()
            .map(PropertyValue::List),
    }
}

/// Parse the values of a shorthand for the four sides.
fn sides(tokens: &[&str], parse: impl Fn(&str) -> Parsed<PropertyValue>) -> Parsed<PropertyValue> {
    if tokens.is_empty() || tokens.len() > 4 {
        return invalid("expected one to four values");
    }
    list(tokens, parse)
}

/// Parse a border shorthand: a width, a style and a color in any order
/// (XSL-FO 1.1 section 7.31.3).
fn border(tokens: &[&str]) -> Parsed<PropertyValue> {
    let (mut has_width, mut has_style, mut has_color) = (false, false, false);
    let mut values = Vec::with_capacity(tokens.len());
    for token in tokens {
        let (value, seen) = if is_border_style(token) {
            let style = PropertyValue::String(Cow::Owned((*token).to_string()));
            (style, &mut has_style)
        } else if let Some(color) = parse_color(token) {
            (PropertyValue::Color(color), &mut has_color)
        } else {
            match parse_length_value(token, BORDER_WIDTH) {
                Ok(width @ PropertyValue::Length(_)) => (width, &mut has_width),
                Err(Rejection::Unsupported) => return Err(Rejection::Unsupported),
                _ if is_color_function(token) => return Err(Rejection::Unsupported),
                _ => return invalid(format!("'{token}' is not a border width, style or color")),
            }
        };
        if std::mem::replace(seen, true) {
            return invalid(format!("'{token}' is given in addition to another one"));
        }
        values.push(value);
    }
    match values.len() {
        0 => invalid("expected a width, a style or a color"),
        1 => Ok(values.remove(0)),
        _ => Ok(PropertyValue::List(values)),
    }
}

/// Color functions of XSL-FO that depend on the system or on a color profile
fn is_color_function(value: &str) -> bool {
    value.starts_with("system-color(") || value.starts_with("rgb-icc(")
}

fn parse_color_value(value: &str) -> Parsed<PropertyValue> {
    if let Some(color) = parse_color(value) {
        return Ok(PropertyValue::Color(color));
    }
    if is_color_function(value) || value.starts_with("from-") || value.starts_with("inherited-") {
        return Err(Rejection::Unsupported);
    }
    invalid("not a color")
}

/// Parse the value of a property that takes a length.
fn parse_length_value(value: &str, length: LengthType) -> Parsed<PropertyValue> {
    match value {
        "auto" => return Ok(PropertyValue::Auto),
        "none" => return Ok(PropertyValue::None),
        "thin" if length.border_width => return Ok(PropertyValue::Length(Length::from_pt(0.5))),
        "medium" if length.border_width => return Ok(PropertyValue::Length(Length::from_pt(1.0))),
        "thick" if length.border_width => return Ok(PropertyValue::Length(Length::from_pt(2.0))),
        _ if length.keywords.contains(&value) => {
            return Ok(PropertyValue::String(Cow::Owned(value.to_string())))
        }
        _ => {}
    }
    let parsed = match value.parse::<f64>() {
        Ok(number) => match Length::try_from_pt(number * 0.75) {
            Some(pixels) => PropertyValue::Length(pixels),
            None => return invalid("the length is out of range"),
        },
        Err(_) => parse_single_value(value)?,
    };
    let is_negative = match &parsed {
        PropertyValue::Length(length) => *length < Length::ZERO,
        PropertyValue::Percentage(percentage) => percentage.as_fraction() < 0.0,
        // proportional-column-width() and calc()
        PropertyValue::Number(number) => *number < 0.0,
        PropertyValue::Expression(_) => false,
        _ => return invalid("not a length"),
    };
    if is_negative && !length.negative {
        return invalid("the length must not be negative");
    }
    Ok(parsed)
}

/// Parse a number of columns or rows, of a table or a region. Numbers that are
/// not positive integers are rounded to one (XSL-FO 1.1 sections 7.27.2 and
/// 7.28.9 to 7.28.15).
fn parse_count(value: &str) -> Parsed<PropertyValue> {
    /// Tables are laid out on a grid, so its size has to be bounded.
    const MAX_COUNT: f64 = 10_000.0;
    match value.parse::<f64>() {
        Ok(count) if count > MAX_COUNT => invalid(format!("the maximum is {MAX_COUNT}")),
        Ok(count) if count.is_finite() => Ok(PropertyValue::Integer(count.round().max(1.0) as i32)),
        _ if value.contains('(') => Err(Rejection::Unsupported),
        _ => invalid("not a number"),
    }
}

/// The numbers other than zero in a value, where lengths are needed.
fn unitless_lengths(property: PropertyId, value: &str) -> Vec<&str> {
    let is_length = matches!(
        property_type(property),
        PropertyType::Length(_) | PropertyType::LengthSides(_) | PropertyType::Border
    );
    let mut numbers = tokenize(value);
    numbers.retain(|token| {
        let number = token.parse::<f64>().ok();
        is_length && number.is_some_and(|n| n != 0.0 && n.is_finite())
    });
    numbers
}

/// Parse a single (non-list) value from a string.
///
/// Attempts parsing in priority order: special keywords, proportional-column-width,
/// percentage, em, length, gradient, integer, float, calc, then falls back to
/// string. Colors are not recognized, because whether a word is a color depends
/// on the property.
pub(super) fn parse_single_value(value: &str) -> Parsed<PropertyValue> {
    // Try parsing as special values first
    match value {
        "auto" => return Ok(PropertyValue::Auto),
        "none" => return Ok(PropertyValue::None),
        "inherit" => return Ok(PropertyValue::Inherit),
        _ => {}
    }
    let number = |text: &str| text.parse::<f64>().ok().filter(|n| n.is_finite());

    // proportional-column-width(N) for table column widths (XSL-FO 1.1 section 5.10.4)
    if let Some(ratio) = value
        .strip_prefix("proportional-column-width(")
        .and_then(|rest| number(rest.strip_suffix(')')?.trim()))
    {
        return Ok(PropertyValue::Number(ratio));
    }

    if value.starts_with("from-table-column(") || value.starts_with("merge-property-values(") {
        return Err(Rejection::Unsupported);
    }

    // Try parsing as percentage (must be before length, as both could have numeric part)
    if value.strip_suffix('%').and_then(number).is_some() {
        if let Ok(percentage) = value.parse::<Percentage>() {
            return Ok(PropertyValue::Percentage(percentage));
        }
    }

    // em is relative to the parent font-size: 1em = 100%, 0.7em = 70%
    if let Some(em) = value.strip_suffix("em").and_then(number) {
        return Ok(PropertyValue::Percentage(Percentage::new(em)));
    }

    match parse_length(value) {
        Some(Some(length)) => return Ok(PropertyValue::Length(length)),
        Some(None) => return invalid("the length is out of range"),
        None => {}
    }

    if value.contains("gradient(") {
        if let Some(gradient) = parse_gradient(value) {
            return Ok(PropertyValue::Gradient(gradient));
        }
    }

    // Try parsing as integer
    if let Ok(integer) = value.parse::<i32>() {
        return Ok(PropertyValue::Integer(integer));
    }

    // Try parsing as float (e.g. line-height="1.5", opacity="0.8"). The names of
    // infinity and NaN are words here.
    if !value.ends_with(|c: char| c.is_ascii_alphabetic()) {
        if let Some(number) = number(value) {
            return Ok(PropertyValue::Number(number));
        }
    }

    if value.starts_with("calc(") {
        return match Expression::parse(value) {
            Ok(expression) => Ok(PropertyValue::Expression(expression)),
            Err(error) => invalid(error.to_string()),
        };
    }

    // Default to string
    Ok(PropertyValue::String(Cow::Owned(value.to_string())))
}

/// Parse a length with a unit: pt, pc, px, mm, cm, in or ex.
///
/// `Some(None)` is a length that is not representable.
fn parse_length(value: &str) -> Option<Option<Length>> {
    /// Units and their size in points. 1px is 1/96in; without a font, 1ex is
    /// taken as 6pt.
    const UNITS: [(&str, f64); 7] = [
        ("pt", 1.0),
        ("pc", 12.0),
        ("px", 0.75),
        ("mm", 72.0 / 25.4),
        ("cm", 72.0 / 2.54),
        ("in", 72.0),
        ("ex", 6.0),
    ];
    let (number, points) = UNITS
        .iter()
        .find_map(|(unit, points)| Some((value.strip_suffix(unit)?, points)))?;
    // Rust reads "inf" and "nan" as numbers, too.
    if number.ends_with(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }
    Some(Length::try_from_pt(number.parse::<f64>().ok()? * points))
}

/// Parse a color value from a string.
pub(super) fn parse_color(value: &str) -> Option<Color> {
    Color::parse(value)
}

/// Split the arguments of a function at commas outside of parentheses.
fn split_arguments(arguments: &str) -> Vec<&str> {
    let mut depth = 0_usize;
    arguments
        .split(move |c: char| {
            match c {
                '(' => depth += 1,
                ')' => depth = depth.saturating_sub(1),
                _ => {}
            }
            c == ',' && depth == 0
        })
        .map(str::trim)
        .collect()
}

/// Parse a gradient value from a string.
///
/// Supports:
/// - linear-gradient(angle, color1, color2, ...)
/// - linear-gradient(to direction, color1, color2, ...)
/// - radial-gradient(color1, color2, ...)
/// - radial-gradient(circle, color1, color2, ...)
pub(super) fn parse_gradient(value: &str) -> Option<fop_types::Gradient> {
    use fop_types::{ColorStop, Gradient, Point};

    let value = value.trim();

    if let Some(content) = value.strip_prefix("linear-gradient(") {
        let content = content.strip_suffix(')')?;
        let parts: Vec<&str> = split_arguments(content);

        if parts.is_empty() {
            return None;
        }

        // Parse angle or direction
        let (angle, color_start_idx) = if parts[0].ends_with("deg") {
            // Parse angle in degrees
            let angle_str = parts[0].strip_suffix("deg")?.trim();
            let angle = angle_str.parse::<f64>().ok()?;
            (angle, 1)
        } else if parts[0].starts_with("to ") {
            // Parse direction (to top, to right, to bottom, to left)
            let direction = parts[0].strip_prefix("to ")?.trim();
            let angle = match direction {
                "top" => 0.0,
                "right" => 90.0,
                "bottom" => 180.0,
                "left" => 270.0,
                _ => return None,
            };
            (angle, 1)
        } else {
            // No angle specified, default to 180deg (top to bottom)
            (180.0, 0)
        };

        // Parse color stops
        let mut color_stops = Vec::new();
        let color_parts = &parts[color_start_idx..];

        if color_parts.is_empty() {
            return None;
        }

        for (i, color_str) in color_parts.iter().enumerate() {
            let color = parse_color(color_str)?;
            let offset = if color_parts.len() == 1 {
                0.5
            } else {
                i as f64 / (color_parts.len() - 1) as f64
            };
            color_stops.push(ColorStop::new(offset, color));
        }

        Some(Gradient::linear_from_angle(angle, color_stops))
    } else if let Some(content) = value.strip_prefix("radial-gradient(") {
        let content = content.strip_suffix(')')?;
        let parts: Vec<&str> = split_arguments(content);

        if parts.is_empty() {
            return None;
        }

        // Check if first part is "circle" (shape specifier)
        let color_start_idx = if parts[0] == "circle" { 1 } else { 0 };

        // Parse color stops
        let mut color_stops = Vec::new();
        let color_parts = &parts[color_start_idx..];

        if color_parts.is_empty() {
            return None;
        }

        for (i, color_str) in color_parts.iter().enumerate() {
            let color = parse_color(color_str)?;
            let offset = if color_parts.len() == 1 {
                0.5
            } else {
                i as f64 / (color_parts.len() - 1) as f64
            };
            color_stops.push(ColorStop::new(offset, color));
        }

        // Center at 50%, 50% with radius 0.5 (normalized)
        let center = Point::new(Length::from_pt(50.0), Length::from_pt(50.0));
        Some(Gradient::radial(center, 0.5, color_stops))
    } else {
        None
    }
}

#[cfg(test)]
mod em_parser_tests {
    use super::{parse_property_value, parse_single_value};
    use crate::properties::{PropertyId, PropertyValue};
    use fop_types::Percentage;

    // ── parse_single_value: em values stored as Percentage ───────────────────

    /// `1.5em` → `Percentage::new(1.5)` (i.e. 150 % of parent, or × 1.5).
    #[test]
    fn test_parse_single_value_1_5em_as_percentage() {
        let val = parse_single_value("1.5em").expect("test: parse 1.5em");
        match val {
            PropertyValue::Percentage(pct) => {
                let diff = (pct.as_fraction() - 1.5_f64).abs();
                assert!(
                    diff < 1e-9,
                    "Expected fraction 1.5, got {}",
                    pct.as_fraction()
                );
            }
            other => panic!("Expected Percentage, got {:?}", other),
        }
    }

    /// `0.8em` → `Percentage::new(0.8)`.
    #[test]
    fn test_parse_single_value_0_8em_as_percentage() {
        let val = parse_single_value("0.8em").expect("test: parse 0.8em");
        match val {
            PropertyValue::Percentage(pct) => {
                let diff = (pct.as_fraction() - 0.8_f64).abs();
                assert!(
                    diff < 1e-9,
                    "Expected fraction 0.8, got {}",
                    pct.as_fraction()
                );
            }
            other => panic!("Expected Percentage, got {:?}", other),
        }
    }

    /// `1em` → `Percentage::new(1.0)` (100 % of parent, or × 1.0).
    #[test]
    fn test_parse_single_value_1em_as_percentage() {
        let val = parse_single_value("1em").expect("test: parse 1em");
        match val {
            PropertyValue::Percentage(pct) => {
                let diff = (pct.as_fraction() - 1.0_f64).abs();
                assert!(
                    diff < 1e-9,
                    "Expected fraction 1.0, got {}",
                    pct.as_fraction()
                );
            }
            other => panic!("Expected Percentage, got {:?}", other),
        }
    }

    /// `2em` → `Percentage::new(2.0)`.
    #[test]
    fn test_parse_single_value_2em_as_percentage() {
        let val = parse_single_value("2em").expect("test: parse 2em");
        match val {
            PropertyValue::Percentage(pct) => {
                let diff = (pct.as_fraction() - 2.0_f64).abs();
                assert!(
                    diff < 1e-9,
                    "Expected fraction 2.0, got {}",
                    pct.as_fraction()
                );
            }
            other => panic!("Expected Percentage, got {:?}", other),
        }
    }

    /// CSS `%` values still parse as Percentage (unrelated to em).
    #[test]
    fn test_parse_single_value_css_percentage() {
        let val = parse_single_value("50%").expect("test: parse 50%");
        match val {
            PropertyValue::Percentage(pct) => {
                // 50% → Percentage::from_percent(50) → fraction = 0.5
                let diff = (pct.as_fraction() - 0.5_f64).abs();
                assert!(
                    diff < 1e-9,
                    "Expected fraction 0.5, got {}",
                    pct.as_fraction()
                );
            }
            other => panic!("Expected Percentage, got {:?}", other),
        }
    }

    // ── parse_property_value: em routed through font-size property ID ────────

    /// `font-size="1.5em"` → `PropertyValue::Percentage(Percentage::new(1.5))`.
    /// This is the end-to-end parser path that triggers the bug when consumed
    /// by `extract_font_size` without a Percentage arm.
    #[test]
    fn test_parse_property_value_font_size_1_5em() {
        let val = parse_property_value(PropertyId::FontSize, "1.5em")
            .expect("test: parse font-size=1.5em");
        match val {
            PropertyValue::Percentage(pct) => {
                let diff = (pct.as_fraction() - 1.5_f64).abs();
                assert!(
                    diff < 1e-9,
                    "Expected fraction 1.5, got {}",
                    pct.as_fraction()
                );
            }
            other => panic!("Expected Percentage, got {:?}", other),
        }
    }

    /// `font-size="0.8em"` → `PropertyValue::Percentage(Percentage::new(0.8))`.
    #[test]
    fn test_parse_property_value_font_size_0_8em() {
        let val = parse_property_value(PropertyId::FontSize, "0.8em")
            .expect("test: parse font-size=0.8em");
        match val {
            PropertyValue::Percentage(pct) => {
                let diff = (pct.as_fraction() - 0.8_f64).abs();
                assert!(
                    diff < 1e-9,
                    "Expected fraction 0.8, got {}",
                    pct.as_fraction()
                );
            }
            other => panic!("Expected Percentage, got {:?}", other),
        }
    }

    /// `font-size="12pt"` → still a Length (not a Percentage).
    #[test]
    fn test_parse_property_value_font_size_12pt_is_length() {
        let val =
            parse_property_value(PropertyId::FontSize, "12pt").expect("test: parse font-size=12pt");
        assert!(
            val.as_length().is_some(),
            "Expected Length for 12pt, got {:?}",
            val
        );
        let len = val.as_length().expect("test: length");
        let diff = (len.to_pt() - 12.0_f64).abs();
        assert!(diff < 0.001, "Expected 12pt, got {}pt", len.to_pt());
    }

    /// Ensure the Percentage encoding for em preserves the multiplier value
    /// so downstream resolution `pct.of(parent)` gives the correct result.
    #[test]
    fn test_em_percentage_of_parent_resolves_correctly() {
        use fop_types::Length;

        let val = parse_single_value("1.5em").expect("test: parse 1.5em");
        let pct = val.as_percentage().expect("test: as_percentage");

        let parent_size = Length::from_pt(10.0);
        let resolved = pct.of(parent_size);
        let diff = (resolved.to_pt() - 15.0_f64).abs();
        assert!(
            diff < 0.001,
            "1.5em × 10pt should resolve to 15pt, got {}pt",
            resolved.to_pt()
        );
    }

    /// 0.8em × 10pt = 8pt.
    #[test]
    fn test_em_0_8_of_10pt_resolves_to_8pt() {
        use fop_types::Length;

        let val = parse_single_value("0.8em").expect("test: parse 0.8em");
        let pct = val.as_percentage().expect("test: as_percentage");

        let parent_size = Length::from_pt(10.0);
        let resolved = pct.of(parent_size);
        let diff = (resolved.to_pt() - 8.0_f64).abs();
        assert!(
            diff < 0.001,
            "0.8em × 10pt should resolve to 8pt, got {}pt",
            resolved.to_pt()
        );
    }

    // ── em does NOT produce a Length (regression guard) ──────────────────────

    /// Verifies that em values are NOT stored as a fixed Length in the parser.
    /// They must remain Percentage so that layout-time resolution is accurate.
    #[test]
    fn test_em_is_not_stored_as_length() {
        let val = parse_single_value("1.5em").expect("test: parse 1.5em");
        assert!(
            val.as_length().is_none(),
            "em must NOT be stored as Length (would bake in wrong 12pt default)"
        );
    }

    // The Percentage type is used in assertions above; suppress unused-import lint.
    #[allow(dead_code)]
    fn _use_percentage(_: Percentage) {}
}
