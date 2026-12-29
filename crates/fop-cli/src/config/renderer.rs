//! `<fonts>` and `<renderers>`

use fop_fonts::{FontTriplet, Slant};
use fop_render::PdfALevel;
use fop_resources::Uri;
use std::path::PathBuf;

use super::element::Element;
use super::{describe, Config, Reader};
use crate::error::CliResult;
use crate::job::{OutputFormat, PDF_VERSIONS};

/// The fonts of a renderer
#[derive(Debug, Default, PartialEq)]
pub struct Fonts {
    pub files: Vec<FontFile>,
    /// Directory, and whether those in it count too
    pub directories: Vec<(PathBuf, bool)>,
    /// Whether to use the fonts of the system
    pub auto_detect: bool,
}

/// A font file and the names that it gets. Without any, it keeps its own.
#[derive(Debug, PartialEq)]
pub struct FontFile {
    pub path: PathBuf,
    /// The name of the font to take from a collection, instead of the first one
    pub sub_font: Option<String>,
    pub triplets: Vec<FontTriplet>,
}

/// The settings for PDF, `None` or `false` if the file does not have them
#[derive(Debug, Default, PartialEq, Eq)]
pub struct PdfConfig {
    pub compress: Option<bool>,
    pub version: Option<String>,
    pub pdfa: Option<PdfALevel>,
    /// Whether the file has to conform to PDF/UA-1
    pub is_ua: bool,
    pub owner_password: Option<String>,
    pub user_password: Option<String>,
    /// The name that `--encryption` has for it
    pub encryption: Option<&'static str>,
    /// `noprint` and so on
    pub restrictions: Vec<String>,
}

/// The restrictions in `<encryption-params>`
const RESTRICTIONS: [&str; 8] = [
    "noprint",
    "nocopy",
    "noedit",
    "noannotations",
    "nofillinforms",
    "noaccesscontent",
    "noassembledoc",
    "noprinthq",
];

/// Elements of `<renderer>` that this program has no setting for, for all formats
const WITHOUT_SETTING: &[(&str, Option<&str>, &str)] = &[
    // PDF
    ("pdf-x-mode", None, "PDF/X cannot be written"),
    ("pdf-vt-mode", None, "PDF/VT cannot be written"),
    ("output-profile", None, "there is one colour profile, sRGB"),
    (
        "disable-srgb-colorspace",
        None,
        "the colour space of the output cannot be chosen",
    ),
    (
        "merge-fonts",
        Some("false"),
        "each font of the document is embedded once",
    ),
    (
        "merge-form-fields",
        Some("false"),
        "there are no form fields",
    ),
    (
        "linearization",
        Some("false"),
        "PDF files are not linearized",
    ),
    (
        "form-xobject",
        Some("false"),
        "pages of other documents cannot be included",
    ),
    (
        "use-object-streams",
        Some("false"),
        "objects are not written in streams",
    ),
    (
        "force-uri-basic-link",
        Some("false"),
        "the kind of a link follows from its destination",
    ),
    ("sign-params", None, "PDF files cannot be signed"),
    ("version", None, "the version is a setting for PDF only"),
    // PostScript
    (
        "auto-rotate-landscape",
        Some("false"),
        "pages are not turned",
    ),
    ("language-level", Some("3"), "the output is for level 3"),
    (
        "optimize-resources",
        Some("false"),
        "each font and picture is written once in any case",
    ),
    (
        "safe-set-page-device",
        None,
        "the size of the page is set in one way",
    ),
    (
        "dsc-compliant",
        Some("true"),
        "the comments of the document structure are always written",
    ),
    (
        "jpeg-compression",
        None,
        "pictures are not compressed again",
    ),
    (
        "compress-streams",
        None,
        "the program decides what is compressed",
    ),
    (
        "acrobat-downsample",
        Some("false"),
        "pictures keep all pixels",
    ),
    ("rendering", None, "there is one quality"),
    // Images
    (
        "transparent-page-background",
        Some("false"),
        "pages are white",
    ),
    ("background-color", Some("white"), "pages are white"),
    ("anti-aliasing", Some("true"), "edges are always smooth"),
    ("rendering-quality", None, "there is one quality"),
    ("color-mode", None, "images are in RGB"),
    ("compression", None, "there is one compression"),
    // Plain text
    ("encoding", Some("UTF-8"), "text is written in UTF-8"),
];

fn mime(format: OutputFormat) -> &'static str {
    match format {
        OutputFormat::Pdf => "application/pdf",
        OutputFormat::PostScript => "application/postscript",
        OutputFormat::Text => "text/plain",
        OutputFormat::Svg => "image/svg+xml",
        OutputFormat::Png => "image/png",
        OutputFormat::Jpeg => "image/jpeg",
    }
}

