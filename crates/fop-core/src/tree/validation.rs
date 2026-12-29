//! Checks where formatting objects stand
//!
//! XSL-FO 1.1 gives every object a content model, and some objects have
//! constraints on their ancestors in addition. An object in the wrong place is
//! worth a warning, but it stays in the tree.

use oxixml_fo::fo::Category;
use oxixml_fo::FoElement;

/// Something that a content model does not allow
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Violation {
    /// What is wrong with the element that has just been entered or left
    pub(crate) message: String,
}

impl Violation {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

/// Follows the start and end tags of a document
#[derive(Default)]
pub(crate) struct NestingValidator {
    open: Vec<Level>,
}

/// An open element
struct Level {
    /// `None` for an element that is not a formatting object. Everything is
    /// allowed in it.
    element: Option<FoElement>,
    /// How many children there are for each part of the content model
    counts: [u32; Self::MAX_PARTS],
    /// The last part of the content model that a child belongs to
    part: usize,
    has_content: bool,
    has_blocks: bool,
    /// Whether what a marker has can stand in the place of what is missing
    retrieves: bool,
}

impl Level {
    /// No content model has more parts.
    const MAX_PARTS: usize = 8;
}

/// The element that decides what is allowed in `open`, ignoring the elements
/// that allow what their parent does (XSL-FO 1.1 sections 6.9.3 to 6.9.6 and
/// 6.13.3).
fn host(open: &[Level]) -> Option<FoElement> {
    open.iter()
        .rev()
        .map(|level| level.element)
        .find(|element| {
            !matches!(
                element,
                Some(
                    FoElement::Wrapper
                        | FoElement::MultiCase
                        | FoElement::MultiSwitch
                        | FoElement::MultiToggle
                        | FoElement::MultiProperties
                )
            )
        })
        .flatten()
}

impl NestingValidator {
    /// Enters an element, `None` for one that is not a formatting object.
    pub(crate) fn enter(&mut self, element: Option<FoElement>) -> Vec<Violation> {
        let violations = element.map_or_else(Vec::new, |element| self.check_child(element));
        if let Some(parent) = self.open.last_mut() {
            parent.has_content |= element != Some(FoElement::Marker);
            parent.has_blocks = true;
            parent.retrieves |= element == Some(FoElement::RetrieveTableMarker);
        }
        self.open.push(Level {
            element,
            counts: [0; Level::MAX_PARTS],
            part: 0,
            has_content: false,
            has_blocks: false,
            retrieves: false,
        });
        violations
    }

    /// Notes text other than white space.
    pub(crate) fn text(&mut self) {
        if let Some(parent) = self.open.last_mut() {
            parent.has_content = true;
        }
    }

    /// Leaves an element. Gives the parts of the content model that are missing.
    pub(crate) fn leave(&mut self) -> Vec<Violation> {
        let Some(level) = self.open.pop() else {
            return Vec::new();
        };
        let Some(element) = level.element else {
            return Vec::new();
        };
        let model = element.content_model();
        if model.block_required && !level.has_blocks {
            return vec![Violation::new("it needs a block-level child")];
        }
        // The body of a table is never retrieved.
        if level.retrieves && element != FoElement::Table {
            return Vec::new();
        }
        let is_missing = |count: &u32, min: u32| *count < min;
        let mut parts = model.particles.iter().zip(&level.counts);
        if model.choice {
            let is_empty = parts.all(|(part, count)| is_missing(count, part.min));
            if !is_empty {
                return Vec::new();
            }
            let names: Vec<String> = model.particles.iter().map(names).collect();
            return vec![Violation::new(format!("it needs {}", names.join(" or ")))];
        }
        parts
            .filter(|(part, count)| is_missing(count, part.min))
            .map(|(part, _)| Violation::new(format!("it needs {}", names(part))))
            .collect()
    }

