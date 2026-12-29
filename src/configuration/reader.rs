//! From the elements of the file to a [`Configuration`]

use super::element::Element;
use super::{Configuration, ConfigurationText, NO_EFFECT};
use crate::error::{place_of, Error, ErrorContext, ErrorKind, Result};
use crate::{uri_of_file, Format};
use fop_context::{Event, EventId, Location, Severity};
use fop_fonts::FontSource;
use fop_fonts::LanguageTag;
use fop_resources::{ResourceError, ResourceKind, ResourceRequest, Uri};
use fop_types::Length;
use std::path::Path;

/// An element, attribute or value that Apache FOP does not know either
const UNKNOWN: EventId = EventId::new("config.unknown");
/// A part of the file that the parser leaves out
const NOT_READ: EventId = EventId::new("config.not-read");
/// The settings of another output format
const OTHER_FORMAT: EventId = EventId::new("config.other-format");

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

impl Configuration {
    /// Reads a file of Apache FOP (`fop.xconf`) for output in `format`, or for none. The
    /// result is for this format only.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Io`], and [`ErrorKind::Options`] if the file is not XML, if a value in it
    /// cannot be read, or if it has `<strict-configuration>` and entries without effect
    pub fn read(path: &Path, format: Option<Format>) -> Result<Self> {
        let name = path.display();
        let document = std::fs::read(path).or_error(ErrorKind::Io, || {
            format!("Failed to read the configuration file {name}")
        });
        let name = name.to_string();
        let document = document.map_err(|error| error.in_file(Some(name.clone())))?;
        Self::interpret(&document, &name, uri_of_file(path)?, None, format)
    }

    /// The same for a file whose content is in memory
    ///
    /// # Errors
    ///
    /// Those of [`Self::read`], except [`ErrorKind::Io`]
    pub fn from_text(text: ConfigurationText<'_>, format: Option<Format>) -> Result<Self> {
        let uri = text.uri.clone();
        Self::interpret(text.document, text.name, uri, Some(text), format)
    }

