//! URIs of links

use std::fmt::Write;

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

    #[test]
    fn a_uri_specification_is_unwrapped() {
        for value in [
            "url(https://example.org/a)",
            "url('https://example.org/a')",
            "  url( \"https://example.org/a\" ) ",
        ] {
            assert_eq!(uri_function(value), Some("https://example.org/a"));
        }
        assert_eq!(uri_function("url(a(b))"), Some("a(b)"));
        assert_eq!(uri_function("https://example.org/a"), None);
    }

    #[test]
    fn uris_are_ascii() {
        assert_eq!(
            encode_uri("https://example.org/ü x?a=%20"),
            "https://example.org/%C3%BC%20x?a=%20"
        );
    }
}
