//! XMP packets (ISO 16684-1) that agree with the document information
//!
//! A packet from the user is parsed, the properties that `/Info` also has are made
//! equal to it, and everything else is kept.

use fop_types::{FopError, Result};
use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};

use super::info::Metadata;
use super::xmp_schemas::Type;
use crate::pdf::compliance::{PdfALevel, PdfCompliance};

const X: &str = "adobe:ns:meta/";
const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const DC: &str = "http://purl.org/dc/elements/1.1/";
const XMP: &str = "http://ns.adobe.com/xap/1.0/";
const PDF: &str = "http://ns.adobe.com/pdf/1.3/";
const PDFA_ID: &str = "http://www.aiim.org/pdfa/ns/id/";
const PDFUA_ID: &str = "http://www.aiim.org/pdfua/ns/id/";
const EXTENSION: &str = "http://www.aiim.org/pdfa/ns/extension/";
const EXTENSION_SCHEMA: &str = "http://www.aiim.org/pdfa/ns/schema#";
const EXTENSION_PROPERTY: &str = "http://www.aiim.org/pdfa/ns/property#";
const XML: &str = "http://www.w3.org/XML/1998/namespace";
const XMLNS: &str = "http://www.w3.org/2000/xmlns/";

/// Prefixes that packets use without declaring them
const WELL_KNOWN: [(&str, &str); 7] = [
    ("x", X),
    ("rdf", RDF),
    ("dc", DC),
    ("xmp", XMP),
    ("pdf", PDF),
    ("pdfaid", PDFA_ID),
    ("pdfuaid", PDFUA_ID),
];

/// Nesting of elements beyond which a packet is refused
const MAX_DEPTH: usize = 100;

/// Container of the values of a property
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    /// The value itself
    Simple,
    /// `rdf:Alt` of texts by language
    Alternatives,
    /// `rdf:Seq`
    Sequence,
    /// `rdf:Bag`
    Unordered,
}

impl Form {
    fn container(self) -> Option<&'static str> {
        match self {
            Self::Simple => None,
            Self::Alternatives => Some("Alt"),
            Self::Sequence => Some("Seq"),
            Self::Unordered => Some("Bag"),
        }
    }
}

/// Dublin Core properties whose values need a container
const DC_FORMS: [(&str, Form); 11] = [
    ("title", Form::Alternatives),
    ("description", Form::Alternatives),
    ("rights", Form::Alternatives),
    ("creator", Form::Sequence),
    ("date", Form::Sequence),
    ("contributor", Form::Unordered),
    ("language", Form::Unordered),
    ("publisher", Form::Unordered),
    ("relation", Form::Unordered),
    ("subject", Form::Unordered),
    ("type", Form::Unordered),
];

/// Properties of a packet that `/Info` also has
#[derive(Debug, Clone, Default)]
pub(crate) struct PacketFields {
    pub title: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
    pub keywords: Option<String>,
    pub creator_tool: Option<String>,
    pub created: Option<String>,
    pub modified: Option<String>,
    pub trapped: Option<String>,
    pub language: Option<String>,
}

#[derive(Debug, Clone)]
struct Attribute {
    name: String,
    namespace: String,
    value: String,
}

#[derive(Default, Debug, Clone)]
struct Element {
    name: String,
    namespace: String,
    attributes: Vec<Attribute>,
    children: Vec<Node>,
}

#[derive(Debug, Clone)]
enum Node {
    Element(Element),
    Text(String),
}

fn local(name: &str) -> &str {
    name.split_once(':').map_or(name, |(_, local)| local)
}

impl Element {
    fn new(name: &str, namespace: &str) -> Self {
        Self {
            name: name.to_string(),
            namespace: namespace.to_string(),
            attributes: Vec::new(),
            children: Vec::new(),
        }
    }

    fn declare(mut self, prefix: &str, uri: &str) -> Self {
        self.attributes.push(Attribute {
            name: format!("xmlns:{prefix}"),
            namespace: XMLNS.to_string(),
            value: uri.to_string(),
        });
        self
    }

    fn is(&self, namespace: &str, name: &str) -> bool {
        self.namespace == namespace && local(&self.name) == name
    }

