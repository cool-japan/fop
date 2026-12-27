//! Recorder for XML that is kept as text: XMP packets and the content of
//! `fo:instream-foreign-object`.
//!
//! The recorder writes the events of one element back as XML that is well-formed
//! on its own: references from the document are resolved and special characters
//! escaped again, every element is closed, and the namespace declarations that
//! the subtree takes from its ancestors are added to its root element. White
//! space is kept as it is.

use super::xmlns;
use crate::xml::XmlParser;
use crate::Result;
use quick_xml::events::{BytesStart, Event};
use std::collections::BTreeSet;
use std::io::BufRead;

/// Records one element and everything in it
pub(super) struct FragmentRecorder {
    /// The XML written so far, beginning with the start tag of the root element
    buffer: String,
    /// Byte offset of the `>` that closes the start tag of the root element
    root_close: usize,
    /// Names of the open elements, innermost last
    open: Vec<String>,
    /// Namespace bindings in scope at the root element
    in_scope: Vec<(String, String)>,
    /// Prefixes the root element declares itself
    declared_on_root: BTreeSet<String>,
    /// Prefixes used anywhere in the subtree
    used: BTreeSet<String>,
}

impl FragmentRecorder {
    /// Start recording at the start tag of the root element. Its namespace scope
    /// must have been pushed to `parser`.
    pub(super) fn new<R: BufRead>(root: &BytesStart<'_>, parser: &XmlParser<R>) -> Result<Self> {
        let mut recorder = Self {
            buffer: String::new(),
            root_close: 0,
            open: Vec::new(),
            in_scope: parser.snapshot_in_scope(),
            declared_on_root: xmlns::declared_on_element(root),
            used: BTreeSet::new(),
        };
        recorder.start(root, parser)?;
        recorder.root_close = recorder.buffer.len() - 1;
        Ok(recorder)
    }

    /// Record an event. Returns whether it closed the root element.
    pub(super) fn record<R: BufRead>(
        &mut self,
        event: &Event<'_>,
        parser: &XmlParser<R>,
    ) -> Result<bool> {
        match event {
            // The parser expands empty elements, so there is no `Event::Empty`.
            Event::Start(start) => self.start(start, parser)?,
            Event::End(_) => {
                if let Some(name) = self.open.pop() {
                    self.buffer.push_str("</");
                    self.buffer.push_str(&name);
                    self.buffer.push('>');
                }
                return Ok(self.open.is_empty());
            }
            Event::Text(text) => {
                let text = parser.extract_text(text)?;
                escape_into(&mut self.buffer, &text, false);
            }
            Event::GeneralRef(reference) => {
                let text = parser.resolve_reference(reference)?;
                escape_into(&mut self.buffer, &text, false);
            }
            Event::CData(cdata) => {
                self.verbatim("<![CDATA[", &parser.extract_cdata(cdata)?, "]]>");
            }
            Event::Comment(comment) => {
                self.verbatim("<!--", &parser.extract_cdata(comment)?, "-->");
            }
            Event::PI(pi) => {
                self.verbatim("<?", &parser.extract_cdata(pi)?, "?>");
            }
            _ => {}
        }
        Ok(false)
    }

    /// The recorded XML, once the root element is closed
    pub(super) fn finish(self) -> String {
        let inherited: Vec<(String, String)> = self
            .in_scope
            .into_iter()
            .filter(|(prefix, _)| {
                self.used.contains(prefix) && !self.declared_on_root.contains(prefix)
            })
            .collect();
        let declarations = xmlns::render_xmlns_attrs(&inherited);
        xmlns::inject_namespace_decls(&self.buffer, &declarations, self.root_close)
    }

    fn start<R: BufRead>(&mut self, start: &BytesStart<'_>, parser: &XmlParser<R>) -> Result<()> {
        xmlns::scan_prefixes_used(start, &mut self.used);
        let name = parser.extract_cdata(start.name().as_ref())?;
        self.buffer.push('<');
        self.buffer.push_str(&name);
        for (attribute, value) in parser.extract_all_attributes(start)? {
            self.buffer.push(' ');
            self.buffer.push_str(&attribute);
            self.buffer.push_str("=\"");
            escape_into(&mut self.buffer, &value, true);
            self.buffer.push('"');
        }
        self.buffer.push('>');
        self.open.push(name);
        Ok(())
    }

    fn verbatim(&mut self, open: &str, content: &str, close: &str) {
        self.buffer.push_str(open);
        self.buffer.push_str(content);
        self.buffer.push_str(close);
    }
}

/// Append `text`, escaped as character data or as an attribute value.
pub(super) fn escape_into(buffer: &mut String, text: &str, attribute: bool) {
    for c in text.chars() {
        match c {
            '&' => buffer.push_str("&amp;"),
            '<' => buffer.push_str("&lt;"),
            '>' => buffer.push_str("&gt;"),
            // A literal carriage return would be read as a line feed.
            '\r' => buffer.push_str("&#13;"),
            '"' if attribute => buffer.push_str("&quot;"),
            '\n' if attribute => buffer.push_str("&#10;"),
            '\t' if attribute => buffer.push_str("&#9;"),
            c => buffer.push(c),
        }
    }
}
