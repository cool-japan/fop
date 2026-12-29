//! What a document says about an object for readers that do not see the pages

use super::builder::{Attributes, StartTag};
use crate::style::Problems;
use crate::xml::Namespace;
use crate::Result;
use oxixml_fo::FoElement;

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
