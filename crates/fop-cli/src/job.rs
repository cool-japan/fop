//! From command-line arguments to a checked description of the work to do.

use fop_context::Event;
use fop_core::Length;
use fop_render::{PdfCompliance, PdfPermissions, TransparentImages};
use fop_resources::Uri;
use log::warn;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};

use crate::cli::Cli;
use crate::config::Config;
use crate::encryption::{Encryption, EncryptionOptions};
use crate::error::{CliError, CliResult, ErrorContext, ErrorKind};
use crate::settings::{pattern_files, ControlOptions, FontOptions, ResourceOptions};

/// Output formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputFormat {
    Pdf,
    PostScript,
    Text,
    Svg,
    Png,
    Jpeg,
}

impl OutputFormat {
    pub fn name(self) -> &'static str {
        match self {
            Self::Pdf => "PDF",
            Self::PostScript => "PostScript",
            Self::Text => "text",
            Self::Svg => "SVG",
            Self::Png => "PNG",
            Self::Jpeg => "JPEG",
        }
    }

    pub fn is_raster(self) -> bool {
        matches!(self, Self::Png | Self::Jpeg)
    }

    /// These formats hold one page; the other pages get files of their own.
    pub fn has_a_file_per_page(self) -> bool {
        self.is_raster() || self == Self::Svg
    }

    fn from_mime(mime: &str) -> CliResult<Self> {
        match mime.to_ascii_lowercase().as_str() {
            "application/pdf" => Ok(Self::Pdf),
            "application/postscript" => Ok(Self::PostScript),
            "text/plain" => Ok(Self::Text),
            "image/svg+xml" => Ok(Self::Svg),
            "image/png" => Ok(Self::Png),
            "image/jpeg" => Ok(Self::Jpeg),
            _ => Err(CliError::usage(format!(
                "Output format '{mime}' is not supported (supported: application/pdf, \
                 application/postscript, image/svg+xml, image/png, image/jpeg, text/plain)"
            ))),
        }
    }

    fn from_file_name(path: &Path) -> CliResult<Self> {
        let extension = path
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase());
        match extension.as_deref() {
            Some("svg") => Ok(Self::Svg),
            Some("png") => Ok(Self::Png),
            Some("jpg" | "jpeg") => Ok(Self::Jpeg),
            Some("ps") => Ok(Self::PostScript),
            Some("txt") => Ok(Self::Text),
            Some("pdf") | None => Ok(Self::Pdf),
            Some(other @ ("pcl" | "tif" | "tiff" | "rtf" | "afp" | "mif")) => {
                Err(CliError::usage(format!(
                    "Output format '{other}' is not supported yet: {}",
                    path.display()
                )))
            }
            Some(other) => {
                warn!("Unknown file name extension '.{other}'; writing PDF");
                Ok(Self::Pdf)
            }
        }
    }
}

/// A file or, for `-`, one of the standard streams.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Location {
    Standard,
    File(PathBuf),
}

impl Location {
    fn new(path: PathBuf) -> Self {
        if path.as_os_str() == "-" {
            Self::Standard
        } else {
            Self::File(path)
        }
    }

    pub fn file(&self) -> Option<&Path> {
        match self {
            Self::Standard => None,
            Self::File(path) => Some(path),
        }
    }
}

/// Where the XSL-FO document comes from.
#[derive(Debug, PartialEq, Eq)]
pub enum Input {
    Fo(Location),
    Xslt {
        xml: Location,
        stylesheet: PathBuf,
        parameters: Vec<(String, String)>,
        /// XML catalogs
        catalogs: Vec<PathBuf>,
    },
}

impl Input {
    pub fn location(&self) -> &Location {
        match self {
            Self::Fo(location) | Self::Xslt { xml: location, .. } => location,
        }
    }

    /// Check that all input files exist.
    pub fn check_files(&self) -> CliResult<()> {
        for path in self.files() {
            if !path.exists() {
                return Err(CliError::io(format!(
                    "Input file does not exist: {}",
                    path.display()
                )));
            }
            if path.is_dir() {
                return Err(CliError::io(format!(
                    "Input path is a directory: {}",
                    path.display()
                )));
            }
        }
        Ok(())
    }

