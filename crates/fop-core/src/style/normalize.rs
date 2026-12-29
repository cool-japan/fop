//! Attribute values, before and after the property engine evaluates them
//!
//! Before: Apache FOP and the stylesheets written for it accept some values that
//! XSL-FO does not have. [`normalize`] rewrites them. After: [`check`] finds
//! computed values that a property does not allow.

use super::convert::ALPHA_PROFILE;
use super::gradient;
use super::keyword::{FontStretch, Keyword};
use fop_types::Color;
use oxixml_fo::property::shorthand::expansion_targets;
use oxixml_fo::property::{forms, Measure, PropertyId as P, PropertyKey, PropertySpec, Value};
use std::borrow::Cow;

/// Tables are laid out on a grid, so its size has to be bounded.
pub(super) const MAX_COUNT: u32 = 10_000;

/// The property engine evaluates `a + b + c` by recursion, one level for each
/// operator, so their number has to be bounded.
const MAX_OPERATORS: usize = 500;

/// The largest length that [`fop_types::Length`] can represent, in points
const MAX_LENGTH: f64 = i32::MAX as f64 / 1000.0;

/// The values of `font` that are not made of font properties (XSL-FO 1.1
/// section 7.31.13)
const SYSTEM_FONTS: [&str; 6] = [
    "caption",
    "icon",
    "menu",
    "message-box",
    "small-caption",
    "status-bar",
];

/// The units of lengths
const UNITS: [&str; 7] = ["cm", "mm", "in", "pt", "pc", "px", "em"];

/// Why a value cannot be used
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Rejection {
    /// Not a value of the property, with the reason
    Invalid(String),
    /// Legal, but not implemented
    Unsupported,
}

fn invalid<T>(reason: impl Into<String>) -> Result<T, Rejection> {
    Err(Rejection::Invalid(reason.into()))
}

/// A value the property engine understands
#[derive(Debug)]
pub(super) struct Normalized<'v> {
    pub(super) value: Cow<'v, str>,
    /// Numbers without a unit where a length is needed; they are taken as pixels
    pub(super) unitless: Vec<&'v str>,
}

/// The angles that `reference-orientation` can have (7.21.3)
const ANGLES: [f64; 7] = [0.0, 90.0, 180.0, 270.0, -90.0, -180.0, -270.0];

