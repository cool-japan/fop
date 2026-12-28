//! Which style sheet rules apply to an element, and what it costs to find that out
//!
//! The rules are read and compared by the crate that the reader of SVG uses, so that
//! comments, strings and errors cannot hide a reference here that it follows there.

use simplecss::{AttributeOperator, DeclarationTokenizer, PseudoClass, StyleSheet};
use std::cell::Cell;
use usvg::roxmltree::{Document, Node};

/// Most comparisons of an element with a part of a selector
pub(super) const MAX_STEPS: u64 = 50_000_000;

/// The end of each declaration is found with an error whose place is counted from the start
/// of the text. So many bytes that are passed count as one element.
const PASSED: u64 = 10_000;

/// So many copies of a declaration, one for each selector of its rule, count as one element.
const COPIES: u64 = 20;

/// The declarations in an attribute `style`
pub(super) fn declarations(style: &str) -> impl Iterator<Item = (&str, &str)> {
    DeclarationTokenizer::from(style).map(|of| (of.name, of.value))
}

/// What the declarations of a style cost when they are read, as a number of elements
pub(super) fn reading(style: &str) -> u64 {
    let ends = style.matches([';', '{', '}', '!']).count() as u64;
    ends.saturating_mul(style.len() as u64) / PASSED
}

/// What it costs to give each selector a copy of its declarations
fn copying(style: &str) -> u64 {
    let count = |text: &str, what: char| text.matches(what).count() as u64;
    let is_plain = !style.contains(['"', '\'']) && !style.contains("/*");
    let blocks: Vec<&str> = if is_plain {
        style.split('}').collect()
    } else {
        // Braces in comments and strings are none.
        vec![style]
    };
    let copies = blocks.into_iter().map(|block| {
        let ends = count(block, ';') + count(block, '{');
        ends.saturating_mul(count(block, ',') + 1)
    });
    copies.fold(0, u64::saturating_add) / COPIES
}

/// The texts of all elements `style`
pub(super) fn sheets(document: &Document<'_>) -> Vec<String> {
    let styles = document
        .descendants()
        .filter(|node| node.has_tag_name("style"));
    styles
        .map(|style| {
            let texts = style.children().filter_map(|child| child.text());
            texts.collect()
        })
        .collect()
}

/// The rules of all style sheets of an image
pub(super) struct Rules<'s> {
    sheet: StyleSheet<'s>,
    /// Comparisons for the element that was looked at last
    steps: Cell<u64>,
}

impl<'s> Rules<'s> {
    /// The rules, and what they cost as a number of elements. `None` if that is more than
    /// `maximum`.
    pub fn read(texts: &'s [String], maximum: u64) -> Option<(Self, u64)> {
        let costs = texts.iter().map(|text| {
            let bytes = text.len() as u64 / super::BYTES as u64;
            bytes
                .saturating_add(reading(text))
                .saturating_add(copying(text))
        });
        let cost = costs.fold(0, u64::saturating_add);
        if cost > maximum {
            return None;
        }
        let mut sheet = StyleSheet::new();
        for text in texts {
            sheet.parse_more(text);
        }
        let steps = Cell::new(0);
        Some((Self { sheet, steps }, cost))
    }

    pub fn declarations(&self) -> impl Iterator<Item = (&'s str, &'s str)> + '_ {
        let rules = self.sheet.rules.iter();
        rules
            .flat_map(|rule| &rule.declarations)
            .map(|of| (of.name, of.value))
    }

    /// Calls `found` with each declaration for this element, and returns the number of
    /// comparisons for it. If there are too many of them, that is all it tells.
    pub fn of(&self, node: Node<'_, '_>, mut found: impl FnMut(&'s str, &'s str)) -> u64 {
        self.steps.set(0);
        let element = Element {
            node,
            steps: &self.steps,
        };
        for rule in &self.sheet.rules {
            if rule.selector.matches(&element) {
                element.step(rule.declarations.len());
                for of in &rule.declarations {
                    found(of.name, of.value);
                }
            }
            if self.steps.get() > MAX_STEPS {
                break;
            }
        }
        self.steps.get()
    }
}

/// An element as the reader compares it. It counts the comparisons, and ends them if there
/// are too many: with several ancestors that match, a selector tries all combinations.
struct Element<'c, 'a, 'input> {
    node: Node<'a, 'input>,
    steps: &'c Cell<u64>,
}

