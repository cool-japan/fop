//! URIs and references as in RFC 3986, and `src` values with `url(...)`

use std::borrow::Cow;
use std::fmt;
use std::net::Ipv6Addr;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::Arc;
use thiserror::Error;

/// Why a text is not a usable URI
#[derive(Clone, Debug, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum UriError {
    /// A relative reference where nothing says what it is relative to
    #[error("the URI is relative and there is no base URI; set one, or use an absolute URI")]
    Relative,
    /// The part between `//` and the path is not `user@host:port`
    #[error("the host or the port of the URI is not valid")]
    InvalidAuthority,
    /// A `file:` URI was needed, and the URI has another scheme
    #[error("the URI does not name a local file")]
    NotAFile,
    /// A `file:` URI names another computer
    #[error("files on other hosts cannot be read")]
    RemoteFile,
    /// The path in a `file:` URI cannot be a path of this system, or a path
    /// cannot be written as a URI
    #[error("the path is not valid: {0}")]
    InvalidPath(&'static str),
    /// A base URI is longer than any path or address in use. It would be copied
    /// for every relative reference in a document.
    #[error("the base URI is longer than {MAX_BASE_LENGTH} bytes")]
    BaseTooLong,
}

/// A path of Linux with 4096 bytes, each of them percent-encoded, fits.
const MAX_BASE_LENGTH: usize = 16 * 1024;

/// An absolute URI, with a scheme and possibly a fragment
///
/// Documents contain characters that RFC 3986 does not allow in a URI, such as
/// spaces, letters outside ASCII, and percent signs that begin no escape. They
/// are accepted, and percent-encoded. A path that begins with a drive letter,
/// such as `C:\logo.png`, becomes a `file:` URI.
///
/// `.` and `..` in a path that begins with a slash are resolved, so that a URI is
/// the same whether it was read alone or relative to a base. Beyond that, two URIs
/// are equal if their texts are. Copies are cheap.
///
/// ```
/// use fop_resources::Uri;
///
/// let document = Uri::parse("file:///home/me/letter.fo")?;
/// assert_eq!(
///     document.join("images/my logo.png")?.as_str(),
///     "file:///home/me/images/my%20logo.png",
/// );
/// # Ok::<(), fop_resources::UriError>(())
/// ```
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Uri(Arc<str>);

impl Uri {
    /// Reads an absolute URI. White space around it is ignored.
    ///
    /// # Errors
    ///
    /// [`UriError::Relative`] without a scheme, and
    /// [`UriError::InvalidAuthority`].
    pub fn parse(text: &str) -> Result<Self, UriError> {
        let text = trim(text);
        if is_drive_path(text.as_bytes()) {
            return Ok(Self::from_drive_path(text));
        }
        let parts = Parts::split(text);
        let scheme = parts.scheme.ok_or(UriError::Relative)?;
        let encoded = parts.encode()?;
        Ok(Self::compose(scheme, &encoded.borrow()))
    }

    /// Reads a reference that may be relative to `base`
    ///
    /// # Errors
    ///
    /// Those of [`Self::join`], and [`UriError::Relative`] if the reference is
    /// relative and there is no base.
    pub fn resolve(base: Option<&Uri>, reference: &str) -> Result<Self, UriError> {
        match base {
            Some(base) => base.join(reference),
            None => Self::parse(reference),
        }
    }