/// Rewrites the value of an attribute for the property engine.
///
/// `parent_stretch` is the `font-stretch` of the parent.
pub(super) fn normalize<'v>(
    key: PropertyKey,
    value: &'v str,
    parent_stretch: FontStretch,
) -> Result<Normalized<'v>, Rejection> {
    let spec = key.id.spec();
    let trimmed = value.trim();
    let plain = |value| {
        Ok(Normalized {
            value,
            unitless: Vec::new(),
        })
    };
    if trimmed.is_empty() {
        // A space is a character.
        if spec.accepts(forms::CHARACTER) && !value.is_empty() {
            return plain(Cow::Borrowed(value));
        }
        return invalid("the value is empty");
    }
    if trimmed == "inherit" {
        return plain(Cow::Borrowed(trimmed));
    }
    // Neither function has access to a system. The names that `font` has for
    // system fonts stand alone.
    let is_system_font = key.id == P::Font && SYSTEM_FONTS.contains(&trimmed);
    if is_system_font || trimmed.contains("system-color(") || trimmed.contains("system-font(") {
        return Err(Rejection::Unsupported);
    }
    if operators(trimmed) > MAX_OPERATORS {
        return invalid(format!(
            "the expression has more than {MAX_OPERATORS} operators"
        ));
    }
    match key.id {
        // Stylesheets write 0 to allow a break anywhere, which asks for no more
        // than the least number of lines there is: one.
        P::Orphans | P::Widows if trimmed == "0" => return plain(Cow::Borrowed("1")),
        // Sections 7.16.9 and 7.16.10: in every writing mode
        P::TextAlign | P::TextAlignLast if trimmed == "left" => {
            return plain(Cow::Borrowed("start"));
        }
        P::TextAlign | P::TextAlignLast if trimmed == "right" => {
            return plain(Cow::Borrowed("end"));
        }
        P::ReferenceOrientation
            if (trimmed.parse::<f64>()).is_ok_and(|angle| !ANGLES.contains(&angle)) =>
        {
            return invalid("use one of: 0, 90, 180, 270, -90, -180, -270");
        }
        P::FontStretch if matches!(trimmed, "wider" | "narrower") => {
            let stretch = parent_stretch.step(trimmed == "wider");
            return plain(Cow::Borrowed(stretch.as_str()));
        }
        // XSL-FO 1.1 section 7.16.9: any other string has to be quoted.
        P::TextAlign
            if !trimmed.starts_with(['"', '\''])
                && !trimmed.contains('(')
                && !spec.accepts_keyword(trimmed) =>
        {
            return invalid(use_one_of(spec));
        }
        P::Format => return plain(string(trimmed)),
        _ => {}
    }

    let mut rewriter = Rewriter {
        spec,
        key,
        is_expression: false,
        unitless: Vec::new(),
    };
    if key.id == P::TextShadow && trimmed != "none" && !trimmed.starts_with("from-") {
        let value = Cow::Owned(rewriter.shadows(trimmed)?);
        let unitless = rewriter.unitless;
        return Ok(Normalized { value, unitless });
    }
    let tokens = tokenize(trimmed);
    // Only a shorthand has a list of lengths. Any other property has one value, so that its
    // parts are those of an expression, such as `22pt -2pt` (XSL-FO 1.1, 5.9). [`check`]
    // looks at the result.
    rewriter.is_expression = tokens.len() > 1 && !key.id.is_shorthand();
    let mut rewritten = String::new();
    let mut end = 0;
    for (index, &(start, token)) in tokens.iter().enumerate() {
        let neighbor = |index: Option<usize>| index.and_then(|index| tokens.get(index));
        let is_number = token.parse::<f64>().is_ok();
        if let Some((_, unit)) = neighbor(Some(index + 1)).filter(|_| is_number) {
            if UNITS.contains(unit) {
                return invalid(format!("write '{token}{unit}' without a space"));
            }
        }
        let is_operand = neighbor(index.checked_sub(1)).is_some_and(|(_, t)| ends_open(t))
            || neighbor(Some(index + 1)).is_some_and(|(_, t)| continues(t));
        if is_operand && is_number {
            // The operators decide what a number in an expression means.
            continue;
        }
        if let Cow::Owned(replacement) = rewriter.token(token)? {
            rewritten.push_str(&trimmed[end..start]);
            rewritten.push_str(&replacement);
            end = start + token.len();
        }
    }
    let unitless = rewriter.unitless;
    let value = if end == 0 {
        Cow::Borrowed(trimmed)
    } else {
        rewritten.push_str(&trimmed[end..]);
        Cow::Owned(rewritten)
    };
    Ok(Normalized { value, unitless })
}

/// Quotes a string unless it is an expression.
///
/// `001` and `(i)` are formats of page numbers, but expressions with other results. XSL-FO
/// 1.1 section 5.11 lets the value stand for itself in this case.
fn string(value: &str) -> Cow<'_, str> {
    let is_expression = value.starts_with(['"', '\''])
        || ["from-", "inherited-property-value("]
            .iter()
            .any(|function| value.starts_with(function) && value.ends_with(')'));
    let quote = ['\'', '"']
        .into_iter()
        .find(|quote| !value.contains(*quote));
    match quote {
        Some(quote) if !is_expression => Cow::Owned(format!("{quote}{value}{quote}")),
        _ => Cow::Borrowed(value),
    }
}

/// How many operators a value has at most; those in strings and URIs are none.
fn operators(value: &str) -> usize {
    let mut count = 0;
    let mut end = None;
    for (index, character) in value.char_indices() {
        match end {
            Some(delimiter) if character == delimiter => end = None,
            Some(_) => {}
            None => match character {
                '"' | '\'' => end = Some(character),
                '(' if value[..index].ends_with("url") => end = Some(')'),
                '+' | '-' | '*' | '/' => count += 1,
                'v' if value[..index].ends_with("di") => count += 1,
                'd' if value[..index].ends_with("mo") => count += 1,
                _ => {}
            },
        }
    }
    count
}

