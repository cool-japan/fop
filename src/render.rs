//! From the FO tree to the bytes of the output, page by page

use crate::error::{Error, ErrorContext, ErrorKind, Result};
use crate::files::Files;
use crate::options::{PdfSettings, SettingOrigin, Settings};
use crate::{events, Format, Job};
use fop_context::{Event, Resource, Severity};
use fop_core::FoTree;
use fop_layout::area::{PageArea, PageNode, PageSink};
use fop_render::{
    Conversion, PdfDocument, PdfRenderer, PsRenderer, SvgDocument, SvgPage, SvgRenderer,
    TextRenderer,
};
#[cfg(feature = "raster")]
use fop_render::{RasterFormat, RasterRenderer};
use fop_types::FopError;
use log::info;
use std::fmt;
use std::io::{self, Write};
use std::num::NonZero;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// Gets each page with its number, from 1 up. An error ends the conversion.
pub type PageReceiver<'t> = dyn FnMut(usize, Vec<u8>) -> io::Result<()> + Send + 't;

/// Where the output goes
pub enum Target<'t> {
    /// A file, or for SVG, PNG and JPEG one for each page, see
    /// [`page_file_name`](crate::page_file_name). They appear when all of them are complete.
    File(PathBuf),
    /// Anything else. What was written is of use only if the conversion succeeds. SVG has
    /// the pages below each other; PNG and JPEG are possible for a document of one page.
    Writer(&'t mut (dyn Write + Send)),
    /// A function for each page of SVG, PNG or JPEG
    Pages(&'t mut PageReceiver<'t>),
}

impl fmt::Debug for Target<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::File(path) => f.debug_tuple("File").field(path).finish(),
            Self::Writer(_) => f.write_str("Writer"),
            Self::Pages(_) => f.write_str("Pages"),
        }
    }
}

/// A document that is laid out and written
#[derive(Debug, Clone, Default)]
pub struct Written {
    /// Number of pages
    pub pages: usize,
    /// Number of areas on them
    pub areas: usize,
    /// Size of the output in bytes
    pub bytes: u64,
    /// The time that the renderer needed, out of the time for all; zero where the standard
    /// library has no clock
    pub render: Duration,
    /// The files, one for each page or for all
    pub files: Vec<PathBuf>,
}

/// See [`Job::convert`]
pub(crate) fn convert(
    job: &Job,
    fo_tree: &FoTree,
    conversion: &Conversion,
    target: Target<'_>,
) -> Result<Written> {
    let tally = Tally::new(job);
    let mut meter = Meter::default();
    let made = make(job, fo_tree, conversion, target, &tally, &mut meter);
    let files = match (tally.take_error(), made) {
        // The renderer passes on what the output says, but only the text of it.
        (Some(error), _) => return Err(error),
        (None, made) => job.finish(made)?,
    };
    if meter.pages == 0 {
        return Err(Error::new(
            ErrorKind::Conversion,
            "The document has no pages",
        ));
    }
    Ok(Written {
        pages: meter.pages,
        areas: meter.areas,
        bytes: tally.bytes(),
        render: meter.time,
        files: files.map_or(Ok(Vec::new()), Files::commit)?,
    })
}

