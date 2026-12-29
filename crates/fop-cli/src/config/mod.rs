//! The configuration file of Apache FOP (`fop.xconf`), as far as this program has the
//! settings.
//!
//! Nothing in the file is passed over: what is unknown, or known without having an
//! effect here, is a [finding](Config::findings) with its place. With
//! `<strict-configuration>` it is an error.

mod element;
mod renderer;
#[cfg(test)]
mod tests;

pub use renderer::{Fonts, PdfConfig};

use element::Element;
use fop_context::{Event, EventId, Location, Severity};
use fop_core::Length;
use fop_fonts::LanguageTag;
use fop_layout::hyphenation::PatternFiles;
use fop_resources::Uri;
use std::path::Path;

use crate::error::{CliError, CliResult, ErrorContext, ErrorKind};
use crate::job::OutputFormat;
use crate::settings::uri_of_file;

/// An element, attribute or value that Apache FOP does not know either
const UNKNOWN: EventId = EventId::new("config.unknown");
/// A setting that this program does not have, or cannot use
pub const NO_EFFECT: EventId = EventId::new("config.no-effect");
/// A part of the file that the parser leaves out
const NOT_READ: EventId = EventId::new("config.not-read");
/// The settings of another output format
const OTHER_FORMAT: EventId = EventId::new("config.other-format");

/// The settings for one run
#[derive(Debug, Default)]
pub struct Config {
    /// What relative references in the document are relative to
    pub base: Option<Uri>,
    /// The resolution of pictures that have none
    pub source_resolution: Option<f64>,
    /// The resolution of images that are written
    pub target_resolution: Option<u32>,
    /// Width and height of pages without a size
    pub page_size: (Option<Length>, Option<Length>),
    /// Whether an entry without effect is an error
    pub is_strict: bool,
    /// Whether documents with certain mistakes are refused
    pub strict_validation: bool,
    /// The fonts for the output format, if the file says something about them
    pub fonts: Option<Fonts>,
    /// Whether PDF files are tagged
    pub is_accessible: bool,
    /// Family, and the one to use in its place
    pub substitutions: Vec<(String, String)>,
    pub pdf: PdfConfig,
    /// Files with patterns for hyphenation
    pub patterns: PatternFiles,
    /// What has no effect
    pub findings: Vec<Event>,
}

/// Elements of `<fop>` that this program has no setting for, and the value that says
/// what it does anyway
const WITHOUT_SETTING: &[(&str, Option<&str>, &str)] = &[
    (
        "break-indent-inheritance",
        Some("false"),
        "indents are inherited as the specification says",
    ),
    ("use-cache", Some("false"), "there is no font cache"),
    ("cache-file", None, "there is no font cache"),
    (
        "table-border-overpaint",
        Some("false"),
        "borders of tables are never painted over each other",
    ),
    (
        "prefer-renderer",
        Some("true"),
        "there is one renderer for each format",
    ),
    (
        "skip-page-position-only-allowed",
        None,
        "pages are never skipped",
    ),
    (
        "legacy-skip-page-position-only",
        None,
        "pages are never skipped",
    ),
    (
        "legacy-last-page-change-ipd",
        Some("false"),
        "a last page of another width is laid out again",
    ),
    (
        "legacy-fo-wrapper",
        Some("false"),
        "fo:wrapper is set as the specification says",
    ),
    (
        "legacy-invalid-break-position",
        Some("false"),
        "there is one way of breaking pages",
    ),
    (
        "use-parent-ipd-image-scaling",
        None,
        "percentages of pictures refer to what the specification says",
    ),
    (
        "base14-kerning",
        Some("false"),
        "the standard fonts are set without kerning",
    ),
    ("image-cache", None, "each picture is read once for a run"),
    (
        "simple-line-breaking",
        Some("false"),
        "there is one way of breaking lines",
    ),
    ("locale", None, "messages are available in English only"),
    (
        "image-loading",
        None,
        "there is one way of loading each kind of picture",
    ),
];