/// Whether the part of a value after this one belongs to the same expression.
fn ends_open(token: &str) -> bool {
    token.ends_with(['*', '+', '-']) || matches!(token, "div" | "mod")
}

/// Whether the part of a value before this one belongs to the same expression.
fn continues(token: &str) -> bool {
    token.starts_with(['*', '+']) || matches!(token, "-" | "div" | "mod")
}

struct Rewriter<'s, 'v> {
    spec: &'s PropertySpec,
    key: PropertyKey,
    /// Whether the tokens are parts of one expression and not a list of values
    is_expression: bool,
    unitless: Vec<&'v str>,
}

impl<'v> Rewriter<'_, 'v> {
    /// Rewrites one of the parts of a value that white space separates.
    fn token(&mut self, token: &'v str) -> Result<Cow<'v, str>, Rejection> {
        let spec = self.spec;
        if token.contains("gradient(") && spec.accepts(forms::URI) {
            if gradient::parse(token).is_none() {
                return invalid(format!("'{token}' is not a gradient"));
            }
            return Ok(Cow::Owned(format!("url(\"{token}\")")));
        }
        if spec.accepts(forms::COLOR) {
            if let Some(color) = extended_color(token) {
                return Ok(Cow::Owned(color));
            }
        }
        // `font` has a grammar of its own, where a number is a weight.
        if !spec.accepts(forms::LENGTH) || self.key.component == Some("precedence") {
            return Ok(Cow::Borrowed(token));
        }

        let number = token.parse::<f64>().ok().filter(|n| n.is_finite());
        let takes_numbers = spec.accepts(forms::NUMBER | forms::INTEGER);
        if let Some(number) = number.filter(|n| *n != 0.0 && !takes_numbers) {
            self.not_negative(token)?;
            self.unitless.push(token);
            return Ok(Cow::Owned(format!("{number}px")));
        }
        self.not_negative(token)?;
        if token.starts_with(['"', '\'']) || token.starts_with("url(") {
            return Ok(Cow::Borrowed(token));
        }
        let mut value = Cow::Borrowed(token);
        if value.contains("calc(") {
            // `calc()` is not part of XSL-FO, whose expressions need no
            // function and have `div` instead of a slash.
            value = Cow::Owned(value.replace("calc(", "(").replace('/', " div "));
        }
        if let Some(replaced) = replace_ex(&value) {
            value = Cow::Owned(replaced);
        }
        Ok(value)
    }

    /// Writes shadows, `red 1pt 2pt, blue 3pt 4pt 5pt`, as the flat list that the
    /// engine can read: for each shadow the color, if it has one, and always
    /// three lengths.
    fn shadows(&mut self, value: &'v str) -> Result<String, Rejection> {
        let mut parts: Vec<Cow<'v, str>> = Vec::new();
        for shadow in split_at_commas(value) {
            let tokens = tokenize(shadow);
            let is_color = |token: &str| token.contains("rgb") || Color::parse(token).is_some();
            let (colors, lengths): (Vec<_>, Vec<_>) =
                tokens.iter().partition(|(_, token)| is_color(token));
            let is_first_or_last = colors
                .iter()
                .all(|color| tokens.first() == Some(color) || tokens.last() == Some(color));
            if colors.len() > 1 || !is_first_or_last || !(2..=3).contains(&lengths.len()) {
                return invalid(format!(
                    "'{}' is not a shadow, which has a color and two or three lengths",
                    shadow.trim()
                ));
            }
            for (_, token) in colors.into_iter().chain(lengths.iter().copied()) {
                parts.push(self.token(token)?);
            }
            if lengths.len() == 2 {
                parts.push(Cow::Borrowed("0pt"));
            }
        }
        Ok(parts.join(", "))
    }

    /// Rejects a literal below zero, in case the property needs a positive one.
    fn not_negative(&self, token: &str) -> Result<(), Rejection> {
        let is_literal = token.strip_prefix('-').is_some_and(|rest| {
            rest.starts_with(|c: char| c.is_ascii_digit() || c == '.')
                && !rest.contains(['+', '-', '*', '('])
        });
        let id = self.key.id;
        if is_literal && !self.is_expression && targets(&id).iter().any(|id| !allows_negative(*id))
        {
            return invalid("the length must not be negative");
        }
        Ok(())
    }
}