    /// The base URI in a place of a document
    ///
    /// `document` is the URI of the document, or the base that the caller has set
    /// instead. `references` are the values of `xml:base` on the elements around
    /// the place, from the outermost to the innermost, each relative to the one
    /// before. The result is `None` if all of them are relative and the document
    /// has no URI.
    ///
    /// ```
    /// use fop_resources::Uri;
    ///
    /// let document = Uri::parse("http://example.org/doc.fo")?;
    /// let base = Uri::base_in_scope(Some(&document), ["images/", "en/"])?;
    /// assert_eq!(base, Some(Uri::parse("http://example.org/images/en/")?));
    /// # Ok::<(), fop_resources::UriError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`UriError::InvalidAuthority`] or [`UriError::BaseTooLong`] if one of the
    /// references is not usable, and none further in is absolute.
    pub fn base_in_scope<'a>(
        document: Option<&Uri>,
        references: impl IntoIterator<Item = &'a str>,
    ) -> Result<Option<Self>, UriError> {
        // An absolute reference may follow an error, and then it does not matter.
        let mut base = document.cloned().ok_or(UriError::Relative);
        for reference in references {
            base = match base {
                _ if reference.len() > MAX_BASE_LENGTH => Err(UriError::BaseTooLong),
                Ok(base) => base.join(reference),
                Err(outer) => Self::parse(reference).map_err(|error| match error {
                    UriError::Relative => outer,
                    error => error,
                }),
            };
        }
        match base {
            Ok(base) => Ok(Some(base)),
            Err(UriError::Relative) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// The base URI that a reference in a place of a document needs
    ///
    /// This is [`Self::base_in_scope`], but `None` for an absolute reference. So a
    /// damaged base around it does no harm, and nothing is joined in vain for
    /// pictures in `data:` URIs.
    ///
    /// ```
    /// use fop_resources::{Uri, UriError};
    ///
    /// let damaged = ["http://host:port/"];
    /// assert_eq!(Uri::base_for("http://example.org/a.png", None, damaged), Ok(None));
    /// let relative = Uri::base_for("a.png", None, damaged);
    /// assert_eq!(relative, Err(UriError::InvalidAuthority));
    /// ```
    ///
    /// # Errors
    ///
    /// Those of [`Self::base_in_scope`], if the reference is relative.
    pub fn base_for<'a>(
        reference: &str,
        document: Option<&Uri>,
        bases: impl IntoIterator<Item = &'a str>,
    ) -> Result<Option<Self>, UriError> {
        let reference = trim(reference);
        if is_drive_path(reference.as_bytes()) || Parts::split(reference).scheme.is_some() {
            return Ok(None);
        }
        Self::base_in_scope(document, bases)
    }

    /// The URI of a file
    ///
    /// The path must be absolute, because the working directory is never a silent
    /// base; see [`std::path::absolute`]. For a directory as a base of relative
    /// references, the path must end with a separator, as from
    /// `directory.join("")`. `..` removes the name in front of it, also where that
    /// is a symbolic link.
    ///
    /// # Errors
    ///
    /// [`UriError::InvalidPath`] if the path is relative or, where the system has
    /// such, names another computer.
    pub fn from_file_path(path: &Path) -> Result<Self, UriError> {
        #[cfg(unix)]
        let bytes = std::os::unix::ffi::OsStrExt::as_bytes(path.as_os_str());
        #[cfg(not(unix))]
        let bytes = path
            .to_str()
            .ok_or(UriError::InvalidPath("it is not Unicode"))?
            .as_bytes();

        if cfg!(windows) {
            let path = bytes.strip_prefix(br"\\?\").unwrap_or(bytes);
            return match std::str::from_utf8(path) {
                Ok(path) if is_drive_path(path.as_bytes()) => Ok(Self::from_drive_path(path)),
                _ => Err(UriError::InvalidPath("it does not begin with a drive")),
            };
        }
        if bytes.first() != Some(&b'/') {
            return Err(UriError::InvalidPath("it is relative"));
        }
        Ok(Self::of_local_path(&encode_literal(bytes)))
    }

    /// From a path for which [`is_drive_path`] holds
    fn from_drive_path(path: &str) -> Self {
        let path = path.replace('\\', "/");
        Self::of_local_path(&format!("/{}", encode_literal(path.as_bytes())))
    }

    /// The path must be encoded.
    fn of_local_path(path: &str) -> Self {
        let parts = Parts {
            scheme: None,
            authority: Some(""),
            path,
            query: None,
            fragment: None,
        };
        Self::compose("file", &parts)
    }

    /// The path that a `file:` URI names. A query and a fragment are ignored.
    ///
    /// The path can contain `..`, also where the URI has `%2e%2e`.
    ///
    /// # Errors
    ///
    /// [`UriError::NotAFile`] for other schemes, [`UriError::RemoteFile`] if the
    /// URI has a host other than `localhost`, and [`UriError::InvalidPath`] if
    /// the path is relative or contains NUL or an encoded slash.
    pub fn to_file_path(&self) -> Result<PathBuf, UriError> {
        let parts = Parts::split(&self.0);
        if parts.scheme != Some("file") {
            return Err(UriError::NotAFile);
        }
        let host = parts.authority.unwrap_or_default();
        if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
            return Err(UriError::RemoteFile);
        }
        if !parts.path.starts_with('/') {
            return Err(UriError::InvalidPath("it is relative"));
        }
        if parts.path.contains("%2F") || parts.path.contains("%2f") {
            return Err(UriError::InvalidPath("it contains an encoded slash"));
        }
        let decoded: Vec<u8> = percent_decode(parts.path).collect();
        if decoded.contains(&0) {
            return Err(UriError::InvalidPath("it contains NUL"));
        }
        native_path(decoded)
    }

    /// Resolves a reference against this URI, as in RFC 3986 section 5.2
    ///
    /// ```
    /// use fop_resources::Uri;
    ///
    /// let base = Uri::parse("http://example.org/a/b.fo")?;
    /// assert_eq!(base.join("../c.png")?.as_str(), "http://example.org/c.png");
    /// assert_eq!(base.join("ftp://h/x")?.as_str(), "ftp://h/x");
    /// # Ok::<(), fop_resources::UriError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`UriError::InvalidAuthority`] if the reference has a host that is not
    /// valid, and [`UriError::BaseTooLong`] if it is relative and this URI has more
    /// than 16 KiB.
    pub fn join(&self, reference: &str) -> Result<Self, UriError> {
        let reference = trim(reference);
        if is_drive_path(reference.as_bytes()) {
            return Ok(Self::from_drive_path(reference));
        }
        let split = Parts::split(reference);
        let encoded = split.encode()?;
        let reference = encoded.borrow();
        if let Some(scheme) = split.scheme {
            return Ok(Self::compose(scheme, &reference));
        }

        if self.0.len() > MAX_BASE_LENGTH {
            return Err(UriError::BaseTooLong);
        }
        let base = Parts::split(&self.0);
        let path;
        let target = if reference.authority.is_some() {
            reference
        } else if reference.path.is_empty() {
            Parts {
                query: reference.query.or(base.query),
                fragment: reference.fragment,
                ..base
            }
        } else {
            path = if reference.path.starts_with('/') {
                Cow::Borrowed(reference.path)
            } else {
                Cow::Owned(remove_dot_segments(&base.merge(reference.path)))
            };
            Parts {
                authority: base.authority,
                path: &path,
                ..reference
            }
        };
        Ok(Self::compose(self.scheme(), &target))
    }

    /// The scheme in lower case, such as `file`
    #[must_use]
    pub fn scheme(&self) -> &str {
        self.0.split_once(':').map_or("", |(scheme, _)| scheme)
    }

    /// The text of the URI, which is ASCII
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// What follows the first `#`, still percent-encoded
    #[must_use]
    pub fn fragment(&self) -> Option<&str> {
        self.0.split_once('#').map(|(_, fragment)| fragment)
    }

    /// The URI of the whole resource. The fragment names a part of it.
    #[must_use]
    pub fn without_fragment(&self) -> Self {
        match self.0.split_once('#') {
            Some((resource, _)) => Self(resource.into()),
            None => self.clone(),
        }
    }

    /// Section 5.3. The components must be encoded; `parts.scheme` is not used.
    fn compose(scheme: &str, parts: &Parts<'_>) -> Self {
        // The rest of `data:` and `mailto:` is not a path with segments.
        let path = if parts.path.starts_with('/') && parts.path.contains("/.") {
            Cow::Owned(remove_dot_segments(parts.path))
        } else {
            Cow::Borrowed(parts.path)
        };
        let mut uri = scheme.to_ascii_lowercase();
        uri.push(':');
        if let Some(authority) = parts.authority {
            uri.push_str("//");
            uri.push_str(authority);
        } else if path.starts_with("//") {
            // The path would be read as a host. The dot is removed by whoever
            // normalizes the path.
            uri.push_str("/.");
        }
        uri.push_str(&path);
        for (delimiter, part) in [('?', parts.query), ('#', parts.fragment)] {
            if let Some(part) = part {
                uri.push(delimiter);
                uri.push_str(part);
            }
        }
        Self(uri.into())
    }
}

