//! XSL-FO processor: converts XSL-FO documents, or XML documents with an XSLT stylesheet, to
//! PDF, PostScript, SVG, PNG, JPEG and plain text
//!
//! [`process`] is one conversion, from the document to the output:
//!
//! ```
//! use fop::{process, Context, Format, Input, Output};
//!
//! # fn main() -> fop::Result<()> {
//! let document = r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
//!   <fo:layout-master-set>
//!     <fo:simple-page-master master-name="page"><fo:region-body/></fo:simple-page-master>
//!   </fo:layout-master-set>
//!   <fo:page-sequence master-reference="page">
//!     <fo:flow flow-name="xsl-region-body"><fo:block>Hello</fo:block></fo:flow>
//!   </fo:page-sequence>
//! </fo:root>"#;
//! let mut pdf = Vec::new();
//! let output = Output::to_writer(Format::Pdf, &mut pdf);
//! let report = process(Input::text(document), output, &Context::new())?;
//! assert!(pdf.starts_with(b"%PDF-"));
//! assert_eq!((report.pages, report.events.len()), (1, 0));
//! # Ok(())
//! # }
//! ```
//!
//! - [`Input`] is a text, bytes, a file or a reader, with or without a `Stylesheet`.
//! - [`Output`] is a format with its [options](OutputOptions), such as [`PdfOptions`] for
//!   PDF/A, PDF/UA, tagged and encrypted files, and a [target](Target).
//! - [`Context`] has the fonts, the configuration file, the access to files, limits, a
//!   timeout, a [`CancelToken`] and the receiver of events. It is for many conversions.
//! - [`Report`] has the number of pages and the [events], and [`Error`] a
//!   [kind](ErrorKind) and the place in the document or stylesheet.
//!
//! ```no_run
//! use fop::{process, AccessPolicy, Context, Input, Limits, Output, PdfALevel, PdfOptions};
//! # #[cfg(all(feature = "xslt", feature = "system-fonts", feature = "fs"))]
//! # fn main() -> fop::Result<()> {
//! use fop::Stylesheet;
//!
//! let context = Context::new()
//!     .with_system_fonts(true)
//!     .with_access(&AccessPolicy::below(["pictures".into()]))?
//!     .with_limits(Limits::strict());
//! let input = Input::file("invoice.xml")
//!     .with_stylesheet(Stylesheet::file("invoice.xsl").with_parameter("copy", "2"));
//! let options = PdfOptions {
//!     pdfa: Some(PdfALevel::A2b),
//!     ..PdfOptions::default()
//! };
//! for event in process(input, Output::to_file(options, "invoice.pdf"), &context)?.events {
//!     eprintln!("{event}");
//! }
//! # Ok(())
//! # }
//! # #[cfg(not(all(feature = "xslt", feature = "system-fonts", feature = "fs")))]
//! # fn main() {}
//! ```
//!
//! Programs that need more than that take the steps of a [`Job`] one by one, or use the
//! crates below this one: `fop-core` has the tree of the document, `fop-layout` the areas
//! and `fop-render` the output formats.
//!
//! # Features
//!
//! All but the last are on by default. Without them the crate is small enough for
//! WebAssembly.
//!
//! | Feature | |
//! |---|---|
//! | `xslt` | stylesheets and XML catalogs |
//! | `config` | the configuration file of Apache FOP |
//! | `raster` | PNG and JPEG |
//! | `fs` | access to files that a document names |
//! | `system-fonts` | installed fonts, and directories with fonts |
//! | `segment-icu` | line breaks by the tables of ICU |
//! | `hyphenation` | built-in patterns |
//! | `gif`, `tiff` | pictures in these formats |
//! | `woff` | fonts in the formats WOFF and WOFF2 |

mod configuration;
mod context;
mod error;
pub mod events;
mod files;
mod fonts;
mod format;
mod input;
mod job;
mod options;
mod render;
#[cfg(feature = "xslt")]
mod xslt;

