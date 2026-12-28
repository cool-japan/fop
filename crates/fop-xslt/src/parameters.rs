//! Names of stylesheet parameters

use oxixml_infoset::{ExpandedName, NodeKind, NodeRef, XdmNode};

const XSLT: &str = "http://www.w3.org/1999/XSL/Transform";

/// `name`, `{namespace}name` or, as in XPath 3, `Q{namespace}name`
pub(crate) fn expanded(name: &str) -> ExpandedName {
    let braced = name.strip_prefix('Q').unwrap_or(name).strip_prefix('{');
    match braced.and_then(|rest| rest.split_once('}')) {
        Some((namespace, local)) if !namespace.is_empty() => {
            ExpandedName::new(Some(namespace), local)
        }
        Some((_, local)) => ExpandedName::new(None::<String>, local),
        None => ExpandedName::new(None::<String>, name),
    }
}

/// The parameters that a stylesheet declares, given the document that it is in
pub(crate) fn declared(document: &NodeRef) -> Vec<ExpandedName> {
    let is_element = |node: &NodeRef| node.node_kind() == NodeKind::Element;
    let is_parameter = |node: &NodeRef| {
        let name = node.node_name();
        name.is_some_and(|name| name.namespace() == Some(XSLT) && name.local_name() == "param")
    };
    let modules = document.children().into_iter().filter(is_element);
    modules
        .flat_map(|module| module.children())
        .filter(|node| is_element(node) && is_parameter(node))
        .filter_map(|parameter| name_in(&parameter))
        .collect()
}

/// The attribute `name`, with its prefix resolved
fn name_in(element: &NodeRef) -> Option<ExpandedName> {
    let attributes = element.attributes();
    let name = attributes.iter().find(|attribute| {
        let name = attribute.node_name();
        name.is_some_and(|name| name.namespace().is_none() && name.local_name() == "name")
    })?;
    let name = name.string_value();
    let name = name.trim();
    let Some((prefix, local)) = name.split_once(':').filter(|_| !name.contains('{')) else {
        return Some(expanded(name));
    };
    let namespaces = element.namespaces();
    let namespace = namespaces.iter().find(|namespace| {
        let name = namespace.node_name();
        name.is_some_and(|name| name.local_name() == prefix)
    })?;
    Some(ExpandedName::new(Some(namespace.string_value()), local))
}