impl fmt::Display for Uri {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Debug for Uri {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Uri({:?})", &*self.0)
    }
}

impl FromStr for Uri {
    type Err = UriError;

    fn from_str(text: &str) -> Result<Self, UriError> {
        Self::parse(text)
    }
}

impl AsRef<str> for Uri {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

/// The URI in the value of a property such as `src`, with or without `url(...)`
///
/// XSL-FO 1.1 section 5.11 writes a URI as `url(...)`, with optional quotes and
/// white space inside. Many documents have the URI alone, which is returned as
/// it is.
///
/// ```
/// use fop_resources::uri_specification;
///
/// assert_eq!(uri_specification("url( 'my logo.png' )"), "my logo.png");
/// assert_eq!(uri_specification("logo.png"), "logo.png");
/// ```
#[must_use]
pub fn uri_specification(value: &str) -> &str {
    let value = trim(value);
    let inner = value
        .get(..4)
        .filter(|function| function.eq_ignore_ascii_case("url("))
        .and_then(|_| value[4..].strip_suffix(')'));
    let Some(inner) = inner.map(trim) else {
        return value;
    };
    ['"', '\'']
        .into_iter()
        .find_map(|quote| inner.strip_prefix(quote)?.strip_suffix(quote))
        .map_or(inner, trim)
}

/// The components of a URI or of a relative reference, without delimiters
#[derive(Clone, Copy)]
struct Parts<'a> {
    scheme: Option<&'a str>,
    authority: Option<&'a str>,
    path: &'a str,
    query: Option<&'a str>,
    fragment: Option<&'a str>,
}

