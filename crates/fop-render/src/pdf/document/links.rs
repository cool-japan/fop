//! Where links and bookmarks lead to outside of the document (ISO 32000-1, 12.6.4)

use super::attachment::file_specification;
use super::object::{PdfDict, PdfValue};
use super::types::WindowUse;

/// A URI in ASCII, as `/URI` requires (12.6.4.7); everything else is percent-encoded
pub(super) fn ascii_uri(uri: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(uri.len());
    for byte in uri.trim().bytes() {
        if matches!(byte, 0x21..=0x7E) {
            out.push(byte);
        } else {
            out.extend_from_slice(format!("%{byte:02X}").as_bytes());
        }
    }
    out
}

/// A place in another PDF file that a reader can open itself
#[derive(Debug, PartialEq)]
struct Remote {
    /// The path in the form of PDF (7.11.2)
    file: String,
    place: Place,
}

#[derive(Debug, PartialEq)]
enum Place {
    /// Counted from 0
    Page(i64),
    Name(String),
}

pub(in crate::pdf) fn percent_decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        let digits = text.get(at + 1..at + 3).filter(|_| byte == b'%');
        match digits.and_then(|digits| u8::from_str_radix(digits, 16).ok()) {
            Some(decoded) => {
                out.push(decoded);
                at += 3;
            }
            None => {
                out.push(byte);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The path of a reference to a file, which has no scheme or `file:`
fn local_path(reference: &str) -> Option<String> {
    let is_file = reference
        .get(..5)
        .is_some_and(|s| s.eq_ignore_ascii_case("file:"));
    if !is_file {
        let first = reference.split('/').next().unwrap_or_default();
        let is_path = !first.contains(':') && !reference.starts_with("//");
        return is_path.then(|| percent_decoded(reference));
    }
    let path = &reference[5..];
    let path = match path.strip_prefix("//") {
        Some(rest) => {
            let (host, _) = rest.split_once('/')?;
            if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
                return None;
            }
            &rest[host.len()..]
        }
        None => path,
    };
    let path = percent_decoded(path);
    // `/C:/a.pdf` is `/C/a.pdf` in PDF (table 29 of ISO 32000-1, 7.11.2.3).
    let bytes = path.as_bytes();
    if matches!(bytes, [b'/', letter, b':', b'/', ..] if letter.is_ascii_alphabetic()) {
        return Some(format!("{}{}", &path[..2], &path[3..]));
    }
    Some(path)
}

impl Remote {
    fn of(uri: &str) -> Option<Self> {
        let (reference, fragment) = uri.split_once('#').unwrap_or((uri, ""));
        let is_pdf = |path: &str| {
            let end = path.len().checked_sub(4).and_then(|at| path.get(at..));
            end.is_some_and(|end| end.eq_ignore_ascii_case(".pdf"))
        };
        if reference.contains('?') || !is_pdf(reference) {
            return None;
        }
        let file = local_path(reference)?;
        let mut place = Place::Page(0);
        for part in fragment.split('&').filter(|part| !part.is_empty()) {
            let page = |number: &str| number.parse().ok().filter(|number: &i64| *number > 0);
            match part.split_once('=') {
                Some(("page", number)) => place = Place::Page(page(number)? - 1),
                Some(("dest" | "nameddest", name)) => place = Place::Name(percent_decoded(name)),
                // Such as `zoom`, which a destination in another file cannot have
                Some(_) => {}
                // RFC 8118, 3
                None => place = Place::Name(percent_decoded(part)),
            }
        }
        Some(Self { file, place })
    }
}

/// Whether a URI leads to a PDF file that a reader opens itself, so that it can use a new
/// window for that
pub(in crate::pdf) fn is_remote(uri: &str) -> bool {
    Remote::of(uri.trim()).is_some()
}

/// The action that opens a URI
pub(super) fn external_action(uri: &str, window: WindowUse) -> PdfDict {
    let Some(remote) = Remote::of(uri.trim()) else {
        return PdfDict::new()
            .with("S", PdfValue::name("URI"))
            .with("URI", PdfValue::Bytes(ascii_uri(uri)));
    };
    let destination = match remote.place {
        Place::Page(page) => {
            let mut place = vec![page.into(), PdfValue::name("XYZ")];
            place.extend([PdfValue::Null, PdfValue::Null, PdfValue::Null]);
            PdfValue::Array(place)
        }
        Place::Name(name) => PdfValue::text(name),
    };
    let mut action = PdfDict::new()
        .with("S", PdfValue::name("GoToR"))
        .with("F", file_specification(&remote.file))
        .with("D", destination);
    if window == WindowUse::New {
        action.insert("NewWindow", true);
    }
    action
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(file: &str, page: i64) -> Option<Remote> {
        let file = file.to_string();
        let place = Place::Page(page);
        Some(Remote { file, place })
    }

    fn name(file: &str, name: &str) -> Option<Remote> {
        let file = file.to_string();
        let place = Place::Name(name.to_string());
        Some(Remote { file, place })
    }

    #[test]
    fn pdf_files_on_the_same_computer() {
        for (uri, expected) in [
            ("other.pdf", page("other.pdf", 0)),
            ("../a%20b/%C3%A4.PDF#page=3", page("../a b/ä.PDF", 2)),
            (
                "file:///home/x/a.pdf#page=1&zoom=50",
                page("/home/x/a.pdf", 0),
            ),
            ("file:///C:/x/a.pdf", page("/C/x/a.pdf", 0)),
            (
                "FILE://localhost/a.pdf#dest=chapter%202",
                name("/a.pdf", "chapter 2"),
            ),
            ("file:a.pdf#nameddest=x", name("a.pdf", "x")),
            ("a.pdf#intro", name("a.pdf", "intro")),
            ("a.pdf#page=0", None),
            ("a.pdf#page=x", None),
            ("https://example.org/a.pdf#page=2", None),
            ("//example.org/a.pdf", None),
            ("file://server/a.pdf", None),
            ("a.pdf?x=1", None),
            ("a.html", None),
            ("mailto:a.pdf", None),
            ("ä", None),
            ("", None),
        ] {
            assert_eq!(Remote::of(uri), expected, "{uri}");
        }
    }

    /// ISO 32000-1, table 200
    #[test]
    fn a_new_window_is_for_other_pdf_files_only() {
        let action = external_action("a.pdf#page=2", WindowUse::New);
        assert_eq!(action.get("S"), Some(&PdfValue::name("GoToR")));
        assert_eq!(action.get("NewWindow"), Some(&true.into()));
        let place = action.get("D").and_then(PdfValue::as_array);
        assert_eq!(place.and_then(<[_]>::first), Some(&PdfValue::Integer(1)));
        let usual = external_action("a.pdf#x", WindowUse::AsUsual);
        assert_eq!(usual.get("NewWindow"), None);
        assert_eq!(usual.get("D"), Some(&PdfValue::text("x")));
        let web = external_action("https://example.org/a.pdf", WindowUse::New);
        assert_eq!(web.get("S"), Some(&PdfValue::name("URI")));
        assert_eq!(web.get("NewWindow"), None);
        assert!(is_remote("a.pdf") && !is_remote("https://example.org/a.pdf"));
    }

    #[test]
    fn percent_signs_that_encode_nothing_stay() {
        assert_eq!(percent_decoded("100%.pdf %zz %4"), "100%.pdf %zz %4");
    }
}
