use crate::error::{place, XsltError};
use crate::events;
use crate::loader::Loader;
use crate::names::{without_host, Names};
use fop_context::{Event, Severity};
use fop_core::tree::ElementStart;
use fop_core::xml::ParseLimits;
use fop_core::{FoTree, FoTreeBuilder, FopError};
use fop_types::Location;
use oxixml_infoset::{NodeKind, NodeRef, XdmNode};
use oxixml_xslt::{serialize, OutputProperties, ResultTree, Transformation};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// Prefix and URI, as they are in a declaration
type Scope = Vec<(String, String)>;

/// The names of the stylesheets for the locations in a tree
///
/// This is small, and does not hold the result of the transformation.
#[derive(Debug, Clone, Default)]
pub struct Origins {
    /// The stylesheets that contain an instruction at a place
    files: Arc<BTreeMap<(usize, usize), BTreeSet<String>>>,
}

impl Origins {
    /// The name of the stylesheet for a location, see [`FoResult::file_at`]
    #[must_use]
    pub fn file_at(&self, location: Location) -> Option<String> {
        let files = self.files.get(&(location.line, location.column))?;
        let files: Vec<&str> = files.iter().map(String::as_str).collect();
        Some(files.join(" or "))
    }
}

/// The result of a transformation
#[derive(Debug, Clone)]
pub struct FoResult {
    tree: ResultTree,
    /// Some parts of a stylesheet take effect only when the result is written as text:
    /// character maps and `disable-output-escaping`. Then this is the text.
    text: Option<String>,
    character_map: BTreeMap<char, String>,
    names: Names,
    origins: Origins,
}

impl FoResult {
    pub(crate) fn new(
        result: &Transformation,
        loader: &Loader,
        stylesheet: &str,
    ) -> Result<Self, XsltError> {
        for (uri, _) in result.secondary_results() {
            let name = loader.names().of(uri);
            let message = format!(
                "the document {name}, which the stylesheet makes with xsl:result-document, is \
                 not written"
            );
            loader.report(
                Event::new(events::SECONDARY_RESULT, Severity::Warning, message)
                    .with_param("uri", without_host(uri))
                    .with_param("stylesheet", stylesheet),
            );
        }
        let mut result = Self {
            tree: result.tree().clone(),
            text: None,
            character_map: result.output_properties().character_map.clone(),
            names: loader.names().clone(),
            origins: Origins::default(),
        };
        let survey = result.survey();
        if !survey.has_element {
            return Err(XsltError::NoDocument {
                found: survey.found,
            });
        }
        if survey.has_markup_in_text || !result.character_map.is_empty() {
            result.text = Some(result.to_xml());
            // The locations in the tree will be those in this text.
            result.origins = Origins::default();
        }
        Ok(result)
    }

    /// The XSL-FO document as XML, in UTF-8 and without indentation, which would change
    /// the text of the pages. The instructions of `xsl:output` that are about the
    /// writing do not count, except for character maps.
    #[must_use]
    pub fn to_xml(&self) -> String {
        if let Some(text) = &self.text {
            return text.clone();
        }
        let properties = OutputProperties {
            method_specified: true,
            character_map: self.character_map.clone(),
            ..OutputProperties::default()
        };
        serialize(&self.tree, &properties)
    }

    /// The tree for the layout
    ///
    /// The locations in it are those of the instructions of the stylesheets, see
    /// [`file_at`](Self::file_at).
    ///
    /// # Errors
    ///
    /// [`XsltError::NotFo`]
    pub fn fo_tree(&self, limits: ParseLimits) -> Result<FoTree, XsltError> {
        let builder = FoTreeBuilder::new().with_limits(limits);
        let result = match &self.text {
            Some(text) => builder.parse_str(text),
            None => self.build(builder),
        };
        result.map_err(|source| XsltError::NotFo {
            file: error_location(&source).and_then(|location| self.file_at(location)),
            source,
        })
    }

    /// The name of the stylesheet for a location in the [tree](Self::fo_tree). Several
    /// names are possible if there are instructions at the same place of several files.
    /// `None` if the location is not in a stylesheet: this is so if the document has to
    /// be written and parsed because of character maps or `disable-output-escaping`.
    #[must_use]
    pub fn file_at(&self, location: Location) -> Option<String> {
        self.origins.file_at(location)
    }

    /// What [`file_at`](Self::file_at) needs, for the time after this result, which can
    /// be large, is dropped
    #[must_use]
    pub fn origins(&self) -> Origins {
        self.origins.clone()
    }

