//! FO tree builder - constructs the FO tree from XML
//!
//! Splits into:
//! - `mod.rs` (this file): `FoTreeBuilder` struct, XML parsing loop, element lifecycle
//! - `node_factory`: FO node creation from element names/attributes
//! - `capture`: Recording of XMP packets and foreign objects
//! - `report`: Warnings about the element being built
//! - `entries`: The elements of `pdf:catalog` and `pdf:info`
//! - `events`: Where the events come from: the XML parser, or a program

mod capture;
mod entries;
mod events;
mod node_factory;
mod report;
mod xmlns;

use super::validation::NestingValidator;
use crate::style::{corner_radius, Problems, StyleResolver};
use crate::tree::accessibility::description_of_svg;
use crate::tree::{
    Accessibility, EmbeddedFile, FoNode, FoNodeData, FoTree, NamedDestination, NodeId,
};
use crate::xml::{Namespace, ParseLimits, XmlParser};
use crate::{FopError, Result};
use capture::FragmentRecorder;
use entries::EntryReader;
pub(super) use events::{Attributes, StartTag};
pub use events::{ElementStart, FoEvents};
use events::{Event, ParsedTag};
use fop_types::{DiagnosticCode, Location};
use oxixml_fo::FoElement;
use quick_xml::events::Event as XmlEvent;
use report::{excerpt, Report};
use std::collections::HashSet;
use std::io::BufRead;
use std::sync::Arc;

/// What happens to the events of the subtree being read
enum Mode {
    /// They build formatting objects
    Build,
    /// They belong to an element that is ignored, with this many elements open
    Skip { open: usize },
    /// They are recorded as XML
    Capture(FragmentRecorder, CaptureTarget),
    /// They are entries of a dictionary of PDF
    Entries(EntryReader, Dictionary),
}

/// Whose entries are read
#[derive(Clone, Copy)]
enum Dictionary {
    Catalog,
    Info,
}

/// The namespace of RDF, which XMP metadata is written in
const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";

/// Where a recorded subtree goes
#[derive(Clone, Copy)]
enum CaptureTarget {
    /// [`FoTree::xmp_packets`]
    XmpPacket,
    /// This `fo:instream-foreign-object`
    ForeignObject(NodeId),
}

/// Character data of one text node, collected across comments, processing
/// instructions, references and CDATA sections
#[derive(Default)]
struct PendingText {
    text: String,
    location: Option<Location>,
}

/// Builder for constructing FO trees from XML
///
/// Input that is not well-formed, or is not an XSL-FO document, is an error with
/// a line and column. Problems with single elements and values are not: they are
/// recorded in [`FoTree::diagnostics`], and the document is built without them.
pub struct FoTreeBuilder {
    tree: FoTree,
    styles: StyleResolver,
    nesting: NestingValidator,
    limits: ParseLimits,
    current_node: Option<NodeId>,
    /// The blocks around it that have had an `fo:initial-property-set`
    first_lines: Vec<NodeId>,
    /// The last object with an `fo:marker`, and the class names of its markers
    marked: (Option<NodeId>, HashSet<String>),
    mode: Mode,
    text: PendingText,
    /// Subjects of warnings that are given once in a document
    reported: HashSet<String>,
}

impl FoTreeBuilder {
    /// Create a new tree builder
    pub fn new() -> Self {
        Self {
            tree: FoTree::new(),
            styles: StyleResolver::new(),
            nesting: NestingValidator::default(),
            limits: ParseLimits::default(),
            current_node: None,
            first_lines: Vec::new(),
            marked: (None, HashSet::new()),
            mode: Mode::Build,
            text: PendingText::default(),
            reported: HashSet::new(),
        }
    }

