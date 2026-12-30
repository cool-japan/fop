//! Command-line arguments.
//!
//! This is only the grammar. What the options mean, which of them exclude each
//! other and which are not supported yet is decided in [`crate::job`].

use clap::{ArgAction, ArgGroup, Parser};
use fop_render::PdfALevel;
use std::ffi::OsString;
use std::path::PathBuf;

fn pdfa_level(name: &str) -> Result<PdfALevel, String> {
    PdfALevel::from_name(name)
        .ok_or_else(|| "the profiles are PDF/A-1a, 1b, 2a, 2b, 2u, 3a, 3b and 3u".into())
}

const LONG_ABOUT: &str = "\
FOP (Rust) converts XSL-FO documents to PDF, PostScript, SVG, PNG, JPEG and plain text.

It is an independent implementation in Rust that accepts the command lines of
Apache FOP. It is not a product of the Apache Software Foundation.";

const EXAMPLES: &str = "\
EXAMPLES:
    # The format follows the file name (.pdf, .ps, .svg, .png, .jpg, .txt)
    fop input.fo output.pdf
    fop input.fo output.png --dpi 300

    # Apache FOP style
    fop -fo input.fo -pdf output.pdf
    fop -xml data.xml -xsl style.xsl -param name value -pdf output.pdf
    fop -c fop.xconf -fo input.fo -pdf output.pdf
    fop -fo input.fo -out image/svg+xml output.svg

    # Save the XSL-FO document that a stylesheet makes
    fop --xml data.xml --xsl style.xsl --foout output.fo

    # Fonts and pictures of a document
    fop input.fo output.pdf --font-dir fonts --base-uri pictures/

    # A PDF file that can be read aloud (PDF/UA-1)
    fop input.fo output.pdf --pdf-ua --title Report

    # A document from somebody else
    fop input.fo output.pdf --allow pictures --strict-limits --timeout 60

    # Pipes: stdout receives nothing but the document
    fop - - < input.fo > output.pdf
    fop -fo input.fo -ps - > output.ps

    # Statistics as JSON
    fop input.fo output.pdf --stats --output-format json > stats.json

NOT SUPPORTED YET (rejected with an error):
    --noconfig, --cache, --flush, --conserve, --max-memory, --fail-fast,
    --images-dir, --pcl, --pdf-version 2.0

EXIT CODES:
    0   success
    1   the document could not be converted or transformed, or the run was stopped
        by --timeout, --limit, --abort-on or a message of the stylesheet
    2   wrong usage or configuration file, or an option that is not supported
    3   the document or the generated PDF is not valid
        (--validate-only, --validate, --render-verify)
    4   a file, stdin or stdout could not be read or written
    70  internal error
    129, 130, 143   the run was stopped by SIGHUP, by SIGINT (Ctrl-C) or by SIGTERM

The output file appears when it is complete. After a failure there is no new one, and an
older file with its name is as it was.";

#[derive(Parser, Debug)]
#[command(
    name = "fop",
    author,
    about = "Converts XSL-FO documents to PDF and other formats (Apache FOP compatible syntax)",
    long_about = LONG_ABOUT,
    after_long_help = EXAMPLES,
    after_help = "Use --help for examples, exit codes and unsupported options.",
    disable_version_flag = true,
    group = ArgGroup::new("checks").multiple(true)
)]
pub struct Cli {
    /// Input and output file; only the output file if --fo or --xml is given ('-' for stdin/stdout)
    #[arg(value_name = "FILE", num_args = 0..=2)]
    pub files: Vec<PathBuf>,

    // ========== Input ==========
    /// XSL-FO input file
    #[arg(short = 'f', long = "fo", value_name = "FILE", conflicts_with = "xml")]
    pub fo: Option<PathBuf>,

    /// XML input file, transformed with --xsl
    #[arg(long = "xml", value_name = "FILE")]
    pub xml: Option<PathBuf>,

    /// XSLT stylesheet for --xml
    #[arg(long = "xsl", alias = "xslt", value_name = "FILE")]
    pub xsl: Option<PathBuf>,