    fn elements(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|node| match node {
            Node::Element(element) => Some(element),
            Node::Text(_) => None,
        })
    }

    fn elements_mut(&mut self) -> impl Iterator<Item = &mut Element> {
        self.children.iter_mut().filter_map(|node| match node {
            Node::Element(element) => Some(element),
            Node::Text(_) => None,
        })
    }

    /// The first element with a name, this one included
    fn find(&self, namespace: &str, name: &str) -> Option<&Element> {
        if self.is(namespace, name) {
            return Some(self);
        }
        self.elements()
            .find_map(|child| child.find(namespace, name))
    }

    fn find_mut(&mut self, namespace: &str, name: &str) -> Option<&mut Element> {
        if self.is(namespace, name) {
            return Some(self);
        }
        self.elements_mut()
            .find_map(|child| child.find_mut(namespace, name))
    }

    fn text(&self) -> String {
        self.children
            .iter()
            .map(|node| match node {
                Node::Text(text) => text.clone(),
                Node::Element(element) => element.text(),
            })
            .collect()
    }

    /// The form of a property and its values with their languages
    fn values(&self) -> (Form, Vec<(Option<&str>, String)>) {
        for form in [Form::Alternatives, Form::Sequence, Form::Unordered] {
            let container = form
                .container()
                .and_then(|name| self.elements().find(|child| child.is(RDF, name)));
            if let Some(container) = container {
                let items = container.elements().filter(|item| item.is(RDF, "li"));
                let values = items.map(|item| (item.language(), item.text())).collect();
                return (form, values);
            }
        }
        (Form::Simple, vec![(self.language(), self.text())])
    }

    fn language(&self) -> Option<&str> {
        self.attributes
            .iter()
            .find(|a| a.namespace == XML && local(&a.name) == "lang")
            .map(|a| a.value.as_str())
    }

    fn write(&self, out: &mut String) {
        out.push('<');
        out.push_str(&self.name);
        for attribute in &self.attributes {
            out.push(' ');
            out.push_str(&attribute.name);
            out.push_str("=\"");
            escape(&attribute.value, true, out);
            out.push('"');
        }
        if self.children.is_empty() {
            out.push_str("/>");
            return;
        }
        out.push('>');
        for child in &self.children {
            match child {
                Node::Text(text) => escape(text, false, out),
                Node::Element(element) => element.write(out),
            }
        }
        out.push_str("</");
        out.push_str(&self.name);
        out.push('>');
    }
}

fn escape(text: &str, in_attribute: bool, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\r' => out.push_str("&#13;"),
            '"' if in_attribute => out.push_str("&quot;"),
            '\t' | '\n' if in_attribute => out.push_str(&format!("&#{};", u32::from(c))),
            // Characters that XML 1.0 does not have
            '\u{0}'..='\u{8}'
            | '\u{B}'
            | '\u{C}'
            | '\u{E}'..='\u{1F}'
            | '\u{FFFE}'
            | '\u{FFFF}' => out.push('\u{FFFD}'),
            _ => out.push(c),
        }
    }
}

fn malformed(message: impl std::fmt::Display) -> FopError {
    FopError::Generic(format!("the XMP packet is not well-formed: {message}"))
}

/// Builds the tree of a packet
struct TreeBuilder {
    /// Elements that are open, outermost first
    open: Vec<Element>,
    root: Option<Element>,
    /// Well-known prefixes that were used without a declaration
    undeclared: Vec<(&'static str, &'static str)>,
}

impl TreeBuilder {
    fn resolve(&mut self, prefix: &str, attributes: &[(String, String)]) -> Result<String> {
        match prefix {
            "xml" => return Ok(XML.to_string()),
            "xmlns" => return Ok(XMLNS.to_string()),
            _ => {}
        }
        let declaration = if prefix.is_empty() {
            "xmlns".to_string()
        } else {
            format!("xmlns:{prefix}")
        };
        let own = attributes.iter().find(|(name, _)| *name == declaration);
        if let Some((_, uri)) = own {
            return Ok(uri.clone());
        }
        let inherited = self.open.iter().rev().find_map(|element| {
            let found = element.attributes.iter().find(|a| a.name == declaration);
            found.map(|a| a.value.clone())
        });
        if let Some(uri) = inherited {
            return Ok(uri);
        }
        if prefix.is_empty() {
            return Ok(String::new());
        }
        let known = WELL_KNOWN.iter().find(|(known, _)| *known == prefix);
        let Some(known) = known else {
            return Err(malformed(format!("the prefix {prefix}: is not declared")));
        };
        if !self.undeclared.contains(known) {
            self.undeclared.push(*known);
        }
        Ok(known.1.to_string())
    }

    fn start(&mut self, reader: &Reader<&[u8]>, start: &BytesStart<'_>) -> Result<()> {
        if self.open.is_empty() && self.root.is_some() {
            return Err(malformed("there is more than one root element"));
        }
        if self.open.len() >= MAX_DEPTH {
            return Err(malformed("the elements are nested too deeply"));
        }
        let utf8 = |bytes: &[u8]| {
            std::str::from_utf8(bytes)
                .map(str::to_string)
                .map_err(malformed)
        };
        let mut attributes = Vec::new();
        for attribute in start.attributes() {
            let attribute = attribute.map_err(malformed)?;
            let value = attribute
                .decoded_and_normalized_value(XmlVersion::Implicit1_0, reader.decoder())
                .map_err(malformed)?;
            attributes.push((utf8(attribute.key.as_ref())?, value.into_owned()));
        }
        let name = utf8(start.name().as_ref())?;
        let prefix = |name: &str| {
            name.split_once(':')
                .map(|(prefix, _)| prefix.to_string())
                .unwrap_or_default()
        };
        let mut element = Element::new(&name, &self.resolve(&prefix(&name), &attributes)?);
        for (name, value) in &attributes {
            let namespace = match prefix(name) {
                _ if name == "xmlns" => XMLNS.to_string(),
                // Attributes without a prefix are in no namespace.
                prefix if prefix.is_empty() => String::new(),
                prefix => self.resolve(&prefix, &attributes)?,
            };
            element.attributes.push(Attribute {
                name: name.clone(),
                namespace,
                value: value.clone(),
            });
        }
        self.open.push(element);
        Ok(())
    }