    /// Set the limits that protect against hostile input
    #[must_use = "this returns the builder"]
    pub fn with_limits(mut self, limits: ParseLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Parse an XSL-FO document and build the tree
    ///
    /// The document may be in any encoding that a byte order mark or the XML
    /// declaration names. Use [`Self::parse_str`] for text that is decoded.
    pub fn parse<R: BufRead>(self, reader: R) -> Result<FoTree> {
        let parser = XmlParser::with_limits(reader, self.limits);
        self.build(parser)
    }

    /// Parse an XSL-FO document held in a string and build the tree
    ///
    /// The encoding named in the XML declaration is ignored.
    pub fn parse_str(self, document: &str) -> Result<FoTree> {
        let parser = XmlParser::from_utf8(document.as_bytes(), self.limits);
        self.build(parser)
    }

    /// Build the tree from events instead of text
    #[must_use = "this returns what takes the events"]
    pub fn events(self) -> FoEvents {
        FoEvents::new(self)
    }

    fn build<R: BufRead>(mut self, mut parser: XmlParser<R>) -> Result<FoTree> {
        loop {
            let event = parser.read_event()?;
            for (code, message, location) in parser.take_warnings() {
                self.tree.diagnostics.warn(code, message, location);
            }

            // The scope of an element includes its own start and end tags. The
            // parser reports empty elements as a start and an end tag.
            if let XmlEvent::Start(start) = &event {
                parser.push_namespace_scope(start);
            }
            self.xml_event(&event, &parser)?;
            match event {
                XmlEvent::End(_) => parser.pop_namespace_scope(),
                XmlEvent::Eof => break,
                _ => {}
            }
        }
        self.finish(parser.location())
    }

    /// The tree, after the last event
    fn finish(self, location: Location) -> Result<FoTree> {
        if self.tree.is_empty() {
            return Err(FopError::NotAnFoDocument {
                found: "missing".to_string(),
                location,
            });
        }
        Ok(self.tree)
    }

    /// Handle an event of the parser.
    fn xml_event<R: BufRead>(
        &mut self,
        event: &XmlEvent<'static>,
        parser: &XmlParser<R>,
    ) -> Result<()> {
        // What is skipped is not even decoded.
        if let Mode::Skip { .. } = self.mode {
            match event {
                XmlEvent::Start(_) => self.skip_start(),
                XmlEvent::End(_) => self.skip_end(),
                _ => {}
            }
            return Ok(());
        }
        let location = parser.location();
        match event {
            XmlEvent::Start(start) => {
                self.event(&Event::Start(&ParsedTag { start, parser }), location)
            }
            XmlEvent::End(_) => self.event(&Event::End, location),
            XmlEvent::Text(text) => self.event(&Event::Text(&parser.extract_text(text)?), location),
            XmlEvent::GeneralRef(reference) => {
                let text = parser.resolve_reference(reference)?;
                self.event(&Event::Text(&text), location)
            }
            XmlEvent::CData(cdata) => {
                self.event(&Event::CData(&parser.extract_cdata(cdata)?), location)
            }
            XmlEvent::Comment(comment) => {
                self.event(&Event::Comment(&parser.extract_cdata(comment)?), location)
            }
            XmlEvent::PI(pi) => {
                self.event(&Event::Instruction(&parser.extract_cdata(pi)?), location)
            }
            _ => Ok(()),
        }
    }

    fn skip_start(&mut self) {
        if let Mode::Skip { open } = &mut self.mode {
            *open += 1;
        }
    }

    fn skip_end(&mut self) {
        if let Mode::Skip { open } = &mut self.mode {
            *open -= 1;
            if *open == 0 {
                self.mode = Mode::Build;
            }
        }
    }

    /// Handle an event according to the current mode.
    fn event(&mut self, event: &Event<'_>, location: Location) -> Result<()> {
        match &mut self.mode {
            Mode::Skip { .. } => {
                match event {
                    Event::Start(_) => self.skip_start(),
                    Event::End => self.skip_end(),
                    _ => {}
                }
                return Ok(());
            }
            Mode::Capture(recorder, _) => {
                if recorder.record(event)? {
                    self.finish_capture();
                }
                return Ok(());
            }
            Mode::Entries(reader, dictionary) => {
                if let Some(entries) = reader.record(event)? {
                    let extensions = &mut self.tree.extensions;
                    match dictionary {
                        Dictionary::Catalog => extensions.catalog.extend(entries),
                        Dictionary::Info => extensions.info.extend(entries),
                    }
                    for (message, location) in std::mem::take(&mut reader.problems) {
                        let code = DiagnosticCode::UnsupportedExtensionElement;
                        self.tree.diagnostics.warn(code, message, location);
                    }
                    self.mode = Mode::Build;
                }
                return Ok(());
            }
            Mode::Build => {}
        }

        match event {
            Event::Start(start) => {
                self.flush_text()?;
                let (name, namespace) = start.name()?;
                if self.current_node.is_none() && !(namespace.is_fo() && name == "root") {
                    return Err(Self::not_fo(*start, &name));
                }
                if namespace.is_fo() {
                    self.start_element(&name, *start)
                } else {
                    self.start_foreign_element(&name, *start)
                }
            }
            Event::End => {
                self.flush_text()?;
                self.end_element();
                Ok(())
            }
            Event::Text(text) | Event::CData(text) => {
                self.add_characters(text, location);
                Ok(())
            }
            // Comments and processing instructions do not end a run of text.
            Event::Comment(_) | Event::Instruction(_) => Ok(()),
        }
    }

    /// The error for documents whose root element is not `fo:root`
    fn not_fo(start: &dyn StartTag, name: &str) -> FopError {
        let found = match start.namespace_name() {
            Some(uri) if !uri.is_empty() => format!("{{{uri}}}{name}"),
            _ => format!("{name} in no namespace"),
        };
        FopError::NotAnFoDocument {
            found,
            location: start.location(),
        }
    }

    /// Handle the start of an element that is not in the XSL-FO namespace.
    fn start_foreign_element(&mut self, name: &str, start: &dyn StartTag) -> Result<()> {
        let parent = self
            .current_node
            .and_then(|id| Some((id, self.tree.get(id)?)));
        let target = match parent {
            Some((id, node)) => match &node.data {
                FoNodeData::InstreamForeignObject { foreign_xml, .. } if foreign_xml.is_empty() => {
                    Some(CaptureTarget::ForeignObject(id))
                }
                FoNodeData::Declarations if name == "xmpmeta" => Some(CaptureTarget::XmpPacket),
                // The element x:xmpmeta around it is optional (ISO 16684-1).
                FoNodeData::Declarations
                    if name == "RDF" && start.namespace_name().as_deref() == Some(RDF) =>
                {
                    Some(CaptureTarget::XmpPacket)
                }
                _ => None,
            },
            None => None,
        };
        if let Some(target) = target {
            self.mode = Mode::Capture(FragmentRecorder::new(start)?, target);
            return Ok(());
        }
        if self.start_extension(name, start)? {
            return Ok(());
        }

        let qualified = start.qualified_name()?;
        let subject = format!(
            "{:?} {qualified}",
            DiagnosticCode::UnsupportedExtensionElement
        );
        if self.reported.insert(subject) {
            self.tree.diagnostics.warn(
                DiagnosticCode::UnsupportedExtensionElement,
                format!(
                    "the element {qualified} is not supported here; it is ignored with its content"
                ),
                start.location(),
            );
        }
        self.mode = Mode::Skip { open: 1 };
        Ok(())
    }

    /// Handle an element of the extensions of Apache FOP that is about the whole document.
    /// Returns false for all others.
    fn start_extension(&mut self, name: &str, start: &dyn StartTag) -> Result<bool> {
        let Some(parent) = self.current_node else {
            return Ok(false);
        };
        let place = self.tree.get(parent).map(|node| &node.data);
        let is_declared = matches!(place, Some(FoNodeData::Declarations));
        let is_known_place = is_declared || matches!(place, Some(FoNodeData::Root));
        let (_, namespace) = start.name()?;
        let location = start.location();
        match (namespace, name) {
            (Namespace::FoxExtensions, "destination") if is_known_place => {
                let id = self.extension_attribute(start, "internal-destination")?;
                if let Some(id) = id {
                    let destinations = &mut self.tree.extensions.destinations;
                    destinations.push(NamedDestination { id, location });
                }
                self.mode = Mode::Skip { open: 1 };
            }
            (Namespace::PdfExtensions, "embedded-file") if is_declared => {
                self.embedded_file(start, parent)?;
                self.mode = Mode::Skip { open: 1 };
            }
            (Namespace::PdfExtensions, "catalog") if is_declared => {
                self.mode = Mode::Entries(EntryReader::new(location), Dictionary::Catalog);
            }
            (Namespace::PdfExtensions, "info") if is_declared => {
                self.mode = Mode::Entries(EntryReader::new(location), Dictionary::Info);
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn embedded_file(&mut self, start: &dyn StartTag, parent: NodeId) -> Result<()> {
        let (filename, src) = (
            self.extension_attribute(start, "filename")?,
            self.extension_attribute(start, "src")?,
        );
        let (Some(filename), Some(src)) = (filename, src) else {
            return Ok(());
        };
        let mut file = EmbeddedFile {
            filename,
            src,
            description: None,
            mime_type: None,
            relationship: None,
            parent,
            location: start.location(),
        };
        for (name, value) in start.attributes()? {
            let value = value.trim();
            let value = (!value.is_empty()).then(|| value.to_string());
            match name.as_str() {
                "filename" | "src" => {}
                "description" => file.description = value,
                "mime-type" => file.mime_type = value,
                "relationship" => file.relationship = value,
                // Links to embedded files are always annotations of this kind.
                "link-as-file-annotation" if value.as_deref() == Some("true") => {}
                _ => self.tree.diagnostics.warn(
                    DiagnosticCode::UnsupportedExtensionAttribute,
                    format!("the attribute {name} of pdf:embedded-file has no effect"),
                    file.location,
                ),
            }
        }
        self.tree.extensions.embedded_files.push(file);
        Ok(())
    }

    /// An attribute that an extension element is useless without. If it is missing, that is
    /// reported.
    fn extension_attribute(
        &mut self,
        start: &dyn StartTag,
        attribute: &str,
    ) -> Result<Option<String>> {
        let attributes = start.attributes()?;
        let value = attributes.iter().find(|(name, _)| name == attribute);
        let value = value.map(|(_, value)| value.trim().to_string());
        let value = value.filter(|value| !value.is_empty());
        if value.is_none() {
            self.tree.diagnostics.warn(
                DiagnosticCode::UnsupportedExtensionElement,
                format!(
                    "{} is ignored, because it has no {attribute}",
                    start.qualified_name()?
                ),
                start.location(),
            );
        }
        Ok(value)
    }

    /// Store the recorded subtree and return to building.
    fn finish_capture(&mut self) {
        let Mode::Capture(recorder, target) = std::mem::replace(&mut self.mode, Mode::Build) else {
            return;
        };
        let xml = recorder.finish();
        match target {
            CaptureTarget::XmpPacket => self.tree.xmp_packets.push(xml),
            CaptureTarget::ForeignObject(id) => {
                let Some(node) = self.tree.get_mut(id) else {
                    return;
                };
                if let FoNodeData::InstreamForeignObject { foreign_xml, .. } = &mut node.data {
                    let access = node.accessibility.get_or_insert_default();
                    if access.alternative_text.is_none() {
                        access.alternative_text = description_of_svg(&xml);
                    }
                    if **access == Accessibility::default() {
                        node.accessibility = None;
                    }
                    *foreign_xml = xml;
                }
            }
        }
    }

    /// Handle the start of a formatting object.
    fn start_element(&mut self, name: &str, start: &dyn StartTag) -> Result<()> {
        let location = start.location();
        let parent = self.current_node.and_then(|id| self.tree.get(id));
        if parent.is_some_and(|p| matches!(p.data, FoNodeData::InstreamForeignObject { .. })) {
            // XSL-FO 1.1 section 6.6.6: the content is one element from a
            // non-XSL namespace.
            self.tree.diagnostics.warn(
                DiagnosticCode::MisplacedContent,
                format!("fo:{name} is not allowed in fo:instream-foreign-object and is ignored"),
                location,
            );
            self.mode = Mode::Skip { open: 1 };
            return Ok(());
        }

        // Whatever is in a marker gets another style where it is retrieved, and the text after
        // an fo:initial-property-set one in the first line.
        let is_restyled = parent.is_some_and(|p| {
            p.specified.is_some()
                || matches!(p.data, FoNodeData::Marker { .. })
                || self.current_node == self.first_lines.last().copied()
        });

        let mut attributes = start.attributes()?;
        let element = FoElement::parse(name);
        let mut report = Report {
            diagnostics: &mut self.tree.diagnostics,
            reported: &mut self.reported,
            element: name,
            location,
        };
        let accessibility = Accessibility::take(&mut attributes, start, element, &mut report)?;
        name_corners(&mut attributes, start, &mut report);
        let find = |name: &str| {
            let (_, value) = attributes.iter().find(|(key, _)| key == name)?;
            Some(value.as_str())
        };
        for violation in self.nesting.enter(element) {
            report.nesting(&violation);
        }
        let style = self.styles.start(element, &attributes, &mut report);
        if self.tree.first_cmyk.is_none() {
            let mut colours = attributes.iter().filter(|(name, _)| has_colour(name));
            let cmyk = colours.find(|(_, value)| is_cmyk(value));
            self.tree.first_cmyk = cmyk.map(|(_, value)| (excerpt(value), location));
        }
        if let Some(value) = find("xml:id").map(str::trim) {
            // Both can be there, for a program that knows only one of them.
            if find("id").map(str::trim) != Some(value) {
                report.warn_once(
                    DiagnosticCode::UnsupportedExtensionAttribute,
                    "xml:id",
                    "xml:id has no effect in XSL-FO; references go to the property id",
                );
            }
        }
        if name == "root" {
            let given = find("xml:lang")
                .or_else(|| find("xml-lang"))
                .filter(|lang| !matches!(lang.trim(), "" | "none" | "inherit"));
            // `language` and `country` say the same, and count more (XSL-FO 1.1, 7.31.24 and
            // 5.2). An `xml:lang` stays as it is, so that a wrong one can be reported.
            let language = &style.language;
            let computed = language.to_tag().filter(|_| language.tag.is_none());
            self.tree.document_lang = computed.or_else(|| given.map(str::to_string));
        }
        let node_data = node_factory::create_node_data(name, &attributes, &mut report);

        if let FoNodeData::Marker { marker_class_name } = &node_data {
            // Markers come before all other children, so that those of an object are together.
            if self.marked.0 != self.current_node {
                self.marked = (self.current_node, HashSet::new());
            }
            // Sections 6.13.5 and 7.25.1
            if !self.marked.1.insert(marker_class_name.trim().to_string()) {
                let reason = "another fo:marker of the same object has this name";
                report.invalid("marker-class-name", marker_class_name, reason);
            }
        }

        let mut node = FoNode::new(node_data, style, location);
        node.accessibility = accessibility;
        // Stylesheets write id="" when they have no value.
        node.id = find("id")
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_string);
        if let Some(id) = node
            .id
            .take_if(|id| self.tree.id_registry().has_id(id.as_str()))
        {
            self.tree.diagnostics.warn(
                DiagnosticCode::DuplicateId,
                format!(
                    "fo:{name}: the id \"{}\" is used already; references go to its first use",
                    excerpt(&id)
                ),
                location,
            );
        }

        let base_uri = find("xml:base").map(Box::from);
        let id = node.id.clone();
        let keeps_context = matches!(
            node.data,
            FoNodeData::RetrieveMarker { .. }
                | FoNodeData::RetrieveTableMarker { .. }
                | FoNodeData::InitialPropertySet
        );
        let is_set = node.data == FoNodeData::InitialPropertySet;
        self.first_lines
            .extend(self.current_node.filter(|_| is_set));
        if is_restyled {
            node.specified = Some(attributes.into_boxed_slice());
        }
        let node_id = self.tree.append(self.current_node, node)?;
        if let Some(id) = id {
            self.tree.id_registry_mut().register_id(id, node_id)?;
        }
        if let Some(uri) = base_uri {
            self.tree.set_base_uri(node_id, uri);
        }
        if let Some(context) = self.styles.context().filter(|_| keeps_context) {
            self.tree.set_retrieval(node_id, context);
        }
        self.current_node = Some(node_id);
        Ok(())
    }

    /// Handle the end of a formatting object.
    fn end_element(&mut self) {
        // Nodes are entered and left in pairs: foreign elements are handled by
        // the other modes.
        self.styles.end();
        let violations = self.nesting.leave();
        if let Some(node) = self.current_node.and_then(|id| self.tree.get(id)) {
            let name = node.data.element_name().to_string();
            let mut report = Report {
                location: node.location,
                diagnostics: &mut self.tree.diagnostics,
                reported: &mut self.reported,
                element: &name,
            };
            for violation in violations {
                report.nesting(&violation);
            }
        }
        let is_ended = |block: &mut NodeId| Some(*block) == self.current_node;
        while self.first_lines.pop_if(is_ended).is_some() {}
        self.current_node = self
            .current_node
            .and_then(|current| self.tree.get(current))
            .and_then(|node| node.parent);
    }

    /// Collect character data.
    fn add_characters(&mut self, characters: &str, location: Location) {
        self.text.location.get_or_insert(location);
        self.text.text.push_str(characters);
    }

    /// Turn the collected character data into a text node.
    ///
    /// White space is kept wherever the content model has #PCDATA, because the
    /// properties that govern it are not known yet. It is dropped elsewhere.
    fn flush_text(&mut self) -> Result<()> {
        let PendingText { mut text, location } = std::mem::take(&mut self.text);
        let Some(parent_id) = self.current_node.filter(|_| !text.is_empty()) else {
            return Ok(());
        };
        let Some(parent) = self.tree.get(parent_id) else {
            return Ok(());
        };

        if !self.accepts_text(parent_id) {
            if !text.chars().all(is_xml_space) {
                let message = format!(
                    "text is not allowed in fo:{} and is ignored: \"{}\"",
                    parent.data.element_name(),
                    excerpt(&text)
                );
                self.tree.diagnostics.warn(
                    DiagnosticCode::MisplacedContent,
                    message,
                    location.unwrap_or_else(Location::unknown),
                );
            }
            return Ok(());
        }
        if matches!(parent.data, FoNodeData::BookmarkTitle) {
            // XSL-FO 1.1 section 6.11.3: a title is a string for the user agent,
            // and none of the white space properties apply to it.
            let words: Vec<&str> = text.split(is_xml_space).filter(|w| !w.is_empty()).collect();
            text = words.join(" ");
            if text.is_empty() {
                return Ok(());
            }
        }

        if !text.chars().all(is_xml_space) {
            self.nesting.text();
        }
        let node = FoNode::new(
            FoNodeData::Text(text),
            Arc::clone(&parent.style),
            location.unwrap_or_else(Location::unknown),
        );
        self.tree.append(Some(parent_id), node)?;
        Ok(())
    }

    /// Whether text is allowed in a node. Some objects allow only what their
    /// parent does.
    fn accepts_text(&self, mut id: NodeId) -> bool {
        while let Some(node) = self.tree.get(id) {
            let transparent = matches!(
                node.data,
                // XSL-FO 1.1 sections 6.13.3, 6.9.4 and 6.9.6
                FoNodeData::Wrapper | FoNodeData::MultiCase { .. }
            );
            match node.parent {
                Some(parent) if transparent => {
                    // The content of a case or of the wrapper in multi-properties
                    // is what the parent of the object around it allows.
                    let around = self.tree.get(parent).filter(|p| {
                        matches!(
                            p.data,
                            FoNodeData::MultiSwitch | FoNodeData::MultiProperties
                        )
                    });
                    id = around.and_then(|p| p.parent).unwrap_or(parent);
                }
                _ => return node.data.can_contain_text(),
            }
        }
        false
    }
}

/// White space as XML defines it. Unlike `char::is_whitespace` this excludes the
/// no-break space and the ideographic space, which are content.
fn is_xml_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

impl Default for FoTreeBuilder {
    fn default() -> Self {
        Self::new()
    }
}

/// Whether the value of a property has a colour, or can have one among other things, as that
/// of the shorthands has (XSL-FO 1.1, 7.31)
fn has_colour(property: &str) -> bool {
    let shorthands = [
        "background",
        "border",
        "border-top",
        "border-right",
        "border-bottom",
        "border-left",
        "text-shadow",
    ];
    property == "color" || property.ends_with("-color") || shorthands.contains(&property)
}

/// Whether the value of such a property has a colour in CMYK. Texts in quotation marks and
/// addresses are not looked at.
fn is_cmyk(value: &str) -> bool {
    let value = value.to_ascii_lowercase();
    let mut rest = value.as_str();
    while let Some(start) = rest.find(['(', '"', '\'']) {
        let (before, after) = rest.split_at(start);
        let (mark, after) = after.split_at(1);
        let skipped = |end: char| after.split_once(end).map_or("", |(_, after)| after);
        rest = match mark {
            "(" => {
                let is_in_name = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_');
                let name = before.trim_end();
                match &name[name.trim_end_matches(is_in_name).len()..] {
                    "cmyk" => return true,
                    "rgb-icc" if after.split(')').next().is_some_and(|a| a.contains("#cmyk")) => {
                        return true
                    }
                    "url" => skipped(')'),
                    _ => after,
                }
            }
            "\"" => skipped('"'),
            _ => skipped('\''),
        };
    }
    false
}

/// Gives the prefix `fox` to the attributes for rounded corners that are in the namespace of
/// Apache FOP with another one, and takes out those that are in another namespace.
fn name_corners(
    attributes: &mut Vec<(String, String)>,
    start: &dyn StartTag,
    problems: &mut dyn Problems,
) {
    attributes.retain_mut(|(name, _)| {
        let Some((prefix, local)) = name.split_once(':') else {
            return true;
        };
        let local = format!("fox:{local}");
        if corner_radius(&local).is_none() {
            return true;
        }
        let namespaces = start.namespaces_in_scope();
        let is_fox = |(known, uri): &(String, String)| known == prefix && uri == Namespace::FOX_URI;
        if namespaces.iter().any(is_fox) {
            *name = local;
            return true;
        }
        problems.unknown(name);
        false
    });
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod additional_tests;

#[cfg(test)]
mod content_tests;

#[cfg(test)]
mod diagnostics_tests;

#[cfg(test)]
mod events_tests;
