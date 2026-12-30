//! What of an SVG image is not right, so that the reader leaves it out or shows it otherwise
//!
//! The reader writes such things only to the log of the program, without the image that they
//! are in, and a program that converts documents does not see that. So the attributes are
//! looked at here with the rules of the reader, and each problem becomes an event. An image
//! can have a thousand of them; the first ones say what is wrong with it.

use super::css::{self, Rules};
use super::references;
use fop_types::Color;
use std::collections::HashMap;
use usvg::roxmltree::{Document, Node, NodeId};

/// Most problems of one image that are told apart
const MAX_PROBLEMS: usize = 20;

/// Characters of a value in a message
const EXCERPT: usize = 40;

const SVG: &str = "http://www.w3.org/2000/svg";

/// The problems in the order of the document
pub(in crate::paint::vector) fn problems(document: &Document<'_>) -> Vec<String> {
    let mut ids = HashMap::new();
    for node in document.descendants() {
        if let Some(id) = node.attribute("id") {
            ids.entry(id).or_insert(node);
        }
    }
    let mut finder = Finder {
        ids,
        found: Vec::new(),
        is_full: false,
    };
    let texts = css::sheets(document);
    // What this costs has been counted against the limit.
    if let Some((rules, _)) = Rules::read(&texts, u64::MAX) {
        for (name, value) in rules.declarations() {
            finder.property(&|| "a style sheet".to_string(), name, value);
        }
    }
    for node in document.descendants().filter(is_svg) {
        finder.element(node);
        if finder.is_full {
            break;
        }
    }
    if !finder.is_full {
        finder.circles(document.root_element());
    }
    finder.found
}

fn is_svg(node: &Node<'_, '_>) -> bool {
    node.is_element() && matches!(node.tag_name().namespace(), None | Some(SVG))
}

/// `href`, which counts more than `xlink:href` (SVG 2, 16.1.5)
fn href<'a>(node: Node<'a, '_>) -> Option<&'a str> {
    let all = || node.attributes().filter(|of| of.name() == "href");
    let plain = all().find(|of| of.namespace().is_none());
    plain.or_else(|| all().next()).map(|of| of.value().trim())
}

/// The element for messages, such as `the rect "door"`
fn label(node: Node<'_, '_>) -> String {
    let name = node.tag_name().name();
    match node.attribute("id") {
        Some(id) => format!("the {name} \"{}\"", excerpt(id)),
        None => {
            let line = node.document().text_pos_at(node.range().start).row;
            format!("the {name} in line {line}")
        }
    }
}

fn excerpt(value: &str) -> String {
    let value = value.trim();
    match value.char_indices().nth(EXCERPT) {
        Some((end, _)) => format!("{}...", &value[..end]),
        None => value.to_string(),
    }
}

struct Finder<'a, 'input> {
    ids: HashMap<&'a str, Node<'a, 'input>>,
    found: Vec<String>,
    is_full: bool,
}

impl<'a, 'input> Finder<'a, 'input> {
    fn add(&mut self, subject: &str, problem: &str) {
        if self.is_full {
            return;
        }
        let mut message = format!("{subject} in an SVG image {problem}");
        if self.found.contains(&message) {
            return;
        }
        if self.found.len() == MAX_PROBLEMS {
            self.is_full = true;
            message = "an SVG image has more problems of this kind".to_string();
        }
        self.found.push(message);
    }

