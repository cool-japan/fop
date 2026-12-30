//! The options of a single conversion

use crate::error::wrong_value;
use crate::event::CancelToken;
use fop::{
    EncryptionAlgorithm, Format, JpegOptions, OutputOptions, PdfALevel, PdfOptions, PdfPermissions,
    PdfVersion, PngOptions, TransparentImages, Uri,
};
use pyo3::exceptions::{PyOverflowError, PyTypeError};
use pyo3::prelude::*;
use pyo3::pybacked::PyBackedBytes;
use pyo3::types::{PyBool, PyDict, PyFloat, PyInt, PyMapping, PyString};
use std::path::PathBuf;
use std::time::Duration;

/// All names, in the order of the documentation
const NAMES: [&str; 23] = [
    "base_url",
    "stylesheet",
    "parameters",
    "timeout",
    "cancel",
    "resolution",
    "quality",
    "pdf_version",
    "pdfa",
    "pdf_ua",
    "tagged",
    "transparent_images",
    "title",
    "author",
    "subject",
    "keywords",
    "owner_password",
    "user_password",
    "encryption",
    "forbid",
    "compress",
    "threads",
    "name",
];

/// What is not about the format
#[derive(Default)]
pub(crate) struct Options<'py> {
    pub base: Option<Uri>,
    pub stylesheet: Option<Bound<'py, PyAny>>,
    pub parameters: Vec<(String, String)>,
    pub timeout: Option<Duration>,
    pub cancel: Option<fop::CancelToken>,
    pub name: Option<String>,
}

/// Reads the keyword arguments of `function`. `None` counts as not given.
pub(crate) fn read<'py>(
    py: Python<'py>,
    function: &str,
    format: Format,
    given: Option<&Bound<'py, PyDict>>,
) -> PyResult<(Options<'py>, OutputOptions)> {
    let mut options = Options::default();
    let mut resolution = None;
    let mut quality = None;
    let mut pdf = PdfOptions::default();
    for (name, value) in given.into_iter().flatten() {
        let name: String = name.extract()?;
        let name = name.as_str();
        if !NAMES.contains(&name) {
            return Err(PyTypeError::new_err(format!(
                "{function}() has no argument '{name}'; there are: {}",
                NAMES.join(", ")
            )));
        }
        if value.is_none() {
            continue;
        }
        let wanted: &[Format] = match name {
            "base_url" | "stylesheet" | "parameters" | "timeout" | "cancel" | "name" => {
                &Format::ALL
            }
            "resolution" => &[Format::Png, Format::Jpeg],
            "quality" => &[Format::Jpeg],
            _ => &[Format::Pdf],
        };
        if !wanted.contains(&format) {
            let names: Vec<_> = wanted.iter().map(|format| format.keyword()).collect();
            return Err(wrong_value(
                py,
                format!(
                    "{name} is for the format {} only, not for {}",
                    names.join(" and "),
                    format.keyword()
                ),
            ));
        }
        let info = &mut pdf.information;
        match name {
            "base_url" => options.base = Some(base_from(&value)?),
            "stylesheet" => options.stylesheet = Some(value),
            "parameters" => options.parameters = parameters_from(&value)?,
            "timeout" => options.timeout = Some(timeout_from(&value)?),
            "cancel" => {
                let token = value.cast::<CancelToken>();
                let token = token.map_err(|_| wrong_type(name, "a fop.CancelToken", &value))?;
                options.cancel = Some(token.get().token());
            }
            "name" => options.name = Some(text(name, &value)?),
            "resolution" => resolution = Some(number(name, &value, 1, fop::MAX_RESOLUTION)?),
            "quality" => {
                let given = number(name, &value, 1, 100)?;
                quality = u8::try_from(given).ok();
            }
            "pdf_version" => {
                let names = PdfVersion::ALL.map(|version| (version.name(), version));
                pdf.version = Some(choice(name, &value, &names)?);
            }
            "pdfa" => {
                let given = text(name, &value)?;
                pdf.pdfa = Some(PdfALevel::from_name(&given).ok_or_else(|| {
                    let message = format!(
                        "pdfa: \"{given}\" is not a profile such as \"PDF/A-2b\" or \"2b\""
                    );
                    wrong_value(py, message)
                })?);
            }
            "pdf_ua" => pdf.is_ua = flag(name, &value)?,
            "tagged" => pdf.is_tagged = flag(name, &value)?,
            "transparent_images" => {
                let names = [
                    ("refuse", TransparentImages::Refuse),
                    ("flatten", TransparentImages::Flatten),
                ];
                pdf.transparent_images = Some(choice(name, &value, &names)?);
            }
            "title" => info.title = Some(text(name, &value)?),
            "author" => info.author = Some(text(name, &value)?),
            "subject" => info.subject = Some(text(name, &value)?),
            "keywords" => info.keywords = Some(text(name, &value)?),
            "owner_password" => pdf.encryption.owner_password = Some(text(name, &value)?),
            "user_password" => pdf.encryption.user_password = Some(text(name, &value)?),
            "encryption" => {
                let names = [
                    ("aes256", EncryptionAlgorithm::Aes256),
                    ("aes128", EncryptionAlgorithm::Aes128),
                    ("rc4", EncryptionAlgorithm::Rc4128),
                ];
                pdf.encryption.algorithm = Some(choice(name, &value, &names)?);
            }
            "forbid" => pdf.encryption.permissions = permissions(&value)?,
            "compress" => pdf.compress = Some(flag(name, &value)?),
            "threads" => {
                let threads = number(name, &value, 0, 1024)?;
                pdf.threads = usize::try_from(threads).ok();
            }
            _ => {}
        }
    }
    let output = match format {
        Format::Pdf => pdf.into(),
        Format::Png => PngOptions { resolution }.into(),
        Format::Jpeg => JpegOptions {
            resolution,
            quality,
        }
        .into(),
        other => other.into(),
    };
    Ok((options, output))
}

