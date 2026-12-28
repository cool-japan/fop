//! How much an SVG image becomes when its references are followed
//!
//! `use`, patterns, markers, masks, clips and filters show an element again each time, also
//! inside of each other, so that a few lines can stand for any number of shapes. The sums
//! here are upper bounds and take a time that depends on the source only.

mod round;

use round::Units;
use std::collections::HashMap;
use usvg::roxmltree::{Document, Node, NodeId};

/// Most elements after all references are followed. Long attributes and texts count as
/// more than one.
pub(super) const MAX_ELEMENTS: u64 = 300_000;

/// Deepest nesting, with references. The reader needs the stack for each level.
pub(super) const MAX_DEPTH: u64 = 200;

/// Most comparisons of an element with a selector of a style sheet
const MAX_MATCHES: u64 = 50_000_000;

/// So many bytes of attributes or text count as one more element.
const BYTES: usize = 256;

/// What an element becomes
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Sum {
    /// Elements that are read
    nodes: u64,
    /// Elements that take up `fill` and `stroke`
    shapes: u64,
    /// Places for markers
    corners: u64,
    /// `nodes`, and what the references of each lead to
    cost: u64,
}

impl Sum {
    fn add(&mut self, other: Self) {
        self.nodes = self.nodes.saturating_add(other.nodes);
        self.shapes = self.shapes.saturating_add(other.shapes);
        self.corners = self.corners.saturating_add(other.corners);
        self.cost = self.cost.saturating_add(other.cost);
    }

    fn pay(&mut self, times: u64, cost: u64) {
        self.cost = self.cost.saturating_add(times.saturating_mul(cost));
    }
}

