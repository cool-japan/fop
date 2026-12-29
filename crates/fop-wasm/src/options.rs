//! The options of a conversion, from the object that JavaScript gives

use crate::error::Failure;
use fop::{
    EncryptionAlgorithm, Format, JpegOptions, OutputOptions, PdfALevel, PdfOptions, PdfPermissions,
    PdfVersion, PngOptions, Severity, TransparentImages,
};
use serde_json::Value;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// All names, in the order of the documentation
pub const NAMES: [&str; 21] = [
    "format",
    "stylesheet",
    "parameters",
    "name",
    "resolution",
    "quality",
    "title",
    "author",
    "subject",
    "keywords",
    "creationDate",
    "pdfVersion",
    "pdfa",
    "pdfUa",
    "tagged",
    "transparentImages",
    "ownerPassword",
    "userPassword",
    "encryption",
    "forbid",
    "compress",
];

/// A value of an option
#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    /// Anything that JSON has. A `Date` is its number of milliseconds.
    Value(Value),
    /// The content of a `Uint8Array`
    Bytes(Vec<u8>),
}

impl From<Value> for Item {
    fn from(value: Value) -> Self {
        Self::Value(value)
    }
}

/// An XML file that the program names or hands over
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XmlFile {
    /// The name of a resource
    Name(String),
    /// The content, decoded
    Text(String),
    /// The content in the encoding that it declares
    Bytes(Vec<u8>),
}

impl XmlFile {
    /// A text is the content if it begins with `<`, which no URI contains.
    pub(crate) fn from_item(name: &str, item: Item) -> Result<Self, Failure> {
        match item {
            Item::Bytes(bytes) => Ok(Self::Bytes(bytes)),
            Item::Value(Value::String(text)) => {
                let start = text.trim_start_matches(['\u{FEFF}', ' ', '\t', '\r', '\n']);
                Ok(if start.starts_with('<') {
                    Self::Text(text)
                } else {
                    Self::Name(text)
                })
            }
            Item::Value(value) => Err(wrong(name, "a string or a Uint8Array", &value)),
        }
    }
}

/// What to do with a document
#[derive(Debug, Clone, PartialEq)]
pub struct Options {
    /// The format, and what is only about it
    pub output: OutputOptions,
    /// Makes the XSL-FO document from the one that is given
    pub stylesheet: Option<XmlFile>,
    /// Parameters of the stylesheet
    pub parameters: Vec<(String, String)>,
    /// The name of the document for messages
    pub name: Option<String>,
}

impl From<Format> for Options {
    fn from(format: Format) -> Self {
        Self {
            output: format.into(),
            stylesheet: None,
            parameters: Vec::new(),
            name: None,
        }
    }
}

impl Options {
    /// Reads the entries of the object. `null` counts as not given.
    ///
    /// # Errors
    ///
    /// `options` for a name that does not exist, a value that is not possible, and an option
    /// that is not for the format
    pub fn from_items(items: Vec<(String, Item)>) -> Result<Self, Failure> {
        let mut format = Format::Pdf;
        let mut given = Vec::new();
        for (name, item) in items {
            if !NAMES.contains(&name.as_str()) {
                let names = NAMES.join(", ");
                let message = format!("there is no option {name}; there are: {names}");
                return Err(Failure::options(message));
            }
            match item {
                Item::Value(Value::Null) => {}
                Item::Value(value) if name == "format" => format = format_from(&value)?,
                item => given.push((name, item)),
            }
        }
        let mut options = Self::from(format);
        let mut raster = JpegOptions::default();
        let mut pdf = PdfOptions::default();
        for (name, item) in given {
            let name = name.as_str();
            let wanted: &[Format] = match name {
                "stylesheet" | "parameters" | "name" => &Format::ALL,
                "resolution" => &[Format::Png, Format::Jpeg],
                "quality" => &[Format::Jpeg],
                _ => &[Format::Pdf],
            };
            if !wanted.contains(&format) {
                let names: Vec<_> = wanted.iter().map(|format| format.keyword()).collect();
                return Err(Failure::options(format!(
                    "{name} is for the format {} only, not for {}",
                    names.join(" and "),
                    format.keyword()
                )));
            }
            if name == "stylesheet" {
                options.stylesheet = Some(XmlFile::from_item(name, item)?);
                continue;
            }
            let value = match item {
                Item::Value(value) => value,
                Item::Bytes(_) => {
                    return Err(Failure::options(format!("{name} cannot be a Uint8Array")))
                }
            };
            match name {
                "parameters" => options.parameters = parameters(&value)?,
                "name" => options.name = Some(text(name, &value)?),
                "resolution" => {
                    raster.resolution = Some(number(name, &value, fop::MAX_RESOLUTION)?);
                }
                "quality" => raster.quality = u8::try_from(number(name, &value, 100)?).ok(),
                _ => pdf_option(&mut pdf, name, &value)?,
            }
        }
        match &mut options.output {
            OutputOptions::Pdf(output) => *output = pdf,
            OutputOptions::Png(output) => {
                *output = PngOptions {
                    resolution: raster.resolution,
                }
            }
            OutputOptions::Jpeg(output) => *output = raster,
            _ => {}
        }
        Ok(options)
    }
}

