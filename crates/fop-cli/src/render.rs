//! From the area tree to the bytes of the output files.

use fop_context::{Event, Severity};
use fop_core::{FoTree, FopError};
use fop_fonts::{FontPolicy, FontSet, FontSetBuilder, FontSource, Origin, StandardFonts};
use fop_layout::{AreaTree, AreaType};
use fop_render::pdf::compliance::extract_dc_fields;
use fop_render::{
    Conversion, Engine, ParallelRenderer, PdfDocument, PdfRenderer, PsRenderer, RasterFormat,
    RasterRenderer, SvgRenderer, TextRenderer,
};
use fop_resources::ImageStoreOptions;
use log::{info, warn};
use std::path::Path;
use std::sync::Arc;

use crate::config;
use crate::error::{CliError, CliResult, ErrorContext, ErrorKind};
use crate::job::{Job, Metadata, OutputFormat, PdfOptions};
use crate::session::Session;

/// Default resolution of PNG and JPEG output.
const DEFAULT_DPI: u32 = 96;

/// Render a document and give the content of every file to be written to `each`: one
/// per page for SVG, PNG and JPEG, as in Apache FOP, and a single one for all other
/// formats. The images come one after the other, so that only one of them has to be in
/// memory.
///
/// `conversion` is the one that the document was laid out with, see [`conversion`].
///
/// SVG for stdout, which can hold only one document, has the pages below each
/// other.
pub fn render(
    job: &Job,
    format: OutputFormat,
    fo_tree: &FoTree,
    area_tree: &AreaTree,
    conversion: &Conversion,
    each: &mut dyn FnMut(Vec<u8>) -> CliResult<()>,
) -> CliResult<()> {
    if page_count(area_tree) == 0 {
        return Err(CliError::conversion("The document has no pages"));
    }
    let failed = || format!("Failed to render {}", format.name());
    let mut raster = |raster_format| {
        let renderer =
            RasterRenderer::new(job.dpi.unwrap_or(DEFAULT_DPI)).with_conversion(conversion);
        // An error of `each` is no failure of the renderer, which only passes it on.
        let mut stopped = None;
        let result = renderer.render_pages(area_tree, raster_format, |_, file| {
            each(file).map_err(|error| {
                let message = error.message();
                stopped = Some(error);
                FopError::Generic(message)
            })
        });
        match stopped {
            Some(error) => Err(error),
            None => result.or_error(ErrorKind::Conversion, failed),
        }
    };
    let text = |result: fop_render::Result<String>| {
        result
            .map(String::into_bytes)
            .or_error(ErrorKind::Conversion, failed)
    };
    let svg = || SvgRenderer::for_conversion(conversion);
    let single = match format {
        OutputFormat::Svg if job.writes_to_stdout() => text(svg().render_to_svg(area_tree)),
        OutputFormat::Svg => {
            let pages = svg().render_to_svg_pages(area_tree);
            let pages = pages.or_error(ErrorKind::Conversion, failed)?;
            return pages
                .into_iter()
                .try_for_each(|page| each(page.into_bytes()));
        }
        OutputFormat::PostScript => {
            text(PsRenderer::for_conversion(conversion).render_to_ps(area_tree))
        }
        OutputFormat::Text => text(TextRenderer::new().render_to_text(area_tree)),
        OutputFormat::Png => return raster(RasterFormat::Png),
        OutputFormat::Jpeg => {
            return raster(RasterFormat::Jpeg {
                quality: job.jpeg_quality,
            })
        }
        OutputFormat::Pdf => pdf(&job.pdf, fo_tree, area_tree, conversion),
    };
    each(single?)
}

pub fn page_count(area_tree: &AreaTree) -> usize {
    area_tree
        .iter()
        .filter(|(_, node)| matches!(node.area.area_type, AreaType::Page))
        .count()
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
    let is_pdfa = is_pdf && job.pdf.compliance.is_some_and(|mode| mode.requires_pdfa());
    let policy = FontPolicy {
        // SVG names its fonts, and an image shows only their shapes.
        need_embedding: is_pdf || format == OutputFormat::PostScript,
        standard_fonts: if is_pdfa {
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
        .with_image_options(images);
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

fn pdf(
    options: &PdfOptions,
    fo_tree: &FoTree,
    area_tree: &AreaTree,
    conversion: &Conversion,
) -> CliResult<Vec<u8>> {
    let renderer = PdfRenderer::for_conversion(conversion);
    let mut document = if options.jobs == 1 {
        renderer.render_with_fo(area_tree, fo_tree)
    } else {
        render_in_parallel(options.jobs, conversion, fo_tree, area_tree)
    }
    .or_error(ErrorKind::Conversion, || "Failed to render PDF".to_string())?;

    if let Some(version) = &options.version {
        document.version.clone_from(version);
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
    if let Some(encryption) = &options.encryption {
        encryption.apply(&mut document)?;
    }
    document.compress = options.compress;
    let pdf = document
        .to_bytes()
        .or_error(ErrorKind::Conversion, || "Failed to write PDF".to_string())?;
    if let Some(version) = &options.version {
        let written = pdf.get(5..8).map(String::from_utf8_lossy);
        if let Some(written) = written.filter(|written| written != version) {
            warn!("The encryption needs PDF {written}, so --pdf-version {version} is ignored");
        }
    }
    Ok(pdf)
}

/// The parallel renderer knows only the area tree. Bookmarks, language and XMP
/// metadata come from the FO tree, so they are taken from the normal renderer,
/// which is given no pages to render.
fn render_in_parallel(
    jobs: usize,
    conversion: &Conversion,
    fo_tree: &FoTree,
    area_tree: &AreaTree,
) -> fop_render::Result<PdfDocument> {
    let renderer = ParallelRenderer::new(jobs).with_conversion(conversion);
    info!("Rendering with {} threads", renderer.effective_threads());
    let mut document = renderer.render(area_tree)?;
    let from_fo = PdfRenderer::new().render_with_fo(&AreaTree::new(), fo_tree)?;
    document.info = from_fo.info;
    document.outline = from_fo.outline;
    document.xmp_metadata = from_fo.xmp_metadata;
    Ok(document)
}

/// Metadata in the document takes precedence over the command line, as in
/// Apache FOP.
fn apply_metadata(document: &mut PdfDocument, metadata: &Metadata) {
    let own = document
        .xmp_metadata
        .as_deref()
        .map(extract_dc_fields)
        .unwrap_or_default();
    let info = &mut document.info;
    for (option, value, own, target) in [
        ("--title", &metadata.title, own.title, &mut info.title),
        ("--author", &metadata.author, own.creator, &mut info.author),
        (
            "--subject",
            &metadata.subject,
            own.description,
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