/// Components with everything encoded that needs to be
struct Encoded {
    authority: Option<String>,
    path: String,
    query: Option<String>,
    fragment: Option<String>,
}

impl<'a> Parts<'a> {
    /// Splits as the regular expression in RFC 3986 appendix B does. What stands
    /// before a colon but cannot be a scheme belongs to the path.
    fn split(text: &'a str) -> Self {
        let cut = |text: &'a str, delimiter| match text.split_once(delimiter) {
            Some((before, after)) => (before, Some(after)),
            None => (text, None),
        };
        let (scheme, rest) = match text.split_once(':') {
            Some((scheme, rest)) if is_scheme(scheme) => (Some(scheme), rest),
            _ => (None, text),
        };
        let (rest, fragment) = cut(rest, '#');
        let (rest, query) = cut(rest, '?');
        let (authority, path) = match rest.strip_prefix("//") {
            Some(rest) => {
                let end = rest.find('/').unwrap_or(rest.len());
                (Some(&rest[..end]), &rest[end..])
            }
            None => (None, rest),
        };
        Self {
            scheme,
            authority,
            path,
            query,
            fragment,
        }
    }

    fn encode(&self) -> Result<Encoded, UriError> {
        let query = |part| encode(part, |b| is_path_byte(b) || b == b'?');
        Ok(Encoded {
            authority: self.authority.map(encode_authority).transpose()?,
            path: encode(self.path, is_path_byte),
            query: self.query.map(query),
            fragment: self.fragment.map(query),
        })
    }

    /// Section 5.2.3
    fn merge(&self, reference: &str) -> String {
        if self.authority.is_some() && self.path.is_empty() {
            return format!("/{reference}");
        }
        let directory = self.path.rfind('/').map_or("", |end| &self.path[..=end]);
        format!("{directory}{reference}")
    }
}

