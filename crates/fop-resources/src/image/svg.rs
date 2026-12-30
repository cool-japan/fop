//! SVG images: their text, and the size that they give themselves
//!
//! Nothing is painted here. The renderers take the text from the
//! [`ImageStore`](super::ImageStore) and paint it as shapes.

use super::probe::skip_prolog;
use super::{ColorModel, ImageError, ImageFormat, ImageInfo, VectorTraits};
use crate::ResourceError;
use oxiarc_deflate::InflateReader;
use std::io::Read;
use std::sync::Arc;

/// The width and the height of an image that says nothing of them, in pixels. SVG 1.1, 7.2
/// leaves them to the program; Apache FOP uses the same.
const DEFAULT_SIDE: f64 = 100.0;

/// The initial `font-size` in pixels, for lengths in `em`
const FONT_SIZE: f64 = 12.0;

/// Signature of a compressed file, which has the extension `.svgz`
const GZIP: [u8; 2] = [0x1f, 0x8b];

/// An SVG image as UTF-8 text; every other file as it is
///
/// # Errors
///
/// If the image is compressed and damaged or longer than `max_bytes`, or if it has a
/// character encoding that is not supported.
pub(super) fn normalize(source: Arc<[u8]>, max_bytes: u64) -> Result<Arc<[u8]>, ImageError> {
    let source = if source.starts_with(&GZIP) {
        let unpacked = unpack(&source, max_bytes)?;
        if ImageFormat::detect(&unpacked) != ImageFormat::Svg && !is_utf16(&unpacked) {
            return Err(ImageError::UnsupportedFormat(ImageFormat::Unknown));
        }
        unpacked.into()
    } else {
        source
    };
    if is_utf16(&source) {
        let text = from_utf16(&source);
        return Ok(match text {
            Some(text) if ImageFormat::detect(text.as_bytes()) == ImageFormat::Svg => {
                Arc::from(text.into_bytes())
            }
            _ => source,
        });
    }
    if ImageFormat::detect(&source) != ImageFormat::Svg {
        return Ok(source);
    }
    match encoding(&source).as_deref() {
        None | Some("utf-8" | "us-ascii") => {
            if std::str::from_utf8(&source).is_err() {
                let reason = "it is not in UTF-8, and does not say what else it is in";
                return Err(ImageError::damaged(ImageFormat::Svg, reason));
            }
            Ok(source)
        }
        Some("iso-8859-1" | "latin1") => {
            let text: String = source.iter().copied().map(char::from).collect();
            Ok(Arc::from(text.into_bytes()))
        }
        // The text is readable, so what it says of itself is wrong.
        Some("utf-16") if std::str::from_utf8(&source).is_ok() => Ok(source),
        Some(other) => {
            let other: String = other.chars().take(40).collect();
            let reason = format!("the character encoding {other} is not known");
            Err(ImageError::unsupported(ImageFormat::Svg, reason))
        }
    }
}

fn unpack(data: &[u8], max_bytes: u64) -> Result<Vec<u8>, ImageError> {
    let mut unpacked = Vec::new();
    // One byte more shows that it is too long, before the rest needs memory.
    let mut reader = InflateReader::gzip(data).take(max_bytes.saturating_add(1));
    reader
        .read_to_end(&mut unpacked)
        .map_err(|error| ImageError::damaged(ImageFormat::Svg, error))?;
    if unpacked.len() as u64 > max_bytes {
        return Err(ResourceError::TooLarge { maximum: max_bytes }.into());
    }
    Ok(unpacked)
}

fn is_utf16(data: &[u8]) -> bool {
    data.starts_with(&[0xff, 0xfe]) || data.starts_with(&[0xfe, 0xff])
}

fn from_utf16(data: &[u8]) -> Option<String> {
    let (mark, rest) = data.split_first_chunk::<2>()?;
    let unit = match mark {
        [0xff, 0xfe] => u16::from_le_bytes,
        _ => u16::from_be_bytes,
    };
    let (pairs, []) = rest.as_chunks::<2>() else {
        return None;
    };
    let units: Vec<u16> = pairs.iter().map(|pair| unit(*pair)).collect();
    String::from_utf16(&units).ok()
}

/// The encoding in the XML declaration in small letters
fn encoding(data: &[u8]) -> Option<String> {
    let data = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data);
    let declaration = data.strip_prefix(b"<?xml")?;
    let end = declaration.windows(2).position(|pair| pair == b"?>")?;
    let declaration = std::str::from_utf8(&declaration[..end]).ok()?;
    attribute(declaration, "encoding").map(str::to_ascii_lowercase)
}