    fn end(&mut self) -> Result<()> {
        let element = self
            .open
            .pop()
            .ok_or_else(|| malformed("an end tag has no start tag"))?;
        match self.open.last_mut() {
            Some(parent) => parent.children.push(Node::Element(element)),
            None => self.root = Some(element),
        }
        Ok(())
    }

    fn text(&mut self, text: &str) -> Result<()> {
        match self.open.last_mut() {
            Some(parent) => parent.children.push(Node::Text(text.to_string())),
            None if text
                .trim_matches(['\u{FEFF}', ' ', '\t', '\r', '\n'])
                .is_empty() => {}
            None => return Err(malformed("there is text outside the root element")),
        }
        Ok(())
    }
}

fn parse(packet: &str) -> Result<Element> {
    let mut reader = Reader::from_str(packet.trim_start_matches('\u{FEFF}'));
    let mut tree = TreeBuilder {
        open: Vec::new(),
        root: None,
        undeclared: Vec::new(),
    };
    loop {
        match reader.read_event().map_err(malformed)? {
            Event::Start(start) => tree.start(&reader, &start)?,
            Event::Empty(start) => {
                tree.start(&reader, &start)?;
                tree.end()?;
            }
            Event::End(_) => tree.end()?,
            Event::Text(text) => tree.text(&text.xml10_content().map_err(malformed)?)?,
            Event::CData(text) => tree.text(&text.xml10_content().map_err(malformed)?)?,
            Event::GeneralRef(reference) => {
                let character = match reference.resolve_char_ref().map_err(malformed)? {
                    Some(character) => character,
                    None => match reference.as_ref() {
                        b"amp" => '&',
                        b"lt" => '<',
                        b"gt" => '>',
                        b"quot" => '"',
                        b"apos" => '\'',
                        name => {
                            return Err(malformed(format!(
                                "the entity &{}; is not declared",
                                String::from_utf8_lossy(name)
                            )))
                        }
                    },
                };
                tree.text(character.encode_utf8(&mut [0; 4]))?;
            }
            Event::DocType(_) => {
                return Err(malformed("a document type declaration is not allowed"))
            }
            Event::Decl(_) | Event::PI(_) | Event::Comment(_) => {}
            Event::Eof => break,
        }
    }
    if let Some(element) = tree.open.last() {
        return Err(malformed(format!("<{}> is not closed", element.name)));
    }
    let mut root = tree
        .root
        .ok_or_else(|| malformed("there is no root element"))?;
    for (prefix, uri) in tree.undeclared {
        root = root.declare(prefix, uri);
    }
    Ok(root)
}

/// The descriptions whose children are the properties of the document
fn descriptions(root: &Element) -> Vec<&Element> {
    match root.find(RDF, "RDF") {
        Some(rdf) => rdf
            .elements()
            .filter(|child| child.is(RDF, "Description"))
            .collect(),
        // A fragment
        None => vec![root],
    }
}

/// The values of a property
fn property(root: &Element, namespace: &str, name: &str) -> Option<(Form, Vec<String>)> {
    for description in descriptions(root) {
        let element = if description.is(namespace, name) {
            Some(description)
        } else {
            description
                .elements()
                .find(|child| child.is(namespace, name))
        };
        if let Some(element) = element {
            let (form, mut values) = element.values();
            if form == Form::Alternatives {
                // The default language comes first.
                values.sort_by_key(|(language, _)| *language != Some("x-default"));
            }
            return Some((form, values.into_iter().map(|(_, text)| text).collect()));
        }
        let attribute = (description.attributes.iter())
            .find(|a| a.namespace == namespace && local(&a.name) == name);
        if let Some(attribute) = attribute {
            return Some((Form::Simple, vec![attribute.value.clone()]));
        }
    }
    None
}

/// The first value of a property, without white space around it
pub(crate) fn first_value(packet: &Packet, name: &str) -> Option<String> {
    non_empty(property(&packet.root, DC, name)?.1.into_iter().next())
}

fn non_empty(text: Option<String>) -> Option<String> {
    text.map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
}

/// All creators, joined in the way that `/Author` lists several
pub(crate) fn authors(packet: &Packet) -> Option<String> {
    let (_, values) = property(&packet.root, DC, "creator")?;
    non_empty(Some(join_authors(&values)))
}

fn join_authors(values: &[String]) -> String {
    let names: Vec<_> = values.iter().map(|value| value.trim()).collect();
    names.join("; ")
}

