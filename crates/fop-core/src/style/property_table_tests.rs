//! Compares the treatment of every property with the property table of the
//! specification

use super::{ComputedStyle, Problems, StyleResolver};
use oxixml_fo::{FoElement, PropertyId};
use std::sync::Arc;

/// Fails the test for whatever is reported.
struct NoProblems;

impl Problems for NoProblems {
    fn invalid(&mut self, attribute: &str, value: &str, reason: &str) {
        panic!("{attribute}={value}: {reason}");
    }
    fn unsupported(&mut self, attribute: &str, value: &str) {
        panic!("{attribute}={value} is not supported");
    }
    fn unitless(&mut self, attribute: &str, number: &str) {
        panic!("{attribute}={number} has no unit");
    }
    fn approximated(&mut self, attribute: &str, reason: &str) {
        panic!("{attribute}: {reason}");
    }
    fn unknown(&mut self, attribute: &str) {
        panic!("{attribute} is unknown");
    }
    fn inapplicable(&mut self, attribute: &str) {
        panic!("{attribute} does not apply");
    }
    /// They are reported whatever their value is.
    fn aural(&mut self, _: &str) {}
}

/// A row of the table
pub(super) struct Row {
    pub(super) name: &'static str,
    id: PropertyId,
    inherited: bool,
    /// The initial value, if it can be written
    initial: Option<&'static str>,
    /// Another value, for the properties that a style has
    pub(super) sample: Option<&'static str>,
}

pub(super) fn table() -> Vec<Row> {
    let optional = |value| (value != "-").then_some(value);
    include_str!("xsl11-properties.tsv")
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| {
            let fields: Vec<&str> = line.split('\t').collect();
            let [name, inherited, _, initial, sample] = fields[..] else {
                panic!("test: {line}");
            };
            Row {
                name,
                id: PropertyId::parse(name).unwrap_or_else(|| panic!("test: {name}")),
                inherited: inherited == "yes",
                initial: optional(initial),
                sample: optional(sample),
            }
        })
        .collect()
}

/// The style of the last of these elements, each of which is a child of the one
/// before
pub(super) fn style(elements: &[(FoElement, &[(&str, &str)])]) -> Arc<ComputedStyle> {
    let mut resolver = StyleResolver::new();
    let mut style = Arc::clone(ComputedStyle::initial());
    for (element, attributes) in elements {
        let attributes: Vec<_> = attributes
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect();
        style = resolver.start(Some(*element), &attributes, &mut NoProblems);
    }
    style
}

/// The lines in which the debug output of two styles differs
pub(super) fn difference(left: &ComputedStyle, right: &ComputedStyle) -> Vec<(String, String)> {
    let (left, right) = (format!("{left:#?}"), format!("{right:#?}"));
    let pairs = left.lines().zip(right.lines());
    pairs
        .filter(|(left, right)| left != right)
        .map(|(left, right)| (left.trim().to_string(), right.trim().to_string()))
        .collect()
}

/// An element that a property applies to
pub(super) fn subject(row: &Row) -> FoElement {
    if row.name == "position" {
        // The values of `absolute-position` need a container.
        return FoElement::BlockContainer;
    }
    // Those of regions have to be zero (section 6.4.14).
    let is_zero = |name: &str| {
        name.starts_with("padding") || (name.starts_with("border") && !name.ends_with("collapse"))
    };
    let preferred = match is_zero(row.name) {
        true => [FoElement::TableCell, FoElement::Block, FoElement::Inline],
        false => [FoElement::RegionBody, FoElement::Block, FoElement::Inline],
    };
    let mut elements = preferred.iter().chain(FoElement::all());
    *elements
        .find(|element| element.accepts_property(row.id))
        .unwrap_or_else(|| panic!("{} applies to nothing", row.name))
}

/// What a property has no effect without
pub(super) fn requirement(name: &str) -> Option<(&'static str, &'static str)> {
    // Section 5.3.2: margins become spaces that are retained.
    match name {
        "margin-top" => return Some(("space-before.conditionality", "retain")),
        "margin-bottom" => return Some(("space-after.conditionality", "retain")),
        _ => {}
    }
    let is_line = name.starts_with("border-") && name != "border-collapse";
    (is_line && !name.contains("style")).then_some(("border-style", "solid"))
}

