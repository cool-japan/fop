//! Destinations of links.

use crate::pdf::document::LinkDestination;
use std::fmt::Write;

/// The destination that a link trait stands for.
///
/// The trait holds the value of either `external-destination` or
/// `internal-destination`. The latter is the id of a formatting object, which is
/// an XML name without a colon; everything else is a URI.
pub(in crate::pdf) fn link_destination(value: &str) -> LinkDestination {
    let value = value.trim();
    if let Some(uri) = uri_function(value) {
        return LinkDestination::External(encode_uri(uri));
    }
    if value.is_empty() || is_id(value) {
        LinkDestination::Internal(value.to_string())
    } else {
        LinkDestination::External(encode_uri(value))
    }
}

/// The URI of a uri-specification `url(...)`, whose quotes and surrounding
/// spaces are not part of it (XSL-FO 1.1, 5.11).
pub(in crate::pdf) fn uri_function(value: &str) -> Option<&str> {
    let inner = value.trim().strip_suffix(')')?;
    let (function, uri) = inner.split_once('(')?;
    if !function.eq_ignore_ascii_case("url") {
        return None;
    }
    let uri = uri.trim();
    let quoted = ['"', '\'']
        .into_iter()
        .find_map(|quote| uri.strip_prefix(quote)?.strip_suffix(quote));
    Some(quoted.unwrap_or(uri).trim())
}

/// Whether `value` can be the value of an `id` property.
fn is_id(value: &str) -> bool {
    let mut chars = value.chars();
    let starts = chars
        .next()
        .is_some_and(|c| c.is_alphanumeric() || c == '_');
    starts && chars.all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '\u{B7}'))
}

/// The URI with everything outside ASCII, spaces and controls percent-encoded.
/// PDF allows only ASCII in URIs (ISO 32000-1, 12.6.4.7).
pub(in crate::pdf) fn encode_uri(uri: &str) -> String {
    let mut out = String::with_capacity(uri.len());
    for byte in uri.bytes() {
        if byte.is_ascii_graphic() {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn external(value: &str) -> Option<String> {
        match link_destination(value) {
            LinkDestination::External(uri) => Some(uri),
            LinkDestination::Internal(_) => None,
        }
    }

    #[test]
    fn a_uri_specification_is_unwrapped() {
        for value in [
            "url(https://example.org/a)",
            "url('https://example.org/a')",
            "  url( \"https://example.org/a\" ) ",
        ] {
            assert_eq!(external(value).as_deref(), Some("https://example.org/a"));
        }
        // Even if it looks like an id
        assert_eq!(external("url(page.html)").as_deref(), Some("page.html"));
        assert_eq!(external("url(a(b))").as_deref(), Some("a(b)"));
    }

    #[test]
    fn every_scheme_is_external() {
        for uri in [
            "http://example.org",
            "mailto:someone@example.org",
            "tel:+4912345",
            "ftp://example.org/x",
            "file:///tmp/x.pdf",
            "urn:isbn:0451450523",
            "../other/page.html",
            "#fragment",
        ] {
            assert_eq!(external(uri).as_deref(), Some(uri));
        }
    }

    #[test]
    fn ids_are_internal() {
        for id in ["ch1", "s1.1", "_x-2", "Übersicht"] {
            assert_eq!(external(id), None, "{id}");
        }
    }

    #[test]
    fn uris_are_ascii() {
        assert_eq!(
            external("https://example.org/ü x?a=%20").as_deref(),
            Some("https://example.org/%C3%BC%20x?a=%20")
        );
    }
}