impl<'c, 'a, 'input> Element<'c, 'a, 'input> {
    /// Returns whether the comparison goes on.
    fn step(&self, count: usize) -> bool {
        let steps = self.steps.get().saturating_add(count as u64);
        self.steps.set(steps);
        steps <= MAX_STEPS
    }

    fn with(&self, node: Option<Node<'a, 'input>>) -> Option<Self> {
        let steps = self.steps;
        node.filter(|_| self.step(1))
            .map(|node| Self { node, steps })
    }

    fn value(&self, name: &str) -> Option<&'a str> {
        let is_going_on = self.step(1 + self.node.attributes().len() / 4);
        let value = self.node.attribute(name).filter(|_| is_going_on);
        // A list of classes is compared as a whole.
        value.filter(|value| self.step(value.len() / 32))
    }
}

impl simplecss::Element for Element<'_, '_, '_> {
    fn parent_element(&self) -> Option<Self> {
        self.with(self.node.parent_element())
    }

    fn prev_sibling_element(&self) -> Option<Self> {
        self.with(self.node.prev_sibling_element())
    }

    fn has_local_name(&self, name: &str) -> bool {
        self.step(1) && self.node.tag_name().name() == name
    }

    fn attribute_matches(&self, name: &str, operator: AttributeOperator<'_>) -> bool {
        self.value(name)
            .is_some_and(|value| operator.matches(value))
    }

    fn pseudo_class_matches(&self, class: PseudoClass<'_>) -> bool {
        let is_first = || self.node.prev_sibling_element().is_none();
        self.step(1) && class == PseudoClass::FirstChild && is_first()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(style: &str, content: &str) -> (Vec<String>, u64) {
        let source = format!("<svg><style>{style}</style>{content}</svg>");
        let document = Document::parse(&source).expect("test: XML");
        let texts = sheets(&document);
        let (rules, _) = Rules::read(&texts, 1_000_000).expect("test: small");
        let rect = document.descendants().find(|n| n.has_tag_name("rect"));
        let mut values = Vec::new();
        let steps = rules.of(rect.expect("test: a rect"), |name, value| {
            values.push(format!("{name}={value}"));
        });
        (values, steps)
    }

    #[test]
    fn rules_are_those_of_the_element() {
        let style = r#"/* a{ */ rect,.b { /**/fill : url("/*") } g > .a{mask:none}
            g .b{x:1} circle+rect{y:2} rect:first-child{z:3}"#;
        let content = r#"<g><circle/><rect class="a c"/></g>"#;
        let mut values = found(style, content).0;
        values.sort_unstable();
        assert_eq!(values, [r#"fill=url("/*")"#, "mask=none", "y=2"]);
    }

    /// Each of the eight parts can be any of the 60 ancestors: more than 2 * 10^9 ways.
    #[test]
    fn combinations_have_an_end() {
        let style = format!("z {} rect{{fill:red}}", "g ".repeat(8));
        let content = format!("{}<rect/>{}", "<g>".repeat(60), "</g>".repeat(60));
        let (values, steps) = found(&style, &content);
        assert!(values.is_empty() && steps > MAX_STEPS, "{steps}");
        // Here it is two comparisons for each of the 60 * 59 / 2 pairs.
        let steps = found("z g rect{fill:red}", &content).1;
        assert!((3540..4000).contains(&steps), "{steps}");
    }

    #[test]
    fn long_styles_cost_more_than_their_length() {
        assert_eq!(reading("fill:red;stroke:blue"), 0);
        // 9000 bytes are passed 1000 times, on average half of them.
        assert_eq!(reading(&"fill:red;".repeat(1000)), 900);
        assert_eq!(copying("a,b{x:1;y:2}c{z:3}"), 0);
        let many = |names: &str| format!("{names}{{{}}}", "x:1;".repeat(2000));
        assert_eq!(copying(&many(&"a,".repeat(1000))), 2001 * 1001 / COPIES);
        assert_eq!(
            copying(&many(&"a,".repeat(1000)).replace('{', "/*}*/{")),
            2001 * 1001 / COPIES
        );
        assert!(Rules::read(&[many(&"a,".repeat(9000))], 300_000).is_none());
    }
}
