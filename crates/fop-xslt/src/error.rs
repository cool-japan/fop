use crate::names::Names;
use fop_context::StopReason;
use fop_core::FopError;
use fop_types::Location;
use thiserror::Error;

/// A transformation has no result
///
/// The messages name files as the caller did, or relative to the stylesheet.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum XsltError {
    /// A limit, the deadline, an event or the caller has stopped the job.
    #[error("{0}")]
    Stopped(#[from] StopReason),
    /// The XML document or the main stylesheet cannot be read as XML.
    #[error("{}: {message}", at(.file, .location))]
    NotXml {
        /// The document
        file: String,
        /// Whether it is the stylesheet, and not the XML document
        is_stylesheet: bool,
        /// The place in it, or unknown
        location: Location,
        /// What is wrong
        message: String,
    },
    /// The XML document or the main stylesheet has an external entity, and nothing allows
    /// it to read the file.
    #[error(
        "{}: the external entity &{entity}; ({system_id}) is not read; an XML document can \
         bring in only files that the access policy allows or an XML catalog leads to",
        at(.file, .location)
    )]
    EntityRefused {
        /// The document
        file: String,
        /// Whether it is the stylesheet, and not the XML document
        is_stylesheet: bool,
        /// The place of the reference in it, or unknown
        location: Location,
        /// The name of the entity
        entity: String,
        /// The file, as the document names it
        system_id: String,
    },
    /// The stylesheet has an error, which is found before the transformation or in it.
    #[error("{}: {code}: {message}", at(.file, .location))]
    Stylesheet {
        /// The file with the instruction, which can be another one than the main
        /// stylesheet
        file: String,
        /// The place in it, or unknown
        location: Location,
        /// The name of the error, such as `XTSE0010`
        code: String,
        /// What is wrong
        message: String,
    },
    /// The stylesheet has ended the transformation with
    /// `<xsl:message terminate="yes">`.
    #[error("{}: the stylesheet stops with the message: {message}", at(.file, .location))]
    Terminated {
        /// The file with the instruction
        file: String,
        /// The place in it, or unknown
        location: Location,
        /// The text of the message
        message: String,
    },
    /// The stylesheet has executed too many instructions; it does not seem to end.
    #[error("the stylesheet does not end within {maximum} steps")]
    TooManySteps {
        /// The number of steps that is allowed
        maximum: u64,
    },
    /// The result of the stylesheet, or what it keeps in variables, is too large.
    #[error("the stylesheet makes more than {nodes} nodes or {text} bytes of text")]
    TooLarge {
        /// The number of nodes that may exist at once, attributes included
        nodes: u64,
        /// The number of bytes of text and names in them
        text: u64,
    },
    /// The result contains no element.
    #[error("the result of the stylesheet is {found}, not an XSL-FO document")]
    NoDocument {
        /// What there is instead
        found: String,
    },
    /// The result is not an XSL-FO document. The place in the error is that of the
    /// instruction which made the element.
    #[error("{source}{}", in_file(.file))]
    NotFo {
        /// The error of the parser for XSL-FO
        source: FopError,
        /// The stylesheet with the instruction, if known
        file: Option<String>,
    },
    /// The system does not give a thread to the transformation.
    #[error("no thread can be started for the transformation: {0}")]
    NoThread(std::io::Error),
    /// The system has no clock, which every transformation reads for `current-dateTime()`.
    #[error("this platform has no clock for stylesheets; set one with set_time_source")]
    NoClock,
}

fn at(file: &str, location: &Location) -> String {
    if *location == Location::unknown() {
        file.to_string()
    } else {
        format!("{file}:{}:{}", location.line, location.column)
    }
}

fn in_file(file: &Option<String>) -> String {
    file.as_ref()
        .map(|file| format!(" (in {file})"))
        .unwrap_or_default()
}

/// The place that the XSLT processor names
pub(crate) fn place(
    location: Option<&oxixml_xslt::Location>,
    names: &Names,
) -> (Option<String>, Location) {
    let Some(location) = location else {
        return (None, Location::unknown());
    };
    let number = |value: Option<u32>| value.and_then(|value| usize::try_from(value).ok());
    let place = match (number(location.line()), number(location.column())) {
        (Some(line), Some(column)) => Location::new(line, column),
        _ => Location::unknown(),
    };
    let file = location.system_id().map(|uri| names.of(uri));
    // Only the main stylesheet can have no URI; the others were found by theirs.
    (file.or_else(|| names.without_uri()), place)
}