impl Encoded {
    fn borrow(&self) -> Parts<'_> {
        Parts {
            scheme: None,
            authority: self.authority.as_deref(),
            path: &self.path,
            query: self.query.as_deref(),
            fragment: self.fragment.as_deref(),
        }
    }
}

/// Section 5.2.4
fn remove_dot_segments(path: &str) -> String {
    let mut input = path;
    let mut output = String::with_capacity(path.len());
    while !input.is_empty() {
        if let Some(rest) = input
            .strip_prefix("../")
            .or_else(|| input.strip_prefix("./"))
        {
            input = rest;
        } else if input.starts_with("/./") {
            input = &input[2..];
        } else if input == "/." {
            input = "/";
        } else if input.starts_with("/../") || input == "/.." {
            input = if input.len() == 3 { "/" } else { &input[3..] };
            output.truncate(output.rfind('/').unwrap_or(0));
        } else if matches!(input, "." | "..") {
            break;
        } else {
            let slash = input.bytes().skip(1).position(|b| b == b'/');
            let (segment, rest) = input.split_at(slash.map_or(input.len(), |at| at + 1));
            output.push_str(segment);
            input = rest;
        }
    }
    output
}

/// White space as XML has it, which surrounds attribute values
fn trim(text: &str) -> &str {
    text.trim_matches([' ', '\t', '\n', '\r'])
}

/// Whether a text begins like `C:\` or `C:/`. No scheme has a single letter.
fn is_drive_path(text: &[u8]) -> bool {
    matches!(text, [drive, b':', b'\\' | b'/', ..] if drive.is_ascii_alphabetic())
}

fn is_scheme(text: &str) -> bool {
    text.starts_with(|c: char| c.is_ascii_alphabetic())
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
}

/// `unreserved` and `sub-delims`
fn is_plain_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=".contains(&byte)
}

/// What a path may contain besides escapes
fn is_path_byte(byte: u8) -> bool {
    is_plain_byte(byte) || matches!(byte, b':' | b'@' | b'/')
}

fn push_escape(output: &mut String, byte: u8) {
    const DIGITS: &[u8; 16] = b"0123456789ABCDEF";
    output.push('%');
    output.push(char::from(DIGITS[usize::from(byte >> 4)]));
    output.push(char::from(DIGITS[usize::from(byte & 15)]));
}

/// Encodes a path of the system, in which a percent sign has no meaning
fn encode_literal(path: &[u8]) -> String {
    let mut output = String::with_capacity(path.len());
    for &byte in path {
        if is_path_byte(byte) {
            output.push(char::from(byte));
        } else {
            push_escape(&mut output, byte);
        }
    }
    output
}

/// Encodes what is not allowed, and leaves escapes as they are.
fn encode(text: &str, allowed: impl Fn(u8) -> bool) -> String {
    let mut output = String::with_capacity(text.len());
    let bytes = text.as_bytes();
    for (at, &byte) in bytes.iter().enumerate() {
        if allowed(byte) || (byte == b'%' && escape_at(bytes, at).is_some()) {
            output.push(char::from(byte));
        } else {
            push_escape(&mut output, byte);
        }
    }
    output
}

/// The byte that the escape at a position stands for
fn escape_at(text: &[u8], at: usize) -> Option<u8> {
    let digit = |offset: usize| {
        let digit = char::from(*text.get(at + offset)?).to_digit(16)?;
        u8::try_from(digit).ok()
    };
    Some(digit(1)? << 4 | digit(2)?)
}