/// The properties that an attribute sets.
pub(super) fn targets(id: &P) -> &[P] {
    if id.is_shorthand() {
        expansion_targets(*id)
    } else {
        std::slice::from_ref(id)
    }
}

/// Rewrites colors that XSL-FO does not have: names in capital letters, colors
/// with an alpha value, and `fop-rgb-icc()`.
fn extended_color(token: &str) -> Option<String> {
    let has_alpha = token.starts_with('#') && matches!(token.len(), 5 | 9)
        || token.starts_with("rgb(")
        || token.starts_with("rgba(");
    let is_capitalized = token.contains(|c: char| c.is_ascii_uppercase())
        && token.chars().all(|c| c.is_ascii_alphabetic());
    if !has_alpha && !is_capitalized && !token.starts_with("fop-rgb-icc(") {
        return None;
    }
    let color = Color::parse(token)?;
    if color.is_opaque() {
        // The engine reads `rgb()` itself, with expressions as arguments.
        return (!token.starts_with("rgb(")).then(|| color.to_hex());
    }
    let Color { r, g, b, a } = color;
    Some(format!("rgb-icc({r}, {g}, {b}, {ALPHA_PROFILE}, {a})"))
}

/// Replaces lengths in `ex` by half as many `em`, which is what CSS suggests if
/// the height of an x is not known.
fn replace_ex(value: &str) -> Option<String> {
    let is_number = |c: char| c.is_ascii_digit() || c == '.';
    let mut result = String::new();
    let mut rest = value;
    while let Some(unit) = rest.find("ex") {
        let (before, after) = rest.split_at(unit);
        let after = &after[2..];
        let number = &before[before.trim_end_matches(is_number).len()..];
        let is_unit = !after.starts_with(|c: char| c.is_alphanumeric() || matches!(c, '-' | '_'));
        match number.parse::<f64>() {
            Ok(ex) if is_unit => {
                result.push_str(&before[..before.len() - number.len()]);
                result.push_str(&format!("{}em", ex * 0.5));
            }
            _ => {
                result.push_str(before);
                result.push_str("ex");
            }
        }
        rest = after;
    }
    (!result.is_empty()).then(|| result + rest)
}

/// Splits a value at commas outside of parentheses.
fn split_at_commas(value: &str) -> impl Iterator<Item = &str> {
    let mut depth = 0_i32;
    value.split(move |c| {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        c == ',' && depth == 0
    })
}

/// Splits a value at white space outside of parentheses and quotes. Gives the
/// offset and the text of each part.
pub(super) fn tokenize(value: &str) -> Vec<(usize, &str)> {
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
                    tokens.push((start, &value[start..position]));
                }
                continue;
            }
            _ => {}
        }
        start.get_or_insert(position);
    }
    tokens.extend(start.map(|start| (start, &value[start..])));
    tokens
}

/// Whether a property takes values below zero.
fn allows_negative(id: P) -> bool {
    !matches!(
        id,
        P::BlockProgressionDimension
            | P::BorderAfterWidth
            | P::BorderBeforeWidth
            | P::BorderBottomWidth
            | P::BorderEndWidth
            | P::BorderLeftWidth
            | P::BorderRightWidth
            | P::BorderSeparation
            | P::BorderStartWidth
            | P::BorderTopWidth
            | P::ChangeBarWidth
            | P::ColumnGap
            | P::ColumnWidth
            | P::ContentHeight
            | P::ContentWidth
            | P::Extent
            | P::FontSize
            | P::FontSizeAdjust
            | P::Height
            | P::InlineProgressionDimension
            | P::LeaderLength
            | P::LeaderPatternWidth
            | P::LineHeight
            | P::MaxHeight
            | P::MaxWidth
            | P::MinHeight
            | P::MinWidth
            | P::Orphans
            | P::PaddingAfter
            | P::PaddingBefore
            | P::PaddingBottom
            | P::PaddingEnd
            | P::PaddingLeft
            | P::PaddingRight
            | P::PaddingStart
            | P::PaddingTop
            | P::PageHeight
            | P::PageWidth
            | P::RuleThickness
            | P::Widows
            | P::Width
    )
}

