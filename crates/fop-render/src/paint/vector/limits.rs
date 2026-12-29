//! How much an SVG image becomes when its references are followed
//!
//! `use`, patterns, markers, masks, clips and filters show an element again each time, also
//! inside of each other, so that a few lines can stand for any number of shapes. The sums
//! here are upper bounds and take a time that depends on the source only.

mod css;
mod problems;
mod round;
mod text;

use css::Rules;
pub(super) use problems::problems;
use round::Units;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use usvg::roxmltree::{Document, Node, NodeId};

/// Most elements after all references are followed. Long attributes and texts count as
/// more than one.
pub(super) const MAX_ELEMENTS: u64 = 300_000;

/// Deepest nesting, with references. The reader needs the stack for each level.
pub(super) const MAX_DEPTH: u64 = 200;

/// Most elements whose references lead back to them. Each one needs another count.
const MAX_CIRCLES: usize = 32;

/// So many bytes of attributes or text count as one more element.
pub(super) const BYTES: usize = 256;

/// What an element becomes
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Sum {
    /// Elements, and what the references of each lead to
    cost: u64,
    /// What takes up `fill` and `stroke`: shapes, and the lines of a text
    shapes: u64,
    /// Places for markers
    corners: u64,
    /// Elements that show the mask, the clip or the filter of the one around them again
    inherited: u64,
    /// Comparisons with the selectors of style sheets
    steps: u64,
    /// Levels below this one
    height: u64,
    /// Whether shapes in it take up the colours of what a marker is on
    has_context: bool,
}

impl Sum {
    fn add(&mut self, other: Self) {
        self.cost = self.cost.saturating_add(other.cost);
        self.shapes = self.shapes.saturating_add(other.shapes);
        self.corners = self.corners.saturating_add(other.corners);
        self.inherited = self.inherited.saturating_add(other.inherited);
        self.steps = self.steps.saturating_add(other.steps);
        self.has_context |= other.has_context;
    }

    fn pay(&mut self, times: u64, cost: u64) {
        self.cost = self.cost.saturating_add(times.saturating_mul(cost));
    }

    fn below(&mut self, other: Self, levels: u64) {
        self.height = self.height.max(other.height.saturating_add(levels));
    }

    /// The larger one of each
    fn most(self, other: Self) -> Self {
        Self {
            cost: self.cost.max(other.cost),
            shapes: self.shapes.max(other.shapes),
            corners: self.corners.max(other.corners),
            inherited: self.inherited.max(other.inherited),
            steps: self.steps.max(other.steps),
            height: self.height.max(other.height),
            has_context: self.has_context || other.has_context,
        }
    }
}

/// How often the target of a reference is shown, in the order in which they count: later
/// ones depend on the shapes of those before
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Use {
    /// As a part of the element
    Content,
    /// At each corner of the shapes in the element
    Corners,
    /// Once for each shape in the element, for a marker at one end
    End,
    /// Once for each shape in the element, for its colour
    Paint,
    /// Once for the element
    Effect,
}

fn property(name: &str) -> Option<Use> {
    Some(match name {
        "fill" | "stroke" => Use::Paint,
        "marker" | "marker-mid" => Use::Corners,
        "marker-start" | "marker-end" => Use::End,
        "clip-path" | "mask" | "filter" => Use::Effect,
        _ => return None,
    })
}

/// The ids in all `url(#id)` of a value
fn references(value: &str) -> impl Iterator<Item = &str> {
    value.split("url(").skip(1).filter_map(|rest| {
        let target = rest.split(')').next()?;
        let target = target.trim_matches(|c: char| c.is_whitespace() || matches!(c, '"' | '\''));
        target.strip_prefix('#')
    })
}

/// What an element says of itself
#[derive(Debug, Default)]
struct Facts<'a> {
    sum: Sum,
    used: Vec<(Use, &'a str)>,
}

impl<'a> Facts<'a> {
    fn declare(&mut self, name: &str, value: &'a str) {
        let Some(of) = property(name) else {
            return;
        };
        self.used.extend(references(value).map(|id| (of, id)));
        self.sum.inherited += u64::from(of == Use::Effect && value.trim() == "inherit");
        self.sum.has_context |= of == Use::Paint && value.contains("context-");
    }
}

struct Counter<'a, 'input> {
    /// The reader takes the first element with an id for `use`, and the last one for others.
    ids: HashMap<&'a str, Vec<Node<'a, 'input>>>,
    rules: &'a Rules<'a>,
    facts: HashMap<NodeId, Rc<Facts<'a>>>,
    /// `None` while the element is being counted
    known: HashMap<NodeId, Option<Sum>>,
    /// Those of the last count, which stand for elements that are being counted
    before: HashMap<NodeId, Option<Sum>>,
    /// Elements that were met while they were being counted
    circles: HashSet<NodeId>,
    /// How many elements were looked at for references
    looked_at: u64,
    /// Comparisons with the selectors of style sheets for all elements up to now
    compared: u64,
    max_depth: u64,
    units: Units,
}

