//! FO tree builder - constructs the FO tree from XML
//!
//! Splits into:
//! - `mod.rs` (this file): `FoTreeBuilder` struct, XML parsing loop, element lifecycle
//! - `node_factory`: FO node creation from element names/attributes
//! - `capture`: Recording of XMP packets and foreign objects
//! - `report`: Warnings about the element being built

mod capture;
mod node_factory;
mod report;
mod xmlns;

use super::validation::NestingValidator;
use crate::style::StyleResolver;
use crate::tree::{FoNode, FoNodeData, FoTree, NodeId};
use crate::xml::{Namespace, ParseLimits, XmlParser};
use crate::{FopError, Result};
use capture::FragmentRecorder;
use fop_types::{DiagnosticCode, Location};
use oxixml_fo::FoElement;
use quick_xml::events::{BytesStart, Event};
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
}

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

    fn build<R: BufRead>(mut self, mut parser: XmlParser<R>) -> Result<FoTree> {
        loop {
            let event = parser.read_event()?;
            for (code, message, location) in parser.take_warnings() {
                self.tree.diagnostics.warn(code, message, location);
            }

            // The scope of an element includes its own start and end tags. The
            // parser reports empty elements as a start and an end tag.
            if let Event::Start(start) = &event {
                parser.push_namespace_scope(start);
            }
            self.dispatch_event(&event, &parser)?;
            match event {
                Event::End(_) => parser.pop_namespace_scope(),
                Event::Eof => break,
                _ => {}
            }
        }

        if self.tree.is_empty() {
            return Err(FopError::NotAnFoDocument {
                found: "missing".to_string(),
                location: parser.location(),
            });
        }
        Ok(self.tree)
    }

    /// Dispatch a single parse event according to the current mode.
    fn dispatch_event<R: BufRead>(
        &mut self,
        event: &Event<'static>,
        parser: &XmlParser<R>,
    ) -> Result<()> {
        match &mut self.mode {
            Mode::Skip { open } => {
                match event {
                    Event::Start(_) => *open += 1,
                    Event::End(_) => *open -= 1,
                    _ => {}
                }
                if *open == 0 {
                    self.mode = Mode::Build;
                }
                return Ok(());
            }
            Mode::Capture(recorder, _) => {
                if recorder.record(event, parser)? {
                    self.finish_capture();
                }
                return Ok(());
            }
            Mode::Build => {}
        }

        match event {
            Event::Start(start) => {
                self.flush_text()?;
                let (name, namespace) = parser.extract_name(start)?;
                if self.current_node.is_none() {
                    self.check_root(start, &name, namespace, parser)?;
                }
                if namespace.is_fo() {
                    self.start_element(&name, start, parser)
                } else {
                    self.start_foreign_element(&name, start, parser)
                }
            }
            Event::End(_) => {
                self.flush_text()?;
                self.end_element();
                Ok(())
            }
            Event::Text(text) => {
                self.add_characters(&parser.extract_text(text)?, parser);
                Ok(())
            }
            Event::CData(cdata) => {
                self.add_characters(&parser.extract_cdata(cdata)?, parser);
                Ok(())
            }
            Event::GeneralRef(reference) => {
                self.add_characters(&parser.resolve_reference(reference)?, parser);
                Ok(())
            }
            // Comments and processing instructions do not end a run of text.
            _ => Ok(()),
        }
    }

    /// Reject documents whose root element is not `fo:root`.
    fn check_root<R: BufRead>(
        &self,
        start: &BytesStart<'_>,
        name: &str,
        namespace: Namespace,
        parser: &XmlParser<R>,
    ) -> Result<()> {
        if namespace.is_fo() && name == "root" {
            return Ok(());
        }
        let qualified = parser.extract_cdata(start.name().as_ref())?;
        let prefix = qualified.split_once(':').map_or("", |(prefix, _)| prefix);
        let found = match parser.resolve_prefix(prefix) {
            Some(uri) if !uri.is_empty() => format!("{{{uri}}}{name}"),
            _ => format!("{name} in no namespace"),
        };
        Err(FopError::NotAnFoDocument {
            found,
            location: parser.location(),
        })
    }

    /// Handle the start of an element that is not in the XSL-FO namespace.
    fn start_foreign_element<R: BufRead>(
        &mut self,
        name: &str,
        start: &BytesStart<'_>,
        parser: &XmlParser<R>,
    ) -> Result<()> {
        let parent = self
            .current_node
            .and_then(|id| Some((id, self.tree.get(id)?)));
        let target = match parent {
            Some((id, node)) => match &node.data {
                FoNodeData::InstreamForeignObject { foreign_xml, .. } if foreign_xml.is_empty() => {
                    Some(CaptureTarget::ForeignObject(id))
                }
                FoNodeData::Declarations if name == "xmpmeta" => Some(CaptureTarget::XmpPacket),
                _ => None,
            },
            None => None,
        };
        if let Some(target) = target {
            self.mode = Mode::Capture(FragmentRecorder::new(start, parser)?, target);
            return Ok(());
        }

        let qualified = parser.extract_cdata(start.name().as_ref())?;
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
                parser.location(),
            );
        }
        self.mode = Mode::Skip { open: 1 };
        Ok(())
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
                if let Some(FoNodeData::InstreamForeignObject { foreign_xml, .. }) =
                    self.tree.get_mut(id).map(|node| &mut node.data)
                {
                    *foreign_xml = xml;
                }
            }
        }
    }

    /// Handle the start of a formatting object.
    fn start_element<R: BufRead>(
        &mut self,
        name: &str,
        start: &BytesStart<'_>,
        parser: &XmlParser<R>,
    ) -> Result<()> {
        let location = parser.location();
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

        let attributes = parser.extract_attributes(start)?;
        let find = |name: &str| {
            let (_, value) = attributes.iter().find(|(key, _)| key == name)?;
            Some(value.as_str())
        };
        // Whatever is in a marker gets another style where it is retrieved.
        let is_in_marker = parent
            .is_some_and(|p| p.specified.is_some() || matches!(p.data, FoNodeData::Marker { .. }));

        let mut report = Report {
            diagnostics: &mut self.tree.diagnostics,
            reported: &mut self.reported,
            element: name,
            location,
        };
        let element = FoElement::parse(name);
        for violation in self.nesting.enter(element) {
            report.nesting(&violation);
        }
        let style = self.styles.start(element, &attributes, &mut report);
        let node_data = node_factory::create_node_data(name, &attributes, &mut report)?;

        let mut node = FoNode::new(node_data, style, location);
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
        if name == "root" {
            self.tree.document_lang = find("xml:lang")
                .or_else(|| find("xml-lang"))
                .map(str::to_string);
        }

        let base_uri = find("xml:base").map(Box::from);
        let id = node.id.clone();
        let retrieves = matches!(
            node.data,
            FoNodeData::RetrieveMarker { .. } | FoNodeData::RetrieveTableMarker { .. }
        );
        if is_in_marker {
            node.specified = Some(attributes.into_boxed_slice());
        }
        let node_id = self.tree.append(self.current_node, node)?;
        if let Some(id) = id {
            self.tree.id_registry_mut().register_id(id, node_id)?;
        }
        if let Some(uri) = base_uri {
            self.tree.set_base_uri(node_id, uri);
        }
        if let Some(context) = self.styles.context().filter(|_| retrieves) {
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
        self.current_node = self
            .current_node
            .and_then(|current| self.tree.get(current))
            .and_then(|node| node.parent);
    }

    /// Collect character data.
    fn add_characters<R: BufRead>(&mut self, characters: &str, parser: &XmlParser<R>) {
        if self.text.location.is_none() {
            self.text.location = Some(parser.location());
        }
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

#[cfg(test)]
mod tests;

#[cfg(test)]
mod additional_tests;

#[cfg(test)]
mod content_tests;

#[cfg(test)]
mod diagnostics_tests;