/// A property as others see it
#[derive(Debug, Clone)]
pub(crate) struct PropertyView {
    pub namespace: String,
    /// Without the prefix
    pub name: String,
    /// With the prefix that the packet has for it
    pub qualified: String,
    /// `Alt`, `Bag` or `Seq`
    pub container: Option<&'static str>,
    /// The values with their languages
    pub values: Vec<(Option<String>, String)>,
}

/// A packet that was parsed
#[derive(Debug, Clone)]
pub(crate) struct Packet {
    root: Element,
}

impl Packet {
    /// Parse a packet, with or without `<?xpacket?>` around it
    pub fn parse(packet: &str) -> Result<Self> {
        parse(packet).map(|root| Self { root })
    }

    /// Whether this is an XMP packet at all and not something else in XML
    pub fn is_xmp(&self) -> bool {
        self.root.is(X, "xmpmeta") || self.root.is(RDF, "RDF")
    }

    /// The properties that `/Info` also has
    pub fn fields(&self) -> PacketFields {
        let simple = |namespace, name| {
            non_empty(property(&self.root, namespace, name)?.1.into_iter().next())
        };
        PacketFields {
            title: first_value(self, "title"),
            author: authors(self),
            subject: first_value(self, "description"),
            keywords: simple(PDF, "Keywords"),
            creator_tool: simple(XMP, "CreatorTool"),
            created: simple(XMP, "CreateDate"),
            modified: simple(XMP, "ModifyDate"),
            trapped: simple(PDF, "Trapped"),
            language: simple(DC, "language"),
        }
    }

    /// The properties of the document
    pub fn properties(&self) -> Vec<PropertyView> {
        let mut found = Vec::new();
        for description in descriptions(&self.root) {
            for element in description.elements() {
                let (form, values) = element.values();
                let values = values.into_iter();
                found.push(PropertyView {
                    namespace: element.namespace.clone(),
                    name: local(&element.name).to_string(),
                    qualified: element.name.clone(),
                    container: form.container(),
                    values: values
                        .map(|(language, text)| (language.map(str::to_string), text))
                        .collect(),
                });
            }
            for attribute in &description.attributes {
                if ![XMLNS, RDF, XML, ""].contains(&attribute.namespace.as_str()) {
                    found.push(PropertyView {
                        namespace: attribute.namespace.clone(),
                        name: local(&attribute.name).to_string(),
                        qualified: attribute.name.clone(),
                        container: None,
                        values: vec![(None, attribute.value.clone())],
                    });
                }
            }
        }
        found
    }

    /// Whether an extension schema of the packet describes a property
    pub fn describes(&self, namespace: &str, name: &str) -> bool {
        let schemas = extension_schemas(&self.root);
        schemas.iter().any(|schema| schema.has(namespace, name))
    }

    /// Names of the properties that are in none of the schemas predefined for a level of PDF/A,
    /// and in no extension schema of the packet
    pub fn undefined_properties(&self, level: PdfALevel) -> Vec<String> {
        let is_undefined = |property: &&PropertyView| {
            let (namespace, name) = (&property.namespace, &property.name);
            Type::of(namespace, name, level).is_none() && !self.describes(namespace, name)
        };
        self.names_of(is_undefined)
    }

    /// Names of the predefined properties whose values are not of the type of the property
    pub fn wrong_properties(&self, level: PdfALevel) -> Vec<String> {
        let is_wrong = |property: &&PropertyView| {
            let kind = Type::of(&property.namespace, &property.name, level);
            kind.is_some_and(|kind| !kind.fits(property))
        };
        self.names_of(is_wrong)
    }

    fn names_of(&self, is_wanted: impl Fn(&&PropertyView) -> bool) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        for property in self.properties().iter().filter(is_wanted) {
            if !names.contains(&property.qualified) {
                names.push(property.qualified.clone());
            }
        }
        names
    }
}

/// The description of a schema in a packet (ISO 19005-1, 6.7.8; ISO 19005-2, 6.6.2.3)
#[derive(Debug)]
struct ExtensionSchema {
    uri: String,
    properties: Vec<String>,
}

impl ExtensionSchema {
    fn has(&self, namespace: &str, name: &str) -> bool {
        self.uri == namespace && self.properties.iter().any(|property| property == name)
    }
}

impl Element {
    /// A field of a structure, which can be an element or an attribute, and be in an
    /// `rdf:Description` of its own (ISO 16684-1, 7.9.2)
    fn field(&self, namespace: &str, name: &str) -> Option<String> {
        let attribute = (self.attributes.iter())
            .find(|a| a.namespace == namespace && local(&a.name) == name)
            .map(|a| a.value.clone());
        let element = || {
            let field = self.elements().find(|child| child.is(namespace, name))?;
            Some(field.text())
        };
        let inner = || {
            let inner = self.elements().find(|child| child.is(RDF, "Description"))?;
            inner.field(namespace, name)
        };
        non_empty(attribute.or_else(element).or_else(inner))
    }

