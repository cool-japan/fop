//! How many curves the reader makes for circles and arcs
//!
//! Their number grows with the radius, without end: one circle can become millions of
//! curves, and with an infinite radius the memory does not suffice. All lengths are
//! logarithms with the base 2 here, so that no product of units is too large.

use super::css::{self, Rules};
use usvg::roxmltree::{Document, Node};

/// So many curves count as one more element.
const CURVES: f64 = 8.0;

/// More than the largest number the reader knows
const ENDLESS: f64 = 128.0;

/// What relative units can become in a document
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Units {
    /// The largest side of a viewport or a view box
    view: f64,
    /// The largest size of a font
    font: f64,
}

/// The number at the start of a text, without its sign, and the rest
pub(super) fn number(text: &str) -> Option<(f64, &str)> {
    let bytes = text.as_bytes();
    let digits = |mut at: usize| {
        while bytes.get(at).is_some_and(u8::is_ascii_digit) {
            at += 1;
        }
        at
    };
    let is_sign = |at: usize| matches!(bytes.get(at), Some(b'+' | b'-'));
    let start = usize::from(is_sign(0));
    let mut end = digits(start);
    if bytes.get(end) == Some(&b'.') {
        end = digits(end + 1);
    }
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let exponent = end + 1 + usize::from(is_sign(end + 1));
        let after = digits(exponent);
        // Otherwise it begins a unit.
        if after > exponent {
            end = after;
        }
    }
    let value: f64 = text.get(start..end)?.parse().ok()?;
    Some((value, text.get(end..)?))
}

fn numbers(mut text: &str) -> impl Iterator<Item = f64> + '_ {
    std::iter::from_fn(move || loop {
        if let Some((value, rest)) = number(text) {
            text = rest;
            return Some(value);
        }
        let mut letters = text.chars();
        letters.next()?;
        text = letters.as_str();
    })
}

fn logarithm(value: f64) -> f64 {
    value.max(1.0).log2().min(ENDLESS)
}

/// The absolute units are at most an inch, which is 96 pixels.
fn absolute(value: f64, unit: &str) -> f64 {
    let is_pixel = unit.is_empty() || unit.starts_with("px");
    logarithm(if is_pixel { value } else { value * 96.0 })
}

impl Units {
    pub fn of(document: &Document<'_>, rules: &Rules<'_>, max_depth: u64) -> Self {
        // Viewports without a size are as large as the default of the reader.
        let mut units = Self {
            view: logarithm(100.0),
            font: 0.0,
        };
        let (mut largest, mut factors) = (logarithm(12.0), 0.0);
        let mut font = |value: &str, times: f64| {
            for part in value.split_whitespace() {
                match number(part) {
                    Some((value, unit)) if unit.starts_with("em") || unit.starts_with("ex") => {
                        factors += logarithm(value) * times;
                    }
                    Some((value, unit)) if unit.starts_with('%') => {
                        factors += logarithm(value / 100.0) * times;
                    }
                    Some((value, unit)) => largest = absolute(value, unit).max(largest),
                    // A name such as "xx-large" is at most 1.2 * 1.2 * 1.2.
                    None if part.contains("large") => factors += 0.8 * times,
                    None => {}
                }
            }
        };
        for value in in_style(rules.declarations()) {
            // The rule can apply to each level.
            font(value, max_depth as f64);
        }
        for node in document.descendants() {
            for attribute in node.attributes() {
                let value = attribute.value();
                match attribute.name() {
                    "font-size" | "font" => font(value, 1.0),
                    "style" => {
                        for value in in_style(css::declarations(value)) {
                            font(value, 1.0);
                        }
                    }
                    "viewBox" => {
                        let largest = numbers(value).fold(0.0, f64::max);
                        units.view = logarithm(largest).max(units.view);
                    }
                    "width" | "height" => {
                        let (value, unit) = number(value.trim()).unwrap_or_default();
                        if !unit.starts_with(['e', '%']) {
                            units.view = absolute(value, unit).max(units.view);
                        }
                    }
                    _ => {}
                }
            }
        }
        units.font = largest + factors;
        // A viewport can have a size in relative units, too: at each level a part of the
        // one around it, or a multiple of the font size.
        let sides = document.descendants().flat_map(|node| {
            ["width", "height"]
                .into_iter()
                .filter_map(move |name| node.attribute(name))
        });
        let (mut parts, mut letters) = (0.0, 0.0);
        for side in sides {
            match number(side.trim()) {
                Some((value, unit)) if unit.starts_with('%') => parts += logarithm(value / 100.0),
                Some((value, unit)) if unit.starts_with('e') => {
                    letters = logarithm(value).max(letters);
                }
                _ => {}
            }
        }
        units.view = units.view.max(letters + units.font) + parts;
        units
    }

    fn length(self, value: &str) -> f64 {
        match number(value.trim()) {
            None => 0.0,
            Some((value, unit)) if unit.starts_with('e') => logarithm(value) + self.font,
            Some((value, unit)) if unit.starts_with('%') => logarithm(value / 100.0) + self.view,
            Some((value, unit)) => absolute(value, unit),
        }
    }