impl Config {
    /// Read a file for output in `format`, or for none.
    pub fn read(path: &Path, format: Option<OutputFormat>) -> CliResult<Self> {
        let name = path.display();
        let document = std::fs::read(path).or_error(ErrorKind::Io, || {
            format!("Failed to read the configuration file {name}")
        })?;
        let (root, warnings) = Element::parse(&document).or_error(ErrorKind::Usage, || {
            format!("The configuration file {name} is not XML")
        })?;
        if root.name != "fop" {
            return Err(CliError::usage(format!(
                "{name} is not a configuration file: the root element is <{}>, not <fop>",
                root.name
            )));
        }
        let mut reader = Reader {
            file: path,
            directory: uri_of_file(path)?,
            findings: Vec::new(),
        };
        for (message, location) in warnings {
            let message = format!("configuration: {message}");
            reader.find(NOT_READ, Severity::Warning, location, "text", message);
        }
        reader.interpret(&root, format)
    }
}

/// Goes through the elements.
struct Reader<'a> {
    file: &'a Path,
    /// The URI of the file, to which references are relative
    directory: Uri,
    findings: Vec<Event>,
}

impl Reader<'_> {
    fn interpret(mut self, root: &Element, format: Option<OutputFormat>) -> CliResult<Config> {
        let mut config = Config::default();
        let (mut font_base, mut pattern_base) = (None, None);
        self.known_attributes(root, &["version"]);
        self.no_text(root);
        let mut seen: Vec<&str> = Vec::new();
        for element in &root.children {
            let name = element.name.as_str();
            if name != "hyphenation-pattern" && self.is_repeated(element, &mut seen) {
                continue;
            }
            match name {
                "base" => config.base = Some(self.directory_uri(element, &self.directory)?),
                "font-base" => font_base = Some(self.directory_uri(element, &self.directory)?),
                "source-resolution" => {
                    config.source_resolution = Some(self.resolution(element)?);
                }
                "target-resolution" => {
                    let dpi = self.resolution(element)?.round();
                    if !(1.0..=10_000.0).contains(&dpi) {
                        return Err(self.wrong(element, "a resolution from 1 to 10000"));
                    }
                    config.target_resolution = Some(dpi as u32);
                }
                "default-page-settings" => {
                    self.leaf(element, &["width", "height"]);
                    self.no_text(element);
                    config.page_size = (
                        self.length(element, "width")?,
                        self.length(element, "height")?,
                    );
                }
                "strict-configuration" => config.is_strict = self.boolean(element)?,
                "strict-validation" => config.strict_validation = self.boolean(element)?,
                "accessibility" => {
                    config.is_accessible = self.boolean(element)?;
                    self.leaf(element, &["keep-empty-tags", "static-region-per-page"]);
                    let tags_regions = element.attribute("static-region-per-page");
                    if config.is_accessible && tags_regions == Some("true") {
                        let reason = "headers and footers of pages are never tagged";
                        self.no_effect(element, Some("static-region-per-page"), reason);
                    }
                    let keeps = element.attribute("keep-empty-tags");
                    if config.is_accessible && keeps == Some("true") {
                        let reason = "only cells of tables are tagged without content";
                        self.no_effect(element, Some("keep-empty-tags"), reason);
                    }
                }
                // These need the others first.
                "fonts" | "renderers" | "hyphenation-pattern" => {}
                "hyphenation-base" => {
                    let base = self.directory_uri(element, &self.directory)?;
                    if base.to_file_path().is_ok_and(|path| !path.is_dir()) {
                        self.no_effect(element, None, "there is no such directory");
                    } else {
                        config.patterns.set_base(base.clone());
                    }
                    pattern_base = Some(base);
                }
                "complex-scripts" => {
                    self.leaf(element, &["disabled"]);
                    self.no_text(element);
                    if element.attribute("disabled").is_some_and(|v| v != "false") {
                        self.no_effect(element, Some("disabled"), "complex scripts are always set");
                    }
                }
                _ => self.without_setting(element, WITHOUT_SETTING),
            }
            if matches!(
                name,
                "base"
                    | "font-base"
                    | "hyphenation-base"
                    | "source-resolution"
                    | "target-resolution"
                    | "strict-configuration"
                    | "strict-validation"
            ) {
                self.leaf(element, &[]);
            }
        }
        let pattern_base = pattern_base
            .or_else(|| config.base.clone())
            .unwrap_or_else(|| self.directory.clone());
        // Apache FOP has `font-base` only for the fonts, and `base` in its place.
        let font_base = font_base
            .or_else(|| config.base.clone())
            .unwrap_or_else(|| self.directory.clone());
        for element in &root.children {
            match element.name.as_str() {
                "fonts" => self.global_fonts(element, &mut config)?,
                "hyphenation-pattern" => self.pattern(element, &pattern_base, &mut config)?,
                "renderers" => self.renderers(element, format, &font_base, &mut config)?,
                _ => {}
            }
        }
        config.findings = self.findings;
        if config.is_strict {
            refuse_findings(self.file, &config.findings)?;
        }
        Ok(config)
    }

    /// The file with the patterns for one language
    fn pattern(&mut self, element: &Element, base: &Uri, config: &mut Config) -> CliResult<()> {
        self.leaf(element, &["lang", "country", "extension"]);
        let country = element.attribute("country").filter(|c| !c.is_empty());
        let codes = [element.attribute("lang"), Some(country.unwrap_or("xx"))];
        let is_code = |code: &str| {
            (2..=3).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_alphabetic())
        };
        let language = codes[0].and_then(|lang| LanguageTag::new(lang, None, country));
        let language = language.filter(|_| codes.into_iter().flatten().all(is_code));
        let Some(language) = language else {
            self.no_effect(
                element,
                None,
                "the attributes lang and country are not codes such as de and CH",
            );
            return Ok(());
        };
        let name = &element.text;
        let has_ending = [".xml", ".tex"].iter().any(|ending| name.ends_with(ending));
        let name = match element.attribute("extension") {
            Some("hyp") => {
                self.no_effect(
                    element,
                    None,
                    "files with patterns that Apache FOP has compiled cannot be read; use the \
                     XML file",
                );
                return Ok(());
            }
            // Then Apache FOP takes the name as it is.
            Some("xml") => name.clone(),
            _ if has_ending || name.is_empty() => name.clone(),
            _ => format!("{name}.xml"),
        };
        let file = self.reference(element, None, &name, base)?;
        config.patterns.add(language, file);
        Ok(())
    }

    /// Handle an element that is in a list of those without a setting, or unknown.
    fn without_setting(&mut self, element: &Element, list: &[(&str, Option<&str>, &str)]) {
        let entry = list.iter().find(|(name, ..)| *name == element.name);
        match entry {
            // The program does this in any case.
            Some((_, Some(usual), _)) if *usual == element.text => {
                self.leaf(element, &[]);
            }
            Some((_, _, reason)) => self.no_effect(element, None, reason),
            None => self.unknown(element, None),
        }
    }

    fn find(
        &mut self,
        id: EventId,
        severity: Severity,
        location: Location,
        about: &str,
        message: String,
    ) {
        // Repeats are recognised by the first parameter, and two entries are none.
        let Location { line, column } = location;
        let event = Event::new(id, severity, message)
            .at(location)
            .with_param("entry", format!("{line}:{column} {about}"))
            .with_param("path", self.file.display().to_string());
        self.findings.push(event);
    }

    fn unknown(&mut self, element: &Element, attribute: Option<&str>) {
        let about = describe(element, attribute);
        let message = format!("configuration: {about} is unknown");
        self.find(
            UNKNOWN,
            Severity::Warning,
            element.location,
            &about,
            message,
        );
    }

    fn no_effect(&mut self, element: &Element, attribute: Option<&str>, reason: &str) {
        let about = describe(element, attribute);
        let message = format!("configuration: {about} has no effect: {reason}");
        self.find(
            NO_EFFECT,
            Severity::Warning,
            element.location,
            &about,
            message,
        );
    }

    fn other_format(&mut self, element: &Element, message: String) {
        let about = describe(element, None);
        self.find(
            OTHER_FORMAT,
            Severity::Info,
            element.location,
            &about,
            message,
        );
    }

    fn known_attributes(&mut self, element: &Element, known: &[&str]) {
        for (name, _) in &element.attributes {
            if !known.contains(&name.as_str()) {
                self.unknown(element, Some(name));
            }
        }
    }

    /// The first of the elements with a name counts, as in Apache FOP. Returns whether
    /// this is another one.
    fn is_repeated<'e>(&mut self, element: &'e Element, seen: &mut Vec<&'e str>) -> bool {
        if seen.contains(&element.name.as_str()) {
            self.no_effect(element, None, "the element is there already");
            return true;
        }
        seen.push(&element.name);
        false
    }

    /// An element that contains a value, or nothing
    fn leaf(&mut self, element: &Element, known_attributes: &[&str]) {
        self.known_attributes(element, known_attributes);
        for child in &element.children {
            self.unknown(child, None);
        }
    }

    fn no_text(&mut self, element: &Element) {
        if !element.text.is_empty() {
            let about = format!("the text in {}", describe(element, None));
            let message = format!("configuration: {about} has no effect");
            self.find(
                NO_EFFECT,
                Severity::Warning,
                element.location,
                &about,
                message,
            );
        }
    }

    /// The error for a value that cannot be read
    fn wrong(&self, element: &Element, expected: &str) -> CliError {
        self.wrong_value(element, None, &element.text, expected)
    }

    fn wrong_value(
        &self,
        element: &Element,
        attribute: Option<&str>,
        value: &str,
        expected: &str,
    ) -> CliError {
        CliError::usage(format!(
            "{}:{}:{}: '{value}' in {} is not {expected}",
            self.file.display(),
            element.location.line,
            element.location.column,
            describe(element, attribute),
        ))
    }

    fn boolean(&self, element: &Element) -> CliResult<bool> {
        match element.text.as_str() {
            "true" => Ok(true),
            "false" => Ok(false),
            _ => Err(self.wrong(element, "true or false")),
        }
    }

    fn resolution(&self, element: &Element) -> CliResult<f64> {
        let dpi = element.text.parse::<f64>().ok();
        dpi.filter(|dpi| dpi.is_finite() && *dpi > 0.0)
            .ok_or_else(|| self.wrong(element, "a resolution"))
    }

    fn length(&self, element: &Element, attribute: &str) -> CliResult<Option<Length>> {
        let Some(value) = element.attribute(attribute) else {
            return Ok(None);
        };
        length(value).map(Some).ok_or_else(|| {
            self.wrong_value(element, Some(attribute), value, "a length such as 8.26in")
        })
    }

    /// The URI in an element, with the slash at the end that a directory needs
    fn directory_uri(&self, element: &Element, base: &Uri) -> CliResult<Uri> {
        let uri = self.reference(element, None, &element.text, base)?;
        // Apache FOP adds it always. Without it, a mistake in the name would lead to files
        // in the directory above.
        let is_file = uri.to_file_path().is_ok_and(|path| path.is_file());
        if !is_file && !uri.as_str().ends_with('/') {
            let with_slash = format!("{uri}/");
            return Uri::parse(&with_slash).map_err(|_| self.wrong(element, "a URI or a path"));
        }
        Ok(uri)
    }

    fn reference(
        &self,
        element: &Element,
        attribute: Option<&str>,
        value: &str,
        base: &Uri,
    ) -> CliResult<Uri> {
        if value.is_empty() {
            return Err(self.wrong_value(element, attribute, value, "a URI or a path"));
        }
        Uri::resolve(Some(base), value)
            .map_err(|_| self.wrong_value(element, attribute, value, "a URI or a path"))
    }
}

