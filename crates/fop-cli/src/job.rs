//! From command-line arguments to a checked description of the work to do.

use fop_render::{PdfCompliance, PdfPermissions};
use log::warn;
use std::fs;
use std::path::{Path, PathBuf};

use crate::cli::Cli;
use crate::encryption::{Encryption, EncryptionOptions};
use crate::error::{CliError, CliResult};
use crate::settings::{ControlOptions, FontOptions, ResourceOptions};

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
        let stylesheet = match self {
            Self::Fo(_) => None,
            Self::Xslt { stylesheet, .. } => Some(stylesheet.as_path()),
        };
        self.location().file().into_iter().chain(stylesheet)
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
    /// `None` if the document is only checked.
    pub output: Option<Output>,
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
        self.output
            .as_ref()
            .is_some_and(|output| output.target == Location::Standard)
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
            pdfua,
            accessibility,
            // The default, unless --no-compress comes later.
            compress: _,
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
            catalog,
            font_cache,
            flush_font_cache,
            conserve_memory,
            max_memory,
            fail_fast,
            images_dir,
            font_files,
            font_dirs,
            no_system_fonts,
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
                config.is_some(),
                "--config (-c)",
                "configuration files are not read",
            ),
            (
                noconfig,
                "--noconfig",
                "no configuration file is ever read, so leave it out",
            ),
            (
                relaxed,
                "--relaxed (-r)",
                "there is only one way of checking documents",
            ),
            (catalog, "--catalog", "XML catalogs are not read"),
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
            (
                accessibility,
                "--accessibility (-a)",
                "tagged PDF cannot be written",
            ),
            (
                pdfua,
                "--pdfua",
                "tagged PDF, which PDF/UA-1 needs, cannot be written",
            ),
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
        let input = input(fo, xml, xsl, param, &mut files)?;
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
        match (&output, validate_only) {
            (None, false) => {
                return Err(CliError::usage(
                    "Output file is required unless --validate-only is specified",
                ))
            }
            (Some(_), true) => {
                return Err(CliError::usage(
                    "--validate-only writes no output; remove the output file or the option",
                ))
            }
            _ => {}
        }
        if let Some(target) = output.as_ref().and_then(|o| o.target.file()) {
            if let Some(source) = input.files().find(|source| same_file(source, target)) {
                return Err(CliError::usage(format!(
                    "The output file would overwrite the input file: {}",
                    source.display()
                )));
            }
        }

        // --- PDF ---
        let version = pdf_version.map(check_pdf_version).transpose()?;
        if pdfa && version.as_ref().is_some_and(|v| v != "1.4") {
            return Err(CliError::usage(
                "--pdfa (PDF/A-1b) requires PDF version 1.4 (ISO 19005-1 §6.1.2)",
            ));
        }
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
            owner_password,
            user_password,
            algorithm: encryption,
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
        if pdfa && encryption.is_some() {
            return Err(CliError::usage(
                "--pdfa (PDF/A-1b) is incompatible with encryption options \
                 (ISO 19005-1 §6.1.3 forbids encryption)",
            ));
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
            output
                .as_ref()
                .is_some_and(|o| o.format == OutputFormat::Text),
            abort_on,
            &severities,
        )?;
        let resources = ResourceOptions::new(base_uri, allow, &input)?;
        let fonts = FontOptions::new(font_files, font_dirs, !no_system_fonts)?;

        // --- Options without effect on the chosen format ---
        let format = output.as_ref().map(|o| o.format);
        let is_pdf = format == Some(OutputFormat::Pdf);
        // Plain text has neither fonts nor pictures.
        let is_painted = format.is_some_and(|format| format != OutputFormat::Text);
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
            (has_base && !is_painted, "--base-uri"),
            (is_restricted && !is_painted, "--allow"),
            (version.is_some() && !is_pdf, "--pdf-version"),
            (pdfa && !is_pdf, "--pdfa"),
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
                format.map_or("--validate-only".to_string(), |f| format!(
                    "{} output",
                    f.name()
                )),
                ignored.join(", ")
            );
        }

        Ok(Self {
            input,
            output,
            dpi,
            jpeg_quality: jpeg_quality.unwrap_or(85),
            pdf: PdfOptions {
                version,
                metadata,
                compliance: pdfa.then_some(PdfCompliance::PdfA1b),
                encryption,
                compress: !no_compress,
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
    files: &mut impl Iterator<Item = PathBuf>,
) -> CliResult<Input> {
    if let Some(xml) = xml {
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
        });
    }
    if xsl.is_some() {
        return Err(CliError::usage(
            "XML input (--xml) is required when using an XSLT stylesheet (--xsl)",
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

fn check_pdf_version(version: String) -> CliResult<String> {
    match version.as_str() {
        "1.4" | "1.5" | "1.6" | "1.7" => Ok(version),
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