    /// The structures in the array of a field
    fn structures(&self, namespace: &str, name: &str) -> Vec<&Element> {
        let field = self.elements().find(|child| child.is(namespace, name));
        let Some(field) = field else {
            let inner = self.elements().find(|child| child.is(RDF, "Description"));
            return inner.map_or_else(Vec::new, |inner| inner.structures(namespace, name));
        };
        let arrays = field.elements().filter(|array| array.namespace == RDF);
        let items = arrays.flat_map(Element::elements);
        items.filter(|item| item.is(RDF, "li")).collect()
    }
}

/// The extension schemas that say everything that they have to
fn extension_schemas(root: &Element) -> Vec<ExtensionSchema> {
    let descriptions = descriptions(root).into_iter();
    let schemas = descriptions.flat_map(|of| of.structures(EXTENSION, "schemas"));
    let complete = schemas.filter_map(|schema| {
        schema.field(EXTENSION_SCHEMA, "schema")?;
        schema.field(EXTENSION_SCHEMA, "prefix")?;
        let properties = schema.structures(EXTENSION_SCHEMA, "property").into_iter();
        let properties = properties.filter_map(|property| {
            for field in ["valueType", "description"] {
                property.field(EXTENSION_PROPERTY, field)?;
            }
            let category = property.field(EXTENSION_PROPERTY, "category")?;
            matches!(category.as_str(), "internal" | "external")
                .then(|| property.field(EXTENSION_PROPERTY, "name"))?
        });
        Some(ExtensionSchema {
            uri: schema.field(EXTENSION_SCHEMA, "namespaceURI")?,
            properties: properties.collect(),
        })
    });
    complete.collect()
}

/// The packet of a document: what the user supplied, made to agree with `/Info`
pub(crate) fn build(
    packet: Option<&Packet>,
    metadata: &Metadata,
    compliance: PdfCompliance,
    version: (u32, u32),
) -> Result<String> {
    let level = compliance.pdfa();
    let mut root = match packet {
        Some(packet) => packet.root.clone(),
        None => Element::new("x:xmpmeta", X).declare("x", X),
    };
    if root.is(RDF, "RDF") {
        let mut outer = Element::new("x:xmpmeta", X).declare("x", X);
        outer.children.push(Node::Element(root));
        root = outer;
    }
    if !root.is(X, "xmpmeta") {
        return Err(FopError::Generic(format!(
            "the root element of the XMP packet has to be <x:xmpmeta> (adobe:ns:meta/) or \
             <rdf:RDF>, not <{}> of the namespace {:?}",
            root.name, root.namespace
        )));
    }
    if root.find(RDF, "RDF").is_none() {
        root.children.push(Node::Element(
            Element::new("rdf:RDF", RDF).declare("rdf", RDF),
        ));
    }

    let date = |date: Option<super::info::PdfDate>| date.map(super::info::PdfDate::to_xmp);
    // No predefined schema of PDF/A has `pdf:Trapped`, and `/Info` may say it alone.
    let trapped = metadata.trapped.clone().filter(|_| level.is_none());
    let version = format!("{}.{}", version.0, version.1);
    let has_version = property(&root, PDF, "PDFVersion").is_some();
    let wanted: [(&str, &str, Form, Option<String>); 10] = [
        (DC, "dc:title", Form::Alternatives, metadata.title.clone()),
        (DC, "dc:creator", Form::Sequence, metadata.author.clone()),
        (
            DC,
            "dc:description",
            Form::Alternatives,
            metadata.subject.clone(),
        ),
        (PDF, "pdf:Keywords", Form::Simple, metadata.keywords.clone()),
        (PDF, "pdf:Producer", Form::Simple, metadata.producer.clone()),
        (
            XMP,
            "xmp:CreatorTool",
            Form::Simple,
            metadata.creator.clone(),
        ),
        (XMP, "xmp:CreateDate", Form::Simple, date(metadata.created)),
        (XMP, "xmp:ModifyDate", Form::Simple, date(metadata.modified)),
        (PDF, "pdf:Trapped", Form::Simple, trapped),
        (
            PDF,
            "pdf:PDFVersion",
            Form::Simple,
            has_version.then_some(version),
        ),
    ];
    let mut properties = Vec::new();
    for (namespace, name, form, value) in wanted {
        let present = property(&root, namespace, local(name));
        if let (Some(value), Some((present, texts))) = (&value, &present) {
            let same = if form == Form::Sequence && level.is_none_or(|level| level.part() != 1) {
                join_authors(texts) == *value
            } else if form == Form::Sequence {
                // PDF/A-1 compares /Author with a sequence of one entry
                // (ISO 19005-1:2005/Cor.1, 6.7.3).
                texts.len() == 1 && texts[0] == *value
            } else {
                texts.first() == Some(value)
            };
            if same && *present == form {
                continue;
            }
        }
        remove(&mut root, namespace, local(name));
        if let Some(value) = value {
            properties.push(make_property(name, namespace, form, &value));
        }
    }
    if property(&root, DC, "format").is_none() {
        properties.push(make_property(
            "dc:format",
            DC,
            Form::Simple,
            "application/pdf",
        ));
    }
    // A packet must not claim a conformance that nobody has checked.
    for (namespace, name) in [
        (PDFA_ID, "part"),
        (PDFA_ID, "conformance"),
        (PDFA_ID, "amd"),
        (PDFA_ID, "corr"),
        (PDFUA_ID, "part"),
    ] {
        remove(&mut root, namespace, name);
    }
    if let Some(level) = level {
        let part = level.part().to_string();
        properties.push(make_property("pdfaid:part", PDFA_ID, Form::Simple, &part));
        properties.push(make_property(
            "pdfaid:conformance",
            PDFA_ID,
            Form::Simple,
            level.conformance(),
        ));
    }
    if compliance.requires_pdfua() {
        properties.push(make_property("pdfuaid:part", PDFUA_ID, Form::Simple, "1"));
    }

    if let Some(rdf) = root.find_mut(RDF, "RDF") {
        put_dublin_core_in_containers(rdf);
        // All descriptions of a packet are about the same resource (7.4).
        let about = rdf.elements().find_map(|description| {
            let found = (description.attributes.iter())
                .find(|a| a.namespace == RDF && local(&a.name) == "about");
            found.map(|a| a.value.clone())
        });
        let mut description = Element::new("rdf:Description", RDF).declare("rdf", RDF);
        description.attributes.push(Attribute {
            name: "rdf:about".to_string(),
            namespace: RDF.to_string(),
            value: about.unwrap_or_default(),
        });
        for (prefix, uri) in WELL_KNOWN {
            if properties.iter().any(|p: &Element| p.namespace == uri) {
                description = description.declare(prefix, uri);
            }
        }
        for property in properties {
            description.children.push(Node::Text("\n  ".to_string()));
            description.children.push(Node::Element(property));
        }
        description.children.push(Node::Text("\n".to_string()));
        rdf.children.push(Node::Text("\n".to_string()));
        rdf.children.push(Node::Element(description));
        rdf.children.push(Node::Text("\n".to_string()));
    }
    if level.is_some() && compliance.requires_pdfua() {
        describe_pdfua(&mut root)?;
    }

    let mut out = String::from("<?xpacket begin=\"\u{FEFF}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n");
    root.write(&mut out);
    out.push_str("\n<?xpacket end=\"w\"?>");
    Ok(out)
}