    fn element(&mut self, node: Node<'a, 'input>) {
        // Animations are not shown, and their `fill` is no colour (SVG 1.1, 19.2.8).
        if matches!(
            node.tag_name().name(),
            "animate" | "animateColor" | "animateMotion" | "animateTransform" | "set"
        ) {
            return;
        }
        let subject = || label(node);
        for attribute in node.attributes() {
            let (name, value) = (attribute.name(), attribute.value());
            match (attribute.namespace(), name) {
                (None, "style") => {
                    for (name, value) in css::declarations(value) {
                        self.property(&subject, name, value);
                    }
                }
                (None, "gradientTransform" | "patternTransform") if !is_transform(value) => {
                    let problem = wrong_transform(value);
                    self.add(&subject(), &problem);
                }
                (None, _) => self.property(&subject, name, value),
                _ => {}
            }
        }
        match node.tag_name().name() {
            "rect" => self.box_of(node, true),
            "circle" => {
                let radius = Size::of(node, "r");
                self.radius(node, radius, "r");
            }
            "ellipse" => self.ellipse(node),
            "polyline" | "polygon" => match node.attribute("points").map(str::trim) {
                None => self.add(&label(node), "has no points and is left out"),
                Some(points) if !is_points(points) => self.add(
                    &label(node),
                    "has an error in its points; what follows the error is left out",
                ),
                Some(_) => {}
            },
            "path" if !node.attribute("d").is_none_or(is_path) => self.add(
                &label(node),
                "has an error in its path data; what follows the error is left out",
            ),
            "image" => {
                self.needs_href(node);
                self.box_of(node, false);
            }
            "feImage" => self.needs_href(node),
            "mask" | "pattern" | "filter" => self.box_of(node, false),
            "use" => {
                self.needs_href(node);
                self.link(node, |_| true);
            }
            "linearGradient" | "radialGradient" => self.link(node, |name| {
                matches!(name, "linearGradient" | "radialGradient")
            }),
            _ => {}
        }
        match node.tag_name().name() {
            "pattern" => self.link(node, |name| name == "pattern"),
            "filter" => {
                self.link(node, |name| name == "filter");
                for child in node.children().filter(is_svg) {
                    self.primitive(child);
                }
            }
            "clipPath" => {
                for child in node.children().filter(is_svg) {
                    let name = child.tag_name().name();
                    if matches!(name, "g" | "a" | "svg" | "image" | "switch" | "symbol") {
                        let problem = "is left out, because a clipPath can contain only shapes, \
                                       text and use";
                        self.add(&label(child), problem);
                    }
                }
            }
            _ => {}
        }
    }

    /// Width and height. 0 is no error, but shows nothing (SVG 1.1, 9.2 and 5.7).
    fn box_of(&mut self, node: Node<'a, 'input>, is_needed: bool) {
        for name in ["width", "height"] {
            let problem = match Size::of(node, name) {
                Size::Missing if is_needed => format!("has no {name} and is left out"),
                Size::Wrong(value) if is_needed => {
                    format!("is left out, because its {name} \"{value}\" is not a length")
                }
                Size::Wrong(value) => {
                    format!("has the {name} \"{value}\", which is not a length and is ignored")
                }
                Size::Negative => format!("is left out, because its {name} is negative"),
                Size::Missing | Size::Right => continue,
            };
            self.add(&label(node), &problem);
        }
    }

    fn radius(&mut self, node: Node<'a, 'input>, radius: Size, name: &str) {
        let problem = match radius {
            Size::Missing => format!("has no radius {name} and is left out"),
            Size::Wrong(value) => {
                format!("is left out, because its radius {name} \"{value}\" is not a length")
            }
            Size::Negative => format!("is left out, because its radius {name} is negative"),
            Size::Right => return,
        };
        self.add(&label(node), &problem);
    }

    /// An ellipse with one radius is a circle (SVG 2, 10.4).
    fn ellipse(&mut self, node: Node<'a, 'input>) {
        let radii = [Size::of(node, "rx"), Size::of(node, "ry")];
        if radii.contains(&Size::Right) {
            for (radius, name) in radii.into_iter().zip(["rx", "ry"]) {
                if matches!(radius, Size::Wrong(_) | Size::Negative) {
                    let problem = format!("has a wrong {name}; it is shown as a circle");
                    self.add(&label(node), &problem);
                }
            }
        } else {
            let [rx, ry] = radii;
            if rx == Size::Missing {
                self.radius(node, ry, "ry");
            } else {
                self.radius(node, rx, "rx");
            }
        }
    }

