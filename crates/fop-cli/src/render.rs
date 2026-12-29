//! From the FO tree to the bytes of the output, page by page.

use fop_context::{Event, Severity};
use fop_core::{FoTree, FopError};
use fop_fonts::{FontPolicy, FontSet, FontSetBuilder, FontSource, Origin, StandardFonts};
use fop_layout::area::{PageArea, PageNode, PageSink};
use fop_render::{
    Conversion, Engine, OutputFile, PdfDocument, PdfRenderer, PsRenderer, RasterFormat,
    RasterRenderer, SvgDocument, SvgPage, SvgRenderer, TextRenderer,
};
use fop_resources::ImageStoreOptions;
use log::{info, warn};
use std::io::Write;
use std::num::NonZero;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::config;
use crate::encryption::Encryption;
use crate::error::{CliError, CliResult, ErrorContext, ErrorKind};
use crate::job::{Job, Metadata, Output, OutputFormat, PdfOptions};
use crate::output::{self, Destination, Finished, Staging, Tally, Writer};
use crate::session::Session;

/// Default resolution of PNG and JPEG output.
const DEFAULT_DPI: u32 = 96;

/// A document that is laid out and written
pub struct Made {
    pub finished: Finished,
    pub pages: usize,
    pub areas: usize,
    /// The time that the renderer needed, out of the time for all
    pub render: Duration,
    /// Size of the output
    pub bytes: u64,
}

/// Lay out a document and write each page as soon as it is finished: SVG, PNG and JPEG to a
/// file per page, as in Apache FOP, and all other formats to a single one. Nothing has its
/// final name yet.
///
/// SVG for stdout, which can hold only one document, has the pages below each other. PNG and
/// JPEG are possible there for one page only.
pub fn convert(
    job: &Job,
    output: &Output,
    fo_tree: &FoTree,
    conversion: &Conversion,
    file: Option<OutputFile>,
    session: &Session,
) -> CliResult<Made> {
    let tally = Tally::new(session);
    let mut meter = Meter::default();
    let finished = make((job, output, fo_tree, conversion), file, &tally, &mut meter);
    let finished = match (tally.take_error(), finished) {
        // The renderer passes on what the output says, but only the text of it.
        (Some(error), _) => Err(error),
        (None, finished) => session.finish(finished),
    }?;
    if meter.pages == 0 {
        return Err(CliError::conversion("The document has no pages"));
    }
    Ok(Made {
        finished,
        pages: meter.pages,
        areas: meter.areas,
        render: meter.time,
        bytes: tally.bytes(),
    })
}

type Task<'t> = (&'t Job, &'t Output, &'t FoTree, &'t Conversion);