    fn check_child(&mut self, child: FoElement) -> Vec<Violation> {
        let has_ancestor = |element| {
            let mut open = self.open.iter();
            open.any(|level| level.element == Some(element))
        };
        let mut violations = Vec::new();
        for (ancestor, forbidden) in FORBIDDEN_DESCENDANTS {
            if forbidden.contains(&child) && has_ancestor(*ancestor) {
                violations.push(not_allowed(*ancestor));
            }
        }
        // Section 6.13.7: also in the place of a header or footer
        let is_part =
            child == FoElement::RetrieveTableMarker && host(&self.open) == Some(FoElement::Table);
        for (element, required) in REQUIRED_ANCESTORS {
            if *element == child
                && !is_part
                && !required.iter().any(|ancestor| has_ancestor(*ancestor))
            {
                let names: Vec<String> = required.iter().map(|e| e.qualified_name()).collect();
                let message = format!("it is only allowed in {}", names.join(" and "));
                violations.push(Violation::new(message));
            }
        }
        if !violations.is_empty() {
            return violations;
        }

        let host = host(&self.open);
        // Section 6.13.5: a marker can have what stands in the place of an
        // fo:retrieve-table-marker, which can be for whole parts of a table.
        let is_in_place = child == FoElement::RetrieveTableMarker
            || host == Some(FoElement::Marker) && PARTS_OF_TABLES.contains(&child);
        if is_in_place {
            return violations;
        }
        let Some(level) = self.open.last_mut() else {
            return violations;
        };
        let Some(parent) = level.element else {
            return violations;
        };
        let model = parent.content_model();

        // An object that the content model names has its place in it.
        let part = |from: usize| {
            let mut parts = model.particles.iter().enumerate().skip(from);
            parts
                .find(|(_, part)| part.accepts(child))
                .map(|(part, _)| part)
        };
        if let Some(index) = part(level.part).or_else(|| part(0)) {
            level.counts[index] += 1;
            if model.choice {
                let others = level.counts.iter().enumerate();
                if others
                    .filter(|(i, count)| *i != index && **count > 0)
                    .count()
                    > 0
                {
                    let message = format!(
                        "the children of {} must all be of the same kind",
                        parent.qualified_name()
                    );
                    violations.push(Violation::new(message));
                }
            } else if index < level.part {
                violations.push(Violation::new(format!(
                    "it must come before {} in {}",
                    names(&model.particles[level.part]),
                    parent.qualified_name()
                )));
            } else if level.counts[index] > model.particles[index].max {
                violations.push(Violation::new(format!(
                    "{} can have only one",
                    parent.qualified_name()
                )));
            }
            level.part = level.part.max(index);
            return violations;
        }

        let category = child.category();
        let is_allowed = match category {
            // XSL-FO 1.1 sections 6.13.8 and 6.13.9: anywhere in a flow, which
            // has been checked
            Category::Point => true,
            _ => {
                let host = host.map(FoElement::content_model);
                model.accepts(child)
                    && (category == Category::Marker || host.is_none_or(|h| h.accepts(child)))
            }
        };
        if !is_allowed {
            violations.push(not_allowed(match host {
                Some(host) if model.accepts(child) => host,
                _ => parent,
            }));
        } else if matches!(category, Category::Marker | Category::InitialPropertySet)
            && level.has_content
        {
            violations.push(Violation::new(format!(
                "it must come before the other content of {}",
                parent.qualified_name()
            )));
        }
        violations
    }
}

fn not_allowed(parent: FoElement) -> Violation {
    Violation::new(format!(
        "it is not allowed in {}, whose content is {}",
        parent.qualified_name(),
        parent.content_model().describe()
    ))
}

fn names(part: &oxixml_fo::fo::Particle) -> String {
    let names: Vec<String> = part
        .alternatives
        .iter()
        .map(|element| element.qualified_name())
        .collect();
    names.join(" or ")
}

/// The parts of a table that a marker can have
const PARTS_OF_TABLES: [FoElement; 4] = [
    FoElement::TableHeader,
    FoElement::TableFooter,
    FoElement::TableRow,
    FoElement::TableCell,
];

/// Constraints on descendants, from the descriptions of the objects
const FORBIDDEN_DESCENDANTS: &[(FoElement, &[FoElement])] = &[
    // Section 6.6.9
    (
        FoElement::Leader,
        &[
            FoElement::Leader,
            FoElement::InlineContainer,
            FoElement::BlockContainer,
            FoElement::Float,
            FoElement::Footnote,
            FoElement::Marker,
        ],
    ),
    // Section 6.13.5
    (
        FoElement::Marker,
        &[
            FoElement::Marker,
            FoElement::RetrieveMarker,
            FoElement::RetrieveTableMarker,
        ],
    ),
    // Section 6.12.2
    (
        FoElement::Float,
        &[FoElement::Float, FoElement::Footnote, FoElement::Marker],
    ),
    // Section 6.12.3
    (
        FoElement::Footnote,
        &[FoElement::Float, FoElement::Footnote, FoElement::Marker],
    ),
];

/// Objects that must have one of these ancestors
const REQUIRED_ANCESTORS: &[(FoElement, &[FoElement])] = &[
    // Section 6.13.5
    (FoElement::Marker, &[FoElement::Flow]),
    // Section 6.13.6
    (FoElement::RetrieveMarker, &[FoElement::StaticContent]),
    // Section 6.13.7
    (
        FoElement::RetrieveTableMarker,
        &[FoElement::TableHeader, FoElement::TableFooter],
    ),
    // Sections 6.13.8 and 6.13.9
    (
        FoElement::ChangeBarBegin,
        &[FoElement::Flow, FoElement::StaticContent],
    ),
    (
        FoElement::ChangeBarEnd,
        &[FoElement::Flow, FoElement::StaticContent],
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_models_fit_into_a_level() {
        for element in FoElement::all() {
            let parts = element.content_model().particles.len();
            assert!(parts <= Level::MAX_PARTS, "{element:?} has {parts}");
        }
    }

    /// What is wrong with `child` as the first child of `parent`
    fn violations(parent: &str, child: &str) -> Vec<Violation> {
        let element = |name| {
            let element = FoElement::parse(name);
            Some(element.unwrap_or_else(|| panic!("test: {name}")))
        };
        let mut validator = NestingValidator::default();
        validator.enter(element(parent));
        validator.enter(element(child))
    }

    /// XSL-FO 1.1 sections 6.4 to 6.9 and 6.11
    #[test]
    fn children_that_are_allowed() {
        for (parent, children) in [
            (
                "root",
                &[
                    "layout-master-set",
                    "declarations",
                    "bookmark-tree",
                    "page-sequence",
                    "page-sequence-wrapper",
                ][..],
            ),
            (
                "layout-master-set",
                &["simple-page-master", "page-sequence-master", "flow-map"],
            ),
            (
                "simple-page-master",
                &[
                    "region-body",
                    "region-before",
                    "region-after",
                    "region-start",
                    "region-end",
                ],
            ),
            ("page-sequence", &["title", "static-content", "flow"]),
            ("flow", &["block", "block-container", "table", "list-block"]),
            (
                "block",
                &["block", "block-container", "inline", "external-graphic"],
            ),
            // Sections 6.6.7 and 6.9.2: (#PCDATA|%inline;|%block;)*. The
            // validator used to reject blocks in both.
            ("inline", &["inline", "block"]),
            ("basic-link", &["inline", "block"]),
            ("inline-container", &["block"]),
            ("table-and-caption", &["table-caption", "table"]),
            (
                "table",
                &["table-column", "table-header", "table-footer", "table-body"],
            ),
            ("table-body", &["table-row", "table-cell"]),
            ("table-row", &["table-cell"]),
            ("table-cell", &["block"]),
            ("list-block", &["list-item"]),
            ("list-item", &["list-item-label", "list-item-body"]),
            ("list-item-label", &["block"]),
            ("list-item-body", &["block"]),
            ("multi-switch", &["multi-case"]),
        ] {
            for child in children {
                assert_eq!(violations(parent, child), [], "{child} in {parent}");
            }
        }
    }

    #[test]
    fn children_that_are_not_allowed() {
        for (parent, children) in [
            ("root", &["block", "inline", "flow"][..]),
            ("layout-master-set", &["block"]),
            ("simple-page-master", &["block"]),
            ("page-sequence", &["block"]),
            ("region-body", &["block"]),
            ("region-before", &["block"]),
            ("flow", &["inline"]),
            ("inline-container", &["inline"]),
            ("table", &["table-row", "table-cell", "block"]),
            ("table-row", &["block"]),
            ("list-block", &["block", "list-item-body"]),
            ("list-item", &["block"]),
            ("multi-switch", &["block"]),
        ] {
            for child in children {
                let violations = violations(parent, child);
                assert_eq!(violations.len(), 1, "{child} in {parent}");
                let message = &violations[0].message;
                let expected = format!("it is not allowed in fo:{parent}, ");
                assert!(message.starts_with(&expected), "{message}");
            }
        }
    }

    /// What is wrong in elements in each other, from the outermost one on
    fn nested(names: &[&str]) -> Vec<Violation> {
        let mut validator = NestingValidator::default();
        let element = |name| Some(FoElement::parse(name).expect("test: a name"));
        let mut violations = Vec::new();
        for name in names {
            violations.extend(validator.enter(element(name)));
        }
        for _ in names {
            violations.extend(validator.leave());
        }
        violations
    }

    /// Sections 6.13.5 and 6.13.7
    #[test]
    fn markers_in_tables() {
        let retriever = "retrieve-table-marker";
        for allowed in [
            &["table-header", retriever][..],
            &["table-footer", "table-row", retriever],
            &[
                "table-header",
                "table-row",
                "table-cell",
                "block",
                "inline",
                retriever,
            ],
        ] {
            assert_eq!(nested(allowed), [], "{allowed:?}");
        }
        // In the place of a header or footer
        let missing = nested(&["table", retriever]);
        assert_eq!(missing, [Violation::new("it needs fo:table-body")]);
        for part in ["table-header", "table-footer", "table-row", "table-cell"] {
            let mut validator = NestingValidator::default();
            for name in ["flow", "marker"] {
                validator.enter(FoElement::parse(name));
            }
            assert_eq!(validator.enter(FoElement::parse(part)), [], "{part}");
        }
        for (parents, message) in [
            (
                &["table-body", "table-row", "table-cell", "block"][..],
                "it is only allowed in fo:table-header and fo:table-footer",
            ),
            (
                &["table-caption", "block"],
                "it is only allowed in fo:table-header and fo:table-footer",
            ),
        ] {
            let path = [parents, &[retriever]].concat();
            assert_eq!(nested(&path), [Violation::new(message)], "{parents:?}");
        }
        let mut validator = NestingValidator::default();
        for name in ["flow", "table-header", "marker"] {
            validator.enter(FoElement::parse(name));
        }
        let in_marker = validator.enter(FoElement::parse(retriever));
        assert_eq!(in_marker.len(), 1);
        let message = &in_marker[0].message;
        assert!(
            message.starts_with("it is not allowed in fo:marker, "),
            "{message}"
        );
    }

    #[test]
    fn required_children_and_their_order() {
        let mut validator = NestingValidator::default();
        validator.enter(Some(FoElement::ListItem));
        validator.enter(Some(FoElement::ListItemBody));
        let missing = validator.leave();
        assert_eq!(missing, [Violation::new("it needs a block-level child")]);
        let misplaced = validator.enter(Some(FoElement::ListItemLabel));
        let expected = "it must come before fo:list-item-body in fo:list-item";
        assert_eq!(misplaced, [Violation::new(expected)]);
        validator.leave();
        assert_eq!(validator.leave(), []);
    }
}