/// The description of `pdfuaid:part` that PDF/A wants, which does not know that schema
const PDFUA_SCHEMA: &str = r##"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:pdfaExtension="http://www.aiim.org/pdfa/ns/extension/" xmlns:pdfaSchema="http://www.aiim.org/pdfa/ns/schema#" xmlns:pdfaProperty="http://www.aiim.org/pdfa/ns/property#">
  <pdfaExtension:schemas><rdf:Bag xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:li xmlns:pdfaSchema="http://www.aiim.org/pdfa/ns/schema#" xmlns:pdfaProperty="http://www.aiim.org/pdfa/ns/property#" xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" rdf:parseType="Resource">
    <pdfaSchema:schema>PDF/UA Universal Accessibility Schema</pdfaSchema:schema>
    <pdfaSchema:namespaceURI>http://www.aiim.org/pdfua/ns/id/</pdfaSchema:namespaceURI>
    <pdfaSchema:prefix>pdfuaid</pdfaSchema:prefix>
    <pdfaSchema:property><rdf:Seq><rdf:li rdf:parseType="Resource">
      <pdfaProperty:name>part</pdfaProperty:name>
      <pdfaProperty:valueType>Integer</pdfaProperty:valueType>
      <pdfaProperty:category>internal</pdfaProperty:category>
      <pdfaProperty:description>Part of ISO 14289 that the document conforms to</pdfaProperty:description>
    </rdf:li></rdf:Seq></pdfaSchema:property>
  </rdf:li></rdf:Bag></pdfaExtension:schemas>
</rdf:Description></rdf:RDF>"##;

/// Adds that description, to the ones of the packet if it has any.
fn describe_pdfua(root: &mut Element) -> Result<()> {
    if (extension_schemas(root).iter()).any(|schema| schema.has(PDFUA_ID, "part")) {
        return Ok(());
    }
    let mut ours = Packet::parse(PDFUA_SCHEMA)?.root;
    if let Some(known) = root.find_mut(EXTENSION, "schemas") {
        let array = ours.find_mut(RDF, "Bag").map(std::mem::take);
        let known = known.elements_mut().find(|array| array.namespace == RDF);
        if let (Some(array), Some(known)) = (array, known) {
            known.children.extend(array.children);
        }
        return Ok(());
    }
    if let Some(rdf) = root.find_mut(RDF, "RDF") {
        let ours = ours.children.into_iter();
        rdf.children
            .extend(ours.filter(|child| matches!(child, Node::Element(_))));
        rdf.children.push(Node::Text("\n".to_string()));
    }
    Ok(())
}

/// Remove a property wherever it is given
fn remove(root: &mut Element, namespace: &str, name: &str) {
    let Some(rdf) = root.find_mut(RDF, "RDF") else {
        return;
    };
    for description in rdf.elements_mut() {
        description
            .children
            .retain(|node| !matches!(node, Node::Element(element) if element.is(namespace, name)));
        description
            .attributes
            .retain(|a| !(a.namespace == namespace && local(&a.name) == name));
    }
}