    fn files(&self) -> impl Iterator<Item = &Path> {
        let (stylesheet, catalogs) = match self {
            Self::Fo(_) => (None, [].as_slice()),
            Self::Xslt {
                stylesheet,
                catalogs,
                ..
            } => (Some(stylesheet.as_path()), catalogs.as_slice()),
        };
        let files = self.location().file().into_iter().chain(stylesheet);
        files.chain(catalogs.iter().map(PathBuf::as_path))
    }

    fn is_xslt(&self) -> bool {
        matches!(self, Self::Xslt { .. })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Output {
    pub format: OutputFormat,
    pub target: Location,
}

/// Metadata for documents that do not bring their own.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Metadata {
    pub title: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
    pub keywords: Option<String>,
}

#[derive(Debug)]
pub struct PdfOptions {
    pub version: Option<String>,
    pub metadata: Metadata,
    pub compliance: Option<PdfCompliance>,
    /// Whether the file is tagged in any case
    pub is_accessible: bool,
    pub transparent_images: TransparentImages,
    pub encryption: Option<Encryption>,
    pub compress: bool,
    /// Number of threads; 0 means one per processor.
    pub jobs: usize,
    /// Check the result; the value is the `--strict` flag.
    pub validate: Option<bool>,
    pub render_verify: bool,
}

/// Everything there is to know about a run.
#[derive(Debug)]
pub struct Job {
    pub input: Input,
    /// `None` if the document is only checked, or saved.
    pub output: Option<Output>,
    /// Where to save the XSL-FO document that the stylesheet makes
    pub fo_output: Option<Location>,
    /// The size of pages that have none
    pub page_size: (Option<Length>, Option<Length>),
    /// What the configuration file has without an effect
    pub findings: Vec<Event>,
    pub dpi: Option<u32>,
    pub jpeg_quality: u8,
    pub pdf: PdfOptions,
    pub fonts: FontOptions,
    pub resources: ResourceOptions,
    pub control: ControlOptions,
    pub stats: bool,
    pub json: bool,
}

impl Job {
    pub fn writes_to_stdout(&self) -> bool {
        let targets = self.output.iter().map(|output| &output.target);
        targets
            .chain(&self.fo_output)
            .any(|target| *target == Location::Standard)
    }