    fn needs_href(&mut self, node: Node<'a, 'input>) {
        let href = href(node).unwrap_or_default();
        if href.is_empty() {
            self.add(&label(node), "has no href and is left out");
        } else if href.get(..5) == Some("data:") && !is_data_uri(href) {
            let problem = "is left out, because its data: URI cannot be read";
            self.add(&label(node), problem);
        }
    }

    /// A reference to another element whose content counts here
    fn link(&mut self, node: Node<'a, 'input>, is_right: impl Fn(&str) -> bool) {
        let Some(id) = href(node).and_then(|href| href.strip_prefix('#')) else {
            return;
        };
        let problem = match self.ids.get(id) {
            None => format!(
                "refers to the unknown id \"{}\", so that something is missing",
                excerpt(id)
            ),
            Some(target) if !is_right(target.tag_name().name()) => format!(
                "refers to \"{}\", which is of another kind and is ignored",
                excerpt(id)
            ),
            Some(_) => return,
        };
        self.add(&label(node), &problem);
    }

    /// An element in a filter
    fn primitive(&mut self, node: Node<'a, 'input>) {
        let name = node.tag_name().name();
        match name {
            "feBlend"
            | "feColorMatrix"
            | "feComponentTransfer"
            | "feComposite"
            | "feConvolveMatrix"
            | "feDiffuseLighting"
            | "feDisplacementMap"
            | "feDropShadow"
            | "feFlood"
            | "feGaussianBlur"
            | "feImage"
            | "feMerge"
            | "feMorphology"
            | "feOffset"
            | "feSpecularLighting"
            | "feTile"
            | "feTurbulence" => {}
            // These have no effect in any case.
            "title" | "desc" | "metadata" | "script" | "style" | "animate" | "set"
            | "animateTransform" => return,
            _ => return self.add(&label(node), "is no part of a filter and is left out"),
        }
        let merged = node.children().filter(|of| of.has_tag_name("feMergeNode"));
        let merged = merged.filter_map(|of| of.attribute("in"));
        let own = ["in", "in2"].map(|name| node.attribute(name));
        for input in own.into_iter().flatten().chain(merged) {
            if matches!(
                input,
                "BackgroundImage" | "BackgroundAlpha" | "FillPaint" | "StrokePaint"
            ) {
                let problem =
                    format!("uses {input}, which is not supported; the source is used instead");
                self.add(&label(node), &problem);
            }
        }
    }

    /// An attribute, or a declaration of a style
    fn property(&mut self, subject: &dyn Fn() -> String, name: &str, value: &'a str) {
        let value = value.trim();
        let is_paint = matches!(name, "fill" | "stroke");
        match name {
            _ if value.is_empty() || value == "inherit" => {}
            "transform" if value != "none" && !is_transform(value) => {
                let problem = wrong_transform(value);
                self.add(&subject(), &problem);
            }
            "fill" | "stroke" | "color" | "stop-color" | "flood-color" | "lighting-color"
                if !(is_color(value) || is_paint && is_other_paint(value)) =>
            {
                let instead = match name {
                    "stroke" => "nothing is drawn with it",
                    "lighting-color" => "white is used instead",
                    _ => "black is used instead",
                };
                let problem = format!(
                    "has the {name} \"{}\", which is not a colour that can be read; {instead}",
                    excerpt(value)
                );
                self.add(&subject(), &problem);
            }
            "fill" | "stroke" | "clip-path" | "mask" | "filter" | "marker" | "marker-start"
            | "marker-mid" | "marker-end" => {
                let has_fallback = || value.split_once(')').is_some_and(|(_, of)| !of.is_empty());
                for id in references(value) {
                    let problem = match self.ids.get(id) {
                        None if is_paint && has_fallback() => continue,
                        None => format!(
                            "has a {name} with the unknown id \"{}\", which has no effect or \
                             hides it",
                            excerpt(id)
                        ),
                        Some(target) if is_paint && !is_paint_server(*target) => format!(
                            "has the {name} \"{}\", which is neither a gradient nor a pattern; \
                             nothing is drawn with it",
                            excerpt(id)
                        ),
                        Some(_) => continue,
                    };
                    self.add(&subject(), &problem);
                }
            }
            _ => {}
        }
    }

