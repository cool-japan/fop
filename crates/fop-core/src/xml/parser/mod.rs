//! XML parser wrapper around quick-xml with enhanced features

use super::dtd::{Entity, InternalSubset};
use super::limits::ParseLimits;
use super::source::XmlSource;
use crate::xml::Namespace;
use fop_types::{DiagnosticCode, FopError, Location, Result};
use quick_xml::errors::WellFormedError;
use quick_xml::events::{BytesRef, BytesStart, Event};
use quick_xml::{NsReader, Reader, XmlVersion};
use std::cell::Cell;
use std::collections::HashMap;
use std::io::{BufRead, Cursor};

/// Resolve a character reference, given as `#233` or `#xE9`.
pub(super) fn character_reference(name: &str) -> Option<char> {
    let digits = name.strip_prefix('#')?;
    let code = match digits.strip_prefix('x') {
        Some(hexadecimal) => u32::from_str_radix(hexadecimal, 16),
        None => digits.parse::<u32>(),
    };
    code.ok().and_then(char::from_u32)
}

/// The replacement text of an entity that XML predefines.
fn predefined_entity(name: &str) -> Option<&'static str> {
    Some(match name {
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "apos" => "'",
        _ => return None,
    })
}

/// Entity resolver for handling XML entities
#[derive(Debug, Clone)]
pub struct EntityResolver {
    entities: HashMap<String, String>,
}

impl EntityResolver {
    /// Create a new entity resolver with built-in entities
    pub fn new() -> Self {
        let mut entities = HashMap::new();

        // Built-in XML entities
        entities.insert("amp".to_string(), "&".to_string());
        entities.insert("lt".to_string(), "<".to_string());
        entities.insert("gt".to_string(), ">".to_string());
        entities.insert("quot".to_string(), "\"".to_string());
        entities.insert("apos".to_string(), "'".to_string());

        Self { entities }
    }

    /// Add a custom entity
    pub fn add_entity(&mut self, name: String, value: String) {
        self.entities.insert(name, value);
    }

    /// Resolve an entity reference
    pub fn resolve(&self, entity: &str, location: Location) -> Result<String> {
        // Handle numeric character references
        if let Some(hex_str) = entity
            .strip_prefix("#x")
            .or_else(|| entity.strip_prefix("#X"))
        {
            // Hexadecimal
            if let Ok(code) = u32::from_str_radix(hex_str, 16) {
                if let Some(ch) = char::from_u32(code) {
                    return Ok(ch.to_string());
                }
            }
            return Err(FopError::EntityError {
                message: format!("Invalid hexadecimal character reference: {}", entity),
                location,
            });
        } else if let Some(dec_str) = entity.strip_prefix('#') {
            // Decimal
            if let Ok(code) = dec_str.parse::<u32>() {
                if let Some(ch) = char::from_u32(code) {
                    return Ok(ch.to_string());
                }
            }
            return Err(FopError::EntityError {
                message: format!("Invalid decimal character reference: {}", entity),
                location,
            });
        }

        // Named entity
        self.entities
            .get(entity)
            .cloned()
            .ok_or_else(|| FopError::EntityError {
                message: format!("Unknown entity: &{};", entity),
                location,
            })
    }

    /// Resolve all entities in a string
    pub fn resolve_entities(&self, text: &str, location: Location) -> Result<String> {
        let mut result = String::new();
        let mut chars = text.chars().peekable();

        while let Some(ch) = chars.next() {
            if ch == '&' {
                // Find the end of the entity reference
                let mut entity_name = String::new();
                let mut found_semicolon = false;

                while let Some(&next_ch) = chars.peek() {
                    if next_ch == ';' {
                        chars.next(); // consume semicolon
                        found_semicolon = true;
                        break;
                    }
                    entity_name.push(next_ch);
                    chars.next();
                }

                if !found_semicolon {
                    return Err(FopError::EntityError {
                        message: format!("Unterminated entity reference: &{}", entity_name),
                        location,
                    });
                }

                let resolved = self.resolve(&entity_name, location)?;
                result.push_str(&resolved);
            } else {
                result.push(ch);
            }
        }

        Ok(result)
    }
}

impl Default for EntityResolver {
    fn default() -> Self {
        Self::new()
    }
}