pub(crate) fn wrong_type(name: &str, expected: &str, value: &Bound<'_, PyAny>) -> PyErr {
    let kind = value.get_type();
    let kind = kind.name().map(|name| name.to_string()).unwrap_or_default();
    PyTypeError::new_err(format!("{name} must be {expected}, not {kind}"))
}

pub(crate) fn text(name: &str, value: &Bound<'_, PyAny>) -> PyResult<String> {
    let text = value.cast::<PyString>();
    let text = text.map_err(|_| wrong_type(name, "a str", value))?;
    Ok(text.to_cow()?.into_owned())
}

pub(crate) fn flag(name: &str, value: &Bound<'_, PyAny>) -> PyResult<bool> {
    value
        .extract()
        .map_err(|_| wrong_type(name, "True or False", value))
}

fn number(name: &str, value: &Bound<'_, PyAny>, least: u32, greatest: u32) -> PyResult<u32> {
    let py = value.py();
    // Python takes True for 1.
    if value.is_instance_of::<PyBool>() {
        return Err(wrong_type(name, "an int", value));
    }
    let number = match value.extract::<u32>() {
        Ok(number) => Some(number),
        Err(error) if error.is_instance_of::<PyOverflowError>(py) => None,
        Err(_) => return Err(wrong_type(name, "an int", value)),
    };
    number
        .filter(|number| (least..=greatest).contains(number))
        .ok_or_else(|| {
            let message = format!("{name} must be from {least} to {greatest}, not {value}");
            wrong_value(py, message)
        })
}

fn choice<T: Copy>(name: &str, value: &Bound<'_, PyAny>, among: &[(&str, T)]) -> PyResult<T> {
    let given = text(name, value)?;
    let found = among.iter().find(|(name, _)| *name == given);
    found.map(|(_, value)| *value).ok_or_else(|| {
        let names: Vec<_> = among
            .iter()
            .map(|(name, _)| format!("\"{name}\""))
            .collect();
        let message = format!("{name}: there is no \"{given}\", only {}", names.join(", "));
        wrong_value(value.py(), message)
    })
}

/// What a reader without the password of the owner may not do
fn permissions(value: &Bound<'_, PyAny>) -> PyResult<PdfPermissions> {
    let expected = || wrong_type("forbid", "a collection of names", value);
    // The letters of a text would be taken for names.
    if value.is_instance_of::<PyString>() {
        return Err(expected());
    }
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
    let mut permissions = PdfPermissions::default();
    for name in value.try_iter().map_err(|_| expected())? {
        *choice("forbid", &name?, &names)?(&mut permissions) = false;
    }
    Ok(permissions)
}