/// Reads the size of an image that [`normalize`] has returned.
pub(super) fn probe(data: &[u8]) -> Result<ImageInfo, ImageError> {
    let text = std::str::from_utf8(data)
        .map_err(|_| ImageError::damaged(ImageFormat::Svg, "it is not in UTF-8"))?;
    let tag = root_tag(text)
        .ok_or_else(|| ImageError::damaged(ImageFormat::Svg, "its first tag has no end"))?;
    let traits = size(tag);
    let is_size = |side: f64| side.is_finite() && side > 0.0;
    if !(is_size(traits.width) && is_size(traits.height)) {
        let reason = "its width and height have to be greater than 0";
        return Err(ImageError::damaged(ImageFormat::Svg, reason));
    }
    // A conversion to an integer stops at its greatest value.
    let pixels = |side: f64| side.ceil().max(1.0) as u32;
    let size = (pixels(traits.width), pixels(traits.height));
    let mut info = ImageInfo::new(ImageFormat::Svg, size, ColorModel::Rgb, 8);
    info.alpha = true;
    info.vector = Some(traits);
    Ok(info)
}

/// The size of the outermost element by its `width` and `height`, or else its `viewBox`
/// (SVG 2, 8.2; CSS Images 3, 5.3)
fn size(tag: &str) -> VectorTraits {
    let shape = attribute(tag, "viewBox").and_then(view_box);
    let font_size = attribute(tag, "font-size").and_then(|value| pixels(value, FONT_SIZE));
    let font_size = font_size.unwrap_or(FONT_SIZE);
    let (across, down) = shape.unwrap_or((DEFAULT_SIDE, DEFAULT_SIDE));
    let side = |name, whole: f64| -> Option<f64> {
        let value = attribute(tag, name)?.trim();
        match value.strip_suffix('%') {
            Some(percent) => Some(percent.trim_end().parse::<f64>().ok()? / 100.0 * whole),
            None => pixels(value, font_size),
        }
    };
    let (width, height) = match (side("width", across), side("height", down), shape) {
        (Some(width), Some(height), _) => (width, height),
        // With one of them, the image has the shape of its `viewBox`.
        (Some(width), None, Some(_)) => (width, width * down / across),
        (None, Some(height), Some(_)) => (height * across / down, height),
        (width, height, _) => (width.unwrap_or(across), height.unwrap_or(down)),
    };
    VectorTraits {
        width,
        height,
        has_view_box: shape.is_some(),
    }
}

/// Width and height of a `viewBox`; one without an area does not count.
fn view_box(value: &str) -> Option<(f64, f64)> {
    let numbers = value.split(|c: char| c == ',' || c.is_ascii_whitespace());
    let numbers = numbers.filter(|number| !number.is_empty());
    let numbers: Result<Vec<f64>, _> = numbers.map(str::parse).collect();
    match numbers.ok()?[..] {
        [_, _, width, height] if width > 0.0 && height > 0.0 => Some((width, height)),
        _ => None,
    }
}

/// A length in pixels, of which an inch has 96 (CSS Values 3, 6.2)
fn pixels(value: &str, font_size: f64) -> Option<f64> {
    let value = value.trim();
    // The `e` of `em` and `ex` is not that of an exponent.
    let unit = value.trim_start_matches(|c: char| c.is_ascii_digit() || "+-.".contains(c));
    let exponent = unit.strip_prefix(['e', 'E']).and_then(|rest| {
        let digits = rest.strip_prefix(['+', '-']).unwrap_or(rest);
        let end = digits.trim_start_matches(|c: char| c.is_ascii_digit());
        (end.len() < digits.len()).then_some(end)
    });
    let unit = exponent.unwrap_or(unit);
    let number: f64 = value[..value.len() - unit.len()].parse().ok()?;
    let factor = match unit.to_ascii_lowercase().as_str() {
        "" | "px" => 1.0,
        "pt" => 96.0 / 72.0,
        "pc" => 16.0,
        "in" => 96.0,
        "cm" => 96.0 / 2.54,
        "mm" => 96.0 / 25.4,
        "em" => font_size,
        "ex" => font_size / 2.0,
        _ => return None,
    };
    Some(number * factor)
}

/// The start tag of the first element without its brackets
fn root_tag(text: &str) -> Option<&str> {
    let start = skip_prolog(text.as_bytes())?;
    let rest = text.get(start..)?.strip_prefix('<')?;
    let mut quote = None;
    let end = rest.find(|c| {
        match quote {
            Some(open) if open == c => quote = None,
            None if matches!(c, '"' | '\'') => quote = Some(c),
            _ => {}
        }
        c == '>' && quote.is_none()
    })?;
    Some(&rest[..end])
}

/// The value of an attribute without a prefix in a start tag
fn attribute<'x>(tag: &'x str, name: &str) -> Option<&'x str> {
    let mut rest = tag;
    while let Some((before, after)) = rest.split_once('=') {
        let after = after.trim_start();
        let quote = after.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        let (value, next) = after[1..].split_once(quote)?;
        if before.split_ascii_whitespace().next_back() == Some(name) {
            return Some(value);
        }
        rest = next;
    }
    None
}

#[cfg(test)]
mod tests;