/// Processing instruction data
#[derive(Debug, Clone, PartialEq)]
pub struct ProcessingInstruction {
    pub target: String,
    pub data: Option<String>,
}

impl ProcessingInstruction {
    pub fn new(target: String, data: Option<String>) -> Self {
        Self { target, data }
    }
}

/// One element's worth of namespace declarations (pushed on element open, popped on element close)
#[derive(Debug, Default)]
struct NamespaceScope {
    /// `(prefix, uri)` pairs; empty-string prefix = default `xmlns`
    decls: Vec<(String, String)>,
}

/// Reader over the replacement text of an entity.
type EntityReader = Reader<Cursor<String>>;

/// Wrapper around quick-xml Reader for parsing XSL-FO documents
///
/// The input may be in any encoding the XML declaration or a byte order mark
/// names. Violations of the well-formedness rules of XML 1.0 and of Namespaces
/// in XML are errors with a line and column.
///
/// References to entities that the internal DTD subset declares are replaced: the
/// caller sees the events of the replacement text. Only character references and
/// references to predefined entities arrive as [`Event::GeneralRef`]; see
/// [`XmlParser::resolve_reference`].
pub struct XmlParser<R: BufRead> {
    reader: NsReader<XmlSource<R>>,
    buf: Vec<u8>,
    /// Entities being expanded, innermost last
    entities: Vec<EntityReader>,
    /// Declarations of the internal DTD subset
    subset: InternalSubset,
    limits: ParseLimits,
    version: XmlVersion,
    /// Number of open elements
    depth: usize,
    /// Size of the attributes supplied by the document type declaration so far
    defaulted_bytes: Cell<usize>,
    /// Problems found since [`Self::take_warnings`]
    warnings: Vec<(DiagnosticCode, String, Location)>,
    /// Namespace scope stack — push on Start/Empty, pop on End/Empty
    namespace_stack: Vec<NamespaceScope>,
    /// Entity resolver
    entity_resolver: EntityResolver,
    /// Processing instructions encountered
    processing_instructions: Vec<ProcessingInstruction>,
}

impl<R: BufRead> XmlParser<R> {
    /// Create a new XML parser for a document in the encoding it declares
    pub fn new(reader: R) -> Self {
        Self::with_limits(reader, ParseLimits::default())
    }

    /// Create a new XML parser with limits other than the default ones
    pub fn with_limits(reader: R, limits: ParseLimits) -> Self {
        Self::from_source(XmlSource::new(reader), limits)
    }

    /// Create a new XML parser for input that has been decoded to UTF-8 already
    ///
    /// The encoding named in the XML declaration is ignored. Use this for text
    /// held in a `String`.
    pub fn from_utf8(reader: R, limits: ParseLimits) -> Self {
        Self::from_source(XmlSource::from_utf8(reader), limits)
    }

    fn from_source(source: XmlSource<R>, limits: ParseLimits) -> Self {
        // The source yields UTF-8 whatever the declaration says.
        let mut reader = NsReader::from_utf8_reader(source);
        let config = reader.config_mut();
        config.expand_empty_elements = true;
        config.enable_all_checks(true);
        // Checked here, to cover elements in entities as well
        config.max_element_depth = usize::MAX;
        config.max_entity_depth = limits.max_entity_depth;

        Self {
            reader,
            buf: Vec::new(),
            entities: Vec::new(),
            subset: InternalSubset::default(),
            limits,
            version: XmlVersion::Implicit1_0,
            depth: 0,
            defaulted_bytes: Cell::new(0),
            warnings: Vec::new(),
            namespace_stack: Vec::new(),
            entity_resolver: EntityResolver::new(),
            processing_instructions: Vec::new(),
        }
    }

    /// Get the entity resolver
    pub fn entity_resolver(&self) -> &EntityResolver {
        &self.entity_resolver
    }

    /// Get a mutable reference to the entity resolver
    pub fn entity_resolver_mut(&mut self) -> &mut EntityResolver {
        &mut self.entity_resolver
    }

    /// Get processing instructions
    pub fn processing_instructions(&self) -> &[ProcessingInstruction] {
        &self.processing_instructions
    }

    /// Get the location (line and column, both from 1) where the last event starts
    ///
    /// For an event from an entity, this is the reference to the entity.
    pub fn location(&self) -> Location {
        self.reader.get_ref().location(0)
    }