/// How often the target of a property is shown
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Use {
    /// Once for each shape in the element
    Paint(&'static str),
    /// At each corner of the shapes in the element
    Marker(&'static str),
    /// Once for the element
    Effect(&'static str),
}

const PROPERTIES: [(&str, Use); 9] = [
    ("fill", Use::Paint("fill")),
    ("stroke", Use::Paint("stroke")),
    ("marker-start", Use::Marker("start")),
    ("marker-mid", Use::Marker("mid")),
    ("marker-end", Use::Marker("end")),
    ("marker", Use::Marker("all")),
    ("clip-path", Use::Effect("clip")),
    ("mask", Use::Effect("mask")),
    ("filter", Use::Effect("filter")),
];

fn property(name: &str) -> Option<Use> {
    let mut known = PROPERTIES.iter();
    known.find(|(known, _)| *known == name).map(|(_, of)| *of)
}

/// The ids in all `url(#id)` of a value
fn references(value: &str) -> impl Iterator<Item = &str> {
    value.split("url(").skip(1).filter_map(|rest| {
        let target = rest.split(')').next()?;
        let target = target.trim_matches(|c: char| c.is_whitespace() || matches!(c, '"' | '\''));
        target.strip_prefix('#')
    })
}

/// The declarations with references in a style
fn declarations(style: &str) -> impl Iterator<Item = (Use, &str)> {
    style
        .split(['{', '}', ';'])
        .filter_map(|part| part.split_once(':'))
        .filter_map(|(name, value)| Some((property(name.trim())?, value)))
        .flat_map(|(of, value)| references(value).map(move |id| (of, id)))
}

struct Counter<'a, 'input> {
    ids: HashMap<&'a str, Node<'a, 'input>>,
    /// `None` while the element is being counted: a circle, which the reader breaks
    known: HashMap<NodeId, Option<Sum>>,
    max_depth: u64,
    units: Units,
}

const TOO_DEEP: &str = "its elements are nested too deeply, or refer to each other too often";

impl<'a, 'input> Counter<'a, 'input> {
    fn target(&mut self, id: &str, depth: u64) -> Result<Sum, String> {
        match self.ids.get(id).copied() {
            Some(node) => self.count(node, depth + 1),
            None => Ok(Sum::default()),
        }
    }

    fn count(&mut self, node: Node<'a, 'input>, depth: u64) -> Result<Sum, String> {
        if let Some(known) = self.known.get(&node.id()) {
            return Ok(known.unwrap_or_default());
        }
        if depth > self.max_depth {
            return Err(TOO_DEEP.to_string());
        }
        self.known.insert(node.id(), None);
        let name = node.tag_name().name();
        let (mut bytes, mut corners, mut used) = (0, 0, Vec::new());
        for attribute in node.attributes() {
            let value = attribute.value();
            bytes += value.len();
            match attribute.name() {
                "d" | "points" => corners = value.len() as u64 / 2 + 1,
                "style" => used.extend(declarations(value)),
                "href" => {
                    if let Some(id) = value.trim().strip_prefix('#') {
                        used.push((Use::Effect("href"), id));
                    }
                }
                name => {
                    if let Some(of) = property(name) {
                        used.extend(references(value).map(|id| (of, id)));
                    }
                }
            }
        }
        let is_shape = matches!(
            name,
            "path"
                | "rect"
                | "circle"
                | "ellipse"
                | "line"
                | "polyline"
                | "polygon"
                | "text"
                | "tspan"
                | "textPath"
                | "tref"
                | "use"
        );
        let weight = 1 + (bytes / BYTES) as u64 + self.units.cost(node);
        let mut sum = Sum {
            nodes: weight,
            shapes: u64::from(is_shape),
            corners: corners.max(if is_shape { 4 } else { 0 }),
            cost: weight,
        };
        for child in node.children() {
            if child.is_element() {
                let child = self.count(child, depth + 1)?;
                sum.add(child);
            } else if let Some(text) = child.text() {
                sum.pay(1, (text.len() / BYTES) as u64);
            }
        }
        for (of, id) in used {
            let target = self.target(id, depth)?;
            match of {
                Use::Paint(_) => sum.pay(sum.shapes.max(1), target.cost),
                Use::Marker(_) => sum.pay(sum.corners.max(1), target.cost),
                Use::Effect("href") => sum.add(target),
                Use::Effect(_) => sum.pay(1, target.cost),
            }
        }
        self.known.insert(node.id(), Some(sum));
        Ok(sum)
    }
}

/// Fails with the reason if the image is too much work. `spent` is that of the images
/// around this one, and grows by it.
pub(super) fn check(
    document: &Document<'_>,
    max_depth: u64,
    spent: &mut u64,
) -> Result<(), String> {
    let mut counter = Counter {
        ids: HashMap::new(),
        known: HashMap::new(),
        max_depth,
        units: Units::of(document, max_depth),
    };
    for node in document.descendants() {
        if let Some(id) = node.attribute("id") {
            counter.ids.entry(id).or_insert(node);
        }
    }
    let mut sum = counter.count(document.root_element(), 0)?;
    let (mut selectors, mut most) = (0, HashMap::new());
    for style in document.descendants().filter(|n| n.has_tag_name("style")) {
        for text in style.children().filter_map(|child| child.text()) {
            selectors += text.matches([',', '{']).count() as u64;
            for (of, id) in declarations(text) {
                // Any element can match, but only one rule wins for each property.
                let cost = counter.target(id, 0)?.cost;
                let most: &mut u64 = most.entry(of).or_default();
                *most = cost.max(*most);
            }
        }
    }
    let all = sum;
    for (of, cost) in most {
        let times = match of {
            Use::Paint(_) => all.shapes,
            Use::Marker(_) => all.corners,
            Use::Effect(_) => all.nodes,
        };
        sum.pay(times, cost);
    }
    *spent = spent.saturating_add(sum.cost);
    if *spent > MAX_ELEMENTS {
        return Err(format!(
            "it can become more than {MAX_ELEMENTS} elements when its references are followed \
             and its shapes are divided"
        ));
    }
    if selectors.saturating_mul(all.nodes) > MAX_MATCHES {
        return Err("its style sheet has too many rules for so many elements".to_string());
    }
    Ok(())
}

/// What the reader ignores although a browser would show it. It loads nothing for an image
/// that is in another one.
pub(super) fn ignored(document: &Document<'_>, is_nested: bool) -> Vec<&'static str> {
    let mut found = Vec::new();
    for node in document.descendants().filter(Node::is_element) {
        let href = || {
            let mut attributes = node.attributes();
            let href = attributes.find(|attribute| attribute.name() == "href");
            href.map_or("", |href| href.value().trim())
        };
        let what = match node.tag_name().name() {
            "foreignObject" => "the content of foreignObject in an SVG image is left out",
            "use" if !href().is_empty() && !href().starts_with('#') => {
                "an element of another file, which \"use\" in an SVG image refers to, is left out"
            }
            "image" | "feImage"
                if is_nested && !matches!(href().get(..5), None | Some("data:")) =>
            {
                "a file that an SVG image inside of another one refers to is not loaded"
            }
            "style" => {
                let has = |rule| {
                    let mut texts = node.children().filter_map(|child| child.text());
                    texts.any(|text| text.contains(rule))
                };
                if has("@font-face") {
                    "the fonts of @font-face in an SVG image are not loaded; those of the job \
                     are used"
                } else if has("@import") {
                    "a style sheet that an SVG image imports is not loaded"
                } else {
                    continue;
                }
            }
            _ => continue,
        };
        if !found.contains(&what) {
            found.push(what);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cost(content: &str) -> Result<u64, String> {
        let source = format!(r#"<svg xmlns="http://www.w3.org/2000/svg">{content}</svg>"#);
        let document = Document::parse(&source).expect("test: XML");
        let mut spent = 0;
        check(&document, 50, &mut spent).map(|()| spent)
    }

    #[test]
    fn references_count_each_time() {
        assert_eq!(cost("<rect/><g><rect/></g>"), Ok(4));
        // svg, g, 2 rect; then use with g and 2 rect again
        assert_eq!(
            cost(r##"<g id="a"><rect/><rect/></g><use href="#a"/>"##),
            Ok(8)
        );
        // svg, pattern, rect, g, 2 rect; each rect shows the pattern with its rect
        let pattern = r#"<pattern id="p"><rect/></pattern>"#;
        assert_eq!(
            cost(&format!(r#"{pattern}<g fill="url(#p)"><rect/><rect/></g>"#)),
            Ok(6 + 2 * 2)
        );
        // By a rule of a style sheet, all 3 shapes could.
        assert_eq!(
            cost(&format!(
                "<style>rect {{ stroke: url( '#p' ) }}</style>{pattern}<g><rect/><rect/></g>"
            )),
            Ok(7 + 3 * 2)
        );
        // "M0 0L1 1L2 2" has at most 7 corners.
        assert_eq!(
            cost(r#"<marker id="m"><rect/></marker><path d="M0 0L1 1L2 2" marker-mid="url(#m)"/>"#),
            Ok(4 + 7 * 2)
        );
    }

    #[test]
    fn bombs_are_found_at_once() {
        let mut uses = r#"<rect id="l0"/>"#.to_string();
        for level in 1..40 {
            let before = level - 1;
            uses += &format!(
                r##"<g id="l{level}"><use href="#l{before}"/><use href="#l{before}"/></g>"##
            );
        }
        let error = cost(&uses).expect_err("test: too many");
        assert!(error.contains("300000 elements"), "{error}");
        // A circle ends.
        assert!(cost(r##"<g id="a"><use href="#b"/></g><g id="b"><use href="#a"/></g>"##).is_ok());
        let deep = "<g>".repeat(51) + &"</g>".repeat(51);
        assert_eq!(cost(&deep), Err(TOO_DEEP.to_string()));
        let rules = "<style>".to_string() + &"rect{x:1}".repeat(100_000) + "</style>";
        let error = cost(&(rules + &"<rect/>".repeat(1000))).expect_err("test: too many");
        assert!(error.contains("style sheet"), "{error}");
    }
}
