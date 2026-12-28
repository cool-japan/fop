//! Recognising the format of an image by its content

use super::ImageFormat;

/// How far into a text file the first element is looked for
const PROLOG_LIMIT: usize = 64 * 1024;

impl ImageFormat {
    /// The format of a file with this content
    #[must_use]
    pub fn detect(data: &[u8]) -> Self {
        let at = |offset: usize, signature: &[u8]| {
            data.get(offset..)
                .is_some_and(|rest| rest.starts_with(signature))
        };
        let begins = |signature: &[u8]| at(0, signature);
        if begins(b"\x89PNG\r\n\x1a\n") {
            Self::Png
        } else if begins(b"\xff\xd8\xff") {
            Self::Jpeg
        } else if [b"II*\0", b"MM\0*", b"II+\0", b"MM\0+"]
            .iter()
            .any(|signature| begins(*signature))
        {
            Self::Tiff
        } else if begins(b"GIF87a") || begins(b"GIF89a") {
            Self::Gif
        } else if begins(b"RIFF") && at(8, b"WEBP") {
            Self::WebP
        } else if begins(b"\0\0\0\x0cjP  \r\n\x87\n") || begins(b"\xff\x4f\xff\x51") {
            Self::Jpeg2000
        } else if begins(b"%!PS-Adobe-") || begins(b"\xc5\xd0\xd3\xc6") {
            Self::Eps
        } else if begins(b"\x01\0\0\0") && at(40, b" EMF") {
            Self::Emf
        } else if is_bmp(data) {
            Self::Bmp
        } else if is_svg(data) {
            Self::Svg
        } else {
            Self::Unknown
        }
    }
}

/// "BM" alone would also be the beginning of many texts, so the size of the second
/// header has to be one that exists.
fn is_bmp(data: &[u8]) -> bool {
    data.starts_with(b"BM")
        && data
            .get(14..18)
            .is_some_and(|size| matches!(size, [12 | 40 | 52 | 56 | 64 | 108 | 124, 0, 0, 0]))
}

/// Whether the first element of an XML document in UTF-8 has the name `svg`
fn is_svg(data: &[u8]) -> bool {
    let start = skip_prolog(data).and_then(|start| data.get(start..));
    let Some(tag) = start.and_then(|rest| rest.strip_prefix(b"<")) else {
        return false;
    };
    let name = tag
        .split(|byte| byte.is_ascii_whitespace() || matches!(byte, b'>' | b'/'))
        .next()
        .unwrap_or_default();
    name == b"svg" || name.ends_with(b":svg")
}

/// The position of what follows the comments and declarations at the beginning of an XML
/// document. `None` if one of them has no end.
pub(super) fn skip_prolog(data: &[u8]) -> Option<usize> {
    let data = &data[..data.len().min(PROLOG_LIMIT)];
    let mut rest = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data);
    loop {
        rest = rest.trim_ascii_start();
        let end = if rest.starts_with(b"<?") {
            find(rest, b"?>")
        } else if rest.starts_with(b"<!--") {
            find(&rest[4..], b"-->").map(|end| end + 4)
        } else if rest.starts_with(b"<!DOCTYPE") {
            end_of_doctype(rest)
        } else {
            return Some(data.len() - rest.len());
        };
        rest = rest.get(end?..)?;
    }
}

/// The position after the first occurrence
fn find(data: &[u8], text: &[u8]) -> Option<usize> {
    data.windows(text.len())
        .position(|window| window == text)
        .map(|start| start + text.len())
}

/// The position after the document type, whose declarations are in brackets
fn end_of_doctype(data: &[u8]) -> Option<usize> {
    let mut inside = false;
    data.iter()
        .position(|byte| {
            match byte {
                b'[' => inside = true,
                b']' => inside = false,
                _ => {}
            }
            *byte == b'>' && !inside
        })
        .map(|end| end + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signatures() {
        let bmp = |size: u8| [&b"BM"[..], &[0; 12], &[size, 0, 0, 0]].concat();
        let emf = [&b"\x01\0\0\0"[..], &[0; 36], b" EMF"].concat();
        let cases: [(&[u8], ImageFormat); 20] = [
            (b"\x89PNG\r\n\x1a\n", ImageFormat::Png),
            (b"\xff\xd8\xff\xe0", ImageFormat::Jpeg),
            (b"II*\0", ImageFormat::Tiff),
            (b"MM\0*", ImageFormat::Tiff),
            (b"MM\0+", ImageFormat::Tiff),
            (b"GIF87a", ImageFormat::Gif),
            (b"GIF89a", ImageFormat::Gif),
            (b"RIFF\x10\0\0\0WEBPVP8 ", ImageFormat::WebP),
            (b"RIFF\x10\0\0\0WAVEfmt ", ImageFormat::Unknown),
            (b"\0\0\0\x0cjP  \r\n\x87\n", ImageFormat::Jpeg2000),
            (b"\xff\x4f\xff\x51\0\x2f", ImageFormat::Jpeg2000),
            (b"%!PS-Adobe-3.0 EPSF-3.0", ImageFormat::Eps),
            (b"\xc5\xd0\xd3\xc6", ImageFormat::Eps),
            (&emf, ImageFormat::Emf),
            (&bmp(40), ImageFormat::Bmp),
            (&bmp(12), ImageFormat::Bmp),
            (&bmp(41), ImageFormat::Unknown),
            (b"BMW", ImageFormat::Unknown),
            (b"%PDF-1.7", ImageFormat::Unknown),
            (b"", ImageFormat::Unknown),
        ];
        for (data, format) in cases {
            assert_eq!(ImageFormat::detect(data), format, "{data:?}");
        }
    }

    #[test]
    fn svg_is_recognised_by_its_first_element() {
        for svg in [
            "<svg xmlns='http://www.w3.org/2000/svg'/>",
            "\u{feff}<?xml version='1.0'?>\n<!-- <html> -->\n<svg>",
            "<!DOCTYPE svg [ <!ENTITY a '<b>'> ]><s:svg xmlns:s='x'/>",
            "<svg/>",
        ] {
            assert_eq!(ImageFormat::detect(svg.as_bytes()), ImageFormat::Svg);
        }
        for other in [
            "<html><svg/></html>",
            "<!-- <svg> --><p/>",
            "<!-- <svg>",
            "<!DOCTYPE svg [",
            "<svgx/>",
            "<",
            "svg",
        ] {
            assert_eq!(ImageFormat::detect(other.as_bytes()), ImageFormat::Unknown);
        }
    }
}