    /// Interpret the command line.
    ///
    /// `Cli` is taken apart field by field on purpose: an option that is added
    /// to the grammar but not handled here is an unused variable, which the
    /// compiler reports.
    pub fn new(cli: Cli) -> CliResult<Self> {
        let Cli {
            files,
            fo,
            xml,
            xsl,
            param,
            pdf,
            ps,
            txt,
            svg,
            png,
            jpeg,
            out,
            pcl,
            dpi,
            jpeg_quality,
            title,
            author,
            subject,
            keywords,
            pdf_version,
            pdfa,
            pdfa_transparency,
            pdf_ua,
            accessibility,
            // The default, unless --no-compress comes later or the configuration says so.
            compress,
            no_compress,
            owner_password,
            user_password,
            encryption,
            noprint,
            nocopy,
            noedit,
            noannotations,
            nofillinforms,
            noaccesscontent,
            noassembledoc,
            noprinthq,
            validate_only,
            validate,
            strict,
            render_verify,
            // These four are read in `main` to set up the messages.
            quiet: _,
            verbose: _,
            debug: _,
            no_progress: _,
            stats,
            output_format,
            jobs,
            // Handled in `main`; nothing is converted then.
            show_version: _,
            config,
            noconfig,
            relaxed,
            catalogs,
            foout,
            font_cache,
            flush_font_cache,
            conserve_memory,
            max_memory,
            fail_fast,
            images_dir,
            font_files,
            font_dirs,
            no_system_fonts,
            hyphenation,
            base_uri,
            allow,
            timeout,
            limits,
            strict_limits,
            abort_on,
            severities,
        } = cli;

        reject_unsupported(&[
            (
                noconfig,
                "--noconfig",
                "only the file of --config is ever read, so leave it out",
            ),
            (font_cache.is_some(), "--cache", "there is no font cache"),
            (flush_font_cache, "--flush", "there is no font cache"),
            (
                conserve_memory,
                "--conserve",
                "memory use cannot be influenced",
            ),
            (
                max_memory.is_some(),
                "--max-memory",
                "memory use cannot be limited",
            ),
            (fail_fast, "--fail-fast", "use --abort-on error"),
            (images_dir.is_some(), "--images-dir", "use --base-uri"),
            (pcl.is_some(), "--pcl", "PCL cannot be written"),
        ])?;

        let json = match output_format.as_str() {
            "text" => false,
            "json" => true,
            other => {
                return Err(CliError::usage(format!(
                    "Invalid output format: {other} (supported: text, json)"
                )))
            }
        };

        // --- Input and output ---
        let mut files = files.into_iter();
        let input = input(fo, xml, xsl, param, catalogs, &mut files)?;
        let mut outputs: Vec<(OutputFormat, PathBuf)> = [
            (OutputFormat::Pdf, pdf),
            (OutputFormat::PostScript, ps),
            (OutputFormat::Text, txt),
            (OutputFormat::Svg, svg),
            (OutputFormat::Png, png),
            (OutputFormat::Jpeg, jpeg),
        ]
        .into_iter()
        .filter_map(|(format, path)| path.map(|path| (format, path)))
        .collect();
        if let [mime, path] = out.as_slice() {
            outputs.push((
                OutputFormat::from_mime(&mime.to_string_lossy())?,
                path.into(),
            ));
        }
        for path in files {
            outputs.push((OutputFormat::from_file_name(&path)?, path));
        }
        if outputs.len() > 1 {
            let names: Vec<String> = outputs
                .iter()
                .map(|(format, path)| format!("{} ({})", path.display(), format.name()))
                .collect();
            return Err(CliError::usage(format!(
                "Only one output file is possible, but there are {}: {}",
                names.len(),
                names.join(", ")
            )));
        }
        let output = outputs.pop().map(|(format, path)| Output {
            format,
            target: Location::new(path),
        });
        let fo_output = foout.map(Location::new);
        if fo_output.is_some() && !input.is_xslt() {
            return Err(CliError::usage(
                "--foout saves the result of a stylesheet, so it needs --xml and --xsl",
            ));
        }
        match (output.is_some() || fo_output.is_some(), validate_only) {
            (false, false) => {
                return Err(CliError::usage(
                    "Output file is required unless --validate-only is specified",
                ))
            }
            (true, true) => {
                return Err(CliError::usage(
                    "--validate-only writes no output; remove the output file or the option",
                ))
            }
            _ => {}
        }
        let targets = [output.as_ref().map(|o| &o.target), fo_output.as_ref()];
        if let [Some(first), Some(second)] = targets {
            let is_same = match (first.file(), second.file()) {
                (Some(first), Some(second)) => first == second || same_file(first, second),
                (first, second) => first == second,
            };
            if is_same {
                return Err(CliError::usage(
                    "--foout and the other output have the same target",
                ));
            }
        }
        for target in targets.into_iter().flatten().filter_map(Location::file) {
            let mut sources = input.files().chain(config.as_deref());
            if let Some(source) = sources.find(|source| same_file(source, target)) {
                return Err(CliError::usage(format!(
                    "The output file would overwrite the input file: {}",
                    source.display()
                )));
            }
        }

        // --- Configuration file ---
        // What an option says wins over it.
        let format = output.as_ref().map(|o| o.format);
        let is_plain = format == Some(OutputFormat::Text);
        let configured = match &config {
            Some(path) => Config::read(path, format)?,
            None => Config::default(),
        };

        // --- PDF ---
        let version = match pdf_version {
            Some(version) => Some(check_pdf_version(version)?),
            // The option has a version of its own.
            None if pdfa.is_some() => None,
            None => configured.pdf.version,
        };
        let pdfa_option = pdfa.is_some();
        let pdfa = pdfa.or(configured.pdf.pdfa);
        let pdfa_name = if pdfa_option {
            "--pdfa"
        } else {
            "<pdf-a-mode> in the configuration file"
        };
        if let Some(level) = pdfa {
            let (major, minor) = level.pdf_version();
            let needed = format!("{major}.{minor}");
            if version.as_ref().is_some_and(|version| *version != needed) {
                return Err(CliError::usage(format!(
                    "{pdfa_name} ({}) requires PDF version {needed} ({} §6.1.2)",
                    level.name(),
                    level.standard()
                )));
            }
        }
        let is_ua = pdf_ua || configured.pdf.is_ua;
        if is_ua && pdfa.is_none() && version.as_deref().is_some_and(|v| v != "1.7") {
            let name = if pdf_ua {
                "--pdf-ua"
            } else {
                "<pdf-ua-mode> in the configuration file"
            };
            return Err(CliError::usage(format!(
                "{name} requires PDF version 1.7, on which ISO 14289-1 is based"
            )));
        }
        // Only part 1 does not have transparency.
        let is_part_1 = pdfa.is_some_and(|level| level.part() == 1);
        let transparent_images = match (pdfa_transparency.as_deref(), is_part_1) {
            (None, _) => TransparentImages::default(),
            (Some("flatten"), true) => TransparentImages::Flatten,
            (Some(_), true) => TransparentImages::Refuse,
            (Some(_), _) => return Err(CliError::usage(
                "--pdfa-transparency is for PDF/A-1a and PDF/A-1b only, which have no transparency",
            )),
        };
        let restricted = |option: bool, name: &str| {
            option
                || configured
                    .pdf
                    .restrictions
                    .iter()
                    .any(|given| given == name)
        };
        let noprint = restricted(noprint, "noprint");
        let nocopy = restricted(nocopy, "nocopy");
        let noedit = restricted(noedit, "noedit");
        let noannotations = restricted(noannotations, "noannotations");
        let nofillinforms = restricted(nofillinforms, "nofillinforms");
        let noaccesscontent = restricted(noaccesscontent, "noaccesscontent");
        let noassembledoc = restricted(noassembledoc, "noassembledoc");
        let noprinthq = restricted(noprinthq, "noprinthq");
        let restrictions = [
            noprint,
            nocopy,
            noedit,
            noannotations,
            nofillinforms,
            noaccesscontent,
            noassembledoc,
            noprinthq,
        ];
        let encryption = EncryptionOptions {
            owner_password: owner_password.or(configured.pdf.owner_password),
            user_password: user_password.or(configured.pdf.user_password),
            algorithm: encryption.or(configured.pdf.encryption.map(str::to_string)),
            permissions: PdfPermissions {
                allow_print: !noprint,
                allow_copy: !nocopy,
                allow_modify: !noedit,
                allow_annotations: !noannotations,
                allow_fill_forms: !nofillinforms,
                allow_accessibility: !noaccesscontent,
                allow_assemble: !noassembledoc,
                allow_print_high_quality: !noprinthq,
            },
            restricted: restrictions.contains(&true),
        }
        .into_request()?;
        if let Some(level) = pdfa.filter(|_| encryption.is_some()) {
            return Err(CliError::usage(format!(
                "{pdfa_name} ({}) is incompatible with encryption options \
                 ({} §6.1.3 forbids encryption)",
                level.name(),
                level.standard()
            )));
        }
        if render_verify && encryption.is_some() {
            return Err(CliError::usage(
                "--render-verify is not supported yet for encrypted PDFs: \
                 the built-in PDF reader cannot decrypt them",
            ));
        }
        let metadata = Metadata {
            title,
            author,
            subject,
            keywords,
        };

        // --- Fonts, resources and limits ---
        let is_restricted = !allow.is_empty();
        let has_base = base_uri.is_some();
        let control = ControlOptions::new(
            timeout,
            strict_limits,
            &limits,
            is_plain,
            abort_on,
            &severities,
            configured.strict_validation && !relaxed,
        )?;
        let mut resources = ResourceOptions::new(base_uri, configured.base, allow, &input)?;
        resources.source_resolution = configured.source_resolution;
        resources.patterns = pattern_files(configured.patterns, &hyphenation)?;
        // As in Apache FOP, a configuration of fonts has to ask for those of the system.
        let detects = configured
            .fonts
            .as_ref()
            .is_none_or(|fonts| fonts.auto_detect);
        let mut fonts = FontOptions::new(font_files, font_dirs, detects && !no_system_fonts)?;
        fonts.configured = configured.fonts.unwrap_or_default();
        fonts.is_strict = configured.is_strict;
        fonts.substitutions = configured.substitutions;

        // --- Options without effect on the chosen format ---
        let is_pdf = format == Some(OutputFormat::Pdf);
        // Plain text has no fonts.
        let is_painted = format.is_some_and(|format| format != OutputFormat::Text);
        // The size of a picture counts even where it is not painted.
        let loads = format.is_some() || input.is_xslt();
        let is_raster = format.is_some_and(OutputFormat::is_raster);
        if encryption.is_some() && !is_pdf {
            return Err(CliError::usage(
                "Passwords and restrictions are possible for PDF output only",
            ));
        }
        let ignored: Vec<&str> = [
            (dpi.is_some() && !is_raster && !render_verify, "--dpi"),
            (
                jpeg_quality.is_some() && format != Some(OutputFormat::Jpeg),
                "--jpeg-quality",
            ),
            (metadata.title.is_some() && !is_pdf, "--title"),
            (metadata.author.is_some() && !is_pdf, "--author"),
            (metadata.subject.is_some() && !is_pdf, "--subject"),
            (metadata.keywords.is_some() && !is_pdf, "--keywords"),
            (no_compress && !is_pdf, "--no-compress"),
            (!fonts.files.is_empty() && !is_painted, "--font-file"),
            (!fonts.directories.is_empty() && !is_painted, "--font-dir"),
            (no_system_fonts && !is_painted, "--no-system-fonts"),
            (has_base && !loads, "--base-uri"),
            (is_restricted && !loads, "--allow"),
            (version.is_some() && !is_pdf, "--pdf-version"),
            (pdfa_option && !is_pdf, "--pdfa"),
            (pdf_ua && !is_pdf, "--pdf-ua"),
            (accessibility && !is_pdf, "--accessibility"),
            (
                pdfa_transparency.is_some() && !is_pdf,
                "--pdfa-transparency",
            ),
            (jobs.is_some() && !is_pdf, "--jobs"),
            (validate && !is_pdf, "--validate"),
            (render_verify && !is_pdf, "--render-verify"),
        ]
        .into_iter()
        .filter_map(|(ignored, name)| ignored.then_some(name))
        .collect();
        if !ignored.is_empty() {
            warn!(
                "No effect on {}: {}",
                match format {
                    Some(format) => format!("{} output", format.name()),
                    None if validate_only => "--validate-only".to_string(),
                    None => "--foout".to_string(),
                },
                ignored.join(", ")
            );
        }

        Ok(Self {
            input,
            output,
            fo_output,
            page_size: configured.page_size,
            findings: configured.findings,
            dpi: dpi.or(configured.target_resolution.filter(|_| is_raster)),
            jpeg_quality: jpeg_quality.unwrap_or(85),
            pdf: PdfOptions {
                version,
                metadata,
                compliance: Some(PdfCompliance::new(pdfa, is_ua))
                    .filter(|mode| *mode != PdfCompliance::Standard),
                is_accessible: accessibility || configured.is_accessible,
                transparent_images,
                encryption,
                compress: match (compress, no_compress) {
                    (false, false) => configured.pdf.compress.unwrap_or(true),
                    _ => !no_compress,
                },
                jobs: jobs.unwrap_or(1),
                validate: validate.then_some(strict),
                render_verify,
            },
            fonts,
            resources,
            control,
            stats,
            json,
        })
    }
}

/// Check that the directory of an output file exists.
pub fn check_output_directory(path: &Path) -> CliResult<()> {
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() && !parent.is_dir() => Err(CliError::io(
            format!("Output directory does not exist: {}", parent.display()),
        )),
        _ => Ok(()),
    }
}