/// The bytes that a component of a URI stands for
pub(crate) fn percent_decode(text: &str) -> impl Iterator<Item = u8> + '_ {
    let bytes = text.as_bytes();
    let mut at = 0;
    std::iter::from_fn(move || {
        let byte = *bytes.get(at)?;
        let escape = (byte == b'%').then(|| escape_at(bytes, at)).flatten();
        at += if escape.is_some() { 3 } else { 1 };
        Some(escape.unwrap_or(byte))
    })
}

/// Section 3.2: `[ userinfo "@" ] host [ ":" port ]`
fn encode_authority(authority: &str) -> Result<String, UriError> {
    let (user, host_and_port) = match authority.rsplit_once('@') {
        Some((user, rest)) => (Some(user), rest),
        None => (None, authority),
    };
    let (host, port, is_literal) = match host_and_port.strip_prefix('[') {
        Some(rest) => {
            let (address, rest) = rest.split_once(']').ok_or(UriError::InvalidAuthority)?;
            let port = rest.strip_prefix(':');
            if !is_ip_literal(address) || (port.is_none() && !rest.is_empty()) {
                return Err(UriError::InvalidAuthority);
            }
            (address, port, true)
        }
        None => match host_and_port.split_once(':') {
            Some((host, port)) => (host, Some(port), false),
            None => (host_and_port, None, false),
        },
    };
    if port.is_some_and(|port| !port.bytes().all(|b| b.is_ascii_digit())) {
        return Err(UriError::InvalidAuthority);
    }

    let mut output = String::with_capacity(authority.len());
    if let Some(user) = user {
        output.push_str(&encode(user, |b| is_plain_byte(b) || b == b':'));
        output.push('@');
    }
    if is_literal {
        output.push('[');
        output.push_str(host);
        output.push(']');
    } else {
        output.push_str(&encode(host, is_plain_byte));
    }
    if let Some(port) = port {
        output.push(':');
        output.push_str(port);
    }
    Ok(output)
}

/// `IPv6address / IPvFuture`
fn is_ip_literal(address: &str) -> bool {
    let future = || {
        let (version, address) = address.strip_prefix(['v', 'V'])?.split_once('.')?;
        let is_valid = !version.is_empty()
            && version.bytes().all(|b| b.is_ascii_hexdigit())
            && !address.is_empty()
            && address.bytes().all(|b| is_plain_byte(b) || b == b':');
        Some(is_valid)
    };
    address.parse::<Ipv6Addr>().is_ok() || future() == Some(true)
}

#[cfg(unix)]
#[allow(clippy::unnecessary_wraps)]
fn native_path(path: Vec<u8>) -> Result<PathBuf, UriError> {
    use std::os::unix::ffi::OsStringExt;
    Ok(std::ffi::OsString::from_vec(path).into())
}

/// Only paths below a drive: `//server/share` would open a connection, and a
/// second colon names a stream of a file.
#[cfg(windows)]
fn native_path(path: Vec<u8>) -> Result<PathBuf, UriError> {
    let path = String::from_utf8(path).map_err(|_| UriError::InvalidPath("it is not UTF-8"))?;
    let path = &path[1..];
    if !is_drive_path(path.as_bytes()) || path[2..].contains(':') {
        return Err(UriError::InvalidPath("it is not a path below a drive"));
    }
    if path.contains('\\') {
        return Err(UriError::InvalidPath("it contains an encoded backslash"));
    }
    Ok(path.replace('/', "\\").into())
}

#[cfg(not(any(unix, windows)))]
fn native_path(path: Vec<u8>) -> Result<PathBuf, UriError> {
    String::from_utf8(path)
        .map(PathBuf::from)
        .map_err(|_| UriError::InvalidPath("it is not UTF-8"))
}

#[cfg(test)]
mod tests;