/// The result is the files that wait for their names, if there are any.
fn make(
    job: &Job,
    fo_tree: &FoTree,
    conversion: &Conversion,
    target: Target<'_>,
    tally: &Tally<'_>,
    meter: &mut Meter,
) -> Result<Option<Files>> {
    let settings = job.output()?;
    let format = settings.format();
    let failed = || format!("Failed to render {}", format.name());
    let fails = |error| Error::from_fop(ErrorKind::Conversion, failed, error);
    let lay_out = |sink: &mut dyn PageSink, meter: &mut Meter| {
        let result = conversion.lay_out(fo_tree, &mut Metered { sink, meter });
        meter.explain(result, failed)
    };
    // One document for all pages
    match settings {
        Settings::Pdf(options) => {
            let mut to = Single::new(target, format)?;
            let renderer = PdfRenderer::for_conversion(conversion);
            let document = settings_of(options, renderer.document(fo_tree), job)?;
            let sink = renderer.stream(document, fo_tree, Counted::new(&mut to, tally));
            let mut sink = sink.map_err(fails)?;
            if threads(options.threads) > 1 {
                info!("Rendering in a second thread");
                let mut metered = Metered {
                    sink: &mut sink,
                    meter,
                };
                let result = conversion.lay_out_in_two_threads(fo_tree, &mut metered);
                meter.explain(result, failed)?;
            } else {
                lay_out(&mut sink, meter)?;
            }
            meter.time(|| sink.finish()).map_err(fails)?;
            to.finish()
        }
        Settings::PostScript => {
            let mut to = Single::new(target, format)?;
            let renderer = PsRenderer::for_conversion(conversion);
            let sink = renderer.stream(fo_tree, Counted::new(&mut to, tally));
            let mut sink = sink.map_err(fails)?;
            lay_out(&mut sink, meter)?;
            meter.time(|| sink.finish()).map_err(fails)?;
            to.finish()
        }
        Settings::Text => {
            let mut to = Single::new(target, format)?;
            let output = Counted::new(&mut to, tally);
            let mut sink = TextRenderer::new().stream(fo_tree, conversion, output);
            lay_out(&mut sink, meter)?;
            meter.time(|| sink.finish()).map_err(fails)?;
            to.finish()
        }
        Settings::Svg => {
            let renderer = SvgRenderer::for_conversion(conversion);
            let Target::Writer(writer) = target else {
                let mut pages = Pages::new(target, tally)?;
                let mut sink = renderer.stream(fo_tree, |_, page: SvgPage| {
                    pages.add(page.to_document().into())
                });
                lay_out(&mut sink, meter)?;
                sink.finish().map_err(fails)?;
                return Ok(pages.files());
            };
            let mut document = SvgDocument::new();
            let mut sink = renderer.stream(fo_tree, |_, page| {
                document.add_page(page);
                Ok(())
            });
            lay_out(&mut sink, meter)?;
            sink.finish().map_err(fails)?;
            let mut to = Single::Writer(writer);
            let mut writer = Counted::new(&mut to, tally);
            let written = meter.time(|| write!(writer, "{document}"));
            written.or_error(ErrorKind::Io, failed)?;
            to.finish()
        }
        #[cfg(feature = "raster")]
        Settings::Png { resolution } => {
            let renderer = RasterRenderer::new(*resolution).with_conversion(conversion);
            let mut pages = Pages::new(target, tally)?;
            let mut sink = renderer.stream(fo_tree, RasterFormat::Png, |_, page| pages.add(page));
            lay_out(&mut sink, meter)?;
            sink.finish().map_err(fails)?;
            pages.finish(meter.pages, format)
        }
        #[cfg(feature = "raster")]
        Settings::Jpeg {
            resolution,
            quality,
        } => {
            let renderer = RasterRenderer::new(*resolution).with_conversion(conversion);
            let mut pages = Pages::new(target, tally)?;
            let raster = RasterFormat::Jpeg { quality: *quality };
            let mut sink = renderer.stream(fo_tree, raster, |_, page| pages.add(page));
            lay_out(&mut sink, meter)?;
            sink.finish().map_err(fails)?;
            pages.finish(meter.pages, format)
        }
        #[cfg(not(feature = "raster"))]
        Settings::Png { .. } | Settings::Jpeg { .. } => Err(Error::options(format!(
            "{} is not possible: this program was built without the feature raster",
            format.name()
        ))),
    }
}

fn threads(number: usize) -> usize {
    match number {
        0 => std::thread::available_parallelism().map_or(1, NonZero::get),
        _ => number,
    }
}

/// How much was written, and why it could not go on. A renderer passes on only the message
/// of such an error. Two threads can use it.
struct Tally<'j> {
    job: &'j Job,
    state: Mutex<(u64, Option<Error>)>,
}

impl<'j> Tally<'j> {
    fn new(job: &'j Job) -> Self {
        Self {
            job,
            state: Mutex::default(),
        }
    }

    fn state(&self) -> MutexGuard<'_, (u64, Option<Error>)> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn bytes(&self) -> u64 {
        self.state().0
    }

    fn take_error(&self) -> Option<Error> {
        self.state().1.take()
    }

    /// Counts bytes against the limit.
    fn count(&self, bytes: usize) -> Result<()> {
        self.job.charge(Resource::OutputBytes, bytes)?;
        self.state().0 += bytes as u64;
        Ok(())
    }

    /// Keeps an error for the end, and makes one of another kind that says the same.
    fn keep<E>(&self, result: Result<()>, other: fn(String) -> E) -> std::result::Result<(), E> {
        result.map_err(|error| {
            let message = error.to_string();
            self.state().1.get_or_insert(error);
            other(message)
        })
    }
}

