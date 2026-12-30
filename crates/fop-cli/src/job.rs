//! From command-line arguments to a checked description of the work to do.

use fop::{
    Configuration, Context, DocumentInformation, EncryptionAlgorithm, EncryptionOptions, Format,
    PdfOptionError, PdfOptions, PdfPermissions, PdfSettings, PdfVersion, SettingOrigin, Settings,
    Severity, TransparentImages, Uri, DEFAULT_JPEG_QUALITY, DEFAULT_RESOLUTION,
};
use log::warn;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::cli::Cli;
use crate::error::{CliError, CliResult, ErrorContext, ErrorKind};
use crate::settings::{self, ControlOptions, FontOptions};

fn format_of_mime(mime: &str) -> CliResult<Format> {
    Format::from_mime_type(mime).ok_or_else(|| {
        let mime = mime.to_ascii_lowercase();
        CliError::usage(format!(
            "Output format '{mime}' is not supported (supported: application/pdf, \
             application/postscript, image/svg+xml, image/png, image/jpeg, text/plain)"
        ))
    })
}

fn format_of_file_name(path: &Path) -> CliResult<Format> {
    let Some(extension) = path.extension() else {
        return Ok(Format::Pdf);
    };
    let extension = extension.to_string_lossy().to_ascii_lowercase();
    match extension.as_str() {
        "pcl" | "tif" | "tiff" | "rtf" | "afp" | "mif" => Err(CliError::usage(format!(
            "Output format '{extension}' is not supported yet: {}",
            path.display()
        ))),
        other => Ok(Format::from_extension(other).unwrap_or_else(|| {
            warn!("Unknown file name extension '.{other}'; writing PDF");
            Format::Pdf
        })),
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
                return Err(
                    CliError::io(format!("Input file does not exist: {}", path.display()))
                        .in_file(path),
                );
            }
            if path.is_dir() {
                return Err(
                    CliError::io(format!("Input path is a directory: {}", path.display()))
                        .in_file(path),
                );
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

    /// Fails if a file of the output is one of the input files.
    pub fn refuse_as_output(&self, target: &Path) -> CliResult<()> {
        refuse_source(self.files(), target)
    }

    fn is_xslt(&self) -> bool {
        matches!(self, Self::Xslt { .. })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Output {
    pub format: Format,
    pub target: Location,
}

/// What is done with a PDF file
#[derive(Debug)]
pub struct Pdf {
    pub settings: PdfSettings,
    /// Check the structure of the result; the value is the `--strict` flag.
    pub validate: Option<bool>,
    /// Draw the result; the value is the `--strict` flag.
    pub render_verify: Option<bool>,
}

/// Everything there is to know about a run.
#[derive(Debug)]
pub struct Job {
    pub input: Input,
    /// `None` if the document is only checked, or saved.
    pub output: Option<Output>,
    /// Where to save the XSL-FO document that the stylesheet makes
    pub fo_output: Option<Location>,
    pub configuration: Arc<Configuration>,
    /// Fonts, resources, limits and events
    pub context: Context,
    /// What references in the document are relative to
    pub base: Option<Uri>,
    /// The severity of events that stop the run
    pub abort_on: Severity,
    pub dpi: Option<u32>,
    pub jpeg_quality: u8,
    pub pdf: Pdf,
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

    /// The settings of the output, if there is one
    pub fn settings(&self) -> Option<Settings> {
        let resolution = self.dpi.unwrap_or(DEFAULT_RESOLUTION);
        self.output.as_ref().map(|output| match output.format {
            Format::Pdf => Settings::Pdf(Box::new(self.pdf.settings.clone())),
            Format::PostScript => Settings::PostScript,
            Format::Svg => Settings::Svg,
            Format::Png => Settings::Png { resolution },
            Format::Jpeg => Settings::Jpeg {
                resolution,
                quality: self.jpeg_quality,
            },
            Format::Text => Settings::Text,
        })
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
        let mut outputs: Vec<(Format, PathBuf)> = [
            (Format::Pdf, pdf),
            (Format::PostScript, ps),
            (Format::Text, txt),
            (Format::Svg, svg),
            (Format::Png, png),
            (Format::Jpeg, jpeg),
        ]
        .into_iter()
        .filter_map(|(format, path)| path.map(|path| (format, path)))
        .collect();
        if let [mime, path] = out.as_slice() {
            outputs.push((format_of_mime(&mime.to_string_lossy())?, path.into()));
        }
        for path in files {
            outputs.push((format_of_file_name(&path)?, path));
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
                (Some(first), Some(second)) => same_target(first, second),
                (first, second) => first == second,
            };
            if is_same {
                return Err(CliError::usage(
                    "--foout and the other output have the same target",
                ));
            }
        }
        for target in targets.into_iter().flatten().filter_map(Location::file) {
            refuse_source(input.files().chain(config.as_deref()), target)?;
        }

        // --- Configuration file ---
        // What an option says wins over it.
        let format = output.as_ref().map(|o| o.format);
        let configured = match &config {
            Some(path) => Configuration::read(path, format).map_err(CliError::from)?,
            None => Configuration::default(),
        };

        // --- PDF ---
        let version = pdf_version.map(|name| pdf_version_of(&name));
        let algorithm = encryption.map(|name| algorithm_of(&name));
        let pdf = PdfOptions {
            version: version.transpose()?,
            information: DocumentInformation {
                title,
                author,
                subject,
                keywords,
            },
            produced_at: None,
            pdfa,
            is_ua: pdf_ua,
            is_tagged: accessibility,
            transparent_images: pdfa_transparency.as_deref().map(|name| match name {
                "flatten" => TransparentImages::Flatten,
                _ => TransparentImages::Refuse,
            }),
            encryption: EncryptionOptions {
                owner_password,
                user_password,
                algorithm: algorithm.transpose()?,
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
            },
            compress: (compress || no_compress).then_some(!no_compress),
            threads: jobs,
        };
        let pdf = PdfSettings::new(&pdf, &configured).map_err(|error| pdf_error(&error))?;
        for note in &pdf.notes {
            warn!(target: "fop::encryption", "{}", note.message);
        }
        if render_verify && pdf.encryption.is_some() {
            return Err(CliError::usage(
                "--render-verify is not supported yet for encrypted PDFs: \
                 the built-in PDF reader cannot decrypt them",
            ));
        }

        // --- Fonts, resources and limits ---
        let is_restricted = !allow.is_empty();
        let has_base = base_uri.is_some();
        let control = ControlOptions::new(timeout, strict_limits, &limits, abort_on, &severities)?;
        let base = settings::base(base_uri, configured.base.as_ref(), &input)?;
        let mut context = settings::with_access(control.apply(Context::new()), allow)?;
        if relaxed || strict && validate_only {
            context = context.with_strict_validation(!relaxed);
        }
        context = settings::with_patterns(context, &hyphenation)?;
        let fonts = FontOptions::new(font_files, font_dirs, !no_system_fonts)?;
        context = fonts.apply(context);
        if let Input::Xslt { catalogs, .. } = &input {
            context = settings::with_catalogs(context, catalogs);
        }

        // --- Options without effect on the chosen format ---
        let is_pdf = format == Some(Format::Pdf);
        // Plain text has no fonts.
        let is_painted = format.is_some_and(|format| format != Format::Text);
        // The size of a picture counts even where it is not painted.
        let loads = format.is_some() || input.is_xslt();
        let is_raster = format.is_some_and(Format::is_raster);
        if pdf.encryption.is_some() && !is_pdf {
            return Err(CliError::usage(
                "Passwords and restrictions are possible for PDF output only",
            ));
        }
        let information = &pdf.information;
        let ignored: Vec<&str> = [
            (dpi.is_some() && !is_raster && !render_verify, "--dpi"),
            (
                jpeg_quality.is_some() && format != Some(Format::Jpeg),
                "--jpeg-quality",
            ),
            (information.title.is_some() && !is_pdf, "--title"),
            (information.author.is_some() && !is_pdf, "--author"),
            (information.subject.is_some() && !is_pdf, "--subject"),
            (information.keywords.is_some() && !is_pdf, "--keywords"),
            (no_compress && !is_pdf, "--no-compress"),
            (!fonts.files.is_empty() && !is_painted, "--font-file"),
            (!fonts.directories.is_empty() && !is_painted, "--font-dir"),
            (no_system_fonts && !is_painted, "--no-system-fonts"),
            (has_base && !loads, "--base-uri"),
            (is_restricted && !loads, "--allow"),
            (pdf.version.is_some() && !is_pdf, "--pdf-version"),
            (pdfa.is_some() && !is_pdf, "--pdfa"),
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
            dpi: dpi.or(configured.target_resolution.filter(|_| is_raster)),
            jpeg_quality: jpeg_quality.unwrap_or(DEFAULT_JPEG_QUALITY),
            pdf: Pdf {
                settings: pdf,
                validate: validate.then_some(strict),
                render_verify: render_verify.then_some(strict),
            },
            configuration: Arc::new(configured),
            context,
            base,
            abort_on: control.abort_on,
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
        )
        .in_file(parent)),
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
                // No scheme has a single letter: this is a path without a root on a drive.
                Ok(uri) if uri.scheme().len() == 1 => name.into(),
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

fn pdf_version_of(name: &str) -> CliResult<PdfVersion> {
    PdfVersion::from_name(name).ok_or_else(|| match name {
        // ISO 32000-2 §9.6.2.1 requires the metrics of the standard 14 fonts,
        // which earlier versions allowed to leave out, as the writer does.
        "2.0" => CliError::usage(
            "--pdf-version 2.0 is not supported yet: \
             the fonts are written in a way that only PDF 1.x allows",
        ),
        _ => CliError::usage(format!(
            "Invalid PDF version: {name} (supported: 1.4, 1.5, 1.6, 1.7)"
        )),
    })
}

fn algorithm_of(name: &str) -> CliResult<EncryptionAlgorithm> {
    match name {
        "rc4" => Ok(EncryptionAlgorithm::Rc4128),
        "aes128" => Ok(EncryptionAlgorithm::Aes128),
        "aes256" => Ok(EncryptionAlgorithm::Aes256),
        other => Err(CliError::usage(format!(
            "Invalid encryption algorithm: {other} (supported: aes256, aes128, rc4)"
        ))),
    }
}

/// Says which options exclude each other, with the names that the user has written.
fn pdf_error(error: &PdfOptionError) -> CliError {
    let name = |origin: &SettingOrigin, option: &'static str, element: &str| match origin {
        SettingOrigin::Options => option.to_string(),
        SettingOrigin::Configuration => format!("<{element}> in the configuration file"),
    };
    CliError::usage(match error {
        PdfOptionError::PdfaVersion {
            level,
            needed,
            origin,
        } => format!(
            "{} ({}) requires PDF version {needed} ({} §6.1.2)",
            name(origin, "--pdfa", "pdf-a-mode"),
            level.name(),
            level.standard()
        ),
        PdfOptionError::UaVersion { origin } => format!(
            "{} requires PDF version 1.7, on which ISO 14289-1 is based",
            name(origin, "--pdf-ua", "pdf-ua-mode")
        ),
        PdfOptionError::Transparency => {
            "--pdfa-transparency is for PDF/A-1a and PDF/A-1b only, which have no transparency"
                .to_string()
        }
        PdfOptionError::PdfaEncryption { level, origin } => format!(
            "{} ({}) is incompatible with encryption options ({} §6.1.3 forbids encryption)",
            name(origin, "--pdfa", "pdf-a-mode"),
            level.name(),
            level.standard()
        ),
        PdfOptionError::NoProtection => {
            "Encryption without a password (-u, -o) or a restriction such as --noprint \
             would protect nothing"
                .to_string()
        }
        PdfOptionError::Password(reason) => format!("Encryption: {reason}"),
        other => other.to_string(),
    })
}

fn refuse_source<'f>(mut sources: impl Iterator<Item = &'f Path>, target: &Path) -> CliResult<()> {
    match sources.find(|source| same_file(source, target)) {
        Some(source) => Err(CliError::usage(format!(
            "The output file would overwrite the input file: {}",
            source.display()
        ))),
        None => Ok(()),
    }
}

/// Whether two outputs, which need not exist yet, would be one file
fn same_target(a: &Path, b: &Path) -> bool {
    if a == b || same_file(a, b) {
        return true;
    }
    let (Some(first), Some(second)) = (a.file_name(), b.file_name()) else {
        return false;
    };
    let is_same_name = if cfg!(windows) {
        let lower = |name: &OsStr| name.to_string_lossy().to_lowercase();
        lower(first) == lower(second)
    } else {
        first == second
    };
    let directory = |path: &Path| match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
        _ => PathBuf::from("."),
    };
    // Where one of them is a link, the other one is not the same.
    let is_new = |path: &Path| fs::symlink_metadata(path).is_err();
    is_same_name && is_new(a) && is_new(b) && same_file(&directory(a), &directory(b))
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

#[cfg(test)]
mod tests;
