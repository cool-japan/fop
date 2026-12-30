//! What a document says about an object for readers that do not see the pages

use super::builder::{Attributes, StartTag};
use crate::style::Problems;
use crate::xml::{Namespace, ParseLimits, XmlParser};
use crate::Result;
use oxixml_fo::FoElement;
use quick_xml::events::Event;

/// Attributes in the namespace of the extensions of Apache FOP, `fox:` in most documents, that
/// describe an object for a reader of the structure
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Accessibility {
    /// `fox:alt-text`: what to read instead of an image or of the content of the object
    pub alternative_text: Option<String>,
    /// `fox:abbreviation`: the full words of an abbreviation
    pub expansion: Option<String>,
    /// `fox:header` of an `fo:table-cell` or an `fo:table-column`: whether the cells are headers
    /// of their rows
    pub is_header: bool,
}

/// What an SVG picture says about itself: its `<title>`, or else its `<desc>` (SVG 1.1, 5.4)
pub(super) fn description_of_svg(xml: &str) -> Option<String> {
    let mut parser = XmlParser::from_utf8(xml.as_bytes(), ParseLimits::default());
    let mut texts: [Option<String>; 2] = Default::default();
    let mut depth = 0_usize;
    let mut inside = None;
    loop {
        let event = parser.read_event().ok()?;
        let text = match &event {
            Event::Start(start) => {
                parser.push_namespace_scope(start);
                depth += 1;
                let name = start.local_name();
                match (depth, name.as_ref()) {
                    (1, name) if name != b"svg" => return None,
                    (2, b"title") => inside = Some(0),
                    (2, b"desc") => inside = Some(1),
                    _ => {}
                }
                continue;
            }
            Event::End(_) => {
                parser.pop_namespace_scope();
                depth = depth.saturating_sub(1);
                if depth < 2 {
                    inside = None;
                }
                continue;
            }
            Event::Eof => break,
            _ if inside.is_none() => continue,
            Event::Text(text) => parser.extract_text(text),
            Event::CData(text) => parser.extract_cdata(text),
            Event::GeneralRef(name) => parser.resolve_reference(name),
            _ => continue,
        };
        if let Some(found) = inside.and_then(|index| texts.get_mut(index)) {
            found.get_or_insert_with(String::new).push_str(&text.ok()?);
        }
    }
    let texts = texts.into_iter().flatten();
    let mut texts = texts.map(|text| text.split_whitespace().collect::<Vec<_>>().join(" "));
    texts.find(|text| !text.is_empty())
}

impl Accessibility {
    /// Takes these attributes out of those of an element, which has none of them usually.
    pub(super) fn take(
        attributes: &mut Attributes,
        start: &dyn StartTag,
        element: Option<FoElement>,
        problems: &mut dyn Problems,
    ) -> Result<Option<Box<Self>>> {
        let is_foreign = |name: &str| name.contains(':') && !name.starts_with("xml:");
        if !attributes.iter().any(|(name, _)| is_foreign(name)) {
            return Ok(None);
        }
        let scope = start.namespaces_in_scope();
        let is_ours = |prefix: &str| {
            let known = scope.iter().find(|(known, _)| known == prefix);
            known.is_some_and(|(_, uri)| uri == Namespace::FOX_URI)
        };
        let has_header = matches!(element, Some(FoElement::TableCell | FoElement::TableColumn));
        let mut found = Self::default();
        attributes.retain(|(name, value)| {
            let Some((prefix, local)) = name.split_once(':') else {
                return true;
            };
            let text = || (!value.trim().is_empty()).then(|| value.trim().to_string());
            match local {
                "alt-text" if is_ours(prefix) => found.alternative_text = text(),
                "abbreviation" if is_ours(prefix) => found.expansion = text(),
                "header" if has_header && is_ours(prefix) => match value.trim() {
                    "true" => found.is_header = true,
                    "false" => {}
                    other => problems.invalid(name, other, "use true or false"),
                },
                _ => return true,
            }
            false
        });
        Ok((found != Self::default()).then(|| Box::new(found)))
    }
}