/// `<font>` or `the attribute kerning of <font>`
fn describe(element: &Element, attribute: Option<&str>) -> String {
    match attribute {
        Some(attribute) => format!("the attribute {attribute} of <{}>", element.name),
        None => format!("<{}>", element.name),
    }
}

/// With `<strict-configuration>`, only the settings of other formats are allowed.
fn refuse_findings(file: &Path, findings: &[Event]) -> CliResult<()> {
    let refused: Vec<String> = findings
        .iter()
        .filter(|event| event.severity >= Severity::Warning)
        .map(ToString::to_string)
        .collect();
    if refused.is_empty() {
        return Ok(());
    }
    Err(CliError::usage(format!(
        "{} has <strict-configuration>, and entries without effect:\n       {}",
        file.display(),
        refused.join("\n       ")
    )))
}

/// A length with one of the absolute units, or without a unit in points as in Apache FOP
fn length(value: &str) -> Option<Length> {
    let value = value.trim();
    let end = value
        .find(|c: char| c.is_ascii_alphabetic())
        .unwrap_or(value.len());
    let (number, unit) = value.split_at(end);
    let points = match unit {
        "" | "pt" => 1.0,
        "in" => 72.0,
        "cm" => 72.0 / 2.54,
        "mm" => 72.0 / 25.4,
        "pc" => 12.0,
        _ => return None,
    };
    let number = number.parse::<f64>().ok()? * points;
    // Longer ones than 200 inches have no meaning in PDF, and a length has a maximum.
    (number > 0.0 && number <= 14_400.0).then(|| Length::from_pt(number))
}