    /// Looks at all nodes once.
    fn survey(&mut self) -> Survey {
        let mut survey = Survey {
            has_element: false,
            has_markup_in_text: false,
            found: "empty".into(),
        };
        let mut files: BTreeMap<_, BTreeSet<_>> = BTreeMap::new();
        let mut open = vec![self.tree.root()];
        while let Some(node) = open.pop() {
            match node.node_kind() {
                NodeKind::Element => survey.has_element = true,
                NodeKind::Text => {
                    let text = node.string_value();
                    if !survey.has_element && survey.found == "empty" && !text.trim().is_empty() {
                        let start: String = text.trim().chars().take(40).collect();
                        survey.found = format!("the text \"{start}\"");
                    }
                    survey.has_markup_in_text |=
                        node.store().is_unescaped_text(node.id()) && text.contains(['<', '>', '&']);
                }
                _ => {}
            }
            let (Some(file), location) = self.origin(&node) else {
                open.extend(node.children().into_iter().rev());
                continue;
            };
            files
                .entry((location.line, location.column))
                .or_default()
                .insert(file);
            open.extend(node.children().into_iter().rev());
        }
        self.origins.files = Arc::new(files);
        survey
    }

    /// Where the instruction is that has made a node
    fn origin(&self, node: &NodeRef) -> (Option<String>, Location) {
        let origin = self.tree.origin(node);
        place(origin.and_then(|origin| origin.instruction()), &self.names)
    }

    fn build(&self, builder: FoTreeBuilder) -> fop_core::Result<FoTree> {
        enum Step {
            Visit(NodeRef),
            /// The end of an element, whose namespaces were these
            Leave,
        }

        let mut events = builder.events();
        let mut scopes: Vec<Scope> = vec![Scope::new()];
        let mut steps = vec![Step::Visit(self.tree.root())];
        while let Some(step) = steps.pop() {
            let Step::Visit(node) = step else {
                scopes.pop();
                events.end_element()?;
                continue;
            };
            let (_, location) = self.origin(&node);
            match node.node_kind() {
                NodeKind::Element => {
                    let scope = namespaces(&node);
                    let outer = scopes.last().map(Vec::as_slice).unwrap_or_default();
                    let declarations = declarations(outer, &scope);
                    let attributes: Vec<_> = node
                        .attributes()
                        .iter()
                        .map(|attribute| (name(attribute, &scope).0, attribute.string_value()))
                        .collect();
                    let (name, namespace) = name(&node, &scope);
                    events.start_element(&ElementStart {
                        name: &name,
                        namespace: &namespace,
                        declarations: &declarations,
                        attributes: &attributes,
                        location,
                    })?;
                    scopes.push(scope);
                    steps.push(Step::Leave);
                }
                NodeKind::Text => events.characters(&node.string_value(), location)?,
                NodeKind::Comment => events.comment(&node.string_value())?,
                NodeKind::ProcessingInstruction => {
                    let target = node.node_name();
                    let target = target.as_ref().map_or("", |name| name.local_name());
                    events.processing_instruction(target, &node.string_value())?;
                }
                _ => {}
            }
            steps.extend(node.children().into_iter().rev().map(Step::Visit));
        }
        events.finish()
    }
}

struct Survey {
    has_element: bool,
    /// Whether there is a text that would become elements or references when written
    has_markup_in_text: bool,
    /// What there is if there is no element
    found: String,
}

/// The namespaces that can be used in an element, sorted by prefix
fn namespaces(element: &NodeRef) -> Scope {
    let mut scope: Scope = element
        .namespaces()
        .iter()
        .map(|node| {
            let prefix = node.node_name();
            let prefix = prefix.as_ref().map_or("", |name| name.local_name());
            (prefix.to_string(), node.string_value())
        })
        .filter(|(prefix, _)| prefix != "xml")
        .collect();
    scope.sort();
    scope
}

/// What an element has to declare for `scope` inside of an element with `outer`
fn declarations(outer: &[(String, String)], scope: &[(String, String)]) -> Scope {
    let mut declarations: Scope = scope
        .iter()
        .filter(|declared| !outer.contains(declared))
        .cloned()
        .collect();
    let is_default = |(prefix, uri): &(String, String)| prefix.is_empty() && !uri.is_empty();
    if outer.iter().any(is_default) && !scope.iter().any(|(prefix, _)| prefix.is_empty()) {
        declarations.push((String::new(), String::new()));
    }
    declarations
}

/// The name of an element or attribute with its prefix, and its namespace
fn name(node: &NodeRef, scope: &[(String, String)]) -> (String, String) {
    let Some(name) = node.node_name() else {
        return Default::default();
    };
    let local = name.local_name();
    let Some(namespace) = name.namespace().filter(|uri| !uri.is_empty()) else {
        return (local.to_string(), String::new());
    };
    let is_attribute = node.node_kind() == NodeKind::Attribute;
    let prefix = match name.prefix() {
        Some(prefix) => prefix,
        None if namespace == "http://www.w3.org/XML/1998/namespace" => "xml",
        // An attribute without a prefix has no namespace.
        None => scope
            .iter()
            .find(|(prefix, uri)| uri == namespace && !(is_attribute && prefix.is_empty()))
            .map_or("", |(prefix, _)| prefix),
    };
    let qualified = match prefix {
        "" => local.to_string(),
        prefix => format!("{prefix}:{local}"),
    };
    (qualified, namespace.to_string())
}

fn error_location(error: &FopError) -> Option<Location> {
    match error {
        FopError::NotAnFoDocument { location, .. }
        | FopError::LimitExceeded { location, .. }
        | FopError::XmlError { location, .. } => Some(*location),
        _ => None,
    }
}
