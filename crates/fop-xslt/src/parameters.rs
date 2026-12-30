//! Names of stylesheet parameters

use oxixml_infoset::ExpandedName;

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
