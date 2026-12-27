//! Declarations of the internal DTD subset
//!
//! The tokenizer checks that the document type declaration is well-formed, but
//! keeps the declarations to itself. [`InternalSubset`] reads the two kinds that
//! change the content of the document: general entities (XML 1.0 section 4.2) and
//! attribute defaults (section 3.3.2).
//!
//! External entities and external subsets are never read; each one is reported.

use super::limits::ParseLimits;
use std::collections::HashMap;

/// A declared general entity
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Entity {
    /// Replacement text, in which character references have been resolved
    Internal(String),
    /// Declared with SYSTEM or PUBLIC, or not parsed at all (NDATA)
    External,
}

/// What the internal subset declares
#[derive(Debug, Default)]
pub(super) struct InternalSubset {
    entities: HashMap<String, Entity>,
    /// Attribute defaults by element name, in order of declaration
    defaults: HashMap<String, Vec<(String, String)>>,
    parameters: HashMap<String, Entity>,
    /// Things that are not read, for people
    pub(super) skipped: Vec<String>,
}

impl InternalSubset {
    /// Read the content of a document type declaration: everything between
    /// `<!DOCTYPE` and the closing `>`.
    pub(super) fn parse(doctype: &str, limits: &ParseLimits) -> Self {
        let mut subset = Self::default();
        let mut scanner = Scanner { rest: doctype };
        scanner.space();
        let _root = scanner.name();
        scanner.space();
        if scanner.external_id() {
            subset
                .skipped
                .push("the external DTD subset is not read".to_string());
            scanner.space();
        }
        if let Some(declarations) = scanner.rest.strip_prefix('[') {
            let declarations = declarations
                .rsplit_once(']')
                .map_or(declarations, |(inner, _)| inner);
            let mut budget = limits.max_expanded_entity_bytes;
            subset.declarations(declarations, limits.max_entity_depth, &mut budget);
        }
        subset
    }

    pub(super) fn entity(&self, name: &str) -> Option<&Entity> {
        self.entities.get(name)
    }

    /// Defaults for the attributes of the element with this qualified name.
    pub(super) fn attribute_defaults(&self, element: &str) -> &[(String, String)] {
        self.defaults.get(element).map_or(&[], Vec::as_slice)
    }

    /// Read a sequence of markup declarations. `depth` more parameter entities
    /// may be nested in it, with `budget` bytes of replacement text in total.
    fn declarations(&mut self, text: &str, depth: usize, budget: &mut usize) {
        let mut scanner = Scanner { rest: text };
        loop {
            scanner.space();
            if scanner.rest.is_empty() {
                return;
            }
            if scanner.eat("<!--") {
                scanner.skip_past("-->");
            } else if scanner.eat("<?") {
                scanner.skip_past("?>");
            } else if scanner.eat("<!ENTITY") {
                self.entity_declaration(&mut scanner);
                scanner.skip_declaration();
            } else if scanner.eat("<!ATTLIST") {
                self.attribute_list(&mut scanner);
                scanner.skip_declaration();
            } else if scanner.eat("%") {
                let name = scanner.name().to_string();
                scanner.skip_past(";");
                self.parameter_reference(&name, depth, budget);
            } else {
                scanner.advance_one();
                scanner.skip_declaration();
            }
        }
    }

    fn parameter_reference(&mut self, name: &str, depth: usize, budget: &mut usize) {
        match self.parameters.get(name).cloned() {
            Some(Entity::Internal(text)) if depth > 0 && text.len() <= *budget => {
                *budget -= text.len();
                self.declarations(&text, depth - 1, budget);
            }
            Some(Entity::Internal(_)) => self.skipped.push(format!(
                "the parameter entity %{name}; exceeds the entity expansion limits and is not read"
            )),
            _ => self.skipped.push(format!(
                "the external parameter entity %{name}; is not read"
            )),
        }
    }

    /// `S ('%' S)? Name S (EntityValue | ExternalID NDataDecl?)`
    fn entity_declaration(&mut self, scanner: &mut Scanner<'_>) {
        scanner.space();
        let is_parameter = scanner.eat("%");
        scanner.space();
        let name = scanner.name().to_string();
        scanner.space();
        let entity = match scanner.literal() {
            Some(value) => Entity::Internal(resolve_character_references(value)),
            None if scanner.external_id() => Entity::External,
            None => return,
        };
        let table = if is_parameter {
            &mut self.parameters
        } else {
            &mut self.entities
        };
        // XML 1.0 section 4.2: the first declaration is binding.
        table.entry(name).or_insert(entity);
    }

