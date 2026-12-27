//! Resources inside of their URI: `data:` as in RFC 2397

use crate::uri::percent_decode;
use crate::{ResourceData, ResourceError, Uri};

/// The content of a `data:` URI
///
/// White space in base64 is ignored, because long values are broken into lines,
/// and the padding at the end may be missing. A `#` begins a fragment, which is
/// not part of the data, as in every other URI.
///
/// ```
/// use fop_resources::{decode_data_uri, Uri};
///
/// let uri = Uri::parse("data:text/plain;base64,SGVsbG8=")?;
/// let data = decode_data_uri(&uri, 100)?;
/// assert_eq!(&*data.bytes, b"Hello");
/// assert_eq!(data.media_type.as_deref(), Some("text/plain"));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// # Errors
///
/// [`ResourceError::UnsupportedScheme`] for other schemes,
/// [`ResourceError::Invalid`] without a comma or with damaged base64, and
/// [`ResourceError::TooLarge`] for more than `max_bytes` bytes.
pub fn decode_data_uri(uri: &Uri, max_bytes: u64) -> Result<ResourceData, ResourceError> {
    let text = uri.as_str().split('#').next().unwrap_or_default();
    let content = text
        .strip_prefix("data:")
        .ok_or_else(|| ResourceError::UnsupportedScheme(uri.scheme().to_string()))?;
    let (header, data) = content
        .split_once(',')
        .ok_or_else(|| ResourceError::Invalid("the data: URI has no comma".to_string()))?;
    let header: Vec<u8> = percent_decode(header).collect();
    let header = String::from_utf8_lossy(&header);
    let header = header.trim();

    let (media_type, is_base64) = match header.rsplit_once(';') {
        Some((media_type, last)) if last.trim().eq_ignore_ascii_case("base64") => {
            (media_type.trim_end(), true)
        }
        _ => (header, false),
    };
    let bytes = if is_base64 {
        decode_base64(percent_decode(data), max_bytes)?
    } else {
        collect(percent_decode(data).map(Ok), max_bytes)?
    };
    Ok(ResourceData {
        bytes: bytes.into(),
        media_type: Some(complete_media_type(media_type)),
    })
}

/// The defaults of RFC 2397 section 3, and type and subtype in lower case
fn complete_media_type(media_type: &str) -> String {
    let (essence, parameters) = match media_type.find(';') {
        Some(at) => media_type.split_at(at),
        None => (media_type, ""),
    };
    match (essence.trim(), parameters) {
        ("", "") => "text/plain;charset=US-ASCII".to_string(),
        ("", parameters) => format!("text/plain{parameters}"),
        (essence, parameters) => essence.to_ascii_lowercase() + parameters,
    }
}

/// Collects at most `max_bytes` bytes, and never reserves more.
fn collect(
    bytes: impl Iterator<Item = Result<u8, ResourceError>>,
    max_bytes: u64,
) -> Result<Vec<u8>, ResourceError> {
    let maximum = usize::try_from(max_bytes).unwrap_or(usize::MAX);
    let mut collected = Vec::new();
    for byte in bytes {
        let byte = byte?;
        if collected.len() == maximum {
            return Err(ResourceError::TooLarge { maximum: max_bytes });
        }
        collected.push(byte);
    }
    Ok(collected)
}