    /// The curves of this shape as a number of elements
    pub fn cost(self, node: Node<'_, '_>) -> u64 {
        let largest = |names: [&str; 2]| {
            let lengths = names.into_iter().filter_map(|name| node.attribute(name));
            lengths.map(|value| self.length(value)).fold(0.0, f64::max)
        };
        let all = match node.tag_name().name() {
            "circle" => curves(largest(["r", "r"])),
            "ellipse" => curves(largest(["rx", "ry"])),
            // Corners are not larger than the rectangle.
            "rect" if node.has_attribute("rx") || node.has_attribute("ry") => {
                curves(largest(["width", "height"]))
            }
            "path" => node.attribute("d").map_or(0.0, in_path),
            _ => 0.0,
        };
        (all / CURVES) as u64
    }
}

/// The curves for a circle (kurbo, `Arc::append_iter` with a tolerance of 0.1)
fn curves(radius: f64) -> f64 {
    ((radius + 11.163_f64.log2()) / 6.0).exp2().max(4.0)
}

/// The curves for the arcs of a path
fn in_path(data: &str) -> f64 {
    let mut arcs = 0;
    for (at, _) in data.match_indices(['a', 'A']) {
        let run = data.get(at + 1..).unwrap_or_default();
        let is_command = |c: char| c.is_ascii_alphabetic() && !matches!(c, 'e' | 'E');
        let length = run.find(is_command).unwrap_or(run.len());
        // No arc is shorter than "1 1 0 001 1".
        arcs += length / 10 + 1;
    }
    if arcs == 0 {
        return 0.0;
    }
    // An arc whose ends are too far from each other gets a larger radius, and relative
    // coordinates add up.
    let (count, largest) = numbers(data).fold((0.0, 0.0_f64), |(count, largest), value| {
        (count + 1.0, largest.max(value))
    });
    arcs as f64 * curves(logarithm(largest) + logarithm(count))
}

/// The values for the size of a font
fn in_style<'s>(style: impl Iterator<Item = (&'s str, &'s str)>) -> impl Iterator<Item = &'s str> {
    style
        .filter(|(name, _)| matches!(*name, "font-size" | "font"))
        .map(|(_, value)| value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cost(content: &str) -> u64 {
        let document = Document::parse(content).expect("test: XML");
        let texts = css::sheets(&document);
        let (rules, _) = Rules::read(&texts, 1000).expect("test: small");
        let units = Units::of(&document, &rules, 100);
        document.descendants().map(|node| units.cost(node)).sum()
    }

    #[test]
    fn numbers_end_before_their_units() {
        assert_eq!(number("-1.5e3em"), Some((1500.0, "em")));
        assert_eq!(number("2em"), Some((2.0, "em")));
        assert_eq!(number(".5%"), Some((0.5, "%")));
        assert_eq!(number("em"), None);
        let found: Vec<f64> = numbers("M1-2.5.5a3,4e2").collect();
        assert_eq!(found, [1.0, 2.5, 0.5, 3.0, 400.0]);
    }

    /// (11.163 * 2^r)^(1/6) curves: with a radius of 1e38 there are 3.22 million.
    #[test]
    fn large_circles_are_many_curves() {
        assert_eq!(cost(r#"<circle r="1000"/>"#), 0);
        let expected = (11.163e38_f64).powf(1.0 / 6.0) / 8.0;
        for shape in [
            r#"<circle r="1e38"/>"#,
            r#"<ellipse rx="1" ry="1e38"/>"#,
            r#"<svg viewBox="0 0 1 1e38"><circle r="100%"/></svg>"#,
            r#"<g font-size="1e19"><circle r="1em" font-size="1e19em"/></g>"#,
            r#"<g style="font-size:1e38"><circle r="1em"/></g>"#,
            r#"<g style="/*;*/font-size:1e38"><circle r="1em"/></g>"#,
            r#"<svg width="1e38" height="1"><circle r="100%"/></svg>"#,
        ] {
            let found = cost(shape) as f64;
            assert!((found / expected - 1.0).abs() < 0.01, "{shape}: {found}");
        }
        assert!(cost(r#"<circle r="1e999"/>"#) > super::super::MAX_ELEMENTS);
        assert!(cost(r#"<path d="M0 0a1 1 0 0 1 1e38 0"/>"#) as f64 >= expected.floor());
        assert_eq!(cost(r#"<rect width="9" height="9" rx="1e38"/>"#), 0);
        assert_eq!(cost(r#"<path d="M0 0L1e38 0"/>"#), 0);
    }

    /// 40 arcs of a length of at most 40 * 7 * 5 are 3 to 5 curves each.
    #[test]
    fn ordinary_shapes_cost_nearly_nothing() {
        let icon = format!(r#"<path d="M0 0{}"/>"#, "a5 5 0 0 1 5 5".repeat(40));
        assert!(cost(&icon) < 80, "{}", cost(&icon));
        let style = "<svg><style>g { font-size: 1.2em }</style><circle r='1em'/></svg>";
        assert!(cost(style) < 200, "{}", cost(style));
    }
}