/// Fail if any of the options was given, and name all that were.
fn reject_unsupported(options: &[(bool, &str, &str)]) -> CliResult<()> {
    let given: Vec<String> = options
        .iter()
        .filter(|(given, ..)| *given)
        .map(|(_, name, reason)| format!("{name} is not supported yet: {reason}"))
        .collect();
    if given.is_empty() {
        Ok(())
    } else {
        Err(CliError::usage(given.join("\n       ")))
    }
}

fn input(
    fo: Option<PathBuf>,
    xml: Option<PathBuf>,
    xsl: Option<PathBuf>,
    param: Vec<String>,
    catalogs: Vec<OsString>,
    files: &mut impl Iterator<Item = PathBuf>,
) -> CliResult<Input> {
    if let Some(xml) = xml {
        if cfg!(not(feature = "xslt")) {
            return Err(CliError::usage(
                "--xml is not possible: this program was built without XSLT",
            ));
        }
        let stylesheet = xsl.ok_or_else(|| {
            CliError::usage("XSLT stylesheet (--xsl) is required when using XML input (--xml)")
        })?;
        return Ok(Input::Xslt {
            xml: Location::new(xml),
            stylesheet,
            parameters: param
                .chunks_exact(2)
                .map(|pair| (pair[0].clone(), pair[1].clone()))
                .collect(),
            catalogs: catalog_files(catalogs, std::env::var_os("XML_CATALOG_FILES"))?,
        });
    }
    if xsl.is_some() {
        return Err(CliError::usage(
            "XML input (--xml) is required when using an XSLT stylesheet (--xsl)",
        ));
    }
    if !catalogs.is_empty() {
        return Err(CliError::usage(
            "--catalog has no effect without an XSLT stylesheet (--xml and --xsl): \
             it is about the files that a stylesheet and the XML document name",
        ));
    }
    if !param.is_empty() {
        return Err(CliError::usage(
            "--param has no effect without an XSLT stylesheet (--xml and --xsl)",
        ));
    }
    let path = fo.or_else(|| files.next()).ok_or_else(|| {
        CliError::usage("No input file specified; name it as the first argument or with --fo")
    })?;
    Ok(Input::Fo(Location::new(path)))
}