    /// Take the warnings that reading the document has raised so far
    pub fn take_warnings(&mut self) -> Vec<(DiagnosticCode, String, Location)> {
        if let Some(message) = self.reader.get_mut().take_warning() {
            let location = Location::new(1, 1);
            self.warnings
                .push((DiagnosticCode::EncodingMismatch, message, location));
        }
        std::mem::take(&mut self.warnings)
    }

    /// Read the next event
    pub fn read_event(&mut self) -> Result<Event<'static>> {
        loop {
            let event = self.read_raw_event()?;
            match &event {
                Event::GeneralRef(reference) => {
                    if !self.expand_reference(reference)? {
                        return Ok(event);
                    }
                }
                Event::Eof if self.entities.pop().is_some() => {}
                Event::Decl(declaration) => {
                    self.version = declaration.xml_version().map_err(|e| self.error(&e))?;
                    return Ok(event);
                }
                Event::DocType(doctype) => {
                    let text = self.decode(doctype.as_ref(), "document type declaration")?;
                    self.subset = InternalSubset::parse(&text, &self.limits);
                    let location = self.location();
                    for message in std::mem::take(&mut self.subset.skipped) {
                        self.warnings
                            .push((DiagnosticCode::ExternalEntity, message, location));
                    }
                    return Ok(event);
                }
                Event::Start(_) => {
                    if self.depth >= self.limits.max_element_depth {
                        return Err(FopError::LimitExceeded {
                            limit: "element nesting depth",
                            maximum: self.limits.max_element_depth,
                            location: self.location(),
                        });
                    }
                    self.depth += 1;
                    return Ok(event);
                }
                Event::End(_) => {
                    self.depth = self.depth.saturating_sub(1);
                    return Ok(event);
                }
                Event::PI(pi) => {
                    let target = self.decode(pi.target(), "processing instruction")?;
                    let data = self.decode(pi.content(), "processing instruction")?;
                    let data = data.trim_start();
                    self.processing_instructions
                        .push(ProcessingInstruction::new(
                            target,
                            (!data.is_empty()).then(|| data.to_string()),
                        ));
                    return Ok(event);
                }
                _ => return Ok(event),
            }
        }
    }

    /// Read an event from the innermost entity, or from the document.
    fn read_raw_event(&mut self) -> Result<Event<'static>> {
        self.buf.clear();
        let event = match self.entities.last_mut() {
            Some(entity) => entity.read_event_into(&mut self.buf),
            None => {
                let start = self.reader.buffer_position();
                self.reader.get_mut().mark(start);
                // A long document may use its entities more often than a short one.
                let read = usize::try_from(start).unwrap_or(usize::MAX);
                let config = self.reader.config_mut();
                config.max_entity_expansions = self.limits.expansions_after(read);
                config.max_expanded_entity_bytes = self.limits.expanded_bytes_after(read);
                self.reader.read_event_into(&mut self.buf)
            }
        };
        match event {
            Ok(event) => Ok(event.into_owned()),
            Err(error) => Err(self.error(&error)),
        }
    }

    /// Start reading the replacement text of a declared entity, and return
    /// whether `reference` was one.
    fn expand_reference(&mut self, reference: &BytesRef<'_>) -> Result<bool> {
        let name = self.decode(reference.as_ref(), "entity reference")?;
        if name.starts_with('#') || predefined_entity(&name).is_some() {
            return Ok(false);
        }
        match self.subset.entity(&name) {
            Some(Entity::Internal(text)) => {
                // The reader has checked the entity already, including that it
                // does not refer to itself.
                if self.entities.len() >= self.limits.max_entity_depth {
                    return Err(FopError::LimitExceeded {
                        limit: "entity nesting depth",
                        maximum: self.limits.max_entity_depth,
                        location: self.location(),
                    });
                }
                let mut entity = Reader::from_utf8_reader(Cursor::new(text.clone()));
                entity.config_mut().expand_empty_elements = true;
                self.entities.push(entity);
                Ok(true)
            }
            Some(Entity::External) => {
                let message = format!("the external entity &{name}; is not read; its text is lost");
                let location = self.location();
                self.warnings
                    .push((DiagnosticCode::ExternalEntity, message, location));
                Ok(true)
            }
            None if self.entity_resolver.entities.contains_key(&name) => Ok(false),
            // Reached only where the reader cannot know, because declarations
            // may be in an external subset
            None => Err(FopError::EntityError {
                message: undeclared_entity(&name),
                location: self.location(),
            }),
        }
    }

    /// The text of a character reference or a reference to a predefined entity
    pub fn resolve_reference(&self, reference: &BytesRef<'_>) -> Result<String> {
        let name = self.decode(reference.as_ref(), "entity reference")?;
        self.entity_resolver.resolve(&name, self.location())
    }

    /// Convert an error of the reader.
    fn error(&self, error: &quick_xml::Error) -> FopError {
        let source = self.reader.get_ref();
        let location = match error {
            quick_xml::Error::Io(_) => source.end_location(),
            _ if !self.entities.is_empty() => self.location(),
            _ => source.location(self.reader.error_position()),
        };
        let message = match error {
            quick_xml::Error::NotWellFormed(WellFormedError::UndeclaredEntity(name)) => {
                return FopError::EntityError {
                    message: undeclared_entity(name),
                    location: self.location(),
                }
            }
            quick_xml::Error::Io(error) => error.to_string(),
            error => error.to_string(),
        };
        FopError::XmlErrorWithLocation {
            message,
            location,
            suggestion: None,
        }
    }

    /// Get a slice of the input, which the source has decoded, as a string.
    fn decode(&self, bytes: &[u8], what: &str) -> Result<String> {
        match std::str::from_utf8(bytes) {
            Ok(text) => Ok(text.to_string()),
            Err(error) => Err(FopError::XmlErrorWithLocation {
                message: format!("Invalid UTF-8 in {what}: {error}"),
                location: self.location(),
                suggestion: None,
            }),
        }
    }

    /// Push a new namespace scope parsed from the element's `xmlns`/`xmlns:*` attributes.
    /// Call this when entering a Start or Empty element.
    pub fn push_namespace_scope(&mut self, start: &BytesStart<'_>) {
        let mut scope = NamespaceScope::default();
        for attr in start.attributes().with_checks(false).flatten() {
            let Ok(key) = std::str::from_utf8(attr.key.as_ref()) else {
                continue;
            };
            let prefix = match key.strip_prefix("xmlns") {
                Some("") => "",
                Some(rest) => match rest.strip_prefix(':') {
                    Some(prefix) => prefix,
                    None => continue,
                },
                None => continue,
            };
            if let Ok(uri) = self.attribute_value(&attr) {
                scope.decls.push((prefix.to_string(), uri));
            }
        }
        self.namespace_stack.push(scope);
    }

    /// The normalized value of an attribute, with its references replaced.
    fn attribute_value(
        &self,
        attribute: &quick_xml::events::attributes::Attribute<'_>,
    ) -> quick_xml::Result<String> {
        attribute
            .decoded_and_normalized_value_with(
                self.version,
                self.reader.decoder(),
                self.limits.max_entity_depth + 1,
                |name| {
                    predefined_entity(name).or_else(|| match self.subset.entity(name) {
                        Some(Entity::Internal(text)) => Some(text.as_str()),
                        _ => None,
                    })
                },
            )
            .map(std::borrow::Cow::into_owned)
    }

    /// Pop the innermost namespace scope.  No-op if the stack is empty.
    pub fn pop_namespace_scope(&mut self) {
        self.namespace_stack.pop();
    }

    /// Resolve a namespace prefix to a URI, searching from innermost scope outward.
    /// Returns `None` if the prefix is not in scope.
    pub fn resolve_prefix<'a>(&'a self, prefix: &str) -> Option<&'a str> {
        for scope in self.namespace_stack.iter().rev() {
            for (p, uri) in &scope.decls {
                if p == prefix {
                    return Some(uri.as_str());
                }
            }
        }
        None
    }

    /// Return all namespaces currently in scope as `(prefix, uri)` pairs,
    /// with innermost bindings winning over outer ones.  Sorted by prefix
    /// for determinism.  Empty string prefix = default namespace.
    pub fn snapshot_in_scope(&self) -> Vec<(String, String)> {
        let mut map: HashMap<String, String> = HashMap::new();
        // Iterate outer→inner so inner overwrites outer (innermost binding wins)
        for scope in self.namespace_stack.iter() {
            for (prefix, uri) in &scope.decls {
                map.insert(prefix.clone(), uri.clone());
            }
        }
        let mut result: Vec<(String, String)> = map.into_iter().collect();
        result.sort_by(|a, b| a.0.cmp(&b.0));
        result
    }

    /// Extract element name and namespace from a BytesStart event
    pub fn extract_name(&self, start: &BytesStart) -> Result<(String, Namespace)> {
        let name = self.decode(start.name().as_ref(), "element name")?;
        let (prefix, local_name) = name.split_once(':').unwrap_or(("", &name));
        let namespace = match self.resolve_prefix(prefix) {
            Some(uri) => Namespace::from_uri(uri),
            None if prefix.is_empty() => Namespace::from_uri(""),
            // The reader checks this too, but not in entities.
            None => {
                return Err(FopError::XmlErrorWithLocation {
                    message: format!("undeclared namespace prefix `{prefix}`"),
                    location: self.location(),
                    suggestion: None,
                })
            }
        };
        Ok((local_name.to_string(), namespace))
    }

    /// Extract attributes from a BytesStart event
    ///
    /// Namespace declarations are left out. Defaults from the internal DTD
    /// subset are included.
    pub fn extract_attributes(&self, start: &BytesStart) -> Result<Vec<(String, String)>> {
        let mut attributes = self.extract_all_attributes(start)?;
        attributes.retain(|(name, _)| name != "xmlns" && !name.starts_with("xmlns:"));
        Ok(attributes)
    }

    /// Extract attributes from a BytesStart event, including namespace
    /// declarations.
    pub(crate) fn extract_all_attributes(
        &self,
        start: &BytesStart,
    ) -> Result<Vec<(String, String)>> {
        let failed = |error: &dyn std::fmt::Display| FopError::XmlErrorWithLocation {
            message: format!("Attribute parsing error: {error}"),
            location: self.location(),
            suggestion: None,
        };
        let mut attributes = Vec::new();
        for attribute in start.attributes() {
            let attribute = attribute.map_err(|e| failed(&e))?;
            let name = self.decode(attribute.key.as_ref(), "attribute name")?;
            let value = self.attribute_value(&attribute).map_err(|e| failed(&e))?;
            attributes.push((name, value));
        }

        let element = self.decode(start.name().as_ref(), "element name")?;
        for (name, value) in self.subset.attribute_defaults(&element) {
            if attributes.iter().all(|(present, _)| present != name) {
                let value = self
                    .attribute_value(&(name.as_bytes(), value.as_bytes()).into())
                    .map_err(|e| failed(&e))?;
                self.charge_default(name.len() + value.len())?;
                attributes.push((name.clone(), value));
            }
        }
        Ok(attributes)
    }

    /// Count an attribute that the document type declaration supplies.
    ///
    /// The declaration writes it once and every element repeats it, so a short
    /// document could take up any amount of memory otherwise.
    fn charge_default(&self, bytes: usize) -> Result<()> {
        let total = self.defaulted_bytes.get().saturating_add(bytes);
        self.defaulted_bytes.set(total);
        let read = usize::try_from(self.reader.buffer_position()).unwrap_or(usize::MAX);
        let maximum = self.limits.expanded_bytes_after(read);
        if total > maximum {
            return Err(FopError::LimitExceeded {
                limit: "size of the attribute defaults, in bytes",
                maximum,
                location: self.location(),
            });
        }
        Ok(())
    }

    /// Extract text content from Text event (with entity resolution)
    pub fn extract_text(&self, text: &[u8]) -> Result<String> {
        let text = self.decode(text, "text")?;
        if text.contains('&') {
            self.entity_resolver
                .resolve_entities(&text, self.location())
        } else {
            Ok(text)
        }
    }

    /// Extract CDATA content (no entity resolution)
    pub fn extract_cdata(&self, cdata: &[u8]) -> Result<String> {
        self.decode(cdata, "CDATA")
    }
}

/// Message for a reference to an entity that is not declared.
fn undeclared_entity(name: &str) -> String {
    let hint = match name {
        "nbsp" => "write &#160; for a no-break space, or declare the entity",
        _ => "declare it in the document type declaration, or use a character reference",
    };
    format!("Unknown entity: &{name}; ({hint})")
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod additional_tests;
