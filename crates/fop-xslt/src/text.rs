//! From bytes to characters

use oxixml_encoding::{sniff_xml_encoding, Encoding};
use oxixml_xslt::ResourceError;

/// Decodes an XML document or entity by its byte order mark or its declaration.
pub(crate) fn decode_xml(bytes: &[u8]) -> Result<String, ResourceError> {
    let found = sniff_xml_encoding(bytes);
    let encoding = match (&found.declared_label, found.declared_encoding) {
        (Some(label), None) => {
            return Err(ResourceError::UnsupportedEncoding {
                encoding: label.clone(),
            })
        }
        _ => found.best_effort_encoding(),
    };
    decode(bytes.get(found.bom_len..).unwrap_or_default(), encoding)
}

/// Decodes a text for `unparsed-text()`. A byte order mark or an XML declaration counts
/// more than the encoding that the stylesheet names.
pub(crate) fn decode_text(bytes: &[u8], label: Option<&str>) -> Result<String, ResourceError> {
    let found = sniff_xml_encoding(bytes);
    if found.bom_len > 0 || found.declared_label.is_some() {
        return decode_xml(bytes);
    }
    let encoding = match label {
        Some(label) => {
            Encoding::for_label(label).ok_or_else(|| ResourceError::UnsupportedEncoding {
                encoding: label.to_string(),
            })?
        }
        None => Encoding::Utf8,
    };
    decode(bytes, encoding).map_err(|error| match label {
        Some(_) => error,
        None => ResourceError::UnknownEncoding,
    })
}

fn decode(bytes: &[u8], encoding: Encoding) -> Result<String, ResourceError> {
    let mut text = String::with_capacity(bytes.len());
    encoding
        .new_decoder()
        .decode_to_string(bytes, &mut text, true)
        .map_err(|_| ResourceError::InvalidOctets)?;
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_declaration_and_the_byte_order_mark_count() {
        let latin = b"<?xml version='1.0' encoding='ISO-8859-1'?><a>\xe9</a>";
        assert!(decode_xml(latin).is_ok_and(|text| text.ends_with("<a>\u{e9}</a>")));
        assert_eq!(decode_xml(b"\xef\xbb\xbf<a/>").as_deref(), Ok("<a/>"));
        let utf16: Vec<u8> = "\u{feff}<a>\u{20ac}</a>"
            .encode_utf16()
            .flat_map(u16::to_be_bytes)
            .collect();
        assert_eq!(decode_xml(&utf16).as_deref(), Ok("<a>\u{20ac}</a>"));
        assert_eq!(
            decode_xml(b"<a>\xe9</a>"),
            Err(ResourceError::InvalidOctets)
        );
        assert_eq!(
            decode_xml(b"<?xml version='1.0' encoding='x-none'?><a/>"),
            Err(ResourceError::UnsupportedEncoding {
                encoding: "x-none".into()
            })
        );
    }

    #[test]
    fn a_text_is_utf_8_unless_the_stylesheet_says_otherwise() {
        assert_eq!(decode_text(b"\xc3\xa9", None).as_deref(), Ok("\u{e9}"));
        assert_eq!(
            decode_text(b"\xe9", None),
            Err(ResourceError::UnknownEncoding)
        );
        assert_eq!(
            decode_text(b"\xe9", Some("iso-8859-1")).as_deref(),
            Ok("\u{e9}")
        );
        assert!(decode_text(b"x", Some("x-none")).is_err());
    }
}