/// The catalogs of `--catalog=FILE`, and those of the variable for `--catalog` alone. As
/// for other programs, spaces separate the names in it, which can be `file:` URIs.
fn catalog_files(options: Vec<OsString>, variable: Option<OsString>) -> CliResult<Vec<PathBuf>> {
    let mut files = Vec::new();
    for option in options {
        if !option.is_empty() {
            files.push(option.into());
            continue;
        }
        let variable = variable.as_deref().map(OsStr::to_string_lossy);
        let before = files.len();
        for name in variable.iter().flat_map(|names| names.split_whitespace()) {
            let path = match Uri::parse(name) {
                Ok(uri) => uri.to_file_path().or_error(ErrorKind::Usage, || {
                    format!("XML_CATALOG_FILES has {name}, which is not a file")
                })?,
                Err(_) => name.into(),
            };
            files.push(path);
        }
        if files.len() == before {
            return Err(CliError::usage(
                "--catalog alone takes the catalogs that the environment variable \
                 XML_CATALOG_FILES names, which is empty; use --catalog=FILE",
            ));
        }
    }
    Ok(files)
}

/// The versions that can be written
pub const PDF_VERSIONS: [&str; 4] = ["1.4", "1.5", "1.6", "1.7"];

fn check_pdf_version(version: String) -> CliResult<String> {
    match version.as_str() {
        given if PDF_VERSIONS.contains(&given) => Ok(version),
        // ISO 32000-2 §9.6.2.1 requires the metrics of the standard 14 fonts,
        // which earlier versions allowed to leave out, as the writer does.
        "2.0" => Err(CliError::usage(
            "--pdf-version 2.0 is not supported yet: \
             the fonts are written in a way that only PDF 1.x allows",
        )),
        _ => Err(CliError::usage(format!(
            "Invalid PDF version: {version} (supported: 1.4, 1.5, 1.6, 1.7)"
        ))),
    }
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

#[cfg(test)]
mod tests;
