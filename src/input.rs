//! What is converted

use crate::error::{ErrorContext, ErrorKind, Result};
use crate::{uri_of_file, Job};
use fop_resources::Uri;
use std::borrow::Cow;
use std::fmt;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

/// Where the bytes of a document are
enum Data<'a> {
    Text(Cow<'a, str>),
    Bytes(Cow<'a, [u8]>),
    File(PathBuf),
    Reader(Box<dyn Read + Send + 'a>),
}

/// An XSL-FO document, or an XML document with the stylesheet that makes one
///
/// ```
/// use fop::Input;
/// # #[cfg(feature = "xslt")]
/// use fop::Stylesheet;
///
/// let fo = Input::file("letter.fo");
/// # #[cfg(feature = "xslt")]
/// let xml = Input::file("letter.xml").with_stylesheet(
///     Stylesheet::file("letter.xsl").with_parameter("colour", "blue"),
/// );
/// ```
#[derive(Debug)]
pub struct Input<'a> {
    pub(crate) document: Named<'a>,
    #[cfg(feature = "xslt")]
    pub(crate) stylesheet: Option<Stylesheet<'a>>,
}

/// Data with a name for messages and a URI for the references in them
#[derive(Debug)]
pub(crate) struct Named<'a> {
    data: Data<'a>,
    name: Option<String>,
    base: Option<Uri>,
}

impl fmt::Debug for Data<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text(text) => write!(f, "Text({} bytes)", text.len()),
            Self::Bytes(bytes) => write!(f, "Bytes({} bytes)", bytes.len()),
            Self::File(path) => write!(f, "File({})", path.display()),
            Self::Reader(_) => f.write_str("Reader"),
        }
    }
}

/// What was read
#[derive(Debug, Clone)]
pub(crate) enum Content<'a> {
    Text(Cow<'a, str>),
    Bytes(Cow<'a, [u8]>),
}

impl Content<'_> {
    pub fn len(&self) -> usize {
        match self {
            Self::Text(text) => text.len(),
            Self::Bytes(bytes) => bytes.len(),
        }
    }

    /// The bytes for an XML parser that knows only those. The encoding that a decoded text
    /// declares is about the bytes that it was made from, so spaces take its place.
    #[cfg(feature = "xslt")]
    pub fn to_xml_bytes(&self) -> Cow<'_, [u8]> {
        let text = match self {
            Self::Bytes(bytes) => return Cow::Borrowed(bytes),
            Self::Text(text) => text,
        };
        match declared_encoding(text) {
            None => Cow::Borrowed(text.as_bytes()),
            Some(place) => {
                let mut bytes = text.as_bytes().to_vec();
                bytes[place].fill(b' ');
                Cow::Owned(bytes)
            }
        }
    }
}

/// The place of `encoding="..."` in the XML declaration
#[cfg(feature = "xslt")]
fn declared_encoding(text: &str) -> Option<std::ops::Range<usize>> {
    let start = text.len() - text.strip_prefix('\u{FEFF}').unwrap_or(text).len();
    let declaration = text[start..].strip_prefix("<?xml")?;
    declaration
        .starts_with([' ', '\t', '\r', '\n'])
        .then_some(())?;
    let declaration = &text[start..start + 5 + declaration.find("?>")?];
    let from = declaration.find("encoding")?;
    let value = declaration[from..].find(['"', '\''])? + from;
    let quote = declaration[value..].chars().next()?;
    let end = declaration[value + 1..].find(quote)? + value + 2;
    Some(start + from..start + end)
}

impl<'a> Named<'a> {
    fn new(data: Data<'a>) -> Self {
        Self {
            data,
            name: None,
            base: None,
        }
    }

    pub fn file(&self) -> Option<&Path> {
        match &self.data {
            Data::File(path) => Some(path),
            _ => None,
        }
    }

    /// The name for messages, if there is one
    pub fn name(&self) -> Option<String> {
        let of_file = || self.file().map(|path| path.display().to_string());
        self.name.clone().or_else(of_file)
    }

    /// What was set, `other`, or the file itself
    pub fn base(&self, other: Option<Uri>) -> Result<Option<Uri>> {
        match (self.base.clone().or(other), self.file()) {
            (Some(base), _) => Ok(Some(base)),
            (None, Some(file)) => uri_of_file(file).map(Some),
            (None, None) => Ok(None),
        }
    }

    /// The URI of the document itself, or else what was set or `other`
    #[cfg(feature = "xslt")]
    pub fn uri(&self, other: Option<Uri>) -> Result<Option<Uri>> {
        match self.file() {
            Some(file) => uri_of_file(file).map(Some),
            None => Ok(self.base.clone().or(other)),
        }
    }

    /// Reads it to the end, or a little more than the limit. `what` is it for messages.
    pub fn read(self, job: &Job, what: &str) -> Result<Content<'a>> {
        let name = self.name();
        let failed = || match &name {
            Some(name) => format!("Failed to read {what} {name}"),
            None => format!("Failed to read {}", what.trim_end_matches(':')),
        };
        let read = match self.data {
            Data::Text(text) => return Ok(Content::Text(text)),
            Data::Bytes(bytes) => return Ok(Content::Bytes(bytes)),
            Data::File(path) => File::open(path).and_then(|file| job.read(file)),
            Data::Reader(reader) => job.read(reader),
        };
        let bytes = read.or_error(ErrorKind::Io, failed);
        let bytes = bytes.map_err(|error| error.in_file(name))?;
        Ok(Content::Bytes(bytes.into()))
    }
}

