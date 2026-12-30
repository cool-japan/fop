//! How much work the reader has with the letters of a text
//!
//! It goes through a whole line for each of its letters and for each of its parts. A line
//! ends where a part has a position of its own.

use super::round::number;
use usvg::roxmltree::Node;

/// So many pairs of two letters count as one element.
const LETTERS: u64 = 5000;

/// So many pairs of a part and a letter count as one element.
const PARTS: u64 = 16;

/// So many pairs of a letter and a point of the path that it is on count as one element.
const POINTS: u64 = 2000;

/// So many nodes of the document that are searched for a text count as one element.
const NODES: u64 = 100;

const UNITS: [&str; 10] = ["", "px", "pt", "pc", "mm", "cm", "in", "em", "ex", "%"];

/// Whether a list of coordinates begins with one that the reader knows
fn has_position(node: Node<'_, '_>) -> bool {
    let is_known = |value: &str| {
        let end = |c: char| c == ',' || c.is_ascii_whitespace();
        let first = value.trim_ascii_start().split(end).next();
        first
            .and_then(number)
            .is_some_and(|(_, unit)| UNITS.contains(&unit))
    };
    ["x", "y"]
        .into_iter()
        .filter_map(|name| node.attribute(name))
        .any(is_known)
}

/// The line that a text is in now
#[derive(Debug, Default)]
struct Line {
    letters: u64,
    parts: u64,
    /// Of the path below it
    points: u64,
    /// Whether the next letter begins another one
    is_new: bool,
    cost: u64,
}

impl Line {
    fn end(&mut self) {
        let pairs = |a: u64, b: u64, of: u64| a.saturating_mul(b) / of;
        let costs = [
            pairs(self.letters, self.letters, LETTERS),
            pairs(self.letters, self.parts, PARTS),
            pairs(self.letters, self.points, POINTS),
        ];
        let costs = costs.into_iter().fold(0, u64::saturating_add);
        *self = Self {
            cost: self.cost.saturating_add(costs),
            ..Self::default()
        };
    }

    fn add(&mut self, letters: usize) {
        if letters == 0 {
            return;
        }
        if self.is_new {
            self.end();
        }
        self.letters = self.letters.saturating_add(letters as u64);
        self.parts += 1;
    }

    /// `points` tells how many a path has: the one with this id, or this one.
    fn walk(&mut self, node: Node<'_, '_>, points: &dyn Fn(Node<'_, '_>) -> u64) {
        let before = self.is_new;
        let count = (self.letters, self.cost);
        let name = node.tag_name().name();
        let is_path = name == "textPath";
        if is_path {
            self.end();
            self.points = points(node);
        }
        self.is_new |= has_position(node);
        if name == "tref" {
            let href = node
                .attributes()
                .find(|attribute| attribute.name() == "href");
            let id = href.and_then(|href| href.value().trim().strip_prefix('#'));
            let (letters, nodes) = id.map_or((0, 0), |id| text_of(node, id));
            self.cost = self.cost.saturating_add(nodes / NODES);
            self.add(letters);
        } else {
            for child in node.children() {
                if child.is_element() {
                    self.walk(child, points);
                } else if let Some(text) = child.text().filter(|_| child.is_text()) {
                    self.add(text.chars().count());
                }
            }
        }
        // The position was for the first letter in the element, and there is none.
        if (self.letters, self.cost) == count {
            self.is_new = before;
        }
        if is_path {
            self.end();
        }
    }
}

/// The length of the text of the element with this id, and the nodes that are searched
fn text_of(node: Node<'_, '_>, id: &str) -> (usize, u64) {
    let mut all = node.document().descendants();
    let mut nodes = 0;
    let target = all.find(|node| {
        nodes += 1;
        node.attribute("id") == Some(id)
    });
    let texts = target.into_iter().flat_map(|target| target.descendants());
    let texts = texts.inspect(|_| nodes += 1).filter(Node::is_text);
    let letters = texts.filter_map(|text| text.text()).map(str::len).sum();
    (letters, nodes)
}

/// The work for a text as a number of elements
pub(super) fn cost(text: Node<'_, '_>, points: &dyn Fn(Node<'_, '_>) -> u64) -> u64 {
    let mut line = Line::default();
    line.walk(text, points);
    line.end();
    line.cost
}

#[cfg(test)]
mod tests {
    use super::*;
    use usvg::roxmltree::Document;

    fn of(content: &str) -> u64 {
        let document = Document::parse(content).expect("test: XML");
        let texts = document.descendants().filter(|n| n.has_tag_name("text"));
        texts.map(|text| cost(text, &|_| 1000)).sum()
    }

    #[test]
    fn long_lines_cost_more_than_short_ones() {
        let letters = "a".repeat(1000);
        // 1000 * 1000 / 5000 and 1000 * 1 / 16
        assert_eq!(of(&format!("<text>{letters}</text>")), 200 + 62);
        let part = format!("<tspan>{letters}</tspan>");
        // 10000^2 / 5000 and 10000 * 10 / 16
        assert_eq!(
            of(&format!("<text>{}</text>", part.repeat(10))),
            20_000 + 6250
        );
        for position in ["x='5'", "y='1em 2'", "x='1,2'", "y='.5%'"] {
            let part = format!("<tspan {position}>{letters}</tspan>");
            let text = format!("<text>{}</text>", part.repeat(10));
            assert_eq!(of(&text), 10 * (200 + 62), "{position}");
        }
        // These are no positions, or for no letter.
        for part in [
            format!("<tspan x='a1'>{letters}</tspan>"),
            format!("<tspan x=''>{letters}</tspan>"),
            format!("<tspan x='1q'>{letters}</tspan>"),
            format!("<tspan x='1'/>{letters}"),
        ] {
            let text = format!("<text>{}</text>", part.repeat(10));
            assert_eq!(of(&text), 20_000 + 6250, "{part:.30}");
        }
        // 1000 letters on 1000 points
        let on_path = format!("<text><textPath>{letters}</textPath></text>");
        assert_eq!(of(&on_path), 200 + 62 + 500);
    }

    #[test]
    fn copied_texts_count() {
        let letters = "a".repeat(1000);
        let text = format!("<svg><g id='g'>{letters}</g><text><tref href='#g'/></text></svg>");
        assert_eq!(of(&text), 200 + 62);
    }
}