    /// `S Name (S Name S AttType S DefaultDecl)*`
    fn attribute_list(&mut self, scanner: &mut Scanner<'_>) {
        scanner.space();
        let element = scanner.name().to_string();
        loop {
            scanner.space();
            let attribute = scanner.name().to_string();
            if attribute.is_empty() {
                return;
            }
            scanner.space();
            if !scanner.rest.starts_with('(') {
                // CDATA, ID, NMTOKEN, ..., or NOTATION before a group
                scanner.name();
                scanner.space();
            }
            if scanner.eat("(") {
                scanner.skip_past(")");
                scanner.space();
            }
            if scanner.eat("#REQUIRED") || scanner.eat("#IMPLIED") {
                continue;
            }
            scanner.eat("#FIXED");
            scanner.space();
            let Some(value) = scanner.literal() else {
                return;
            };
            let defaults = self.defaults.entry(element.clone()).or_default();
            // XML 1.0 section 3.3: the first declaration is binding.
            if defaults.iter().all(|(name, _)| *name != attribute) {
                defaults.push((attribute, value.to_string()));
            }
        }
    }
}

/// Resolve the character references in an entity value (XML 1.0 section 4.4.5).
/// References to general entities are left for later (section 4.4.7).
fn resolve_character_references(value: &str) -> String {
    let mut text = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(start) = rest.find("&#") {
        text.push_str(&rest[..start]);
        rest = &rest[start..];
        let end = rest.find(';').map_or(rest.len(), |end| end + 1);
        let (reference, tail) = rest.split_at(end);
        let name = reference.trim_start_matches('&').trim_end_matches(';');
        match super::parser::character_reference(name) {
            Some(c) => text.push(c),
            None => text.push_str(reference),
        }
        rest = tail;
    }
    text.push_str(rest);
    text
}

/// A cursor over declarations. `rest` is always cut at character boundaries.
struct Scanner<'s> {
    rest: &'s str,
}

impl<'s> Scanner<'s> {
    fn space(&mut self) {
        self.rest = self
            .rest
            .trim_start_matches(|c: char| c.is_ascii_whitespace());
    }

    fn eat(&mut self, token: &str) -> bool {
        match self.rest.strip_prefix(token) {
            Some(rest) => {
                self.rest = rest;
                true
            }
            None => false,
        }
    }