fn make_property(name: &str, namespace: &str, form: Form, value: &str) -> Element {
    let mut property = Element::new(name, namespace);
    property.children = values_in_form(form, vec![Node::Text(value.to_string())]);
    property
}

/// Put the content of a simple property into the container of a form
fn values_in_form(form: Form, content: Vec<Node>) -> Vec<Node> {
    let Some(name) = form.container() else {
        return content;
    };
    let mut item = Element::new("rdf:li", RDF);
    if form == Form::Alternatives {
        item.attributes.push(Attribute {
            name: "xml:lang".to_string(),
            namespace: XML.to_string(),
            value: "x-default".to_string(),
        });
    }
    item.children = content;
    let mut container = Element::new(&format!("rdf:{name}"), RDF).declare("rdf", RDF);
    container.children.push(Node::Element(item));
    vec![Node::Element(container)]
}

/// Dublin Core properties given as plain text have the wrong type in XMP (8.3)
fn put_dublin_core_in_containers(rdf: &mut Element) {
    for description in rdf.elements_mut() {
        // An attribute has room for a simple value only.
        let (moved, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut description.attributes)
            .into_iter()
            .partition(|a| {
                a.namespace == DC && DC_FORMS.iter().any(|(name, _)| *name == local(&a.name))
            });
        description.attributes = kept;
        for attribute in moved {
            let mut property = Element::new(&attribute.name, DC);
            property.children.push(Node::Text(attribute.value));
            description.children.push(Node::Element(property));
        }
        for property in description.elements_mut().filter(|p| p.namespace == DC) {
            let form = DC_FORMS.iter().find(|(name, _)| property.is(DC, name));
            if let Some((_, form)) = form {
                if property.elements().next().is_none() && !property.text().trim().is_empty() {
                    let content = std::mem::take(&mut property.children);
                    property.children = values_in_form(*form, content);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::info::PdfDate;
    use super::*;

    fn metadata(title: &str) -> Metadata {
        Metadata {
            title: Some(title.to_string()),
            producer: Some("P".to_string()),
            created: PdfDate::parse_pdf("D:20260102030405Z"),
            ..Default::default()
        }
    }

    fn value(packet: &str, namespace: &str, name: &str) -> Option<(Form, Vec<String>)> {
        property(&parse(packet).expect("test: well-formed"), namespace, name)
    }

    fn texts(values: &[&str]) -> Vec<String> {
        values.iter().map(|text| text.to_string()).collect()
    }

    #[test]
    fn values_are_escaped() {
        let title = "A & B <c> \"d\" ]]> \u{1}";
        let packet = build(None, &metadata(title), PdfCompliance::Standard, (1, 4))
            .expect("test: buildable");
        assert!(packet.contains("A &amp; B &lt;c&gt;"), "{packet}");
        assert_eq!(
            value(&packet, DC, "title"),
            Some((Form::Alternatives, texts(&["A & B <c> \"d\" ]]> \u{FFFD}"])))
        );
        assert_eq!(
            value(&packet, XMP, "CreateDate"),
            Some((Form::Simple, texts(&["2026-01-02T03:04:05Z"])))
        );
        assert_eq!(value(&packet, PDFA_ID, "part"), None);
    }

    const USER: &str = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
<r:RDF xmlns:r="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
<r:Description r:about="uuid:1" xmlns:d="http://purl.org/dc/elements/1.1/"
  xmlns:p="http://ns.adobe.com/pdf/1.3/" xmlns:acme="http://example.com/acme"
  xmlns:pdfaid="http://www.aiim.org/pdfa/ns/id/" pdfaid:part="1" p:Producer="Other">
<d:title><r:Alt><r:li xml:lang="de">Titel</r:li><r:li xml:lang="x-default">Title</r:li></r:Alt></d:title>
<d:creator><r:Seq><r:li>Ann</r:li><r:li>Bob &amp; Co</r:li></r:Seq></d:creator>
<d:rights>CC-BY</d:rights>
<acme:Order>42</acme:Order>
</r:Description></r:RDF></x:xmpmeta>"#;

    #[test]
    fn prefixes_do_not_matter_when_reading() {
        let packet = Packet::parse(USER).expect("test: well-formed");
        let fields = packet.fields();
        assert_eq!(fields.title.as_deref(), Some("Title"));
        assert_eq!(fields.author.as_deref(), Some("Ann; Bob & Co"));
        assert_eq!(packet.undefined_properties(PdfALevel::A1b), ["acme:Order"]);
    }

    #[test]
    fn consistent_and_foreign_properties_are_kept() {
        let packet = Packet::parse(USER).expect("test: well-formed");
        let mut metadata = metadata("Title");
        metadata.author = packet.fields().author;
        let out = build(Some(&packet), &metadata, PdfCompliance::Standard, (1, 4)).expect("test");
        assert!(out.contains("Titel"), "the translation is kept: {out}");
        assert!(out.contains("<acme:Order>42</acme:Order>"));
        assert_eq!(
            value(&out, DC, "creator"),
            Some((Form::Sequence, texts(&["Ann", "Bob & Co"])))
        );
        assert_eq!(
            value(&out, DC, "rights"),
            Some((Form::Alternatives, texts(&["CC-BY"])))
        );
        assert_eq!(
            value(&out, PDF, "Producer"),
            Some((Form::Simple, texts(&["P"])))
        );
        assert!(!out.contains("Other"), "one producer only: {out}");
        assert_eq!(value(&out, PDFA_ID, "part"), None, "no unchecked claim");
        assert_eq!(out.matches("about=\"uuid:1\"").count(), 2);
    }

    /// ISO 19005-1, 6.7.8: a property outside the predefined schemas needs an extension
    /// schema, and so does one that a predefined schema does not have.
    #[test]
    fn properties_that_no_schema_has() {
        let packet = Packet::parse(
            "<x:xmpmeta><rdf:RDF><rdf:Description pdf:Trapped=\"False\" dc:rights=\"R\">\
             <dc:titel>T</dc:titel><dc:source>S</dc:source><xmp:Label>L</xmp:Label>\
             <q:NPages xmlns:q=\"http://ns.adobe.com/xap/1.0/t/pg/\">3</q:NPages>\
             </rdf:Description></rdf:RDF></x:xmpmeta>",
        )
        .expect("test: well-formed");
        assert_eq!(
            packet.undefined_properties(PdfALevel::A1b),
            ["dc:titel", "xmp:Label", "pdf:Trapped"]
        );
    }

    /// An attribute cannot hold the array that `dc:rights` and others are.
    #[test]
    fn attributes_with_the_wrong_type_become_elements() {
        let packet = Packet::parse(
            "<x:xmpmeta><rdf:RDF><rdf:Description dc:rights=\"A &amp; B\" dc:source=\"S\"/>\
             </rdf:RDF></x:xmpmeta>",
        )
        .expect("test: well-formed");
        let out =
            build(Some(&packet), &metadata("T"), PdfCompliance::PdfA1b, (1, 4)).expect("test");
        assert_eq!(
            value(&out, DC, "rights"),
            Some((Form::Alternatives, texts(&["A & B"])))
        );
        assert!(out.contains("<rdf:Description dc:source=\"S\">"), "{out}");
    }

    #[test]
    fn conflicting_properties_are_replaced() {
        let packet = Packet::parse(USER).expect("test: well-formed");
        let mut metadata = metadata("New");
        metadata.author = Some("Ann; Bob & Co".to_string());
        let out = build(Some(&packet), &metadata, PdfCompliance::PdfA1b, (1, 4)).expect("test");
        assert!(!out.contains("Titel"));
        assert_eq!(
            value(&out, DC, "title"),
            Some((Form::Alternatives, texts(&["New"])))
        );
        // PDF/A-1 compares /Author with one entry.
        assert_eq!(
            value(&out, DC, "creator"),
            Some((Form::Sequence, texts(&["Ann; Bob & Co"])))
        );
        assert_eq!(
            value(&out, PDFA_ID, "conformance"),
            Some((Form::Simple, texts(&["B"])))
        );
    }

    #[test]
    fn missing_declarations_of_well_known_prefixes_are_added() {
        let packet = Packet::parse(
            "<x:xmpmeta><rdf:RDF><rdf:Description><dc:title>T</dc:title>\
             </rdf:Description></rdf:RDF></x:xmpmeta>",
        )
        .expect("test: well-known prefixes");
        let out = build(
            Some(&packet),
            &metadata("T"),
            PdfCompliance::Standard,
            (1, 4),
        )
        .expect("test");
        assert!(out.contains(r#"<x:xmpmeta xmlns:x="adobe:ns:meta/" xmlns:rdf="#));
    }

    #[test]
    fn broken_packets_are_refused() {
        for (packet, message) in [
            ("<x:xmpmeta><rdf:RDF></x:xmpmeta>", "well-formed"),
            ("<x:xmpmeta>", "not closed"),
            ("<x:xmpmeta><y:z/></x:xmpmeta>", "prefix y:"),
            ("<x:xmpmeta>&nbsp;</x:xmpmeta>", "&nbsp;"),
            ("<!DOCTYPE x><x:xmpmeta/>", "document type"),
            ("", "no root"),
            ("<x:xmpmeta/><x:xmpmeta/>", "more than one"),
        ] {
            let error = Packet::parse(packet).expect_err("test: broken").to_string();
            assert!(error.contains(message), "{packet}: {error}");
        }
        let other = Packet::parse("<html/>").expect("test: well-formed");
        let error = build(
            Some(&other),
            &metadata("T"),
            PdfCompliance::Standard,
            (1, 4),
        );
        assert!(error
            .expect_err("test: not XMP")
            .to_string()
            .contains("<html>"));
    }
}