fn pdf_option(pdf: &mut PdfOptions, name: &str, value: &Value) -> Result<(), Failure> {
    let info = &mut pdf.information;
    match name {
        "title" => info.title = Some(text(name, value)?),
        "author" => info.author = Some(text(name, value)?),
        "subject" => info.subject = Some(text(name, value)?),
        "keywords" => info.keywords = Some(text(name, value)?),
        "creationDate" => pdf.produced_at = Some(time(name, value)?),
        "pdfVersion" => {
            let versions = PdfVersion::ALL.map(|version| (version.name(), version));
            pdf.version = Some(choice(name, value, &versions)?);
        }
        "pdfa" => {
            let given = text(name, value)?;
            pdf.pdfa = Some(PdfALevel::from_name(&given).ok_or_else(|| {
                Failure::options(format!(
                    "pdfa: \"{given}\" is not a profile such as \"PDF/A-2b\" or \"2b\""
                ))
            })?);
        }
        "pdfUa" => pdf.is_ua = flag(name, value)?,
        "tagged" => pdf.is_tagged = flag(name, value)?,
        "transparentImages" => {
            let ways = [
                ("refuse", TransparentImages::Refuse),
                ("flatten", TransparentImages::Flatten),
            ];
            pdf.transparent_images = Some(choice(name, value, &ways)?);
        }
        "ownerPassword" => pdf.encryption.owner_password = Some(text(name, value)?),
        "userPassword" => pdf.encryption.user_password = Some(text(name, value)?),
        "encryption" => {
            let algorithms = [
                ("aes256", EncryptionAlgorithm::Aes256),
                ("aes128", EncryptionAlgorithm::Aes128),
                ("rc4", EncryptionAlgorithm::Rc4128),
            ];
            pdf.encryption.algorithm = Some(choice(name, value, &algorithms)?);
        }
        "forbid" => pdf.encryption.permissions = permissions(value)?,
        "compress" => pdf.compress = Some(flag(name, value)?),
        // All others are read above.
        _ => return Err(Failure::options(format!("there is no option {name}"))),
    }
    Ok(())
}

/// The formats that this module can write
pub(crate) fn formats() -> impl Iterator<Item = Format> {
    let is_possible = |format: &Format| cfg!(feature = "raster") || !format.is_raster();
    Format::ALL.into_iter().filter(is_possible)
}

fn format_from(value: &Value) -> Result<Format, Failure> {
    let formats: Vec<_> = formats().map(|format| (format.keyword(), format)).collect();
    choice("format", value, &formats)
}

fn wrong(name: &str, expected: &str, value: &Value) -> Failure {
    Failure::options(format!("{name} must be {expected}, not {value}"))
}

pub(crate) fn text(name: &str, value: &Value) -> Result<String, Failure> {
    let text = value.as_str().map(str::to_string);
    text.ok_or_else(|| wrong(name, "a string", value))
}

