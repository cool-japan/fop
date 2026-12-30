//! Encryption of a serialized document
//!
//! PDF encrypts every string and every stream of a file, with few exceptions
//! (ISO 32000-1, 7.6.1). The objects are therefore written in clear first and
//! encrypted in one pass over the result, so that no object writer can leave
//! anything out.

use crate::pdf::security::EncryptionDict;
use fop_types::{FopError, Result};

/// Encrypts the objects of a serialized document.
///
/// `offsets` holds the start of each object by its number (number 0 is the free
/// object), and the last object ends with `plain`. The object `encrypt_id` is the
/// encryption dictionary, which stays in clear.
///
/// Returns the encrypted file up to its cross-reference table, and the new offsets.
pub(super) fn encrypt_objects(
    plain: &[u8],
    offsets: &[usize],
    encrypt_id: usize,
    encryption: &EncryptionDict,
) -> Result<(Vec<u8>, Vec<usize>)> {
    let header_end = offsets.get(1).copied().unwrap_or(plain.len());
    let mut out = Vec::with_capacity(plain.len() + plain.len() / 8);
    out.extend_from_slice(&plain[..header_end]);

    let mut new_offsets = vec![0];
    for (id, &start) in offsets.iter().enumerate().skip(1) {
        let end = offsets.get(id + 1).copied().unwrap_or(plain.len());
        let object = plain
            .get(start..end)
            .filter(|object| object.starts_with(format!("{id} 0 obj").as_bytes()))
            .ok_or_else(|| malformed(id, "it is not where the cross-reference table says"))?;

        new_offsets.push(out.len());
        if id == encrypt_id {
            out.extend_from_slice(object);
        } else {
            encrypt_object(object, id, encryption, &mut out)?;
        }
    }
    Ok((out, new_offsets))
}

/// Appends an object to `out`, with its strings and its stream encrypted.
fn encrypt_object(
    object: &[u8],
    id: usize,
    encryption: &EncryptionDict,
    out: &mut Vec<u8>,
) -> Result<()> {
    let obj_num = u32::try_from(id).map_err(|_| malformed(id, "its number is too large"))?;
    let mut depth = 0usize;
    // The length of the stream: its value, and where its digits stand in `out`.
    let mut length: Option<(usize, std::ops::Range<usize>)> = None;
    let mut pos = 0;

    while let Some(&byte) = object.get(pos) {
        let next = object.get(pos + 1);
        match byte {
            b'<' if next == Some(&b'<') => {
                depth += 1;
                out.extend_from_slice(b"<<");
                pos += 2;
            }
            b'>' if next == Some(&b'>') => {
                depth = depth.saturating_sub(1);
                out.extend_from_slice(b">>");
                pos += 2;
            }
            b'(' | b'<' => {
                let (string, end) = if byte == b'(' {
                    literal_string(object, pos)
                } else {
                    hex_string(object, pos)
                }
                .ok_or_else(|| malformed(id, "it has a string without an end"))?;
                out.push(b'<');
                for byte in encryption.encrypt_data(&string, obj_num, 0) {
                    out.extend_from_slice(format!("{byte:02X}").as_bytes());
                }
                out.push(b'>');
                pos = end;
            }
            b'/' => {
                let end = name_end(object, pos);
                let name = &object[pos..end];
                out.extend_from_slice(name);
                pos = end;
                if name == b"/Length" && depth == 1 {
                    let digits = object[pos..]
                        .iter()
                        .position(|b| !b.is_ascii_whitespace())
                        .map_or(object.len(), |n| pos + n);
                    let digits_end = object[digits..]
                        .iter()
                        .position(|b| !b.is_ascii_digit())
                        .map_or(object.len(), |n| digits + n);
                    let value = std::str::from_utf8(&object[digits..digits_end])
                        .ok()
                        .and_then(|digits| digits.parse().ok())
                        .ok_or_else(|| malformed(id, "its /Length is not a number"))?;
                    out.extend_from_slice(&object[pos..digits]);
                    let start = out.len();
                    out.extend_from_slice(&object[digits..digits_end]);
                    length = Some((value, start..out.len()));
                    pos = digits_end;
                }
            }
            b's' if depth == 0 && object[pos..].starts_with(b"stream\n") => {
                let (value, digits) = length
                    .take()
                    .ok_or_else(|| malformed(id, "its stream has no /Length"))?;
                let start = pos + b"stream\n".len();
                let data = object
                    .get(start..start + value)
                    .filter(|_| object[start + value..].starts_with(b"\nendstream"))
                    .ok_or_else(|| malformed(id, "its /Length is wrong"))?;
                let data = encryption.encrypt_data(data, obj_num, 0);
                // After the replacement of the digits: they stand before the stream.
                out.splice(digits, data.len().to_string().into_bytes());
                out.extend_from_slice(b"stream\n");
                out.extend_from_slice(&data);
                out.extend_from_slice(b"\nendstream");
                pos = start + value + b"\nendstream".len();
            }
            _ => {
                out.push(byte);
                pos += 1;
            }
        }
    }
    Ok(())
}