const TOO_DEEP: &str = "its elements are nested too deeply, or refer to each other too often";
const TOO_MANY_RULES: &str = "its style sheet has too many rules for so many elements";

fn too_large() -> String {
    format!(
        "it can become more than {MAX_ELEMENTS} elements when its references are followed \
         and its shapes are divided"
    )
}

fn is_shape(name: &str) -> bool {
    matches!(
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
            | "a"
            | "use"
    )
}

/// The most corners that a path or a list of points can have
fn corners(value: &str) -> u64 {
    value.len() as u64 / 2 + 1
}

impl<'a, 'input> Counter<'a, 'input> {
    fn facts(&mut self, node: Node<'a, 'input>) -> Result<Rc<Facts<'a>>, String> {
        if let Some(known) = self.facts.get(&node.id()) {
            return Ok(Rc::clone(known));
        }
        let mut facts = Facts::default();
        let is_shape = is_shape(node.tag_name().name());
        let (mut bytes, mut positions, mut style_cost) = (0, 0, 0);
        facts.sum.corners = if is_shape { 4 } else { 0 };
        for attribute in node.attributes() {
            let value = attribute.value();
            bytes += value.len();
            match attribute.name() {
                "d" | "points" => facts.sum.corners = corners(value).max(facts.sum.corners),
                "x" | "y" => positions += value.len() as u64 / 2,
                "style" => {
                    style_cost += css::reading(value);
                    for (name, value) in css::declarations(value) {
                        facts.declare(name, value);
                    }
                }
                "href" => {
                    if let Some(id) = value.trim().strip_prefix('#') {
                        facts.used.push((Use::Content, id));
                    }
                }
                name => facts.declare(name, value),
            }
        }
        facts.sum.steps = self
            .rules
            .of(node, |name, value| facts.declare(name, value));
        // Not only at the end: the work is done by then.
        self.compared = self.compared.saturating_add(facts.sum.steps);
        if self.compared > css::MAX_STEPS {
            return Err(TOO_MANY_RULES.to_string());
        }
        for text in node.children().filter(Node::is_text) {
            bytes += text.text().map_or(0, str::len);
        }
        facts.sum.cost = 1 + (bytes / BYTES) as u64 + style_cost + self.units.cost(node);
        // Each letter with a position of its own begins another line.
        facts.sum.shapes = if is_shape { 1 + positions } else { 0 };
        facts.used.sort_unstable();
        facts.used.dedup();
        let facts = Rc::new(facts);
        self.facts.insert(node.id(), Rc::clone(&facts));
        Ok(facts)
    }

    fn target(&mut self, id: &str, depth: u64) -> Result<Sum, String> {
        let nodes = self.ids.get(id).cloned().unwrap_or_default();
        self.looked_at += nodes.len() as u64;
        if self.looked_at > css::MAX_STEPS {
            return Err(too_large());
        }
        nodes.into_iter().try_fold(Sum::default(), |most, node| {
            Ok(most.most(self.count(node, depth)?))
        })
    }

    fn count(&mut self, node: Node<'a, 'input>, depth: u64) -> Result<Sum, String> {
        let sum = match self.known.get(&node.id()) {
            Some(Some(known)) => *known,
            Some(None) => {
                self.circles.insert(node.id());
                let before = self.before.get(&node.id()).copied().flatten();
                before.unwrap_or_default()
            }
            None if depth > self.max_depth => return Err(TOO_DEEP.to_string()),
            None => self.count_new(node, depth)?,
        };
        if depth.saturating_add(sum.height) > self.max_depth {
            return Err(TOO_DEEP.to_string());
        }
        Ok(sum)
    }

    fn count_new(&mut self, node: Node<'a, 'input>, depth: u64) -> Result<Sum, String> {
        self.known.insert(node.id(), None);
        let facts = self.facts(node)?;
        let mut sum = facts.sum;
        for child in node.children().filter(Node::is_element) {
            let child = self.count(child, depth + 1)?;
            sum.add(child);
            sum.below(child, 1);
        }
        if node.tag_name().name() == "text" {
            // The children have shown that it is not too deep.
            sum.pay(1, text::cost(node, &|path| self.points(path)));
        }
        for &(of, id) in &facts.used {
            let levels = if of == Use::Content { 2 } else { 1 };
            let target = self.target(id, depth + levels)?;
            sum.below(target, levels);
            let times = match of {
                Use::Content => {
                    sum.add(target);
                    continue;
                }
                Use::Corners => sum.corners.max(1),
                Use::End | Use::Paint => sum.shapes.max(1),
                Use::Effect => sum.inherited.saturating_add(1),
            };
            sum.pay(times, target.cost);
            if target.has_context && matches!(of, Use::Corners | Use::End) {
                let shapes = times.saturating_mul(target.shapes);
                sum.shapes = sum.shapes.saturating_add(shapes);
            }
        }
        self.known.insert(node.id(), Some(sum));
        Ok(sum)
    }

    /// The most points of the path that a `textPath` is on
    fn points(&self, node: Node<'_, '_>) -> u64 {
        let own = node.attribute("path").map_or(0, corners);
        let mut attributes = node.attributes();
        let href = attributes.find(|attribute| attribute.name() == "href");
        let id = href.and_then(|href| href.value().trim().strip_prefix('#'));
        let targets = id.and_then(|id| self.ids.get(id)).into_iter().flatten();
        let points = targets.map(|node| {
            let data = ["d", "points"].map(|name| node.attribute(name).map_or(4, corners));
            data[0]
                .max(data[1])
                .saturating_add(8 * self.units.cost(*node))
        });
        points.fold(own, u64::max)
    }

    /// Counts everything in an element. References in a circle are not followed for ever,
    /// but where the reader ends a circle is its secret. So an element that is met again
    /// counts as much as in the count before, as often as there are such elements: no way
    /// through all of them is longer.
    fn all(&mut self, root: Node<'a, 'input>) -> Result<Sum, String> {
        for round in 0..=MAX_CIRCLES {
            let sum = self.count(root, 0)?;
            if sum.cost > MAX_ELEMENTS {
                return Err(too_large());
            }
            if round >= self.circles.len() {
                return Ok(sum);
            }
            self.before = std::mem::take(&mut self.known);
        }
        Err("too many of its elements refer to each other in circles".to_string())
    }
}