    fn name(&mut self) -> &'s str {
        let end = self
            .rest
            .find(|c: char| {
                c.is_ascii_whitespace()
                    || matches!(
                        c,
                        '<' | '>' | '[' | ']' | '(' | ')' | ';' | '%' | '"' | '\'' | '#'
                    )
            })
            .unwrap_or(self.rest.len());
        let (name, rest) = self.rest.split_at(end);
        self.rest = rest;
        name
    }

    /// A quoted string, without its quotes.
    fn literal(&mut self) -> Option<&'s str> {
        let quote = self
            .rest
            .chars()
            .next()
            .filter(|c| matches!(c, '"' | '\''))?;
        let (value, rest) = self.rest[1..].split_once(quote)?;
        self.rest = rest;
        Some(value)
    }

    /// `'SYSTEM' S SystemLiteral | 'PUBLIC' S PubidLiteral S SystemLiteral`
    fn external_id(&mut self) -> bool {
        let literals = if self.eat("SYSTEM") {
            1
        } else if self.eat("PUBLIC") {
            2
        } else {
            return false;
        };
        for _ in 0..literals {
            self.space();
            self.literal();
        }
        true
    }

    fn skip_past(&mut self, end: &str) {
        self.rest = self.rest.split_once(end).map_or("", |(_, rest)| rest);
    }

    fn advance_one(&mut self) {
        let mut characters = self.rest.chars();
        characters.next();
        self.rest = characters.as_str();
    }

    /// Skip to behind the `>` that ends a declaration, ignoring quoted ones.
    fn skip_declaration(&mut self) {
        while let Some(position) = self.rest.find(['>', '"', '\'']) {
            self.rest = &self.rest[position..];
            if self.eat(">") {
                return;
            }
            if self.literal().is_none() {
                break;
            }
        }
        self.rest = "";
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(doctype: &str) -> InternalSubset {
        InternalSubset::parse(doctype, &ParseLimits::default())
    }

    fn internal(text: &str) -> Option<Entity> {
        Some(Entity::Internal(text.to_string()))
    }

    #[test]
    fn reads_general_entities() {
        let subset = parse(
            r#" fo:root [
                <!-- <!ENTITY co "commented out"> -->
                <?pi <!ENTITY co "in a PI"> ?>
                <!ELEMENT a (b, "x>")>
                <!ENTITY co "A > B">
                <!ENTITY co 'second declaration'>
                <!ENTITY nbsp "&#160;">
                <!ENTITY amp2 "&#38;#38;">
                <!ENTITY nested "&co;&#x20AC;">
                <!ENTITY logo SYSTEM "logo.gif" NDATA gif>
                <!ENTITY chapter PUBLIC "-//X" "chapter.xml">
            ]"#,
        );
        assert_eq!(subset.entity("co").cloned(), internal("A > B"));
        assert_eq!(subset.entity("nbsp").cloned(), internal("\u{A0}"));
        assert_eq!(subset.entity("amp2").cloned(), internal("&#38;"));
        assert_eq!(subset.entity("nested").cloned(), internal("&co;€"));
        assert_eq!(subset.entity("logo"), Some(&Entity::External));
        assert_eq!(subset.entity("chapter"), Some(&Entity::External));
        assert_eq!(subset.entity("missing"), None);
        assert!(subset.skipped.is_empty(), "{:?}", subset.skipped);
    }

    #[test]
    fn reads_attribute_defaults() {
        let subset = parse(
            r#"r [<!ATTLIST fo:block
                    id ID #IMPLIED
                    color CDATA "red"
                    kind (a|b) 'a'
                    note NOTATION (n|m) #REQUIRED
                    color CDATA "blue"
                    fixed NMTOKEN #FIXED "x>y">
                 <!ATTLIST fo:block role CDATA "p">]"#,
        );
        let expected: Vec<(String, String)> = [
            ("color", "red"),
            ("kind", "a"),
            ("fixed", "x>y"),
            ("role", "p"),
        ]
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .to_vec();
        assert_eq!(subset.attribute_defaults("fo:block"), expected);
        assert!(subset.attribute_defaults("fo:inline").is_empty());
    }

    #[test]
    fn follows_internal_parameter_entities_only() {
        let subset = parse(
            r#"r [<!ENTITY % decls '<!ENTITY co "ACME">'> %decls;
                 <!ENTITY % ext SYSTEM "x.ent"> %ext;]"#,
        );
        assert_eq!(subset.entity("co").cloned(), internal("ACME"));
        assert_eq!(subset.skipped.len(), 1);
        assert!(subset.skipped[0].contains("%ext;"));
    }

    #[test]
    fn bounds_parameter_entities() {
        // Each level doubles; without a limit this is 2^40 declarations.
        let mut text = String::from("r [<!ENTITY % p0 '<!ENTITY x \"y\">'>");
        for level in 1..=40 {
            let previous = level - 1;
            text.push_str(&format!(
                "<!ENTITY % p{level} '%p{previous};%p{previous};'>"
            ));
        }
        text.push_str("%p40;]");
        let subset = parse(&text);
        assert!(subset.skipped.iter().any(|s| s.contains("limits")));
    }

    #[test]
    fn reports_the_external_subset() {
        let subset = parse(r#"html PUBLIC "-//W3C//DTD" "x.dtd" [<!ENTITY a "b">]"#);
        assert_eq!(subset.entity("a").cloned(), internal("b"));
        assert_eq!(subset.skipped, ["the external DTD subset is not read"]);
    }

    #[test]
    fn survives_malformed_input() {
        for text in [
            "",
            "r [",
            "r [<!ENTITY",
            "r [<!ENTITY é \"é",
            "r [<!ATTLIST a b (",
            "r [%é",
        ] {
            assert_eq!(parse(text).entity("é"), None, "{text}");
        }
    }
}
