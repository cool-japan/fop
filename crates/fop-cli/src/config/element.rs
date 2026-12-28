//! The elements of a configuration file, with their places

use fop_context::Location;
use fop_core::xml::{ParseLimits, XmlParser};
use fop_core::FopError;
use quick_xml::events::Event;

/// An element with everything in it. Prefixes are a part of the names: there are no
/// namespaces in these files.
#[derive(Debug)]
pub struct Element {
    pub name: String,
    pub attributes: Vec<(String, String)>,
    pub children: Vec<Element>,
    /// All text between the tags, without spaces around it
    pub text: String,
    pub location: Location,
}

impl Element {
    /// Read a document and return its root element, and what the parser warns of.
    pub fn parse(document: &[u8]) -> Result<(Self, Vec<(String, Location)>), FopError> {
        let mut parser = XmlParser::with_limits(document, ParseLimits::default());
        let mut open: Vec<Self> = Vec::new();
        let mut root = None;
        let mut warnings = Vec::new();
        loop {
            let event = parser.read_event()?;
            let found = parser.take_warnings().into_iter();
            warnings.extend(found.map(|(_, message, location)| (message, location)));
            // The parser checks that there is one root element, and that the tags match.
            let text = match &event {
                Event::Start(start) => {
                    parser.push_namespace_scope(start);
                    open.push(Self {
                        name: parser.extract_cdata(start.name().as_ref())?,
                        attributes: parser.extract_attributes(start)?,
                        children: Vec::new(),
                        text: String::new(),
                        location: parser.location(),
                    });
                    continue;
                }
                Event::End(_) => {
                    parser.pop_namespace_scope();
                    if let Some(mut element) = open.pop() {
                        element.text = element.text.trim().to_string();
                        match open.last_mut() {
                            Some(parent) => parent.children.push(element),
                            None => root = Some(element),
                        }
                    }
                    continue;
                }
                Event::Text(text) => parser.extract_text(text)?,
                Event::CData(text) => parser.extract_cdata(text)?,
                Event::GeneralRef(name) => parser.resolve_reference(name)?,
                Event::Eof => break,
                _ => continue,
            };
            if let Some(element) = open.last_mut() {
                element.text.push_str(&text);
            }
        }
        match root {
            Some(root) => Ok((root, warnings)),
            None => Err(FopError::XmlErrorWithLocation {
                message: "there is no element".into(),
                location: parser.location(),
                suggestion: None,
            }),
        }
    }

    pub fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find_map(|(given, value)| (given == name).then_some(value.as_str()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elements_keep_text_and_places() {
        let document = b"<?xml version='1.0'?>\n<a b='1 &amp; 2'>\n <c> x&#x20;<![CDATA[<y>]]> </c><!-- no --><d/></a>";
        let (root, warnings) = Element::parse(document).expect("test: well-formed");
        assert_eq!(warnings, []);
        assert_eq!(root.name, "a");
        assert_eq!(root.attribute("b"), Some("1 & 2"));
        assert_eq!(root.attribute("c"), None);
        assert_eq!(root.location, Location::new(2, 1));
        assert_eq!(root.text, "");
        let [c, d] = root.children.as_slice() else {
            panic!("two children: {root:?}");
        };
        assert_eq!(
            (c.text.as_str(), c.location),
            ("x <y>", Location::new(3, 2))
        );
        assert_eq!((d.name.as_str(), d.text.as_str()), ("d", ""));
    }

    #[test]
    fn garbage_is_an_error() {
        for document in ["", "nothing", "<a>", "<a></b>", "<a/><b/>", "<a b=c/>"] {
            assert!(Element::parse(document.as_bytes()).is_err(), "{document}");
        }
    }
}