impl<'a> Input<'a> {
    fn new(data: Data<'a>) -> Self {
        Self {
            document: Named::new(data),
            #[cfg(feature = "xslt")]
            stylesheet: None,
        }
    }

    /// A text that is decoded; an encoding that it declares does not count.
    #[must_use]
    pub fn text(text: impl Into<Cow<'a, str>>) -> Self {
        Self::new(Data::Text(text.into()))
    }

    /// The content of a file, in the encoding that it declares
    #[must_use]
    pub fn bytes(bytes: impl Into<Cow<'a, [u8]>>) -> Self {
        Self::new(Data::Bytes(bytes.into()))
    }

    /// A file. References in it are relative to it, unless something else is set.
    #[must_use]
    pub fn file(path: impl Into<PathBuf>) -> Self {
        Self::new(Data::File(path.into()))
    }

    /// Something that is read to its end, such as the standard input
    #[must_use]
    pub fn reader(reader: impl Read + Send + 'a) -> Self {
        Self::new(Data::Reader(Box::new(reader)))
    }

    /// Sets the name for messages. That of a file is its path.
    #[must_use]
    pub fn with_name(mut self, name: impl Into<String>) -> Self {
        self.document.name = Some(name.into());
        self
    }

    /// Sets what relative references are relative to, before the
    /// [context](crate::Context::with_base) and everything else.
    #[must_use]
    pub fn with_base(mut self, base: Uri) -> Self {
        self.document.base = Some(base);
        self
    }

    /// Transforms the document with a stylesheet. The result has to be XSL-FO.
    #[cfg(feature = "xslt")]
    #[must_use]
    pub fn with_stylesheet(mut self, stylesheet: Stylesheet<'a>) -> Self {
        self.stylesheet = Some(stylesheet);
        self
    }

    /// The files that are read: the document, and its stylesheet
    pub(crate) fn files(&self) -> impl Iterator<Item = &Path> {
        #[cfg(feature = "xslt")]
        let stylesheet = self.stylesheet.as_ref().and_then(|it| it.source.file());
        #[cfg(not(feature = "xslt"))]
        let stylesheet = None;
        self.document.file().into_iter().chain(stylesheet)
    }
}

/// An XSLT 1.0 stylesheet and its parameters
#[cfg(feature = "xslt")]
#[derive(Debug)]
pub struct Stylesheet<'a> {
    pub(crate) source: Named<'a>,
    pub(crate) parameters: Vec<(String, String)>,
}

#[cfg(feature = "xslt")]
impl<'a> Stylesheet<'a> {
    fn new(data: Data<'a>) -> Self {
        Self {
            source: Named::new(data),
            parameters: Vec::new(),
        }
    }

    /// See [`Input::text`]
    #[must_use]
    pub fn text(text: impl Into<Cow<'a, str>>) -> Self {
        Self::new(Data::Text(text.into()))
    }

    /// See [`Input::bytes`]
    #[must_use]
    pub fn bytes(bytes: impl Into<Cow<'a, [u8]>>) -> Self {
        Self::new(Data::Bytes(bytes.into()))
    }

    /// See [`Input::file`]
    #[must_use]
    pub fn file(path: impl Into<PathBuf>) -> Self {
        Self::new(Data::File(path.into()))
    }

    /// See [`Input::reader`]
    #[must_use]
    pub fn reader(reader: impl Read + Send + 'a) -> Self {
        Self::new(Data::Reader(Box::new(reader)))
    }

    /// Sets the name for messages. That of a file is its path.
    #[must_use]
    pub fn with_name(mut self, name: impl Into<String>) -> Self {
        self.source.name = Some(name.into());
        self
    }

    /// Sets the URI that `xsl:import` and `xsl:include` are relative to. That of a file is
    /// its own.
    #[must_use]
    pub fn with_uri(mut self, uri: Uri) -> Self {
        self.source.base = Some(uri);
        self
    }

    /// Sets the value of a global `xsl:param`, as text. The name can be `{namespace}name`.
    #[must_use]
    pub fn with_parameter(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.parameters.push((name.into(), value.into()));
        self
    }
}

#[cfg(all(test, feature = "xslt"))]
mod tests {
    use super::*;

    #[test]
    fn a_decoded_text_has_no_encoding() {
        for (text, expected) in [
            (
                "<?xml version='1.0' encoding='ISO-8859-1' standalone=\"no\"?><a/>",
                "<?xml version='1.0'                       standalone=\"no\"?><a/>",
            ),
            (
                "\u{FEFF}<?xml version=\"1.0\" encoding = \"x\"?><a/>",
                "\u{FEFF}<?xml version=\"1.0\"               ?><a/>",
            ),
            ("<?xml version='1.0'?><a encoding='x'/>", ""),
            ("<?xml-stylesheet encoding='x'?><a/>", ""),
            ("<a>encoding='x'?></a>", ""),
            ("<?xml encoding='x", ""),
            ("<?xml encoding='x?>", ""),
            ("<?xml", ""),
        ] {
            let expected = if expected.is_empty() { text } else { expected };
            let content = Content::Text(text.into());
            let bytes = content.to_xml_bytes();
            assert_eq!(String::from_utf8_lossy(&bytes), expected);
        }
    }
}