/// RFC 4648 section 4
fn decode_base64(text: impl Iterator<Item = u8>, max_bytes: u64) -> Result<Vec<u8>, ResourceError> {
    let damaged = || ResourceError::Invalid("the base64 in the data: URI is damaged".to_string());
    let mut text = text.filter(|b| !b.is_ascii_whitespace());
    // The bits that are not part of a byte yet, and their number
    let (mut bits, mut pending) = (0_u32, 0_u32);
    let mut characters = 0_usize;
    let mut padding = 0_usize;

    let bytes = std::iter::from_fn(|| loop {
        let Some(character) = text.next() else {
            // Six bits are no byte, and padding fills up a group of four.
            let is_complete = characters % 4 != 1
                && (padding == 0 || (padding <= 2 && (characters + padding).is_multiple_of(4)));
            return (!is_complete).then(|| Err(damaged()));
        };
        let value = match character {
            b'A'..=b'Z' => character - b'A',
            b'a'..=b'z' => character - b'a' + 26,
            b'0'..=b'9' => character - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => {
                padding += 1;
                continue;
            }
            _ => return Some(Err(damaged())),
        };
        if padding > 0 {
            return Some(Err(damaged()));
        }
        characters += 1;
        bits = (bits << 6 | u32::from(value)) & 0xFFFF;
        pending += 6;
        if pending >= 8 {
            pending -= 8;
            return Some(Ok((bits >> pending).to_be_bytes()[3]));
        }
    });
    collect(bytes, max_bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(text: &str, max_bytes: u64) -> Result<(Vec<u8>, String), ResourceError> {
        let uri = Uri::parse(text).expect("test: valid URI");
        let data = decode_data_uri(&uri, max_bytes)?;
        let media_type = data.media_type.expect("test: always has a media type");
        Ok((data.bytes.to_vec(), media_type))
    }

    #[track_caller]
    fn check(text: &str, bytes: &[u8], media_type: &str) {
        let expected = (bytes.to_vec(), media_type.to_string());
        assert_eq!(decode(text, 1000), Ok(expected), "{text}");
    }

    const DEFAULT: &str = "text/plain;charset=US-ASCII";

    /// The examples of RFC 2397, the picture shortened
    #[test]
    fn examples_of_the_rfc() {
        check("data:,A%20brief%20note", b"A brief note", DEFAULT);
        check(
            "data:text/plain;charset=iso-8859-7,%be%fg%be",
            b"\xBE%fg\xBE",
            "text/plain;charset=iso-8859-7",
        );
        check("data:image/gif;base64,R0lGODdh", b"GIF87a", "image/gif");
    }

    /// RFC 4648 section 10
    #[test]
    fn base64_of_every_length() {
        for (text, bytes) in [
            ("", ""),
            ("Zg==", "f"),
            ("Zm8=", "fo"),
            ("Zm9v", "foo"),
            ("Zm9vYg==", "foob"),
            ("Zm9vYmE=", "fooba"),
            ("Zm9vYmFy", "foobar"),
        ] {
            let padded = format!("data:;base64,{text}");
            check(&padded, bytes.as_bytes(), DEFAULT);
            check(padded.trim_end_matches('='), bytes.as_bytes(), DEFAULT);
        }
        check("data:;base64,+/+/", &[0xFB, 0xFF, 0xBF], DEFAULT);
        check("data:;base64,%2B%2f+/", &[0xFB, 0xFF, 0xBF], DEFAULT);
        check("data:;base64,Zm\n 9v\r\n\tYg = =", b"foob", DEFAULT);
    }

    #[test]
    fn damaged_base64() {
        for text in [
            "Z", "Zm9vY", "Zg=", "Zm9v=", "Zg===", "Z===", "Zg==Zg==", "Zm-_", "=",
        ] {
            assert!(
                matches!(
                    decode(&format!("data:;base64,{text}"), 1000),
                    Err(ResourceError::Invalid(_))
                ),
                "{text}"
            );
        }
    }

    #[test]
    fn media_types() {
        check("DATA:Image/PNG;BASE64,Zg==", b"f", "image/png");
        check("data: image/png ; base64 ,Zg==", b"f", "image/png");
        check("data:;charset=UTF-8,f", b"f", "text/plain;charset=UTF-8");
        check("data:text/x;a=B;base64,Zg==", b"f", "text/x;a=B");
        // Not the last parameter, so it is not the marker
        check("data:text/x;base64;a=b,Zg==", b"Zg==", "text/x;base64;a=b");
        check("data:base64,Zg==", b"Zg==", "base64");
    }

    #[test]
    fn data_without_base64() {
        check(
            "data:image/svg+xml,<svg a='?'/>",
            b"<svg a='?'/>",
            "image/svg+xml",
        );
        check("data:,100%,東", "100%,東".as_bytes(), DEFAULT);
        check("data:,a%23b#c", b"a#b", DEFAULT);
        assert!(matches!(
            decode("data:text/plain", 9),
            Err(ResourceError::Invalid(_))
        ));
        assert_eq!(
            decode("http://a/,b", 9),
            Err(ResourceError::UnsupportedScheme("http".to_string()))
        );
    }

    #[test]
    fn the_limit_is_on_the_decoded_bytes() {
        for text in ["data:,%41%41%41", "data:;base64,QUFB"] {
            assert!(decode(text, 3).is_ok(), "{text}");
            assert_eq!(
                decode(text, 2),
                Err(ResourceError::TooLarge { maximum: 2 }),
                "{text}"
            );
        }
        assert!(decode("data:,", 0).is_ok());
    }
}