fn make(
    (job, output, fo_tree, conversion): Task<'_>,
    file: Option<OutputFile>,
    tally: &Tally<'_>,
    meter: &mut Meter,
) -> CliResult<Finished> {
    let format = output.format;
    let failed = || format!("Failed to render {}", format.name());
    let target = output.target.file().zip(file);
    let lay_out = |sink: &mut dyn PageSink, meter: &mut Meter| {
        let result = conversion.lay_out(fo_tree, &mut Metered { sink, meter });
        meter.explain(result, failed)
    };
    // One document for all pages
    let writer = |target, held| {
        let to = match target {
            Some((path, file)) => {
                let path: &Path = path;
                Destination::File(path.to_path_buf(), output::create(path, file)?)
            }
            None if held => Destination::Memory,
            None => Destination::Stdout,
        };
        Ok(Writer::new(tally, to))
    };
    let kind = ErrorKind::Conversion;
    match format {
        OutputFormat::Pdf => {
            // Whether it may be written at all is known at the end.
            let is_checked = job.pdf.validate.is_some() || job.pdf.render_verify;
            let writer = writer(target, is_checked || job.pdf.compliance.is_some())?;
            let renderer = PdfRenderer::for_conversion(conversion);
            let settings = settings(&job.pdf, renderer.document(fo_tree))?;
            let mut sink = renderer
                .stream(settings, fo_tree, writer)
                .or_error(kind, failed)?;
            if threads(job.pdf.jobs) > 1 {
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
            meter
                .time(|| sink.finish())
                .or_error(kind, failed)?
                .finish()
        }
        OutputFormat::PostScript => {
            let renderer = PsRenderer::for_conversion(conversion);
            let mut sink = renderer
                .stream(fo_tree, writer(target, false)?)
                .or_error(kind, failed)?;
            lay_out(&mut sink, meter)?;
            meter
                .time(|| sink.finish())
                .or_error(kind, failed)?
                .finish()
        }
        OutputFormat::Text => {
            let writer = writer(target, false)?;
            let mut sink = TextRenderer::new().stream(fo_tree, conversion, writer);
            lay_out(&mut sink, meter)?;
            meter
                .time(|| sink.finish())
                .or_error(kind, failed)?
                .finish()
        }
        OutputFormat::Svg => {
            let renderer = SvgRenderer::for_conversion(conversion);
            if let Some(target) = target {
                let mut pages = PageFiles::new(target, tally);
                let mut sink = renderer.stream(fo_tree, |_, page: SvgPage| {
                    pages.add(page.to_document().as_bytes())
                });
                lay_out(&mut sink, meter)?;
                sink.finish().or_error(kind, failed)?;
                return Ok(Finished::Files(pages.staging));
            }
            let mut document = SvgDocument::new();
            let mut sink = renderer.stream(fo_tree, |_, page| {
                document.add_page(page);
                Ok(())
            });
            lay_out(&mut sink, meter)?;
            sink.finish().or_error(kind, failed)?;
            let mut writer = writer(None, false)?;
            let written = meter.time(|| write!(writer, "{document}"));
            written.or_error(ErrorKind::Io, failed)?;
            writer.finish()
        }
        OutputFormat::Png | OutputFormat::Jpeg => {
            let raster = match format {
                OutputFormat::Png => RasterFormat::Png,
                _ => RasterFormat::Jpeg {
                    quality: job.jpeg_quality,
                },
            };
            let renderer = RasterRenderer::new(job.dpi.unwrap_or(DEFAULT_DPI));
            let renderer = renderer.with_conversion(conversion);
            if let Some(target) = target {
                let mut pages = PageFiles::new(target, tally);
                let mut sink = renderer.stream(fo_tree, raster, |_, page| pages.add(&page));
                lay_out(&mut sink, meter)?;
                sink.finish().or_error(kind, failed)?;
                return Ok(Finished::Files(pages.staging));
            }
            let mut first = None;
            let mut sink = renderer.stream(fo_tree, raster, |_, page| {
                tally.keep(tally.count(page.len()), FopError::Generic)?;
                first.get_or_insert(page);
                Ok(())
            });
            lay_out(&mut sink, meter)?;
            sink.finish().or_error(kind, failed)?;
            if meter.pages > 1 {
                return Err(CliError::conversion(format!(
                    "The document has {} pages, but {} output on stdout can hold only one; \
                     write to a file instead",
                    meter.pages,
                    format.name()
                )));
            }
            Ok(Finished::Held(first.unwrap_or_default()))
        }
    }
}

fn threads(jobs: usize) -> usize {
    match jobs {
        0 => std::thread::available_parallelism().map_or(1, NonZero::get),
        _ => jobs,
    }
}

/// The files of a document with one for each page
struct PageFiles<'t, 's> {
    path: &'t Path,
    /// The one that was looked at before the conversion
    first: Option<OutputFile>,
    staging: Staging,
    tally: &'t Tally<'s>,
}

impl<'t, 's> PageFiles<'t, 's> {
    fn new((path, first): (&'t Path, OutputFile), tally: &'t Tally<'s>) -> Self {
        Self {
            path,
            first: Some(first),
            staging: Staging::default(),
            tally,
        }
    }

    fn add(&mut self, page: &[u8]) -> fop_render::Result<()> {
        let result = self.write(page);
        self.tally.keep(result, FopError::Generic)
    }

    fn write(&mut self, page: &[u8]) -> CliResult<()> {
        self.tally.count(page.len())?;
        let path = output::page_file_name(self.path, self.staging.len() + 1);
        let file = match self.first.take() {
            Some(file) => file,
            None => output::output_file(&path)?,
        };
        self.staging.write(&path, file, page)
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

impl Meter {
    fn time<T, E>(&mut self, work: impl FnOnce() -> Result<T, E>) -> Result<T, E> {
        let start = Instant::now();
        let result = work();
        self.time += start.elapsed();
        self.has_failed |= result.is_err();
        result
    }

    fn explain(
        &self,
        result: fop_render::Result<()>,
        failed: impl FnOnce() -> String,
    ) -> CliResult<()> {
        result.or_error(ErrorKind::Conversion, || {
            if self.has_failed {
                failed()
            } else {
                "Failed to process layout".into()
            }
        })
    }
}

/// Counts the pages on their way to a renderer.
struct Metered<'m, S: ?Sized> {
    sink: &'m mut S,
    meter: &'m mut Meter,
}

impl<S: PageSink + ?Sized> PageSink for Metered<'_, S> {
    fn page(&mut self, page: PageArea) -> fop_render::Result<()> {
        self.meter.pages += 1;
        self.meter.areas += page.nodes.len();
        self.meter.time(|| self.sink.page(page))
    }

    fn late(&mut self, page: u32, place: u32, nodes: Vec<PageNode>) -> fop_render::Result<()> {
        self.meter.areas += nodes.len();
        self.meter.time(|| self.sink.late(page, place, nodes))
    }
}

/// The services for layout and renderer: the fonts of the options and of the system,
/// which are used for measuring and painting alike, and the resources that the
/// document may load.
pub fn conversion(job: &Job, format: OutputFormat, session: &Session) -> CliResult<Conversion> {
    // Plain text has no fonts.
    let fonts = if format == OutputFormat::Text {
        FontSet::standard_only()
    } else {
        fonts(job, session)?
    };
    let is_pdf = format == OutputFormat::Pdf;
    // PDF/A and PDF/UA need all fonts in the file.
    let is_standard = is_pdf && job.pdf.compliance.is_some();
    let policy = FontPolicy {
        // SVG names its fonts, and an image shows only their shapes.
        need_embedding: is_pdf || format == OutputFormat::PostScript,
        standard_fonts: if is_standard {
            StandardFonts::MustEmbed
        } else {
            StandardFonts::ByName
        },
    };
    let mut images = ImageStoreOptions::default();
    if let Some(dpi) = job.resources.source_resolution {
        images = images.with_default_dpi(dpi);
    }
    let engine = Engine::new(fonts)
        .with_resolver(Arc::new(job.resources.resolver.clone()))
        .with_image_options(images)
        .with_patterns(job.resources.patterns.clone());
    let base = job.resources.base.clone();
    Ok(engine.conversion_of(session.context.clone(), policy, base))
}

fn fonts(job: &Job, session: &Session) -> CliResult<Arc<FontSet>> {
    let mut fonts = FontSetBuilder::new().system_fonts(job.fonts.system);
    for file in &job.fonts.files {
        fonts = fonts.add_file(file);
    }
    for font in &job.fonts.configured.files {
        if font.triplets.is_empty() {
            fonts = fonts.add_file(&font.path);
            continue;
        }
        let index = match &font.sub_font {
            Some(name) => index_in_collection(&font.path, name, job.fonts.is_strict, session)?,
            None => 0,
        };
        for triplet in &font.triplets {
            let source = FontSource::File(font.path.clone());
            fonts = fonts.map_face(triplet.clone(), source, index);
        }
    }
    for directory in &job.fonts.directories {
        fonts = fonts.add_directory(directory, true);
    }
    for (directory, recursive) in &job.fonts.configured.directories {
        fonts = fonts.add_directory(directory, *recursive);
    }
    for (family, target) in &job.fonts.substitutions {
        fonts = fonts.alias(family, target);
    }
    let fonts = fonts
        .build(&session.context)
        .or_error(ErrorKind::Conversion, || "Failed to read the fonts".into())?;
    let is_own = |origin| origin == Origin::Directory;
    if !job.fonts.directories.is_empty() && !fonts.faces().any(|(_, face)| is_own(face.origin)) {
        let directories = job.fonts.directories.iter();
        let directories: Vec<_> = directories.map(|d| d.display().to_string()).collect();
        warn!(
            "There are no TrueType or OpenType fonts in {}",
            directories.join(", ")
        );
    }
    Ok(fonts)
}

/// The position of the font with this name in a collection
fn index_in_collection(
    path: &Path,
    name: &str,
    is_strict: bool,
    session: &Session,
) -> CliResult<u32> {
    // Problems with the file are reported when it is added.
    let fonts = FontSetBuilder::new()
        .add_file(path)
        .build(&session.context.without_events())
        .or_error(ErrorKind::Conversion, || "Failed to read the fonts".into())?;
    let is_name = |given: &str| given.eq_ignore_ascii_case(name);
    let found = fonts.faces().map(|(_, face)| face).find(|face| {
        let names = face.full_names.iter().chain(&face.families);
        face.origin == Origin::Explicit && names.into_iter().any(|given| is_name(given))
    });
    if let Some(face) = found {
        return Ok(face.index);
    }
    let message = format!("configuration: there is no font '{name}' in the file");
    if is_strict {
        return Err(CliError::usage(format!("{message} {}", path.display())));
    }
    session.report_findings(&[Event::new(
        config::NO_EFFECT,
        Severity::Warning,
        format!("{message}; the first one is used"),
    )
    .with_param("sub-font", name)
    .with_param("path", path.display().to_string())])?;
    Ok(0)
}

/// The settings of the options, added to those of the document
fn settings(options: &PdfOptions, mut document: PdfDocument) -> CliResult<PdfDocument> {
    if let Some(version) = &options.version {
        document.version.clone_from(version);
        let needed = options
            .encryption
            .as_ref()
            .map(Encryption::required_version);
        if let Some(needed) = needed.filter(|needed| needed > version) {
            warn!("The encryption needs PDF {needed}, so --pdf-version {version} is ignored");
        }
    }
    apply_metadata(&mut document, &options.metadata);
    if let Some(compliance) = options.compliance {
        document
            .set_compliance(compliance)
            .or_error(ErrorKind::Conversion, || {
                "Failed to apply the PDF compliance mode".to_string()
            })?;
        info!("PDF compliance mode: {compliance:?}");
    }
    document.accessible = options.is_accessible;
    document.transparent_images = options.transparent_images;
    if let Some(encryption) = &options.encryption {
        encryption.apply(&mut document)?;
    }
    document.compress = options.compress;
    Ok(document)
}

/// Metadata in the document takes precedence over the command line, as in
/// Apache FOP.
fn apply_metadata(document: &mut PdfDocument, metadata: &Metadata) {
    let own = document.info.clone();
    let info = &mut document.info;
    for (option, value, own, target) in [
        ("--title", &metadata.title, own.title, &mut info.title),
        ("--author", &metadata.author, own.author, &mut info.author),
        (
            "--subject",
            &metadata.subject,
            own.subject,
            &mut info.subject,
        ),
        (
            "--keywords",
            &metadata.keywords,
            own.keywords,
            &mut info.keywords,
        ),
    ] {
        let Some(value) = value else { continue };
        if let Some(own) = own {
            warn!("{option} is ignored, because the document defines it as '{own}'");
            continue;
        }
        *target = Some(value.clone());
    }
}