/// The values of an option that is a list; `None` is an empty one
pub(crate) fn list<'py>(
    name: &str,
    value: Option<&Bound<'py, PyAny>>,
) -> PyResult<Vec<Bound<'py, PyAny>>> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let wrong = || wrong_type(name, "a list", value);
    // A single path or font, whose letters or bytes would be taken for the values
    if value.is_instance_of::<PyString>() || value.extract::<PyBackedBytes>().is_ok() {
        return Err(wrong());
    }
    value.try_iter().map_err(|_| wrong())?.collect()
}

pub(crate) fn paths(name: &str, value: Option<&Bound<'_, PyAny>>) -> PyResult<Vec<PathBuf>> {
    let values = list(name, value)?.into_iter().enumerate();
    let path = |(index, value): (usize, Bound<'_, PyAny>)| {
        let path = value.extract();
        path.map_err(|_| wrong_type(&format!("{name}[{index}]"), "a path", &value))
    };
    values.map(path).collect()
}

/// The entries of an option that is a dictionary
pub(crate) fn entries<'py>(
    about: &str,
    mapping: &Bound<'py, PyMapping>,
) -> PyResult<Vec<(String, Bound<'py, PyAny>)>> {
    let mut entries = Vec::new();
    for item in mapping.items()? {
        let (name, value): (Bound<'py, PyAny>, Bound<'py, PyAny>) = item.extract()?;
        entries.push((text(&format!("a name in {about}"), &name)?, value));
    }
    Ok(entries)
}

/// The values become text, as XSLT 1.0 sees them.
fn parameters_from(value: &Bound<'_, PyAny>) -> PyResult<Vec<(String, String)>> {
    let mapping = value.cast::<PyMapping>();
    let mapping = mapping.map_err(|_| wrong_type("parameters", "a mapping", value))?;
    let mut parameters = Vec::new();
    for (name, value) in entries("parameters", mapping)? {
        let about = format!("parameters[\"{name}\"]");
        let is_bool = value.is_instance_of::<PyBool>();
        let text = if value.is_instance_of::<PyInt>() && !is_bool {
            // An enumeration has another text, but this is its number.
            value
                .call_method0("__index__")?
                .str()?
                .to_cow()?
                .into_owned()
        } else if let Ok(number) = value.cast::<PyFloat>() {
            number_text(&about, number)?
        } else {
            text(&about, &value).map_err(|_| wrong_type(&about, "a str or a number", &value))?
        };
        parameters.push((name, text));
    }
    Ok(parameters)
}

/// A number as XPath 1.0 writes it (4.2): without an exponent, which it could not read
fn number_text(about: &str, number: &Bound<'_, PyFloat>) -> PyResult<String> {
    let value = number.value();
    if value.is_infinite() {
        let message = format!("{about}: a stylesheet cannot read the number {number}");
        return Err(wrong_value(number.py(), message));
    }
    // There is no negative zero either.
    Ok(if value == 0.0 {
        "0".into()
    } else {
        value.to_string()
    })
}

pub(crate) fn timeout_from(value: &Bound<'_, PyAny>) -> PyResult<Duration> {
    let seconds = match value.extract::<f64>() {
        // An int that is greater than all floats
        Err(error) if error.is_instance_of::<PyOverflowError>(value.py()) => Some(f64::INFINITY),
        seconds => seconds.ok(),
    };
    // Python takes True for 1.
    let seconds = seconds.filter(|_| !value.is_instance_of::<PyBool>());
    let seconds = seconds.ok_or_else(|| wrong_type("timeout", "a number", value))?;
    Duration::try_from_secs_f64(seconds)
        .ok()
        .filter(|timeout| !timeout.is_zero())
        .ok_or_else(|| {
            let message = "timeout must be a number of seconds above 0 and below 2**64";
            wrong_value(value.py(), message)
        })
}

/// A URI, or the path of a file or directory as `str` or `os.PathLike`
pub(crate) fn base_from(base: &Bound<'_, PyAny>) -> PyResult<Uri> {
    let py = base.py();
    let uri = if let Ok(text) = base.extract::<String>() {
        fop::base_uri(&text)
    } else {
        let path: PathBuf = base
            .extract()
            .map_err(|_| wrong_type("base_url", "a str or a path", base))?;
        let is_directory = path.is_dir();
        fop::uri_of_file(&if is_directory { path.join("") } else { path })
    };
    uri.map_err(|error| wrong_value(py, format!("base_url: {}", error.explain())))
}