    fn interpret(
        document: &[u8],
        name: &str,
        uri: Uri,
        text: Option<ConfigurationText<'_>>,
        format: Option<Format>,
    ) -> Result<Self> {
        let (root, warnings) = Element::parse(document).map_err(|error| {
            Error::options(format!("The configuration file {name} is not XML"))
                .at(place_of(&error))
                .in_file(Some(name.to_string()))
                .because(error)
        })?;
        if root.name != "fop" {
            let message = format!(
                "{name} is not a configuration file: the root element is <{}>, not <fop>",
                root.name
            );
            let error = Error::options(message).at(Some(root.location));
            return Err(error.in_file(Some(name.to_string())));
        }
        let mut reader = Reader {
            file: name,
            directory: uri,
            text,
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
pub(super) struct Reader<'a> {
    pub(super) file: &'a str,
    /// The URI of the file, to which references are relative
    directory: Uri,
    /// Where fonts without a path come from, if they can
    text: Option<ConfigurationText<'a>>,
    findings: Vec<Event>,
}

impl Reader<'_> {
    fn interpret(mut self, root: &Element, format: Option<Format>) -> Result<Configuration> {
        let mut config = Configuration::default();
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
    fn pattern(&mut self, element: &Element, base: &Uri, config: &mut Configuration) -> Result<()> {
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
    pub(super) fn without_setting(
        &mut self,
        element: &Element,
        list: &[(&str, Option<&str>, &str)],
    ) {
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
            .with_param("path", self.file);
        self.findings.push(event);
    }

    pub(super) fn unknown(&mut self, element: &Element, attribute: Option<&str>) {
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

    pub(super) fn no_effect(&mut self, element: &Element, attribute: Option<&str>, reason: &str) {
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

    pub(super) fn other_format(&mut self, element: &Element, message: String) {
        let about = describe(element, None);
        self.find(
            OTHER_FORMAT,
            Severity::Info,
            element.location,
            &about,
            message,
        );
    }

    pub(super) fn known_attributes(&mut self, element: &Element, known: &[&str]) {
        for (name, _) in &element.attributes {
            if !known.contains(&name.as_str()) {
                self.unknown(element, Some(name));
            }
        }
    }

    /// The first of the elements with a name counts, as in Apache FOP. Returns whether
    /// this is another one.
    pub(super) fn is_repeated<'e>(
        &mut self,
        element: &'e Element,
        seen: &mut Vec<&'e str>,
    ) -> bool {
        if seen.contains(&element.name.as_str()) {
            self.no_effect(element, None, "the element is there already");
            return true;
        }
        seen.push(&element.name);
        false
    }

    /// An element that contains a value, or nothing
    pub(super) fn leaf(&mut self, element: &Element, known_attributes: &[&str]) {
        self.known_attributes(element, known_attributes);
        for child in &element.children {
            self.unknown(child, None);
        }
    }

    pub(super) fn no_text(&mut self, element: &Element) {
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
    pub(super) fn wrong(&self, element: &Element, expected: &str) -> Error {
        self.wrong_value(element, None, &element.text, expected)
    }

    pub(super) fn wrong_value(
        &self,
        element: &Element,
        attribute: Option<&str>,
        value: &str,
        expected: &str,
    ) -> Error {
        let file = self.file;
        let Location { line, column } = element.location;
        let about = describe(element, attribute);
        Error::options(format!(
            "{file}:{line}:{column}: '{value}' in {about} is not {expected}"
        ))
        .at(Some(element.location))
        .in_file(Some(file.to_string()))
    }

    fn boolean(&self, element: &Element) -> Result<bool> {
        match element.text.as_str() {
            "true" => Ok(true),
            "false" => Ok(false),
            _ => Err(self.wrong(element, "true or false")),
        }
    }

    fn resolution(&self, element: &Element) -> Result<f64> {
        let dpi = element.text.parse::<f64>().ok();
        dpi.filter(|dpi| dpi.is_finite() && *dpi > 0.0)
            .ok_or_else(|| self.wrong(element, "a resolution"))
    }

    fn length(&self, element: &Element, attribute: &str) -> Result<Option<Length>> {
        let Some(value) = element.attribute(attribute) else {
            return Ok(None);
        };
        length(value).map(Some).ok_or_else(|| {
            self.wrong_value(element, Some(attribute), value, "a length such as 8.26in")
        })
    }

    /// The URI in an element, with the slash at the end that a directory needs
    fn directory_uri(&self, element: &Element, base: &Uri) -> Result<Uri> {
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

    /// The name and the content of a font
    pub(super) fn font_at(
        &self,
        uri: &Uri,
    ) -> std::result::Result<(String, FontSource), ResourceError> {
        if let Ok(path) = uri.to_file_path() {
            let name = path.display().to_string();
            let source = path.is_file().then_some(FontSource::File(path));
            return Ok((name, source.ok_or(ResourceError::NotFound)?));
        }
        let text = self.text.ok_or(ResourceError::NotFound)?;
        let request = ResourceRequest {
            uri,
            kind: ResourceKind::Font,
            max_bytes: text.max_font_bytes,
        };
        let data = text.resolver.resolve(&request)?;
        Ok((uri.to_string(), FontSource::Memory(data.bytes)))
    }

    pub(super) fn reference(
        &self,
        element: &Element,
        attribute: Option<&str>,
        value: &str,
        base: &Uri,
    ) -> Result<Uri> {
        if value.is_empty() {
            return Err(self.wrong_value(element, attribute, value, "a URI or a path"));
        }
        Uri::resolve(Some(base), value)
            .map_err(|_| self.wrong_value(element, attribute, value, "a URI or a path"))
    }
}

/// `<font>` or `the attribute kerning of <font>`
pub(super) fn describe(element: &Element, attribute: Option<&str>) -> String {
    match attribute {
        Some(attribute) => format!("the attribute {attribute} of <{}>", element.name),
        None => format!("<{}>", element.name),
    }
}

/// With `<strict-configuration>`, only the settings of other formats are allowed.
fn refuse_findings(file: &str, findings: &[Event]) -> Result<()> {
    let refused: Vec<String> = findings
        .iter()
        .filter(|event| event.severity >= Severity::Warning)
        .map(ToString::to_string)
        .collect();
    if refused.is_empty() {
        return Ok(());
    }
    let refused = refused.join("\n       ");
    let message =
        format!("{file} has <strict-configuration>, and entries without effect:\n       {refused}");
    Err(Error::options(message).in_file(Some(file.to_string())))
}

/// A length with one of the absolute units, or without a unit in points as in Apache FOP
pub(super) fn length(value: &str) -> Option<Length> {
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
