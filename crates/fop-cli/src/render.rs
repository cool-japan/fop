//! From the area tree to the bytes of the output files.

use fop_core::FoArena;
use fop_layout::{AreaTree, AreaType};
use fop_render::pdf::compliance::extract_dc_fields;
use fop_render::{
    FontConfig, ParallelRenderer, PdfDocument, PdfRenderer, PsRenderer, RasterFormat,
    RasterRenderer, SvgRenderer, TextRenderer,
};
use log::{info, warn};
use std::path::Path;

use crate::error::{CliError, CliResult, ErrorContext, ErrorKind};
use crate::job::{Job, Metadata, OutputFormat, PdfOptions};

/// Default resolution of PNG and JPEG output.
const DEFAULT_DPI: u32 = 96;

/// Render a document. The result has one element for every file to be written:
/// one per page for SVG, PNG and JPEG, as in Apache FOP, and a single one for all
/// other formats; it is never empty.
///
/// SVG for stdout, which can hold only one document, has the pages below each
/// other.
pub fn render(
    job: &Job,
    format: OutputFormat,
    fo_tree: &FoArena,
    area_tree: &AreaTree,
) -> CliResult<Vec<Vec<u8>>> {
    if page_count(area_tree) == 0 {
        return Err(CliError::conversion("The document has no pages"));
    }
    let failed = || format!("Failed to render {}", format.name());
    let raster = |raster_format| {
        RasterRenderer::new(job.dpi.unwrap_or(DEFAULT_DPI))
            .render_to_raster(area_tree, raster_format)
            .or_error(ErrorKind::Conversion, failed)
    };
    let single = |result: fop_render::Result<String>| {
        result
            .map(|text| vec![text.into_bytes()])
            .or_error(ErrorKind::Conversion, failed)
    };
    match format {
        OutputFormat::Svg if job.writes_to_stdout() => {
            single(SvgRenderer::new().render_to_svg(area_tree))
        }
        OutputFormat::Svg => SvgRenderer::new()
            .render_to_svg_pages(area_tree)
            .map(|pages| pages.into_iter().map(String::into_bytes).collect())
            .or_error(ErrorKind::Conversion, failed),
        OutputFormat::PostScript => single(PsRenderer::new().render_to_ps(area_tree)),
        OutputFormat::Text => single(TextRenderer::new().render_to_text(area_tree)),
        OutputFormat::Png => raster(RasterFormat::Png),
        OutputFormat::Jpeg => raster(RasterFormat::Jpeg {
            quality: job.jpeg_quality,
        }),
        OutputFormat::Pdf => Ok(vec![pdf(&job.pdf, fo_tree, area_tree)?]),
    }
}

pub fn page_count(area_tree: &AreaTree) -> usize {
    area_tree
        .iter()
        .filter(|(_, node)| matches!(node.area.area_type, AreaType::Page))
        .count()
}

fn pdf(options: &PdfOptions, fo_tree: &FoArena, area_tree: &AreaTree) -> CliResult<Vec<u8>> {
    let fonts = options
        .font_dir
        .as_deref()
        .map_or_else(FontConfig::new, fonts);
    let mut document = if options.jobs == 1 {
        PdfRenderer::new()
            .with_font_config(fonts)
            .render_with_fo(area_tree, fo_tree)
    } else {
        render_in_parallel(options.jobs, fonts, fo_tree, area_tree)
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

fn fonts(directory: &Path) -> FontConfig {
    let mut fonts = FontConfig::new();
    fonts.add_directory(directory);
    if fonts.is_empty() {
        warn!(
            "There are no TrueType or OpenType fonts in {}",
            directory.display()
        );
    }
    fonts
}

/// The parallel renderer knows only the area tree. Bookmarks, language and XMP
/// metadata come from the FO tree, so they are taken from the normal renderer,
/// which is given no pages to render.
fn render_in_parallel(
    jobs: usize,
    fonts: FontConfig,
    fo_tree: &FoArena,
    area_tree: &AreaTree,
) -> fop_render::Result<PdfDocument> {
    let renderer = ParallelRenderer::new(jobs).with_font_config(fonts);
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
