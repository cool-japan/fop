//! What the builder builds from: the events of a document, which come from the XML
//! parser or from a program that has the document as something else than text

use super::FoTreeBuilder;
use crate::tree::FoTree;
use crate::xml::{Namespace, XmlParser};
use crate::{FopError, Result};
use fop_types::Location;
use quick_xml::events::BytesStart;
use std::io::BufRead;

/// Names and values, in the order of the document
pub(super) type Attributes = Vec<(String, String)>;

/// An event of a document
pub(super) enum Event<'e> {
    Start(&'e dyn StartTag),
    End,
    Text(&'e str),
    CData(&'e str),
    Comment(&'e str),
    /// Target and data
    Instruction(&'e str),
}

/// The start of an element
///
/// Nothing is computed until it is asked for, so a mistake in an element that is
/// ignored does not matter.
pub(super) trait StartTag {
    fn location(&self) -> Location;
    /// The name as it is written, with its prefix
    fn qualified_name(&self) -> Result<String>;
    /// The name without the prefix, and the namespace
    fn name(&self) -> Result<(String, Namespace)>;
    /// The namespace name, if there is one
    fn namespace_name(&self) -> Option<String>;
    /// The namespace declarations as `xmlns` and `xmlns:prefix`, and the attributes
    fn all_attributes(&self) -> Result<Attributes>;
    /// The attributes without the namespace declarations
    fn attributes(&self) -> Result<Attributes>;
    /// Prefix and name of all namespaces that can be used here, sorted by prefix
    fn namespaces_in_scope(&self) -> Attributes;
}

/// A start tag from the parser, to which its namespace scope has been pushed
pub(super) struct ParsedTag<'p, R: BufRead> {
    pub(super) start: &'p BytesStart<'p>,
    pub(super) parser: &'p XmlParser<R>,
}

impl<R: BufRead> StartTag for ParsedTag<'_, R> {
    fn location(&self) -> Location {
        self.parser.location()
    }

    fn qualified_name(&self) -> Result<String> {
        self.parser.extract_cdata(self.start.name().as_ref())
    }

    fn name(&self) -> Result<(String, Namespace)> {
        self.parser.extract_name(self.start)
    }

    fn namespace_name(&self) -> Option<String> {
        let name = self.qualified_name().ok()?;
        let prefix = name.split_once(':').map_or("", |(prefix, _)| prefix);
        self.parser.resolve_prefix(prefix).map(str::to_string)
    }

    fn all_attributes(&self) -> Result<Attributes> {
        self.parser.extract_all_attributes(self.start)
    }

    fn attributes(&self) -> Result<Attributes> {
        self.parser.extract_attributes(self.start)
    }

    fn namespaces_in_scope(&self) -> Attributes {
        self.parser.snapshot_in_scope()
    }
}

/// The start of an element for [`FoEvents::start_element`]
#[derive(Debug, Clone, Copy)]
pub struct ElementStart<'a> {
    /// The name with its prefix, such as `fo:block`
    pub name: &'a str,
    /// The name of its namespace; empty if there is none
    pub namespace: &'a str,
    /// The namespaces that this element declares: prefix, which is empty for the
    /// default one, and name
    pub declarations: &'a [(String, String)],
    /// The attributes: name with its prefix, such as `xml:lang`, and value
    pub attributes: &'a [(String, String)],
    /// Where the element comes from, for messages, or [`Location::unknown`]
    pub location: Location,
}

struct GivenTag<'a> {
    element: &'a ElementStart<'a>,
    /// The declarations of all open elements, this one included
    scopes: &'a [Attributes],
}

impl StartTag for GivenTag<'_> {
    fn location(&self) -> Location {
        self.element.location
    }

    fn qualified_name(&self) -> Result<String> {
        Ok(self.element.name.to_string())
    }

    fn name(&self) -> Result<(String, Namespace)> {
        let name = self.element.name;
        let local = name.split_once(':').map_or(name, |(_, local)| local);
        let namespace = Namespace::from_uri(self.element.namespace);
        Ok((local.to_string(), namespace))
    }

    fn namespace_name(&self) -> Option<String> {
        let name = self.element.namespace;
        (!name.is_empty()).then(|| name.to_string())
    }

    fn all_attributes(&self) -> Result<Attributes> {
        let declarations = self.element.declarations.iter().map(|(prefix, uri)| {
            let name = match prefix.as_str() {
                "" => "xmlns".to_string(),
                prefix => format!("xmlns:{prefix}"),
            };
            (name, uri.clone())
        });
        Ok(declarations
            .chain(self.element.attributes.iter().cloned())
            .collect())
    }

    fn attributes(&self) -> Result<Attributes> {
        Ok(self.element.attributes.to_vec())
    }

    fn namespaces_in_scope(&self) -> Attributes {
        let mut found = std::collections::BTreeMap::new();
        for (prefix, uri) in self.scopes.iter().flatten() {
            found.insert(prefix, uri);
        }
        found
            .into_iter()
            .map(|(prefix, uri)| (prefix.clone(), uri.clone()))
            .collect()
    }
}