    /// XSLT parameter (can be repeated)
    #[arg(
        long = "param",
        value_names = ["NAME", "VALUE"],
        num_args = 2,
        allow_hyphen_values = true,
        action = ArgAction::Append
    )]
    pub param: Vec<String>,

    /// XML catalog for the files that the stylesheet and the XML file name (can be
    /// repeated); without a file, those in the variable XML_CATALOG_FILES
    #[arg(
        long = "catalog",
        value_name = "FILE",
        num_args = 0..=1,
        require_equals = true,
        default_missing_value = "",
        value_parser = clap::value_parser!(OsString),
        action = ArgAction::Append
    )]
    pub catalogs: Vec<OsString>,

    /// Configuration file of Apache FOP (fop.xconf); options of the command line win
    #[arg(short = 'c', long = "config", value_name = "FILE")]
    pub config: Option<PathBuf>,

    // ========== Output ==========
    /// Write PDF
    #[arg(long = "pdf", value_name = "FILE")]
    pub pdf: Option<PathBuf>,

    /// Write PostScript
    #[arg(long = "ps", value_name = "FILE")]
    pub ps: Option<PathBuf>,

    /// Write plain text
    #[arg(long = "txt", value_name = "FILE")]
    pub txt: Option<PathBuf>,

    /// Write SVG; page 2 of out.svg becomes out-page2.svg, and so on. On stdout
    /// the pages are below each other in one document
    #[arg(long = "svg", value_name = "FILE")]
    pub svg: Option<PathBuf>,

    /// Write PNG; page 2 of out.png becomes out-page2.png, and so on
    #[arg(long = "png", value_name = "FILE")]
    pub png: Option<PathBuf>,

    /// Write JPEG; pages are named as for --png
    #[arg(long = "jpeg", alias = "jpg", value_name = "FILE")]
    pub jpeg: Option<PathBuf>,

    /// Write the format given as a MIME type, for example image/svg+xml
    #[arg(long = "out", alias = "at", value_names = ["MIME", "FILE"], num_args = 2, value_parser = clap::value_parser!(OsString))]
    pub out: Vec<OsString>,

    /// Save the XSL-FO document that the stylesheet makes, also in addition to other output
    #[arg(long = "foout", value_name = "FILE")]
    pub foout: Option<PathBuf>,

    #[arg(long = "pcl", value_name = "FILE", hide = true)]
    pub pcl: Option<PathBuf>,

    /// Resolution of PNG and JPEG output in dots per inch [default: 96]
    #[arg(long = "dpi", value_name = "DPI", value_parser = clap::value_parser!(u32).range(1..=10000))]
    pub dpi: Option<u32>,

    /// JPEG quality, 1 to 100 [default: 85]
    #[arg(long = "jpeg-quality", value_name = "QUALITY", value_parser = clap::value_parser!(u8).range(1..=100))]
    pub jpeg_quality: Option<u8>,

    // ========== PDF ==========
    /// Title of the PDF, unless the document has its own XMP metadata
    #[arg(long, value_name = "TITLE")]
    pub title: Option<String>,

    /// Author of the PDF, unless the document has its own XMP metadata
    #[arg(long, value_name = "AUTHOR")]
    pub author: Option<String>,

    /// Subject of the PDF, unless the document has its own XMP metadata
    #[arg(long, value_name = "SUBJECT")]
    pub subject: Option<String>,

    /// Keywords of the PDF, unless the document has its own XMP metadata
    #[arg(long, value_name = "KEYWORDS")]
    pub keywords: Option<String>,

    /// PDF version (1.4, 1.5, 1.6, 1.7) [default: 1.4, or what the encryption needs]
    #[arg(long, value_name = "VERSION")]
    pub pdf_version: Option<String>,

    /// Write PDF/A (ISO 19005): PDF/A-1a, 1b, 2a, 2b, 2u, 3a, 3b or
    /// 3u [without a profile: PDF/A-1b];
    /// fails and gives the reasons if the document cannot conform
    #[arg(
        long = "pdfa",
        value_name = "PROFILE",
        num_args = 0..=1,
        require_equals = true,
        default_missing_value = "PDF/A-1b",
        overrides_with = "pdfa",
        value_parser = pdfa_level
    )]
    pub pdfa: Option<PdfALevel>,

    /// Pictures with transparent parts in PDF/A-1, which has no transparency: refuse the
    /// document, or flatten them against white [default: refuse]
    #[arg(long, value_name = "WAY", value_parser = ["refuse", "flatten"])]
    pub pdfa_transparency: Option<String>,

    /// Write PDF/UA-1 (ISO 14289-1), which screen readers can read; fails and gives the
    /// reasons if the document cannot conform, as without a title or texts for its pictures
    #[arg(long = "pdf-ua", alias = "pdfua")]
    pub pdf_ua: bool,

    /// Write tagged PDF, with the headings, lists, tables and the reading order of the
    /// document (included in --pdf-ua and --pdfa=1a, 2a, 3a)
    #[arg(short = 'a', long = "accessibility")]
    pub accessibility: bool,

    /// Compress page contents, fonts and images (the default)
    #[arg(long, overrides_with = "no_compress")]
    pub compress: bool,

    /// Do not compress page contents and fonts, for example to look at them
    #[arg(long, overrides_with = "compress")]
    pub no_compress: bool,

    // ========== PDF encryption ==========
    /// Encrypt the PDF; this password gives full access
    #[arg(short = 'o', long = "owner-password", value_name = "PASSWORD")]
    pub owner_password: Option<String>,

    /// Encrypt the PDF; this password is needed to open it
    #[arg(short = 'u', long = "user-password", value_name = "PASSWORD")]
    pub user_password: Option<String>,

    /// Encryption algorithm (aes256, aes128, rc4) [default: aes256]
    #[arg(long = "encryption", value_name = "ALGORITHM")]
    pub encryption: Option<String>,

    /// Forbid printing
    #[arg(long = "noprint")]
    pub noprint: bool,

    /// Forbid copying text and graphics
    #[arg(long = "nocopy")]
    pub nocopy: bool,

    /// Forbid editing
    #[arg(long = "noedit")]
    pub noedit: bool,

    /// Forbid adding annotations
    #[arg(long = "noannotations")]
    pub noannotations: bool,

    /// Forbid filling in forms
    #[arg(long = "nofillinforms")]
    pub nofillinforms: bool,

    /// Forbid text extraction for accessibility
    #[arg(long = "noaccesscontent")]
    pub noaccesscontent: bool,

    /// Forbid assembling the document
    #[arg(long = "noassembledoc")]
    pub noassembledoc: bool,

    /// Forbid high-quality printing
    #[arg(long = "noprinthq")]
    pub noprinthq: bool,

    // ========== Fonts ==========
    /// TrueType or OpenType font, or a collection of them (can be repeated)
    #[arg(long = "font-file", value_name = "FILE", action = ArgAction::Append)]
    pub font_files: Vec<PathBuf>,

    /// Directory with TrueType and OpenType fonts, searched recursively (can be repeated)
    #[arg(long = "font-dir", value_name = "DIR", action = ArgAction::Append)]
    pub font_dirs: Vec<PathBuf>,

    /// Do not use the fonts of the system, so that the result is the same on every computer;
    /// PNG and JPEG then need a font file for all text
    #[arg(long)]
    pub no_system_fonts: bool,

    // ========== Hyphenation ==========
    /// Patterns for the words of a language, in a file of TeX or of Apache FOP, for example
    /// nl=hyph-nl.tex or de-CH=swiss.xml (can be repeated)
    #[arg(long = "hyphenation", value_name = "LANG=FILE", action = ArgAction::Append)]
    pub hyphenation: Vec<String>,

    // ========== Resources ==========
    /// What relative references in the document are relative to: a URI, a file or a
    /// directory [default: the input file]
    #[arg(long, value_name = "URI")]
    pub base_uri: Option<String>,

    /// Let the document and the stylesheet read only this file or what is below this
    /// directory (can be repeated) [default: every file, but no external entities of the
    /// file of -xml: these always need --allow or --catalog]
    #[arg(long, value_name = "PATH", action = ArgAction::Append)]
    pub allow: Vec<PathBuf>,

    // ========== Limits ==========
    /// Stop the conversion after this time
    #[arg(long, value_name = "SECONDS")]
    pub timeout: Option<f64>,

    /// Stop beyond a limit, for example pages=100 (can be repeated); see USAGE.md
    #[arg(long = "limit", value_name = "NAME=NUMBER", action = ArgAction::Append)]
    pub limits: Vec<String>,

    /// Use limits for documents from strangers; --limit changes single ones
    #[arg(long)]
    pub strict_limits: bool,

    // ========== Checks ==========
    /// Only check that the XSL-FO document can be parsed, and that the page masters,
    /// regions and ids exist that it refers to; write no output
    #[arg(long, group = "checks")]
    pub validate_only: bool,

    /// Convert documents with mistakes, although <strict-validation> in the configuration
    /// file refuses them
    #[arg(short = 'r', long = "relaxed")]
    pub relaxed: bool,

    /// Check the structure of the generated PDF; on failure nothing is written
    #[arg(long, group = "checks")]
    pub validate: bool,

    /// Treat warnings of --validate, and what --render-verify cannot check, as failures; with
    /// --validate-only, refuse what <strict-validation> in the configuration file does
    #[arg(long, requires = "checks")]
    pub strict: bool,

    /// Read the generated PDF back and rasterize it; on failure nothing is written
    #[arg(long, group = "checks")]
    pub render_verify: bool,

    // ========== Messages ==========
    /// Show warnings and errors only
    #[arg(
        short = 'q',
        long,
        overrides_with = "quiet",
        conflicts_with_all = ["verbose", "debug"]
    )]
    pub quiet: bool,

    /// Show more messages
    #[arg(short = 'v', long, overrides_with = "verbose")]
    pub verbose: bool,

    /// Show debugging messages
    #[arg(short = 'd', long = "debug", overrides_with = "debug")]
    pub debug: bool,

    /// Stop at the first message about the document of this severity or a higher one:
    /// info, warning, error or fatal [default: fatal]
    #[arg(long, value_name = "SEVERITY")]
    pub abort_on: Option<String>,

    /// Change the severity of messages by name, for example fonts=info (can be repeated)
    #[arg(long = "severity", value_name = "NAME=SEVERITY", action = ArgAction::Append)]
    pub severities: Vec<String>,

    /// Do not show the progress of the conversion
    #[arg(long)]
    pub no_progress: bool,

    /// Show times and sizes after the conversion
    #[arg(long)]
    pub stats: bool,

    /// Format of the report on validation and statistics: text or json
    ///
    /// Text goes to stderr. JSON goes to stdout, or to stderr if the document
    /// itself is written to stdout.
    #[arg(long, value_name = "FORMAT", default_value = "text")]
    pub output_format: String,

    /// Number of threads for PDF, of which two are used at most (0: one per processor)
    #[arg(short = 'j', long, value_name = "N")]
    pub jobs: Option<usize>,

    /// Print the version and exit
    #[arg(short = 'V', long = "version")]
    pub show_version: bool,

    // ========== Not supported yet ==========
    #[arg(long = "noconfig", hide = true)]
    pub noconfig: bool,

    #[arg(long = "cache", value_name = "FILE", hide = true)]
    pub font_cache: Option<PathBuf>,

    #[arg(long = "flush", hide = true)]
    pub flush_font_cache: bool,

    #[arg(long = "conserve", hide = true)]
    pub conserve_memory: bool,

    #[arg(long, value_name = "MB", hide = true)]
    pub max_memory: Option<String>,

    #[arg(long, hide = true)]
    pub fail_fast: bool,

    #[arg(long, value_name = "DIR", hide = true)]
    pub images_dir: Option<PathBuf>,
}

impl Cli {
    /// Whether the command line asks for a document on stdout, as far as that can be said
    /// before it is checked
    pub fn names_stdout(&self) -> bool {
        let is_standard = |path: &PathBuf| path.as_os_str() == "-";
        let options = [
            &self.pdf,
            &self.ps,
            &self.txt,
            &self.svg,
            &self.png,
            &self.jpeg,
            &self.foout,
        ];
        let has_input = self.fo.is_some() || self.xml.is_some();
        let outputs = self.files.iter().skip(usize::from(!has_input));
        options
            .into_iter()
            .flatten()
            .chain(outputs)
            .any(is_standard)
            || self.out.last().is_some_and(|file| file == "-")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn the_grammar_is_consistent() {
        Cli::command().debug_assert();
    }

    #[test]
    fn every_hidden_option_is_listed_as_unsupported() {
        for arg in Cli::command().get_arguments().filter(|a| a.is_hide_set()) {
            let long = format!("--{}", arg.get_long().unwrap_or_default());
            assert!(EXAMPLES.contains(&long), "{long} is hidden but not listed");
        }
    }
}