const NOT_FINITE: &str = "the expression has no finite value";

/// Why a computed value is not one that the property can have, if so.
pub(super) fn check(id: P, value: &Value) -> Option<&'static str> {
    if let Value::Angle(number)
    | Value::ProportionalColumnWidth(number)
    | Value::ColumnWidth { share: number, .. } = value
    {
        if !number.is_finite() {
            return Some(NOT_FINITE);
        }
    }
    if let Some(number) = value.as_number() {
        if !number.is_finite() {
            return Some(NOT_FINITE);
        }
        let is_count = matches!(
            id,
            P::ColumnCount
                | P::ColumnNumber
                | P::NumberColumnsRepeated
                | P::NumberColumnsSpanned
                | P::NumberRowsSpanned
        );
        return if is_count && number > f64::from(MAX_COUNT) {
            Some("the maximum is 10000")
        } else if id == P::FontWeight && !(1.0..=1000.0).contains(&number) {
            Some("use a number from 100 to 900")
        } else if number < 0.0 && !allows_negative(id) {
            Some("the number must not be negative")
        } else {
            None
        };
    }
    let none = Measure::Auto;
    let measures = match value {
        Value::LengthConditional(value) => [value.length, none, none],
        Value::Space(value) => [value.minimum, value.optimum, value.maximum],
        Value::LengthRange(value) => [value.minimum, value.optimum, value.maximum],
        Value::LengthBpIp(value) => [
            value.block_progression_direction,
            value.inline_progression_direction,
            none,
        ],
        Value::ProportionalColumnWidth(share) | Value::ColumnWidth { share, .. }
            if *share < 0.0 =>
        {
            return Some("the length must not be negative");
        }
        value => [value.as_measure().unwrap_or(none), none, none],
    };
    for measure in measures {
        let (length, percent) = match measure {
            Measure::Auto => continue,
            Measure::Length(length) => (length.points(), 0.0),
            Measure::Percent(percent) => (0.0, percent),
            // Whether the sum is below zero is up to layout.
            Measure::Linear(sum) => {
                let length = sum.length.points();
                let percent = f64::from(sum.percent);
                if percent > 0.0 {
                    (length.max(0.0), percent)
                } else {
                    (length, percent)
                }
            }
            _ => return Some("this form of a length is not supported"),
        };
        let is_representable = length.abs() <= MAX_LENGTH && percent.is_finite();
        if !is_representable {
            return Some("the length is out of range");
        }
        if (length < 0.0 || percent < 0.0) && !allows_negative(id) {
            return Some("the length must not be negative");
        }
    }
    None
}