/// Fewer attributes than this in a tag are no trouble.
const FEW_ATTRIBUTES: u64 = 200;

/// Most pairs of attributes in one tag that are compared with each other
const MAX_PAIRS: u64 = 500_000_000;

/// So often the content of an entity can be repeated.
const REPEATS: u64 = 255;

/// Fails if tags have so many attributes that the search for equal names takes too long.
/// This has to be known before the text is read.
pub(super) fn check_tags(text: &str) -> Result<(), String> {
    // Nothing but markup has this character. Other parts can only make the count larger.
    let counts = text
        .split('<')
        .map(|tag| tag.matches('=').count() as u64)
        .filter(|count| *count > FEW_ATTRIBUTES);
    let pairs = counts
        .map(|count| count * count / 2)
        .fold(0, u64::saturating_add);
    let repeats = if text.contains("<!ENTITY") {
        REPEATS
    } else {
        1
    };
    if pairs > MAX_PAIRS / repeats {
        return Err("its elements have too many attributes".to_string());
    }
    Ok(())
}

/// Fails with the reason if the image is too much work, and returns otherwise how deep it
/// is. `spent` is the work for the images around this one, and grows by it.
pub(super) fn check(
    document: &Document<'_>,
    max_depth: u64,
    spent: &mut u64,
) -> Result<u64, String> {
    let texts = css::sheets(document);
    let left = MAX_ELEMENTS.saturating_sub(*spent);
    let (rules, reading) = Rules::read(&texts, left).ok_or_else(too_large)?;
    let styles = document
        .descendants()
        .filter_map(|node| node.attribute("style"));
    if styles.map(css::reading).fold(0, u64::saturating_add) > left {
        return Err(too_large());
    }
    let mut counter = Counter {
        ids: HashMap::new(),
        rules: &rules,
        facts: HashMap::new(),
        known: HashMap::new(),
        before: HashMap::new(),
        circles: HashSet::new(),
        looked_at: 0,
        compared: 0,
        max_depth,
        units: Units::of(document, &rules, max_depth),
    };
    for node in document.descendants() {
        if let Some(id) = node.attribute("id") {
            counter.ids.entry(id).or_default().push(node);
        }
    }
    let sum = counter.all(document.root_element())?;
    *spent = spent.saturating_add(sum.cost).saturating_add(reading);
    if *spent > MAX_ELEMENTS {
        return Err(too_large());
    }
    if sum.steps > css::MAX_STEPS {
        return Err(TOO_MANY_RULES.to_string());
    }
    Ok(sum.height)
}

/// Rules of a style sheet that the reader leaves out
const AT_RULES: [(&str, &str); 3] = [
    (
        "@font-face",
        "the fonts of @font-face in an SVG image are not loaded; those of the job are used",
    ),
    (
        "@import",
        "a style sheet that an SVG image imports is not loaded",
    ),
    (
        "@media",
        "the rules in @media in an SVG image are left out, whatever medium they are for",
    ),
];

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
            "a" if !href().is_empty() => {
                "a link in an SVG image is not active; its content is shown without it"
            }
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
                let rules = AT_RULES.iter().filter(|(rule, _)| has(rule));
                for (_, what) in rules {
                    if !found.contains(what) {
                        found.push(*what);
                    }
                }
                continue;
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
mod tests;
