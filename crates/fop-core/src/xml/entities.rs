//! The entities that a document declares for itself, in its document type declaration.

use super::parser::EntityResolver;
use fop_types::Location;
use quick_xml::escape::escape;
use std::collections::HashMap;

/// Greatest length, in bytes, of all declared entities together. Entities that
/// refer to one another would otherwise grow without bounds.
const MAX_DECLARED: usize = 1024 * 1024;

/// The entities that `doctype`, the content of a document type declaration,
/// declares: name and escaped text.
///
/// `None` in place of the text stands for an entity that cannot be used here: it
/// holds markup, is in another file, refers to an entity that is not declared
/// before it, or is too long.
pub(super) fn declared_entities(doctype: &str) -> HashMap<String, Option<String>> {
    let predefined = EntityResolver::new();
    let resolve = |name: &str| predefined.resolve(name, Location::new(0, 0)).ok();

    let mut texts: HashMap<&str, Option<String>> = HashMap::new();
    let mut room = MAX_DECLARED;
    for (name, value) in entity_declarations(doctype) {
        // The first declaration of a name counts.
        if texts.contains_key(name) {
            continue;
        }
        // Character references are replaced when the entity is declared, the
        // others when its text is read.
        let text = value
            .and_then(|value| {
                replace_references(value, room, |name| match name.strip_prefix('#') {
                    Some(_) => resolve(name),
                    None => Some(format!("&{name};")),
                })
            })
            .filter(|text| !text.contains('<'))
            .and_then(|text| {
                replace_references(&text, room, |name| match texts.get(name) {
                    Some(text) => text.clone(),
                    None => resolve(name),
                })
            });
        room -= text.as_ref().map_or(0, String::len);
        texts.insert(name, text);
    }
    texts
        .into_iter()
        .map(|(name, text)| {
            let text = text.map(|text| escape(text.as_str()).into_owned());
            (name.to_string(), text)
        })
        .collect()
}

/// `text` with the references in it replaced, unless `resolve` does not know one
/// of them or the result has more than `limit` bytes.
fn replace_references(
    text: &str,
    limit: usize,
    resolve: impl Fn(&str) -> Option<String>,
) -> Option<String> {
    let mut replaced = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('&') {
        let end = start + rest[start..].find(';')?;
        replaced.push_str(&rest[..start]);
        replaced.push_str(&resolve(&rest[start + 1..end])?);
        if replaced.len() > limit {
            return None;
        }
        rest = &rest[end + 1..];
    }
    replaced.push_str(rest);
    (replaced.len() <= limit).then_some(replaced)
}

/// The general entities declared in the internal subset: name and literal value,
/// or `None` for an entity in another file.
fn entity_declarations(doctype: &str) -> Vec<(&str, Option<&str>)> {
    let subset = find_unquoted(doctype, '[')
        .zip(doctype.rfind(']'))
        .and_then(|(start, end)| doctype.get(start + 1..end));
    let mut rest = subset.unwrap_or_default();
    let mut declarations = Vec::new();
    while let Some(start) = rest.find('<') {
        rest = &rest[start..];
        let end = if let Some(comment) = rest.strip_prefix("<!--") {
            comment.find("-->").map(|at| at + "<!---->".len())
        } else if rest.starts_with("<?") {
            rest.find("?>").map(|at| at + "?>".len())
        } else {
            find_unquoted(rest, '>').map(|at| at + 1)
        };
        let Some((declaration, after)) = end.and_then(|end| rest.split_at_checked(end)) else {
            break;
        };
        declarations.extend(entity_declaration(declaration));
        rest = after;
    }
    declarations
}

/// Name and value in `<!ENTITY name "value">`; nothing for a parameter entity or
/// another declaration.
fn entity_declaration(declaration: &str) -> Option<(&str, Option<&str>)> {
    let declaration = declaration.strip_prefix("<!ENTITY")?;
    let (name, value) = declaration
        .strip_prefix(char::is_whitespace)?
        .trim_start()
        .split_once(char::is_whitespace)?;
    if name == "%" {
        return None;
    }
    let value = value.trim_start();
    let literal = ['"', '\'']
        .into_iter()
        .find_map(|quote| value.strip_prefix(quote)?.split(quote).next());
    Some((name, literal))
}

/// Position of the first `wanted` that is not between quotes.
fn find_unquoted(text: &str, wanted: char) -> Option<usize> {
    let mut quote = None;
    let (at, _) = text.char_indices().find(|&(_, c)| match quote {
        Some(open) => {
            if c == open {
                quote = None;
            }
            false
        }
        None if c == '"' || c == '\'' => {
            quote = Some(c);
            false
        }
        None => c == wanted,
    })?;
    Some(at)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(entities: &HashMap<String, Option<String>>, name: &str) -> Option<String> {
        entities.get(name).expect("test: declared").clone()
    }

    #[test]
    fn test_texts_of_declared_entities() {
        let entities = declared_entities(
            r#"fo:root SYSTEM "a[b.dtd" [
  <!-- <!ENTITY co "commented out"> it's -->
  <?pi <!ENTITY co "in an instruction"> ?>
  <!ELEMENT a (b)> %more;
  <!ENTITY % co "parameter entity">
  <!ENTITY co 'A &amp; "B" > C'>
  <!ENTITY co "second declaration">
  <!ENTITY nested "&co; &#169;&#x20AC;">
  <!ENTITY less "&#38;#60;">
]"#,
        );
        assert_eq!(entities.len(), 3);
        let company = "A &amp; &quot;B&quot; &gt; C";
        assert_eq!(text(&entities, "co").as_deref(), Some(company));
        let nested = format!("{company} \u{a9}\u{20ac}");
        assert_eq!(text(&entities, "nested"), Some(nested));
        assert_eq!(text(&entities, "less").as_deref(), Some("&lt;"));
    }

    #[test]
    fn test_entities_that_cannot_be_used() {
        let entities = declared_entities(
            r#"a [<!ENTITY file SYSTEM "x.fo"><!ENTITY markup "<b/>"><!ENTITY also "&#60;b/>">
<!ENTITY loop "&loop;"><!ENTITY open "a & b"><!ENTITY late "&later;"><!ENTITY later "x">]"#,
        );
        for name in ["file", "markup", "also", "loop", "open", "late"] {
            assert_eq!(text(&entities, name), None, "{name}");
        }
        assert_eq!(text(&entities, "later").as_deref(), Some("x"));
        for doctype in ["", "a", "a [", "a [<!ENTITY", "a [<!ENTITY>]", "a [<!-- ]"] {
            assert!(declared_entities(doctype).is_empty(), "{doctype}");
        }
    }

    /// Each entity is ten times the one before: the last would be 10 GB.
    #[test]
    fn test_entities_do_not_grow_without_bounds() {
        let mut doctype = String::from("a [<!ENTITY e0 \"0123456789\">");
        for level in 1..10 {
            let value = format!("&e{};", level - 1).repeat(10);
            doctype.push_str(&format!("<!ENTITY e{level} \"{value}\">"));
        }
        doctype.push(']');
        let entities = declared_entities(&doctype);
        assert!(entities.values().flatten().map(String::len).sum::<usize>() <= MAX_DECLARED);
        assert_eq!(text(&entities, "e3").map(|text| text.len()), Some(10_000));
        assert_eq!(text(&entities, "e9"), None);
    }
}