/// The bytes of the literal string that starts at `start`, and the position after it.
fn literal_string(object: &[u8], start: usize) -> Option<(Vec<u8>, usize)> {
    let mut string = Vec::new();
    let mut nesting = 0usize;
    let mut pos = start;
    loop {
        let byte = *object.get(pos)?;
        pos += 1;
        match byte {
            b'(' => {
                if nesting > 0 {
                    string.push(byte);
                }
                nesting += 1;
            }
            b')' => {
                nesting -= 1;
                if nesting == 0 {
                    return Some((string, pos));
                }
                string.push(byte);
            }
            b'\\' => {
                let escaped = *object.get(pos)?;
                pos += 1;
                match escaped {
                    b'n' => string.push(b'\n'),
                    b'r' => string.push(b'\r'),
                    b't' => string.push(b'\t'),
                    b'b' => string.push(0x08),
                    b'f' => string.push(0x0C),
                    // A line break after a backslash is not part of the string.
                    b'\n' => {}
                    b'\r' => {
                        if object.get(pos) == Some(&b'\n') {
                            pos += 1;
                        }
                    }
                    b'0'..=b'7' => {
                        let mut code = u32::from(escaped - b'0');
                        for _ in 0..2 {
                            match object.get(pos) {
                                Some(&digit @ b'0'..=b'7') => {
                                    code = code * 8 + u32::from(digit - b'0');
                                    pos += 1;
                                }
                                _ => break,
                            }
                        }
                        // Bits beyond a byte are ignored, as the specification says.
                        string.push((code & 0xFF) as u8);
                    }
                    other => string.push(other),
                }
            }
            other => string.push(other),
        }
    }
}

/// The bytes of the hexadecimal string that starts at `start`, and the position after it.
fn hex_string(object: &[u8], start: usize) -> Option<(Vec<u8>, usize)> {
    let end = start + object.get(start..)?.iter().position(|&b| b == b'>')?;
    let mut digits: Vec<u8> = Vec::with_capacity(end - start);
    for &byte in &object[start + 1..end] {
        if !byte.is_ascii_whitespace() {
            digits.push(u8::try_from(char::from(byte).to_digit(16)?).ok()?);
        }
    }
    // A missing last digit counts as 0.
    let string = digits
        .chunks(2)
        .map(|pair| pair[0] * 16 + pair.get(1).copied().unwrap_or(0))
        .collect();
    Some((string, end + 1))
}

/// The end of the name that starts at `start`.
fn name_end(object: &[u8], start: usize) -> usize {
    object[start + 1..]
        .iter()
        .position(|b| b.is_ascii_whitespace() || b"()<>[]{}/%".contains(b))
        .map_or(object.len(), |n| start + 1 + n)
}