/// Builds a tree from the events of a document that is not text, such as the result
/// of an XSLT transformation
///
/// The events are those of a document that is well-formed; references are replaced
/// and attribute values normalized already. [`FoTreeBuilder::events`] makes one.
///
/// ```
/// use fop_core::tree::ElementStart;
/// use fop_core::FoTreeBuilder;
/// use fop_types::Location;
///
/// const FO: &str = "http://www.w3.org/1999/XSL/Format";
/// let mut events = FoTreeBuilder::new().events();
/// events.start_element(&ElementStart {
///     name: "fo:root",
///     namespace: FO,
///     declarations: &[("fo".into(), FO.into())],
///     attributes: &[("font-size".into(), "10pt".into())],
///     location: Location::unknown(),
/// })?;
/// events.end_element()?;
/// let tree = events.finish()?;
/// assert_eq!(tree.len(), 1);
/// # Ok::<(), fop_core::FopError>(())
/// ```
pub struct FoEvents {
    builder: FoTreeBuilder,
    scopes: Vec<Attributes>,
    /// Whether the root element has ended
    is_complete: bool,
}

impl FoEvents {
    pub(super) fn new(builder: FoTreeBuilder) -> Self {
        Self {
            builder,
            scopes: Vec::new(),
            is_complete: false,
        }
    }

    /// An element starts.
    ///
    /// # Errors
    ///
    /// The first element is not `fo:root`, there is a second one after its end, or
    /// more elements are open than [`ParseLimits`](crate::xml::ParseLimits) allows.
    pub fn start_element(&mut self, element: &ElementStart<'_>) -> Result<()> {
        if self.is_complete {
            return Err(FopError::XmlErrorWithLocation {
                message: format!("the document has a second root element, {}", element.name),
                location: element.location,
                suggestion: None,
            });
        }
        let maximum = self.builder.limits.max_element_depth;
        if self.scopes.len() >= maximum {
            return Err(FopError::LimitExceeded {
                limit: "element nesting depth",
                maximum,
                location: element.location,
            });
        }
        self.scopes.push(element.declarations.to_vec());
        let tag = GivenTag {
            element,
            scopes: &self.scopes,
        };
        self.builder.event(&Event::Start(&tag), element.location)
    }

    /// The innermost open element ends.
    ///
    /// # Errors
    ///
    /// No element is open.
    pub fn end_element(&mut self) -> Result<()> {
        if self.scopes.pop().is_none() {
            return Err(FopError::Generic("no element is open".into()));
        }
        self.is_complete = self.scopes.is_empty();
        self.builder.event(&Event::End, Location::unknown())
    }

    /// Character data. Several calls in a row make one text.
    ///
    /// # Errors
    ///
    /// There is text outside of the root element.
    pub fn characters(&mut self, text: &str, location: Location) -> Result<()> {
        if self.scopes.is_empty() {
            if text.chars().all(super::is_xml_space) {
                return Ok(());
            }
            return Err(FopError::XmlErrorWithLocation {
                message: format!(
                    "there is text outside of the root element: \"{}\"",
                    super::excerpt(text)
                ),
                location,
                suggestion: None,
            });
        }
        self.builder.event(&Event::Text(text), location)
    }

    /// A comment. It matters only in XML that is kept, as in
    /// `fo:instream-foreign-object`.
    ///
    /// # Errors
    ///
    /// None at present.
    pub fn comment(&mut self, text: &str) -> Result<()> {
        self.builder
            .event(&Event::Comment(text), Location::unknown())
    }

    /// A processing instruction, which matters where a comment does
    ///
    /// # Errors
    ///
    /// None at present.
    pub fn processing_instruction(&mut self, target: &str, data: &str) -> Result<()> {
        let text = match data {
            "" => target.to_string(),
            data => format!("{target} {data}"),
        };
        self.builder
            .event(&Event::Instruction(&text), Location::unknown())
    }

    /// The document ends.
    ///
    /// # Errors
    ///
    /// There was no element, or one is still open.
    pub fn finish(self) -> Result<FoTree> {
        if !self.scopes.is_empty() {
            return Err(FopError::Generic(format!(
                "{} elements are still open",
                self.scopes.len()
            )));
        }
        self.builder.finish(Location::unknown())
    }
}