    /// Finds references that lead back to an element around them. The reader follows none of
    /// them. The search keeps its own stack, and looks at each element and reference once.
    fn circles(&mut self, root: Node<'a, 'input>) {
        let mut is_open: HashMap<NodeId, bool> = HashMap::from([(root.id(), true)]);
        let mut path = vec![(root, self.next(root))];
        while let Some((node, left)) = path.last_mut() {
            let node = *node;
            let Some((next, is_reference)) = left.pop() else {
                is_open.insert(node.id(), false);
                path.pop();
                continue;
            };
            match is_open.get(&next.id()) {
                Some(true) if is_reference => {
                    let problem = format!(
                        "refers to {}, which it is a part of; the reference is not followed",
                        label(next)
                    );
                    self.add(&label(node), &problem);
                }
                Some(_) => {}
                None => {
                    is_open.insert(next.id(), true);
                    let left = self.next(next);
                    path.push((next, left));
                }
            }
        }
    }

    /// The children of an element, and what it refers to
    fn next(&self, node: Node<'a, 'input>) -> Vec<(Node<'a, 'input>, bool)> {
        let children = node.children().filter(is_svg);
        let mut next: Vec<_> = children.map(|child| (child, false)).collect();
        let mut refer = |id: &str| next.extend(self.ids.get(id).map(|node| (*node, true)));
        for attribute in node.attributes() {
            let value = attribute.value();
            match attribute.name() {
                "style" => {
                    for (name, value) in css::declarations(value) {
                        if super::property(name).is_some() {
                            references(value).for_each(&mut refer);
                        }
                    }
                }
                name if super::property(name).is_some() => {
                    references(value).for_each(&mut refer);
                }
                _ => {}
            }
        }
        let has_content = matches!(
            node.tag_name().name(),
            "use" | "pattern" | "linearGradient" | "radialGradient" | "filter" | "feImage"
        );
        let id = href(node).and_then(|href| href.strip_prefix('#'));
        if let Some(id) = id.filter(|_| has_content) {
            refer(id);
        }
        next
    }
}

fn is_paint_server(node: Node<'_, '_>) -> bool {
    matches!(
        node.tag_name().name(),
        "linearGradient" | "radialGradient" | "pattern"
    )
}

fn wrong_transform(value: &str) -> String {
    format!(
        "has the transformation \"{}\", which cannot be read and is ignored",
        excerpt(value)
    )
}

/// What an attribute with a size says
#[derive(Debug, Clone, PartialEq, Eq)]
enum Size {
    Missing,
    Wrong(String),
    Negative,
    /// 0 is a size, too.
    Right,
}

impl Size {
    fn of(node: Node<'_, '_>, name: &str) -> Self {
        let value = node.attribute(name).map(str::trim);
        let Some(value) = value.filter(|value| !matches!(*value, "" | "auto")) else {
            return Self::Missing;
        };
        let mut reader = Reader(value);
        match reader.length() {
            Some(number) if number < 0.0 => Self::Negative,
            Some(_) if reader.0.is_empty() => Self::Right,
            _ => Self::Wrong(excerpt(value)),
        }
    }
}

/// Reads numbers as the grammars of SVG have them.
struct Reader<'a>(&'a str);