/// Puts a message of the property engine in the words of the other warnings.
pub(super) fn explain(id: P, message: &str) -> String {
    // These messages show the syntax tree of the engine.
    if message.ends_with(" is not a numeric") {
        return "a number or a length is needed".to_string();
    }
    if message.starts_with("expected a length, got ") {
        return "not a length".to_string();
    }
    if message.starts_with("expected an integer, got ") {
        return "not an integer".to_string();
    }
    if message.ends_with(" is not a colour") {
        return "not a color".to_string();
    }
    // The warning quotes the value already.
    let kinds = ["a length", "a percentage", "an integer", "an angle"];
    let is_kind = |kind: &&str| message.ends_with(&format!("` is not {kind}"));
    if let Some(kind) = kinds.into_iter().find(is_kind) {
        return format!("not {kind}");
    }
    if message.contains("% of ") && message.ends_with(" is not a value of this property") {
        return "a length cannot be used here".to_string();
    }
    let is_cut = ["trailing ", "unexpected ", "cannot negate "]
        .iter()
        .any(|start| message.starts_with(start))
        && !message.starts_with("unexpected character ");
    if is_cut || message.starts_with("expected `") && message.contains(", found ") {
        return "the expression is not complete, or goes on after its end".to_string();
    }
    if !message.contains("is not one of [") {
        return message.replace('`', "'");
    }
    let spec = id.spec();
    if spec.keywords.is_empty() || spec.accepts(forms::COLOR | forms::LENGTH) {
        let what = if spec.accepts(forms::COLOR) && !spec.accepts(forms::LENGTH) {
            "a color"
        } else if spec.accepts(forms::LENGTH) && !spec.accepts(forms::COLOR) {
            "a length"
        } else if spec.accepts(forms::NUMBER | forms::INTEGER) {
            "a number"
        } else {
            return message
                .split(" is not ")
                .next()
                .map(|word| format!("{} cannot be used here", word.replace('`', "'")))
                .unwrap_or_default();
        };
        return format!("not {what}");
    }
    use_one_of(spec)
}