/// The output of a format with one document for all pages
enum Single<'t> {
    Writer(&'t mut (dyn Write + Send)),
    Files(Files),
}

impl<'t> Single<'t> {
    fn new(target: Target<'t>, format: Format) -> Result<Self> {
        match target {
            Target::Writer(writer) => Ok(Self::Writer(writer)),
            Target::File(path) => Files::single(&path).map(Self::Files),
            Target::Pages(_) => Err(Error::options(format!(
                "{} has one document for all pages, not one for each",
                format.name()
            ))),
        }
    }

    fn write(&mut self, data: &[u8]) -> Result<()> {
        match self {
            Self::Writer(writer) => writer
                .write_all(data)
                .or_error(ErrorKind::Io, || "Failed to write the output".into()),
            Self::Files(files) => files.append(data),
        }
    }

    fn finish(self) -> Result<Option<Files>> {
        match self {
            Self::Writer(writer) => {
                let written = writer.flush();
                written.or_error(ErrorKind::Io, || "Failed to write the output".into())?;
                Ok(None)
            }
            Self::Files(files) => Ok(Some(files)),
        }
    }
}

/// Counts the bytes on their way to the output.
struct Counted<'c, 't> {
    to: &'c mut Single<'t>,
    tally: &'c Tally<'c>,
}

impl<'c, 't> Counted<'c, 't> {
    fn new(to: &'c mut Single<'t>, tally: &'c Tally<'c>) -> Self {
        Self { to, tally }
    }
}

impl Write for Counted<'_, '_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.write_all(data).map(|()| data.len())
    }

    fn write_all(&mut self, data: &[u8]) -> io::Result<()> {
        let counted = self.tally.count(data.len());
        let result = counted.and_then(|()| self.to.write(data));
        self.tally.keep(result, io::Error::other)
    }

    /// The end is [`Single::finish`].
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The output of a format with one document for each page
struct Pages<'t, 'c> {
    to: PagesTo<'t>,
    count: usize,
    tally: &'c Tally<'c>,
}

enum PagesTo<'t> {
    Files(Files),
    Receiver(&'t mut PageReceiver<'t>),
    /// A writer can take one page, which has to be the only one.
    #[cfg(feature = "raster")]
    Writer(&'t mut (dyn Write + Send), Vec<u8>),
}

impl<'t, 'c> Pages<'t, 'c> {
    fn new(target: Target<'t>, tally: &'c Tally<'c>) -> Result<Self> {
        Ok(Self {
            to: match target {
                Target::File(path) => PagesTo::Files(Files::new(&path)?),
                Target::Pages(receiver) => PagesTo::Receiver(receiver),
                #[cfg(feature = "raster")]
                Target::Writer(writer) => PagesTo::Writer(writer, Vec::new()),
                // SVG for a writer is one document.
                #[cfg(not(feature = "raster"))]
                Target::Writer(_) => return Err(Error::options("a writer cannot take pages")),
            },
            count: 0,
            tally,
        })
    }

    fn add(&mut self, page: Vec<u8>) -> fop_types::Result<()> {
        let result = self.write(page);
        self.tally.keep(result, FopError::Generic)
    }

    fn write(&mut self, page: Vec<u8>) -> Result<()> {
        self.tally.count(page.len())?;
        self.count += 1;
        match &mut self.to {
            PagesTo::Files(files) => {
                self.tally.job.refuse_source(&files.next_path())?;
                files.write(&page)
            }
            PagesTo::Receiver(receiver) => {
                let number = self.count;
                let failed = || format!("Failed to write page {number}");
                receiver(number, page).or_error(ErrorKind::Io, failed)
            }
            #[cfg(feature = "raster")]
            PagesTo::Writer(_, first) => {
                if self.count == 1 {
                    *first = page;
                }
                Ok(())
            }
        }
    }

    fn files(self) -> Option<Files> {
        match self.to {
            PagesTo::Files(files) => Some(files),
            _ => None,
        }
    }

    #[cfg(feature = "raster")]
    fn finish(self, pages: usize, format: Format) -> Result<Option<Files>> {
        let PagesTo::Writer(writer, page) = self.to else {
            return Ok(self.files());
        };
        if pages > 1 {
            return Err(Error::new(
                ErrorKind::Conversion,
                format!(
                    "The document has {pages} pages, but {} can hold only one; \
                     ask for a file or a function for each page",
                    format.name()
                ),
            ));
        }
        let mut to = Single::Writer(writer);
        to.write(&page)?;
        to.finish()
    }
}