impl Reader<'_> {
    fn skip_spaces(&mut self) {
        self.0 = self.0.trim_start_matches([' ', '\t', '\n', '\r', '\x0c']);
    }

    fn take(&mut self, what: char) -> bool {
        let rest = self.0.strip_prefix(what);
        self.0 = rest.unwrap_or(self.0);
        rest.is_some()
    }

    /// White space with at most one comma
    fn separator(&mut self) {
        self.skip_spaces();
        self.take(',');
        self.skip_spaces();
    }

    fn number(&mut self) -> Option<f64> {
        self.skip_spaces();
        let bytes = self.0.as_bytes();
        let digits = |mut at: usize| {
            while bytes.get(at).is_some_and(u8::is_ascii_digit) {
                at += 1;
            }
            at
        };
        let start = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
        let mut end = digits(start);
        if bytes.get(end) == Some(&b'.') {
            end = digits(end + 1);
        }
        if matches!(bytes.get(end), Some(b'e' | b'E')) {
            let sign = usize::from(matches!(bytes.get(end + 1), Some(b'+' | b'-')));
            let last = digits(end + 1 + sign);
            // Otherwise it can be the unit `em`.
            if last > end + 1 + sign {
                end = last;
            }
        }
        let number: f64 = self.0.get(..end)?.parse().ok()?;
        self.0 = self.0.get(end..)?;
        Some(number).filter(|number| number.is_finite())
    }

    /// A number in a list
    fn item(&mut self) -> Option<f64> {
        let number = self.number()?;
        self.separator();
        Some(number)
    }

    /// 0 or 1, which needs nothing between it and the next number
    fn flag(&mut self) -> Option<f64> {
        self.skip_spaces();
        let value = if self.take('0') {
            0.0
        } else if self.take('1') {
            1.0
        } else {
            return None;
        };
        self.separator();
        Some(value)
    }

    fn length(&mut self) -> Option<f64> {
        let number = self.number()?;
        let units = ["em", "ex", "px", "in", "cm", "mm", "pt", "pc", "%"];
        let mut rests = units.iter().filter_map(|unit| self.0.strip_prefix(unit));
        if let Some(rest) = rests.next() {
            self.0 = rest;
        }
        Some(number)
    }
}

/// An odd number of values is an error (SVG 1.1, 9.7.1).
fn is_points(value: &str) -> bool {
    let mut reader = Reader(value);
    while !reader.0.is_empty() {
        if reader.item().is_none() || reader.item().is_none() {
            return false;
        }
    }
    true
}

/// SVG 1.1, 8.3.9
fn is_path(data: &str) -> bool {
    let mut reader = Reader(data);
    let mut command = None;
    loop {
        reader.skip_spaces();
        let Some(first) = reader.0.chars().next() else {
            return true;
        };
        if first.is_ascii_alphabetic() {
            // The first one is a "moveto".
            if command.is_none() && !matches!(first, 'M' | 'm') {
                return false;
            }
            command = Some(first.to_ascii_lowercase());
            reader.take(first);
            if command == Some('z') {
                continue;
            }
        }
        let count = match command {
            Some('m' | 'l' | 't') => 2,
            Some('h' | 'v') => 1,
            Some('c') => 6,
            Some('s' | 'q') => 4,
            Some('a') => {
                let is_right = (0..3).all(|_| reader.item().is_some())
                    && (0..2).all(|_| reader.flag().is_some());
                if !is_right {
                    return false;
                }
                2
            }
            // No numbers belong to "closepath", nor to an unknown letter.
            _ => return false,
        };
        if !(0..count).all(|_| reader.item().is_some()) {
            return false;
        }
    }
}

/// SVG 1.1, 7.6
fn is_transform(value: &str) -> bool {
    let mut reader = Reader(value);
    loop {
        reader.skip_spaces();
        if reader.0.is_empty() {
            return true;
        }
        let end = reader.0.find(|c: char| !c.is_ascii_alphabetic());
        let (name, rest) = reader.0.split_at(end.unwrap_or(reader.0.len()));
        reader.0 = rest;
        reader.skip_spaces();
        if !reader.take('(') {
            return false;
        }
        let mut count = 0;
        while reader.item().is_some() {
            count += 1;
        }
        let is_right = match name {
            "matrix" => count == 6,
            "translate" | "scale" => matches!(count, 1 | 2),
            "rotate" => matches!(count, 1 | 3),
            "skewX" | "skewY" => count == 1,
            _ => false,
        };
        if !(is_right && reader.take(')')) {
            return false;
        }
        reader.separator();
    }
}