pub use configuration::{
    Configuration, ConfigurationText, FontFile, FontsConfiguration, PdfConfiguration,
};
pub use context::Context;
pub use error::{Error, ErrorKind, Result};
pub use fop_context::{
    Action, CancelToken, Clock, CollectSink, Event, EventId, EventSink, Limits, Location, Severity,
    StopReason,
};
pub use fop_core::FoTree;
pub use fop_render::{
    Conversion, EncryptionAlgorithm, PdfALevel, PdfPermissions, TransparentImages,
};
pub use fop_resources::{AccessPolicy, ResourceResolver, Uri};
#[cfg(feature = "xslt")]
pub use fop_xslt::{set_time_source, Origins, TimeSourceIsSet};
pub use format::{page_file_name, Format};
pub use input::Input;
#[cfg(feature = "xslt")]
pub use input::Stylesheet;
pub use job::Job;
pub use options::{
    DocumentInformation, EncryptionOptions, JpegOptions, OutputOptions, PdfOptionError, PdfOptions,
    PdfSettings, PdfVersion, PngOptions, SettingOrigin, Settings, DEFAULT_JPEG_QUALITY,
    DEFAULT_RESOLUTION, MAX_RESOLUTION,
};
pub use render::{PageReceiver, Target, Written};
#[cfg(feature = "xslt")]
pub use xslt::Transformed;

use error::ErrorContext;
use fop_resources::UriError;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// The examples of the README are tests.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;

/// What is written, and where
#[derive(Debug)]
pub struct Output<'t> {
    /// The format and its options
    pub options: OutputOptions,
    /// Where it goes
    pub target: Target<'t>,
}

impl<'t> Output<'t> {
    /// To a file; for SVG, PNG and JPEG to one for each page, see [`page_file_name`]. They
    /// appear only if the conversion succeeds, and until then older ones stay as they are.
    #[must_use]
    pub fn to_file(options: impl Into<OutputOptions>, path: impl Into<PathBuf>) -> Self {
        Self {
            options: options.into(),
            target: Target::File(path.into()),
        }
    }

    /// See [`Target::Writer`]
    #[must_use]
    pub fn to_writer<W: Write + Send>(
        options: impl Into<OutputOptions>,
        writer: &'t mut W,
    ) -> Self {
        Self {
            options: options.into(),
            target: Target::Writer(writer),
        }
    }