/// What is known of the pages that have gone to the renderer
#[derive(Default)]
struct Meter {
    pages: usize,
    areas: usize,
    time: Duration,
    /// Whether the renderer has failed, and not the layout
    has_failed: bool,
}

/// `None` where the standard library has no clock
fn now() -> Option<Instant> {
    (!cfg!(all(target_family = "wasm", target_os = "unknown"))).then(Instant::now)
}

impl Meter {
    fn time<T, E>(
        &mut self,
        work: impl FnOnce() -> std::result::Result<T, E>,
    ) -> std::result::Result<T, E> {
        let start = now();
        let result = work();
        self.time += start.map_or(Duration::ZERO, |start| start.elapsed());
        self.has_failed |= result.is_err();
        result
    }

    fn explain(
        &self,
        result: fop_types::Result<()>,
        failed: impl FnOnce() -> String,
    ) -> Result<()> {
        let message = || {
            if self.has_failed {
                failed()
            } else {
                "Failed to process layout".into()
            }
        };
        result.map_err(|error| Error::from_fop(ErrorKind::Conversion, message, error))
    }
}

/// Counts the pages on their way to a renderer.
struct Metered<'m, S: ?Sized> {
    sink: &'m mut S,
    meter: &'m mut Meter,
}

impl<S: PageSink + ?Sized> PageSink for Metered<'_, S> {
    fn page(&mut self, page: PageArea) -> fop_types::Result<()> {
        self.meter.pages += 1;
        self.meter.areas += page.nodes.len();
        self.meter.time(|| self.sink.page(page))
    }

    fn late(&mut self, page: u32, place: u32, nodes: Vec<PageNode>) -> fop_types::Result<()> {
        self.meter.areas += nodes.len();
        self.meter.time(|| self.sink.late(page, place, nodes))
    }
}

/// The settings of the options, added to those of the document
fn settings_of(options: &PdfSettings, mut document: PdfDocument, job: &Job) -> Result<PdfDocument> {
    if let Some(version) = options.version {
        document.version = version.name().to_string();
        let needed = options.encryption.as_ref().map(|encryption| {
            let (major, minor) = encryption.algorithm.required_version();
            format!("{major}.{minor}")
        });
        if let Some(needed) = needed.filter(|needed| needed.as_str() > version.name()) {
            let place = options.version_origin;
            let origin = match place {
                SettingOrigin::Configuration => "configuration",
                SettingOrigin::Options => "options",
            };
            let message = format!(
                "The encryption needs PDF {needed}, so the version {version}{place} is ignored"
            );
            let event = Event::new(events::VERSION_IGNORED, Severity::Warning, message);
            job.report(
                event
                    .with_param("needed", needed)
                    .with_param("given", version.name())
                    .with_param("origin", origin),
            )?;
        }
    }
    add_information(options, &mut document, job)?;
    document.info.produced_at = options.produced_at;
    if let Some(compliance) = options.compliance {
        document.set_compliance(compliance).map_err(|error| {
            let message = || "Failed to apply the PDF compliance mode".to_string();
            Error::from_fop(ErrorKind::Conversion, message, error)
        })?;
        info!("PDF compliance mode: {compliance:?}");
    }
    document.accessible = options.is_tagged;
    document.transparent_images = options.transparent_images;
    if let Some(encryption) = &options.encryption {
        document.encrypt(encryption.clone()).map_err(|error| {
            let message = || "Failed to encrypt PDF".to_string();
            Error::from_fop(ErrorKind::Conversion, message, error)
        })?;
    }
    document.compress = options.compress;
    Ok(document)
}

/// What the document says about itself wins over the options, as in Apache FOP.
fn add_information(options: &PdfSettings, document: &mut PdfDocument, job: &Job) -> Result<()> {
    let given = &options.information;
    let info = &mut document.info;
    for (name, value, own) in [
        ("title", &given.title, &mut info.title),
        ("author", &given.author, &mut info.author),
        ("subject", &given.subject, &mut info.subject),
        ("keywords", &given.keywords, &mut info.keywords),
    ] {
        let Some(value) = value else { continue };
        let Some(own) = own else {
            *own = Some(value.clone());
            continue;
        };
        let message =
            format!("The option {name} is ignored, because the document defines it as '{own}'");
        let event = Event::new(events::INFORMATION_IGNORED, Severity::Warning, message);
        job.report(
            event
                .with_param("name", name)
                .with_param("value", own.as_str()),
        )?;
    }
    Ok(())
}