fn flag(name: &str, value: &Value) -> Result<bool, Failure> {
    let flag = value.as_bool();
    flag.ok_or_else(|| wrong(name, "true or false", value))
}

/// A whole number from 1 to `greatest`
fn number(name: &str, value: &Value, greatest: u32) -> Result<u32, Failure> {
    let number = value.as_u64().and_then(|number| u32::try_from(number).ok());
    let number = number.filter(|number| (1..=greatest).contains(number));
    number.ok_or_else(|| {
        let expected = format!("a whole number from 1 to {greatest}");
        wrong(name, &expected, value)
    })
}

fn choice<T: Copy>(name: &str, value: &Value, among: &[(&str, T)]) -> Result<T, Failure> {
    let given = text(name, value)?;
    let found = among.iter().find(|(name, _)| *name == given);
    found.map(|(_, value)| *value).ok_or_else(|| {
        let names: Vec<_> = among
            .iter()
            .map(|(name, _)| format!("\"{name}\""))
            .collect();
        let names = names.join(", ");
        Failure::options(format!("{name}: there is no \"{given}\", only {names}"))
    })
}

pub(crate) fn severity(name: &str, value: &Value) -> Result<Severity, Failure> {
    let severities = [
        Severity::Info,
        Severity::Warning,
        Severity::Error,
        Severity::Fatal,
    ]
    .map(|severity| (severity.to_string(), severity));
    let severities = severities
        .each_ref()
        .map(|(name, severity)| (name.as_str(), *severity));
    choice(name, value, &severities)
}

/// A number of milliseconds since 1970, which a `Date` is too
fn time(name: &str, value: &Value) -> Result<SystemTime, Failure> {
    let time = value.as_f64().and_then(|milliseconds| {
        let since = Duration::try_from_secs_f64(milliseconds / 1000.0).ok()?;
        UNIX_EPOCH.checked_add(since)
    });
    time.ok_or_else(|| wrong(name, "a Date from 1970 on, or its milliseconds", value))
}

/// What a reader without the password of the owner may not do
fn permissions(value: &Value) -> Result<PdfPermissions, Failure> {
    type Field = fn(&mut PdfPermissions) -> &mut bool;
    let names: [(&str, Field); 8] = [
        ("print", |all| &mut all.allow_print),
        ("print-high-quality", |all| {
            &mut all.allow_print_high_quality
        }),
        ("copy", |all| &mut all.allow_copy),
        ("modify", |all| &mut all.allow_modify),
        ("annotate", |all| &mut all.allow_annotations),
        ("fill-forms", |all| &mut all.allow_fill_forms),
        ("accessibility", |all| &mut all.allow_accessibility),
        ("assemble", |all| &mut all.allow_assemble),
    ];
    let list = value.as_array();
    let list = list.ok_or_else(|| wrong("forbid", "an array of names", value))?;
    let mut permissions = PdfPermissions::default();
    for name in list {
        *choice("forbid", name, &names)?(&mut permissions) = false;
    }
    Ok(permissions)
}

/// The values become text, as XSLT 1.0 sees them.
fn parameters(value: &Value) -> Result<Vec<(String, String)>, Failure> {
    let entries = value.as_object();
    let entries = entries.ok_or_else(|| wrong("parameters", "an object", value))?;
    let mut parameters = Vec::new();
    for (name, value) in entries {
        let text = match value {
            Value::Null => continue,
            Value::String(text) => text.clone(),
            Value::Number(number) => number_text(number),
            value => {
                let about = format!("parameters.{name}");
                return Err(wrong(&about, "a string or a number", value));
            }
        };
        parameters.push((name.clone(), text));
    }
    Ok(parameters)
}

/// A number as XPath 1.0 writes it (4.2): without an exponent, which it could not read
fn number_text(number: &serde_json::Number) -> String {
    match number.as_f64() {
        // There is no negative zero either.
        Some(0.0) => "0".into(),
        Some(value) if !(number.is_i64() || number.is_u64()) => value.to_string(),
        _ => number.to_string(),
    }
}