fn malformed(id: usize, what: &str) -> FopError {
    FopError::Generic(format!("cannot encrypt PDF object {id}: {what}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::security::{PdfPermissions, PdfSecurity};

    /// RC4 with the same key is its own inverse, so a second pass decrypts.
    fn rc4() -> EncryptionDict {
        PdfSecurity::new("owner", "user", PdfPermissions::default())
            .compute_encryption_dict(b"0123456789abcdef")
    }

    fn encrypt(object: &str) -> Vec<u8> {
        let mut out = Vec::new();
        encrypt_object(object.as_bytes(), 7, &rc4(), &mut out).expect("test: encrypt");
        out
    }

    fn twice(object: &[u8]) -> Vec<u8> {
        let mut once = Vec::new();
        encrypt_object(object, 7, &rc4(), &mut once).expect("test: encrypt");
        let mut twice = Vec::new();
        encrypt_object(&once, 7, &rc4(), &mut twice).expect("test: decrypt");
        twice
    }

    #[test]
    fn strings_are_encrypted_and_everything_else_stays() {
        let object = "7 0 obj\n<<\n/Title (Secret)\n/Kids [1 0 R 2 0 R]\n/Open false\n\
                      /Rect [0.5 -1 2 3]\n/A <<\n  /URI (https://secret.example)\n>>\n>>\nendobj\n";
        let encrypted = String::from_utf8(encrypt(object)).expect("test: ASCII");
        assert!(!encrypted.to_lowercase().contains("secret"), "{encrypted}");
        for part in [
            "7 0 obj\n<<\n/Title <",
            ">\n/Kids [1 0 R 2 0 R]\n/Open false\n/Rect [0.5 -1 2 3]\n/A <<\n  /URI <",
            ">\n>>\n>>\nendobj\n",
        ] {
            assert!(encrypted.contains(part), "no {part:?} in {encrypted}");
        }
    }

    #[test]
    fn strings_survive_escapes_nesting_and_hexadecimal() {
        let object = br"7 0 obj << /A (a\(b\) (c) \\ \101\7 \n) /B <48 65 6C 6c 7> /C () >> endobj";
        let hex = |s: &[u8]| s.iter().map(|b| format!("{b:02X}")).collect::<String>();
        assert_eq!(
            String::from_utf8(twice(object)).expect("test: ASCII"),
            format!(
                "7 0 obj << /A <{}> /B <48656C6C70> /C <> >> endobj",
                hex(b"a(b) (c) \\ A\x07 \n")
            )
        );
    }

    #[test]
    fn streams_are_encrypted_as_a_whole_and_their_length_follows() {
        // The data holds what would end a string, a dictionary or the stream.
        let data = b"(\x00\xFF<< /Length 3 >>\nendstream\nendobj\n) stream\n";
        let mut object = format!(
            "7 0 obj\n<<\n/Length1 9\n/P << /Length 5 >>\n/Length {}\n/S (x)\n>>\nstream\n",
            data.len()
        )
        .into_bytes();
        object.extend_from_slice(data);
        object.extend_from_slice(b"\nendstream\nendobj\n");

        let mut decrypted = object.clone();
        let string = decrypted
            .windows(3)
            .position(|w| w == b"(x)")
            .expect("test: string");
        decrypted.splice(string..string + 3, *b"<78>");
        assert_eq!(twice(&object), decrypted);

        let aes = PdfSecurity::new_aes256("owner", "user", PdfPermissions::default())
            .compute_encryption_dict(b"");
        let mut out = Vec::new();
        encrypt_object(&object, 7, &aes, &mut out).expect("test: encrypt");
        // An initialization vector, and the data padded to a multiple of 16.
        let length = 16 + (data.len() / 16 + 1) * 16;
        let text = String::from_utf8_lossy(&out);
        assert!(
            text.contains(&format!(
                "/Length1 9\n/P << /Length 5 >>\n/Length {length}\n"
            )),
            "{text}"
        );
        let start = out
            .windows(10)
            .position(|w| w == b">>\nstream\n")
            .expect("test: stream")
            + 10;
        assert_eq!(&out[start + length..], b"\nendstream\nendobj\n");
    }

    #[test]
    fn objects_that_do_not_fit_are_refused() {
        for object in [
            "7 0 obj\n<< /A (open >>\nendobj\n",
            "7 0 obj\n<< /A <0G> >>\nendobj\n",
            "7 0 obj\n<< /Length 4 >>\nstream\nabcdef\nendstream\nendobj\n",
            "7 0 obj\n<< /Length 400 >>\nstream\nabcdef\nendstream\nendobj\n",
            "7 0 obj\n<< >>\nstream\nabcdef\nendstream\nendobj\n",
            "7 0 obj\n<< /Length x >>\nstream\nabcdef\nendstream\nendobj\n",
        ] {
            let result = encrypt_object(object.as_bytes(), 7, &rc4(), &mut Vec::new());
            assert!(result.is_err(), "{object}");
        }
        let wrong = encrypt_objects(b"%PDF\n2 0 obj\nendobj\n", &[0, 5], 0, &rc4());
        assert!(wrong.is_err());
    }
}