fn use_one_of(spec: &PropertySpec) -> String {
    format!("use one of: {}", spec.keywords.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn normalized(name: &str, value: &str) -> Result<String, Rejection> {
        let key = PropertyKey::parse(name).expect("test: a property");
        normalize(key, value, FontStretch::Condensed).map(|n| n.value.into_owned())
    }

    #[test]
    fn values_of_xsl_fo_are_not_changed() {
        for (name, value) in [
            ("margin", "1pt 2mm 0 auto"),
            ("line-height", "1.2"),
            ("width", "3 * 4pt div 2 - 1pt"),
            ("font", "bold 12pt/1.5 \"Next Exit\", serif"),
            (
                "start-indent",
                "body-start() + 2 * from-parent('start-indent')",
            ),
            ("color", "rgb(10%, 20%, 30%)"),
            ("background", "url('calc(2ex).png') red"),
            ("space-before.precedence", "3"),
            ("font-family", "Vertex2ex"),
        ] {
            assert_eq!(normalized(name, value).as_deref(), Ok(value), "{name}");
        }
    }

    #[test]
    fn extensions_are_rewritten() {
        for (name, value, expected) in [
            ("margin", "8 0 2.5", "8px 0 2.5px"),
            ("text-indent", "3ex", "1.5em"),
            ("text-indent", "1pt+2ex", "1pt+1em"),
            ("width", "calc(100% - 20pt / 2)", "(100% - 20pt  div  2)"),
            ("color", "Navy", "#000080"),
            ("color", "#ff000080", "rgb-icc(255, 0, 0, fop-alpha, 128)"),
            (
                "border",
                "1pt solid rgba(0, 0, 255, 0.5)",
                "1pt solid rgb-icc(0, 0, 255, fop-alpha, 128)",
            ),
            ("font-stretch", "wider", "semi-condensed"),
            ("font-stretch", "narrower", "extra-condensed"),
            ("orphans", "0", "1"),
            ("text-shadow", "1pt 2pt", "1pt, 2pt, 0pt"),
            (
                "text-shadow",
                "rgb(1, 2, 3) 1pt 2pt,4 5pt 1ex Red",
                "rgb(1, 2, 3), 1pt, 2pt, 0pt, #FF0000, 4px, 5pt, 0.5em",
            ),
        ] {
            assert_eq!(normalized(name, value).as_deref(), Ok(expected), "{value}");
        }
    }

    #[test]
    fn formats_stand_for_themselves() {
        for (value, expected) in [
            ("1", "'1'"),
            ("001", "'001'"),
            ("(i)", "'(i)'"),
            ("- 1 -", "'- 1 -'"),
            ("1'", "\"1'\""),
            ("'(a)'", "'(a)'"),
            ("from-parent(format)", "from-parent(format)"),
            ("inherit", "inherit"),
        ] {
            assert_eq!(normalized("format", value).as_deref(), Ok(expected));
        }
    }

    /// The first message of each pair is from the property engine.
    #[test]
    fn messages_of_the_engine_are_explained() {
        let incomplete = "the expression is not complete, or goes on after its end";
        for (id, message, expected) in [
            (P::Color, "`redd` is not a colour", "not a color"),
            (P::Width, "expected a length, got `3`", "not a length"),
            (P::ColumnWidth, "`auto` is not a length", "not a length"),
            (P::ColumnNumber, "`x` is not an integer", "not an integer"),
            (P::Width, "expected `)`, found the end", incomplete),
            (P::Width, "unexpected `*`", incomplete),
            (
                P::Width,
                "unexpected character `;`",
                "unexpected character ';'",
            ),
            (
                P::PageBreakAfter,
                "expected auto, always, avoid, left or right",
                "expected auto, always, avoid, left or right",
            ),
            (
                P::Width,
                "`red` is not a length, and it is not one of [auto]",
                "not a length",
            ),
            (
                P::LineHeight,
                "`red` is not a length, and it is not one of [normal]",
                "not a length",
            ),
            (
                P::ColumnCount,
                "`4pt + 100% of InlineProgressionDimension` is not a value of this property",
                "a length cannot be used here",
            ),
        ] {
            assert_eq!(explain(id, message), expected, "{message}");
        }
    }

    #[test]
    fn long_expressions_do_not_exhaust_the_stack() {
        let sum = |terms: usize| format!("1pt{}", " + 1pt".repeat(terms - 1));
        assert_eq!(normalized("width", &sum(501)), Ok(sum(501)));
        let too_long = Err(Rejection::Invalid(
            "the expression has more than 500 operators".to_string(),
        ));
        assert_eq!(normalized("width", &sum(502)), too_long);
        for operator in ["-", "*", "/", "div", "mod"] {
            let value = format!("1{}", format!(" {operator} 1").repeat(100_000));
            assert_eq!(normalized("width", &format!("calc({value})")), too_long);
        }
        // The same characters in a URI are no operators.
        let uri = format!("url(data:image/png;base64,{})", "+/".repeat(2_000));
        assert_eq!(normalized("background-image", &uri), Ok(uri.clone()));
    }

    /// A minus needs white space before it, but not after it (XSL-FO 1.1, 5.9: a name can
    /// contain a `-`). In a list, it is a sign.
    #[test]
    fn a_minus_after_a_space_subtracts() {
        for name in ["font-size", "width", "padding-top", "border-top-width"] {
            for value in ["22pt -2pt", "-2pt + 22pt", "22pt + -2pt"] {
                assert_eq!(normalized(name, value).as_deref(), Ok(value), "{name}");
            }
        }
        assert_eq!(normalized("width", "22 -2").as_deref(), Ok("22px -2px"));
        for name in ["padding", "border-width"] {
            assert!(normalized(name, "22pt -2pt").is_err(), "{name}");
        }
    }

    #[test]
    fn numbers_read_as_pixels_are_listed() {
        let key = PropertyKey::whole(P::Padding);
        let padding = normalize(key, "0 4 1pt 6", FontStretch::Normal).expect("test: valid");
        assert_eq!(padding.unitless, ["4", "6"]);
    }

    #[test]
    fn invalid_values_are_rejected() {
        for (name, value, reason) in [
            ("border", "", "the value is empty"),
            ("padding", "1pt -2pt", "the length must not be negative"),
            ("font-size", "-3", "the length must not be negative"),
            (
                "background-image",
                "linear-gradient(red, nonsense)",
                "'linear-gradient(red, nonsense)' is not a gradient",
            ),
        ] {
            let expected = Err(Rejection::Invalid(reason.to_string()));
            assert_eq!(normalized(name, value), expected, "{name}={value}");
        }
        assert_eq!(
            normalized("color", "system-color('menu')"),
            Err(Rejection::Unsupported)
        );
        assert!(normalized("text-align", "middle").is_err());
        assert_eq!(normalized("text-align", "'.'").as_deref(), Ok("'.'"));
        assert_eq!(normalized("margin-left", "-3pt").as_deref(), Ok("-3pt"));
    }
}