    /// See [`Target::Pages`]
    ///
    /// Text in PNG and JPEG needs fonts, see [`Context::with_font_file`] and
    /// `Context::with_system_fonts`.
    ///
    /// ```
    /// # fn main() -> fop::Result<()> {
    /// # let document = r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    /// #   <fo:layout-master-set>
    /// #     <fo:simple-page-master master-name="page"><fo:region-body/></fo:simple-page-master>
    /// #   </fo:layout-master-set>
    /// #   <fo:page-sequence master-reference="page">
    /// #     <fo:flow flow-name="xsl-region-body">
    /// #       <fo:block>One</fo:block><fo:block break-before="page">Two</fo:block>
    /// #     </fo:flow>
    /// #   </fo:page-sequence>
    /// # </fo:root>"#;
    /// use fop::{process, Context, Format, Input, Output};
    ///
    /// let mut pages = Vec::new();
    /// let mut add = |_number, page| {
    ///     pages.push(page);
    ///     Ok(())
    /// };
    /// let output = Output::to_pages(Format::Svg, &mut add);
    /// process(Input::text(document), output, &Context::new())?;
    /// assert_eq!(pages.len(), 2);
    /// assert!(String::from_utf8_lossy(&pages[1]).contains("Two"));
    /// # Ok(())
    /// # }
    /// ```
    #[must_use]
    pub fn to_pages<F>(options: impl Into<OutputOptions>, receiver: &'t mut F) -> Self
    where
        F: FnMut(usize, Vec<u8>) -> io::Result<()> + Send + 't,
    {
        Self {
            options: options.into(),
            target: Target::Pages(receiver),
        }
    }
}

/// What a conversion has done
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct Report {
    /// Number of pages
    pub pages: usize,
    /// Size of the output in bytes
    pub bytes: u64,
    /// The files that were written: one for all pages, or one for each
    pub files: Vec<PathBuf>,
    /// Everything that the author of the document or the user should know, in the order in
    /// which it happened. The place of an event is in the document, unless the event has
    /// the parameter `stylesheet` or `path`, which names another file.
    pub events: Vec<Event>,
}

/// Converts a document.
///
/// # Errors
///
/// [`Error`] has a [kind](Error::kind), and a [place](Error::location) if it is about the
/// document, the stylesheet or the configuration file. The events until then are known only
/// to the [receiver](Context::with_event_receiver). A file that was asked for does not
/// appear; what a writer or a function has got is not complete.
pub fn process(input: Input<'_>, output: Output<'_>, context: &Context) -> Result<Report> {
    let Output { options, target } = output;
    let configuration = context.configuration(Some(options.format()))?;
    let settings = Settings::new(&options, &configuration)?;
    let notes = match &settings {
        Settings::Pdf(settings) => settings.notes.clone(),
        _ => Vec::new(),
    };
    let mut job = Job::new(context, configuration, Some(settings))?;
    job.keep_files(input.files());
    if let Target::File(path) = &target {
        files::look_at(path)?;
        job.refuse_source(path)?;
    }
    job.report_findings()?;
    notes.into_iter().try_for_each(|note| job.report(note))?;

    let base = input.document.base(context.base(job.configuration()))?;
    let tree = parse(&job, input)?;
    job.report_problems(&tree)?;
    let conversion = job.finish(job.conversion(base))?;
    let written = job.convert(&tree, &conversion, target)?;
    Ok(Report {
        pages: written.pages,
        bytes: written.bytes,
        files: written.files,
        events: job.take_events(),
    })
}

/// Reads a document without converting it. What prevents its conversion is an error, and
/// what is ignored or wrong otherwise is an event, also references to page masters, regions
/// and IDs that do not exist. The report has no pages. What only layout can find is not in it,
/// such as a picture that does not exist.
///
/// # Errors
///
/// As for [`process`]
pub fn check(input: Input<'_>, context: &Context) -> Result<Report> {
    let job = Job::new(context, context.configuration(None)?, None)?;
    job.report_findings()?;
    let tree = parse(&job, input)?;
    job.report_problems(&tree)?;
    job.check_references(&tree)?;
    Ok(Report {
        events: job.take_events(),
        ..Report::default()
    })
}

fn parse(job: &Job, input: Input<'_>) -> Result<fop_core::FoTree> {
    #[cfg(feature = "xslt")]
    if input.stylesheet.is_some() {
        return job.parse_result(&job.transform(input)?);
    }
    let name = input.document.name();
    let document = input.document.read(job, "input file:")?;
    job.parse_content(&document, name.as_deref())
}

/// The `file:` URI of a path, which can be relative to the working directory
///
/// A file on a network share of Windows has one with the name of the server. It says where
/// the file is, but what is relative to it is not read: documents open no connections.
///
/// # Errors
///
/// [`ErrorKind::Io`] if the path has none, such as an empty one
pub fn uri_of_file(path: &Path) -> Result<Uri> {
    let failed = || format!("There is no URI for the path {}", path.display());
    let path = std::path::absolute(path).or_error(ErrorKind::Io, failed)?;
    let share = path.to_str().filter(|_| cfg!(windows));
    match share.and_then(uri_on_share) {
        Some(uri) => Ok(uri),
        None => Uri::from_file_path(&path).or_error(ErrorKind::Io, failed),
    }
}

/// `file://server/share/a.fo` for `\\server\share\a.fo`
fn uri_on_share(path: &str) -> Option<Uri> {
    let place = match path.strip_prefix(r"\\?\UNC\") {
        Some(place) => place,
        // The others name devices, or are paths of a drive.
        None => path
            .strip_prefix(r"\\")
            .filter(|place| !place.starts_with(['?', '.']))?,
    };
    let place = place
        .replace('%', "%25")
        .replace('?', "%3F")
        .replace('#', "%23")
        .replace('\\', "/");
    Uri::parse(&format!("file://{place}")).ok()
}

/// What references are relative to, from a URI, or from the path of a file or directory
///
/// # Errors
///
/// [`ErrorKind::Options`] if the text is empty or not a URI
pub fn base_uri(text: &str) -> Result<Uri> {
    base_from(text, Path::is_dir)
}

/// See [`base_uri`]. Without the separator at the end, the name of a directory would be
/// replaced, as that of a file is.
fn base_from(text: &str, is_directory: impl Fn(&Path) -> bool) -> Result<Uri> {
    let failed = || format!("{text} is not a URI");
    match Uri::parse(text) {
        Err(UriError::Relative) if text.trim().is_empty() => {
            Err(Error::options("the base URI is empty"))
        }
        // No scheme has a single letter: `C:reports` is relative to the working directory of
        // the drive.
        Ok(uri) if uri.scheme().len() > 1 => {
            // `C:\reports` is a URI for the parser, but may be the path of a directory.
            let is_path = begins_with_drive(text) && is_directory(Path::new(text.trim()));
            if is_path && !uri.as_str().ends_with('/') {
                return Uri::parse(&format!("{uri}/")).or_error(ErrorKind::Options, failed);
            }
            Ok(uri)
        }
        Ok(_) | Err(UriError::Relative) => {
            let path = Path::new(text);
            if is_directory(path) {
                uri_of_file(&path.join(""))
            } else {
                uri_of_file(path)
            }
        }
        Err(error) => Err(error).or_error(ErrorKind::Options, failed),
    }
}

fn begins_with_drive(text: &str) -> bool {
    text.trim_start().chars().nth(1) == Some(':')
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Paths as Windows has them; the parser of URIs knows them on every system.
    #[test]
    fn a_directory_on_a_drive_is_a_base() {
        for (text, is_directory, picture) in [
            // As Python and the command get it, without a separator at the end
            (
                r"C:\Users\RUNNER~1\in",
                true,
                "file:///C:/Users/RUNNER~1/in/red.bmp",
            ),
            (
                r"C:\Users\RUNNER~1\in\",
                true,
                "file:///C:/Users/RUNNER~1/in/red.bmp",
            ),
            (" C:/a b/100%\n", true, "file:///C:/a%20b/100%25/red.bmp"),
            (r"C:\", true, "file:///C:/red.bmp"),
            (r"C:\in\x.fo", false, "file:///C:/in/red.bmp"),
            ("file:///C:/in/x.fo", false, "file:///C:/in/red.bmp"),
            // As before, a URI is taken by the letter.
            ("file:///C:/in", true, "file:///C:/red.bmp"),
            ("http://example.org/in", true, "http://example.org/red.bmp"),
        ] {
            let base = base_from(text, |_| is_directory).expect("test: a base");
            let joined = base.join("red.bmp").expect("test: a reference");
            assert_eq!(joined.as_str(), picture, "{text:?}");
        }
    }

    #[test]
    fn a_path_relative_to_a_drive_is_no_uri() {
        let base = base_from("C:in", |_| true).expect("test: a base");
        assert_eq!(base.scheme(), "file");
        assert!(base.as_str().ends_with("in/"), "{base}");
    }

    #[test]
    fn files_on_shares_have_uris_that_nothing_reads() {
        for (path, expected) in [
            (
                r"\\server\share\a b\100%.fo",
                Some("file://server/share/a%20b/100%25.fo"),
            ),
            (
                r"\\?\UNC\server\share\a#1.fo",
                Some("file://server/share/a%231.fo"),
            ),
            (r"\\wsl$\x\a.fo", Some("file://wsl$/x/a.fo")),
            (r"\\localhost\c$\a.fo", Some("file://localhost/c$/a.fo")),
            (r"\\?\C:\a.fo", None),
            (r"\\.\NUL", None),
            (r"C:\a.fo", None),
            ("/a.fo", None),
        ] {
            let uri = uri_on_share(path);
            assert_eq!(uri.as_ref().map(Uri::as_str), expected, "{path}");
        }
        let uri = uri_on_share(r"\\server\share\a.fo").expect("test: a share");
        let picture = uri.join("red.bmp").expect("test: a reference");
        assert_eq!(picture.to_file_path(), Err(UriError::RemoteFile));
    }

    #[cfg(windows)]
    #[test]
    fn bases_of_real_directories() {
        let directory = tempfile::tempdir().expect("test: directory");
        let verbatim = std::fs::canonicalize(directory.path()).expect("test: canonical path");
        for path in [directory.path(), &verbatim] {
            let text = path.to_str().expect("test: Unicode");
            let base = base_uri(text).expect("test: a base");
            let file = base.join("a.bmp").and_then(|uri| uri.to_file_path());
            let file = file.expect("test: a path");
            std::fs::write(path.join("a.bmp"), "x").expect("test: write");
            assert!(file.is_file(), "{text}: {}", file.display());
            assert_eq!(base, uri_of_file(&path.join("")).expect("test: a URI"));
        }
        let share = uri_of_file(Path::new(r"\\server\share\a.fo")).expect("test: a URI");
        assert_eq!(share.as_str(), "file://server/share/a.fo");
    }
}