/// Whether a `data:` URI has a comma, and what is behind it can be base 64 (RFC 2397)
fn is_data_uri(uri: &str) -> bool {
    let Some((kind, data)) = uri.split_once(',') else {
        return false;
    };
    let is_encoded = kind.to_ascii_lowercase().trim_end().ends_with("base64");
    // With an escaped character it is left to the reader.
    if !is_encoded || data.contains('%') {
        return true;
    }
    let data = data.split('#').next().unwrap_or_default();
    let digits = || data.bytes().filter(|byte| !byte.is_ascii_whitespace());
    let length = digits().count();
    let ends = digits().skip_while(|byte| *byte != b'=').count();
    let is_right = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'=');
    digits().all(is_right) && ends <= 2 && (length - ends) % 4 != 1
}

/// What `fill` and `stroke` can be besides a colour
fn is_other_paint(value: &str) -> bool {
    if matches!(value, "none" | "context-fill" | "context-stroke") {
        return true;
    }
    let link = value.strip_prefix("url(").and_then(|of| of.split_once(')'));
    link.is_some_and(|(_, fallback)| {
        let fallback = fallback.trim();
        fallback.is_empty() || fallback == "none" || is_color(fallback)
    })
}

/// The colours that the reader knows. A colour of an ICC profile behind one, which SVG 1.1
/// has, makes it unreadable.
fn is_color(value: &str) -> bool {
    if let Some(digits) = value.strip_prefix('#') {
        let is_hexadecimal = digits.bytes().all(|digit| digit.is_ascii_hexdigit());
        return is_hexadecimal && matches!(digits.len(), 3 | 4 | 6 | 8);
    }
    let Some((name, values)) = value.split_once('(') else {
        return value == "currentColor" || Color::from_name(value).is_some();
    };
    let name = name.to_ascii_lowercase();
    if matches!(name.as_str(), "hsl" | "hsla" | "hwb") {
        return values.ends_with(')');
    }
    if !matches!(name.as_str(), "rgb" | "rgba") {
        return false;
    }
    // The first three are numbers, or all are percentages; the opacity is a number.
    let mut reader = Reader(values);
    let mut is_percentage = false;
    for part in 0..3 {
        if reader.number().is_none() {
            return false;
        }
        let has_sign = reader.take('%');
        if part == 0 {
            is_percentage = has_sign;
        } else if has_sign && !is_percentage {
            return false;
        }
        reader.separator();
    }
    if reader.take('/') || !reader.0.starts_with(')') {
        if reader.number().is_none() {
            return false;
        }
        reader.skip_spaces();
    }
    reader.0 == ")"
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(content: &str) -> Vec<String> {
        let source = format!(
            r#"<svg xmlns="{SVG}" xmlns:xlink="http://www.w3.org/1999/xlink">{content}</svg>"#
        );
        problems(&Document::parse(&source).expect("test: XML"))
    }

    fn is_found(content: &str, subject: &str, problem: &str) {
        let expected = format!("{subject} in an SVG image {problem}");
        assert_eq!(found(content), [expected], "{content}");
    }

    /// 0 disables the rendering and is no error (SVG 1.1, 9.2 to 9.4 and 5.7), an ellipse
    /// needs only one radius (SVG 2, 10.4), and numbers need no space between them (SVG 1.1,
    /// 8.3.1).
    #[test]
    fn right_images_have_no_problems() {
        for content in [
            r#"<rect width="0" height="5"/><rect width="1e1px" height="+.5E1%"/>"#,
            r#"<circle r="0"/><circle r="1em"/><ellipse rx="3"/><ellipse rx="auto" ry="3mm"/>"#,
            r#"<polyline points=""/><polygon points="1,2 3-4.5.5 6 , 7 8"/>"#,
            r#"<g><set fill="freeze"/><animate fill="freeze"/><animateMotion fill="remove"/></g>"#,
            r#"<g><animateColor fill="freeze"/><animateTransform fill="freeze"/></g>"#,
            r#"<path/><path d=""/><path d=" M0 0 10-5.5z m1,1l.5.5L1 2 3 4H5V6h.1.2"/>"#,
            r#"<path d="M0,0C1 2 3 4 5 6 1 2 3 4 5 6S1 2 3 4Q1 2 3 4T5 6a1 1 0 0110 10 1,1,0,1,0,5,5"/>"#,
            r#"<g transform="translate(1) scale(2,3),rotate(45 1 2)skewX(1) matrix(1 0 0 1 0 0)"/>"#,
            r#"<g transform="" fill="" stroke="none" style="transform:none;fill:inherit"/>"#,
            "<g fill=\"#FFF\" stroke=\"#12345678\" color=\"RED\" style=\"fill:rgb(1,2,3);stroke:rgba(10%, 20%, 30%, .5)\"/>",
            r#"<g fill="rgb(1 2 3 / 0.5)" stroke="hsl(120,100%,50%)" color="transparent"/>"#,
            "<linearGradient id=\"a\"/><linearGradient id=\"b\" xlink:href=\"#a\"/><g fill=\"url(#b)\" stroke=\"url(#none) red\"/>",
            "<g id=\"a\"/><use href=\"#a\"/><use xlink:href=\"other.svg#a\"/><a href=\"#gone\"/>",
            r#"<filter><title/><feBlend in="SourceAlpha" in2="x"/></filter>"#,
            r#"<x:rect xmlns:x="urn:other" fill="wrong"/><image href="a.png"/>"#,
            r#"<image href="data:image/png;base64, iVBO Rw=="/><image href="data:,a!"/>"#,
            "<style>rect{fill:navy} g{stroke:url(#none) none}</style>",
        ] {
            assert_eq!(found(content), [""; 0], "{content}");
        }
    }

    #[test]
    fn shapes_that_are_left_out() {
        let line = |name: &str| format!("the {name} in line 1");
        for (content, name, problem) in [
            (
                r#"<rect width="5"/>"#,
                "rect",
                "has no height and is left out",
            ),
            (
                r#"<rect width="-5" height="5"/>"#,
                "rect",
                "is left out, because its width is negative",
            ),
            (
                r#"<rect width="5" height="5 px"/>"#,
                "rect",
                "is left out, because its height \"5 px\" is not a length",
            ),
            ("<circle/>", "circle", "has no radius r and is left out"),
            (
                r#"<circle r="wide"/>"#,
                "circle",
                "is left out, because its radius r \"wide\" is not a length",
            ),
            (
                r#"<ellipse ry="-1"/>"#,
                "ellipse",
                "is left out, because its radius ry is negative",
            ),
            (
                r#"<ellipse rx="-1" ry="2"/>"#,
                "ellipse",
                "has a wrong rx; it is shown as a circle",
            ),
            ("<polygon/>", "polygon", "has no points and is left out"),
            (
                r#"<image width="-1" href="a.png"/>"#,
                "image",
                "is left out, because its width is negative",
            ),
            ("<image/>", "image", "has no href and is left out"),
            ("<use/>", "use", "has no href and is left out"),
            (
                r#"<image href="data:image/png;base64,!!!"/>"#,
                "image",
                "is left out, because its data: URI cannot be read",
            ),
            (
                r#"<image href="data:image/png"/>"#,
                "image",
                "is left out, because its data: URI cannot be read",
            ),
            (
                "<clipPath><g/></clipPath>",
                "g",
                "is left out, because a clipPath can contain only shapes, text and use",
            ),
            (
                "<filter><rect width=\"1\" height=\"1\"/></filter>",
                "rect",
                "is no part of a filter and is left out",
            ),
            (
                "<filter><feMerge><feMergeNode in=\"FillPaint\"/></feMerge></filter>",
                "feMerge",
                "uses FillPaint, which is not supported; the source is used instead",
            ),
        ] {
            is_found(content, &line(name), problem);
        }
    }

    /// The part up to the error is shown (SVG 1.1, F.2).
    #[test]
    fn lists_with_errors() {
        for data in [
            "L1 1",
            "M0",
            "M0 0 1",
            "M0 0x1",
            "M0 0z5 5",
            "M0 0L1,,2",
            "M0 0A1 1 0 2 0 5 5",
            "M0 0C1 2 3 4 5",
            "M-",
            "M1e999 0",
            "5 5",
        ] {
            let problem = "has an error in its path data; what follows the error is left out";
            is_found(
                &format!(r#"<path id="p" d="{data}"/>"#),
                "the path \"p\"",
                problem,
            );
        }
        for points in ["1 2 3", "1,2;3,4", "a"] {
            let problem = "has an error in its points; what follows the error is left out";
            let content = format!(r#"<polyline id="p" points="{points}"/>"#);
            is_found(&content, "the polyline \"p\"", problem);
        }
        for value in [
            "rotate(45deg)",
            "scale(1 2 3)",
            "turn(5)",
            "translate(5",
            "skewx(1)",
        ] {
            let problem =
                format!("has the transformation \"{value}\", which cannot be read and is ignored");
            let mut contents = vec![format!(r#"<g id="p" transform="{value}"/>"#)];
            // Without its bracket a declaration has no end.
            if value.ends_with(')') {
                contents.push(format!(r#"<g id="p" style="transform:{value}"/>"#));
            }
            for content in contents {
                is_found(&content, "the g \"p\"", &problem);
            }
        }
    }

    #[test]
    fn colours_and_references() {
        for value in [
            "#12",
            "#ggg",
            "redd",
            "red icc-color(p, 1)",
            "color(srgb 1 0 0)",
            "var(--a)",
            "rgb(1,2)",
            "rgb(1,2,3",
            "rgb(1 2 3 / 50%)",
            "rgb(1, 20%, 3)",
            "currentcolor",
        ] {
            let problem = format!(
                "has the fill \"{value}\", which is not a colour that can be read; black is used \
                 instead"
            );
            is_found(
                &format!(r#"<g id="p" fill="{value}"/>"#),
                "the g \"p\"",
                &problem,
            );
            if value != "rgb(1,2,3" {
                let content = format!("<style>g{{fill:{value}}}</style>");
                is_found(&content, "a style sheet", &problem);
            }
        }
        let unknown = "has a mask with the unknown id \"m\", which has no effect or hides it";
        is_found("<g id=\"p\" mask=\"url(#m)\"/>", "the g \"p\"", unknown);
        let kind = "has the stroke \"p\", which is neither a gradient nor a pattern; nothing is \
                    drawn with it";
        is_found(
            "<g id=\"p\"/><line stroke=\"url('#p')\"/>",
            "the line in line 1",
            kind,
        );
        let missing = "refers to the unknown id \"gone\", so that something is missing";
        is_found("<use id=\"p\" href=\"#gone\"/>", "the use \"p\"", missing);
        let other = "refers to \"q\", which is of another kind and is ignored";
        is_found(
            "<pattern id=\"p\" href=\"#q\"/><g id=\"q\"/>",
            "the pattern \"p\"",
            other,
        );
    }

    #[test]
    fn circles_are_found_once() {
        is_found(
            "<g id=\"a\">\n<use href=\"#a\"/></g>",
            "the use in line 2",
            "refers to the g \"a\", which it is a part of; the reference is not followed",
        );
        let content = "<g id=\"a\"><use id=\"u\" href=\"#b\"/></g><g id=\"b\"><use id=\"v\" href=\"#a\"/></g>";
        assert_eq!(found(content).len(), 1);
        // A picture that is shown twice is no circle, nor is a link to the page it is on.
        let content = "<g id=\"a\"><a href=\"#a\"/></g><use href=\"#a\"/><use href=\"#a\"/>";
        assert_eq!(found(content), [""; 0]);
    }

    #[test]
    fn many_problems_have_an_end() {
        let content: String = (0..1000).map(|n| format!(r#"<rect id="r{n}"/>"#)).collect();
        let found = found(&content);
        assert_eq!(found.len(), MAX_PROBLEMS + 1);
        assert_eq!(found[20], "an SVG image has more problems of this kind");
    }
}