/// The table has all properties, and says about inheritance what the engine does.
#[test]
fn inheritance_is_that_of_the_specification() {
    let table = table();
    assert_eq!(table.len(), 272);
    for id in PropertyId::all() {
        let row = table.iter().find(|row| row.id == *id);
        let row = row.unwrap_or_else(|| panic!("{id:?} is not in the table"));
        assert_eq!(id.is_inherited(), row.inherited, "{}", row.name);
    }
}

/// Every property that a style has makes a difference on its element, and on a
/// child if and only if it is inherited.
#[test]
fn values_take_effect_and_are_inherited() {
    let mut count = 0;
    let mut failures = Vec::new();
    for row in table() {
        // An `id` and the like is kept in the tree, not in the style.
        let Some(sample) = row.sample.filter(|_| !is_kept_elsewhere(row.name)) else {
            continue;
        };
        count += 1;
        let element = subject(&row);
        let required = requirement(row.name);
        let plain: Vec<_> = required.into_iter().collect();
        let mut set = plain.clone();
        set.push((row.name, sample));

        let without = style(&[(FoElement::Root, &[]), (element, &plain)]);
        let with = style(&[(FoElement::Root, &[]), (element, &set)]);
        if with == without {
            failures.push(format!("{}={sample} has no effect", row.name));
        }

        let child = |attributes| {
            style(&[
                (FoElement::Root, &[]),
                (element, attributes),
                (element, &plain),
            ])
        };
        let is_inherited = child(&set) != child(&plain);
        // The decoration extends over the content, although it is not inherited
        // (section 7.17.4).
        // Margins are added to the indents, which are (section 5.3.2).
        let adds_to_indents = matches!(row.name, "margin" | "margin-left" | "margin-right");
        let is_expected = row.inherited || adds_to_indents || row.name == "text-decoration";
        if is_inherited != is_expected {
            failures.push(format!("{} is inherited: {is_inherited}", row.name));
        }
    }
    assert_eq!(failures, [""; 0]);
    // All but the 20 aural properties, which no output format has a use for, and
    // the 34 that identify something or belong to a single element
    assert_eq!(count, 218);
}

/// Writing the initial value of the specification changes nothing.
#[test]
fn initial_values_are_those_of_the_specification() {
    let mut count = 0;
    let mut failures = Vec::new();
    for row in table() {
        let Some(initial) = row.initial.filter(|_| !is_kept_elsewhere(row.name)) else {
            continue;
        };
        count += 1;
        let element = subject(&row);
        let plain: Vec<_> = requirement(row.name).into_iter().collect();
        let mut set = plain.clone();
        set.push((row.name, initial));
        let without = style(&[(FoElement::Root, &[]), (element, &plain)]);
        let with = style(&[(FoElement::Root, &[]), (element, &set)]);
        if with != without && !is_equivalent(row.name) {
            let difference = difference(&with, &without);
            failures.push(format!("{}={initial}: {difference:.200?}", row.name));
        }
    }
    assert_eq!(failures, [""; 0]);
    assert!(count > 180, "{count}");
}

/// Whether the initial value means the same as leaving the property out, but in
/// other words.
fn is_equivalent(name: &str) -> bool {
    // Without a minimum, that of the dimension is `auto`. Section 7.31.22 sets
    // `alignment-baseline` to `baseline`, the parent's, which `auto` amounts to. A U+2010 that
    // is specified for `hyphenation-character` is told from the initial one, which can be shown
    // by "-" (section 7.10.5 leaves the glyph open).
    matches!(
        name,
        "hyphenation-character" | "min-height" | "min-width" | "vertical-align"
    )
}

/// Without attributes, an element has the values that `Default` documents.
#[test]
fn the_root_has_initial_values() {
    let root = style(&[(FoElement::Root, &[])]);
    let initial = ComputedStyle::initial();
    assert!(root == *initial, "{:?}", difference(&root, initial));
}

/// Whether [`crate::FoNodeData`] has the attribute, or nothing reads it.
pub(super) fn is_kept_elsewhere(name: &str) -> bool {
    matches!(
        name,
        "active-state"
            | "blank-or-not-blank"
            | "maximum-repeats"
            | "odd-or-even"
            | "page-position"
            | "region-name"
            | "retrieve-boundary"
            | "retrieve-boundary-within-table"
            | "retrieve-position"
            | "retrieve-position-within-table"
            | "starting-state"
            | "switch-to"
    )
}