/// Formats that Apache FOP can write, and this program not
const OTHER_MIME_TYPES: [&str; 14] = [
    "application/pcl",
    "application/vnd.hp-PCL",
    "application/x-pcl",
    "application/x-afp",
    "application/vnd.ibm.modcap",
    "application/rtf",
    "application/mif",
    "application/vnd.mif",
    "application/X-fop-awt-preview",
    "application/X-fop-print",
    "application/X-fop-areatree",
    "application/X-fop-intermediate-format",
    "image/tiff",
    "text/xsl",
];

const FORMATS: [OutputFormat; 6] = [
    OutputFormat::Pdf,
    OutputFormat::PostScript,
    OutputFormat::Text,
    OutputFormat::Svg,
    OutputFormat::Png,
    OutputFormat::Jpeg,
];

impl Reader<'_> {
    /// `<fonts>` in `<fop>`
    pub(super) fn global_fonts(&mut self, element: &Element, config: &mut Config) -> CliResult<()> {
        self.known_attributes(element, &[]);
        self.no_text(element);
        for child in &element.children {
            match child.name.as_str() {
                "substitutions" => self.substitutions(child, config)?,
                "referenced-fonts" => self.referenced_fonts(child),
                _ => self.unknown(child, None),
            }
        }
        Ok(())
    }

    /// An element without a value
    fn empty(&mut self, element: &Element, known_attributes: &[&str]) {
        self.leaf(element, known_attributes);
        self.no_text(element);
    }

    fn referenced_fonts(&mut self, element: &Element) {
        self.no_effect(
            element,
            None,
            "all fonts are embedded except for the standard ones",
        );
    }

    fn substitutions(&mut self, element: &Element, config: &mut Config) -> CliResult<()> {
        self.known_attributes(element, &[]);
        self.no_text(element);
        for substitution in &element.children {
            if substitution.name != "substitution" {
                self.unknown(substitution, None);
                continue;
            }
            self.known_attributes(substitution, &[]);
            let mut families = [None, None];
            for side in &substitution.children {
                let index = match side.name.as_str() {
                    "from" => 0,
                    "to" => 1,
                    _ => {
                        self.unknown(side, None);
                        continue;
                    }
                };
                self.empty(side, &["font-family", "font-style", "font-weight"]);
                for attribute in ["font-style", "font-weight"] {
                    if side
                        .attribute(attribute)
                        .is_some_and(|v| v != "normal" && v != "400")
                    {
                        self.no_effect(
                            side,
                            Some(attribute),
                            "a family is replaced in all its styles",
                        );
                    }
                }
                families[index] = side.attribute("font-family").map(str::to_string);
            }
            match families {
                [Some(from), Some(to)] => config.substitutions.push((from, to)),
                _ => self.no_effect(
                    substitution,
                    None,
                    "it needs <from> and <to> with a font-family",
                ),
            }
        }
        Ok(())
    }

    pub(super) fn renderers(
        &mut self,
        element: &Element,
        format: Option<OutputFormat>,
        font_base: &Uri,
        config: &mut Config,
    ) -> CliResult<()> {
        self.known_attributes(element, &[]);
        self.no_text(element);
        let mut is_found = false;
        for renderer in &element.children {
            if renderer.name != "renderer" {
                self.unknown(renderer, None);
                continue;
            }
            self.known_attributes(renderer, &["mime"]);
            let given = renderer.attribute("mime").unwrap_or_default();
            let is_mime = |other: &str| other.eq_ignore_ascii_case(given);
            if let Some(format) = format.filter(|format| is_mime(mime(*format))) {
                if is_found {
                    self.no_effect(renderer, None, "there is one for this format already");
                    continue;
                }
                is_found = true;
                self.renderer(renderer, format, font_base, config)?;
            } else if FORMATS.into_iter().any(|format| is_mime(mime(format))) {
                let message =
                    format!("configuration: the settings for {given} are not used in this run");
                self.other_format(renderer, message);
            } else if OTHER_MIME_TYPES.into_iter().any(is_mime) {
                let message = format!(
                    "configuration: there are settings for {given}, which cannot be written"
                );
                self.other_format(renderer, message);
            } else {
                self.unknown(renderer, Some("mime"));
            }
        }
        Ok(())
    }

    fn renderer(
        &mut self,
        element: &Element,
        format: OutputFormat,
        font_base: &Uri,
        config: &mut Config,
    ) -> CliResult<()> {
        self.no_text(element);
        let is_pdf = format == OutputFormat::Pdf;
        let mut seen = Vec::new();
        for child in &element.children {
            // There is a list for each type of content.
            if child.attribute("type").is_none() && self.is_repeated(child, &mut seen) {
                continue;
            }
            match child.name.as_str() {
                "fonts" if format == OutputFormat::Text => {
                    self.no_effect(child, None, "plain text has no fonts");
                }
                "fonts" => {
                    let fonts = config.fonts.get_or_insert_default();
                    self.fonts(child, font_base, fonts)?;
                }
                "filterList" if is_pdf => self.filters(child, &mut config.pdf),
                "version" if is_pdf => {
                    self.leaf(child, &[]);
                    if !PDF_VERSIONS.contains(&child.text.as_str()) {
                        return Err(self.wrong(child, "1.4, 1.5, 1.6 or 1.7"));
                    }
                    config.pdf.version = Some(child.text.clone());
                }
                "pdf-a-mode" if is_pdf => {
                    self.leaf(child, &[]);
                    match PdfALevel::from_name(&child.text) {
                        Some(level) => config.pdf.pdfa = Some(level),
                        None => self.no_effect(
                            child,
                            None,
                            "the profiles are PDF/A-1a, 1b, 2a, 2b, 2u, 3a, 3b and 3u",
                        ),
                    }
                }
                "pdf-ua-mode" if is_pdf => {
                    self.leaf(child, &[]);
                    match child.text.as_str() {
                        "PDF/UA-1" => config.pdf.is_ua = true,
                        _ => self.no_effect(child, None, "the profile is PDF/UA-1"),
                    }
                }
                "encryption-params" if is_pdf => self.encryption(child, &mut config.pdf)?,
                _ => self.without_setting(child, WITHOUT_SETTING),
            }
        }
        Ok(())
    }

    fn filters(&mut self, element: &Element, pdf: &mut PdfConfig) {
        self.known_attributes(element, &["type"]);
        self.no_text(element);
        let kind = element.attribute("type");
        for value in &element.children {
            if value.name != "value" {
                self.unknown(value, None);
                continue;
            }
            self.leaf(value, &[]);
            match (kind, value.text.as_str()) {
                (None, "flate") => pdf.compress = Some(true),
                (None, "null") if pdf.compress.is_none() => pdf.compress = Some(false),
                (None, _) => {
                    self.no_effect(value, None, "the filters are flate and null");
                }
                (Some(_), "flate") => {}
                (Some(_), _) => {
                    self.no_effect(value, None, "there is one filter for all content");
                }
            }
        }
    }

    fn encryption(&mut self, element: &Element, pdf: &mut PdfConfig) -> CliResult<()> {
        self.known_attributes(element, &[]);
        self.no_text(element);
        let mut seen = Vec::new();
        for child in &element.children {
            if self.is_repeated(child, &mut seen) {
                continue;
            }
            self.leaf(child, &[]);
            match child.name.as_str() {
                "owner-password" => pdf.owner_password = Some(child.text.clone()),
                "user-password" => pdf.user_password = Some(child.text.clone()),
                "encryption-length" => {
                    let bits = child.text.parse::<u16>().ok();
                    let bits = bits.filter(|bits| bits % 8 == 0 && (40..=256).contains(bits));
                    pdf.encryption = Some(match bits {
                        Some(256) => "aes256",
                        Some(128) => "aes128",
                        Some(bits) if bits < 128 => {
                            self.no_effect(child, None, "the shortest key has 128 bits, with RC4");
                            "rc4"
                        }
                        _ => return Err(self.wrong(child, "40, 128 or 256")),
                    });
                }
                "encrypt-metadata" if child.text == "true" => {}
                "encrypt-metadata" => {
                    self.no_effect(child, None, "metadata is always encrypted");
                }
                name if RESTRICTIONS.contains(&name) => {
                    // The element alone says it. Another reading of `false` would be a
                    // guess about what is allowed.
                    if !matches!(child.text.as_str(), "" | "true") {
                        return Err(self.wrong(child, "empty"));
                    }
                    pdf.restrictions.push(name.to_string());
                }
                _ => self.unknown(child, None),
            }
        }
        Ok(())
    }

    fn fonts(&mut self, element: &Element, base: &Uri, fonts: &mut Fonts) -> CliResult<()> {
        self.known_attributes(element, &[]);
        self.no_text(element);
        for child in &element.children {
            match child.name.as_str() {
                "font" => {
                    if let Some(font) = self.font(child, base)? {
                        fonts.files.push(font);
                    }
                }
                "directory" => {
                    self.leaf(child, &["recursive"]);
                    let recursive = match child.attribute("recursive") {
                        None | Some("false") => false,
                        Some("true") => true,
                        Some(value) => {
                            return Err(self.wrong_value(
                                child,
                                Some("recursive"),
                                value,
                                "true or false",
                            ))
                        }
                    };
                    let uri = self.reference(child, None, &child.text, base)?;
                    match uri.to_file_path() {
                        Ok(path) if path.is_dir() => fonts.directories.push((path, recursive)),
                        _ => self.no_effect(child, None, "there is no such directory"),
                    }
                }
                "auto-detect" => {
                    self.empty(child, &[]);
                    fonts.auto_detect = true;
                }
                "referenced-fonts" => self.referenced_fonts(child),
                _ => self.unknown(child, None),
            }
        }
        Ok(())
    }

    fn font(&mut self, element: &Element, base: &Uri) -> CliResult<Option<FontFile>> {
        // Name, the values that say what is done anyway, and why others have no effect
        const ATTRIBUTES: [(&str, &[&str], &str); 12] = [
            ("metrics-url", &[], "the font file has the metrics"),
            ("metrics-file", &[], "the font file has the metrics"),
            ("kerning", &["yes", "true"], "pairs are always kerned"),
            (
                "advanced",
                &["yes", "true"],
                "complex scripts are always set",
            ),
            (
                "embedding-mode",
                &["auto", "subset"],
                "only the glyphs in use are embedded",
            ),
            (
                "encoding-mode",
                &["auto", "cid"],
                "characters are always encoded in the same way",
            ),
            ("embed-as-type1", &["false"], "fonts keep their kind"),
            ("simulate-style", &["false"], "styles are not simulated"),
            (
                "svg",
                &["true"],
                "the output format decides which glyphs can be shown",
            ),
            ("embed-url-pfb", &[], "Type 1 fonts cannot be used"),
            ("embed-url-afm", &[], "Type 1 fonts cannot be used"),
            ("embed-url-pfm", &[], "Type 1 fonts cannot be used"),
        ];
        for (name, value) in &element.attributes {
            if matches!(name.as_str(), "embed-url" | "embed-file" | "sub-font") {
                continue;
            }
            match ATTRIBUTES.iter().find(|(known, ..)| known == name) {
                Some((_, usual, _)) if usual.contains(&value.as_str()) => {}
                Some((_, _, reason)) => self.no_effect(element, Some(name), reason),
                None => self.unknown(element, Some(name)),
            }
        }
        self.no_text(element);

        let mut triplets = Vec::new();
        for child in &element.children {
            if child.name != "font-triplet" {
                self.unknown(child, None);
                continue;
            }
            self.empty(child, &["name", "style", "weight"]);
            triplets.push(self.triplet(child)?);
        }

        let attribute = if element.attribute("embed-url").is_some() {
            "embed-url"
        } else {
            "embed-file"
        };
        let Some(url) = element.attribute(attribute) else {
            self.no_effect(element, None, "it needs the attribute embed-url");
            return Ok(None);
        };
        let uri = self.reference(element, Some(attribute), url, base)?;
        let path = match uri.to_file_path() {
            Ok(path) if path.is_file() => path,
            _ => {
                let about = describe(element, Some(attribute));
                self.no_effect(element, None, &format!("{about} names no file: {url}"));
                return Ok(None);
            }
        };
        let sub_font = element.attribute("sub-font").map(str::to_string);
        if sub_font.is_some() && triplets.is_empty() {
            let reason = "without names, all fonts of the collection are used";
            self.no_effect(element, Some("sub-font"), reason);
        }
        Ok(Some(FontFile {
            path,
            sub_font,
            triplets,
        }))
    }

    fn triplet(&self, element: &Element) -> CliResult<FontTriplet> {
        let family = element.attribute("name").unwrap_or_default().trim();
        if family.is_empty() {
            return Err(self.wrong_value(element, Some("name"), "", "the name of a font family"));
        }
        let slant = match element.attribute("style").unwrap_or("normal") {
            "normal" => Slant::Normal,
            "italic" => Slant::Italic,
            "oblique" => Slant::Oblique,
            "backslant" => Slant::Backslant,
            other => {
                let expected = "normal, italic, oblique or backslant";
                return Err(self.wrong_value(element, Some("style"), other, expected));
            }
        };
        let weight = match element.attribute("weight").unwrap_or("normal") {
            "normal" => 400,
            "bold" => 700,
            other => other
                .parse::<u16>()
                .ok()
                .filter(|weight| (1..=1000).contains(weight))
                .ok_or_else(|| {
                    let expected = "normal, bold or a number such as 700";
                    self.wrong_value(element, Some("weight"), other, expected)
                })?,
        };
        Ok(FontTriplet {
            family: family.to_string(),
            weight,
            slant,
        })
    }
}
