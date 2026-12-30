//! The exceptions of the module

use fop::{Error, ErrorKind};
use pyo3::exceptions::{PyOSError, PyRuntimeError, PyTimeoutError, PyValueError};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyDict, PyTuple, PyType};

/// The classes. All derive from the first one, and that from `RuntimeError`.
struct Classes {
    fop: Py<PyType>,
    document: Py<PyType>,
    stylesheet: Py<PyType>,
    conformance: Py<PyType>,
    stopped: Py<PyType>,
    limit: Py<PyType>,
    timeout: Py<PyType>,
    cancelled: Py<PyType>,
    option: Py<PyType>,
    file: Py<PyType>,
}

/// Names of the attributes that every exception has, `None` if there is nothing to say
const ATTRIBUTES: [&str; 5] = ["kind", "file", "line", "column", "code"];

fn classes(py: Python<'_>) -> PyResult<&'static Classes> {
    static CLASSES: PyOnceLock<Classes> = PyOnceLock::new();
    CLASSES.get_or_try_init(py, || {
        let new = |name: &str, doc: &str, bases: &[&Bound<'_, PyType>]| {
            let members = PyDict::new(py);
            members.set_item("__module__", "fop")?;
            members.set_item("__doc__", doc)?;
            for name in ATTRIBUTES {
                members.set_item(name, py.None())?;
            }
            let bases = PyTuple::new(py, bases)?;
            let class = py.get_type::<PyType>().call1((name, bases, members))?;
            PyResult::Ok(class.cast_into::<PyType>()?.unbind())
        };
        let fop = new(
            "FopError",
            "A document cannot be converted; the base of all exceptions of this module",
            &[&py.get_type::<PyRuntimeError>()],
        )?;
        let base = fop.bind(py);
        let stopped = new(
            "StoppedError",
            "The conversion was stopped, by an event or for the reason in the derived class",
            &[base],
        )?;
        let stop = stopped.bind(py);
        Ok(Classes {
            document: new(
                "DocumentError",
                "The document is not well-formed XML or not XSL-FO",
                &[base],
            )?,
            stylesheet: new(
                "StylesheetError",
                "The stylesheet has an error, or ended the transformation itself",
                &[base],
            )?,
            conformance: new(
                "ConformanceError",
                "The document cannot conform to PDF/A or PDF/UA",
                &[base],
            )?,
            limit: new(
                "LimitError",
                "The document needs more of something than the limits allow",
                &[stop],
            )?,
            timeout: new(
                "TimeoutExceeded",
                "The time for the conversion was over",
                &[stop, &py.get_type::<PyTimeoutError>()],
            )?,
            cancelled: new(
                "CancelledError",
                "Somebody has called CancelToken.cancel()",
                &[stop],
            )?,
            option: new(
                "OptionError",
                "An option or the configuration file has a wrong value",
                &[base, &py.get_type::<PyValueError>()],
            )?,
            file: new(
                "FileError",
                "A file cannot be read or written",
                &[base, &py.get_type::<PyOSError>()],
            )?,
            fop: fop.clone_ref(py),
            stopped: stopped.clone_ref(py),
        })
    })
}

/// Adds the classes to the module.
pub(crate) fn add_to(module: &Bound<'_, PyModule>) -> PyResult<()> {
    let all = classes(module.py())?;
    for (name, class) in [
        ("FopError", &all.fop),
        ("DocumentError", &all.document),
        ("StylesheetError", &all.stylesheet),
        ("ConformanceError", &all.conformance),
        ("StoppedError", &all.stopped),
        ("LimitError", &all.limit),
        ("TimeoutExceeded", &all.timeout),
        ("CancelledError", &all.cancelled),
        ("OptionError", &all.option),
        ("FileError", &all.file),
    ] {
        module.add(name, class)?;
    }
    Ok(())
}

/// Makes the exception for an error.
pub fn to_python(py: Python<'_>, error: &Error) -> PyErr {
    match raise(py, error) {
        Ok(raised) | Err(raised) => raised,
    }
}

fn raise(py: Python<'_>, error: &Error) -> PyResult<PyErr> {
    let all = classes(py)?;
    let class = match error.kind() {
        ErrorKind::Options => &all.option,
        ErrorKind::Io => &all.file,
        ErrorKind::Document => &all.document,
        ErrorKind::Stylesheet => &all.stylesheet,
        ErrorKind::Conformance => &all.conformance,
        ErrorKind::Limit => &all.limit,
        ErrorKind::Timeout => &all.timeout,
        ErrorKind::Cancelled => &all.cancelled,
        ErrorKind::Event => &all.stopped,
        _ => &all.fop,
    };
    let advice = match error.code() {
        Some(Error::EXTERNAL_ENTITY) => {
            "; to allow it, give the Engine the directory in allow, a resolver or catalogs"
        }
        Some("stylesheet-memory") => "; the limit max_stylesheet_memory sets another maximum",
        Some(Error::FONT_MISSING) => {
            "; to give a font, use fonts, font_dirs or system_fonts=True of the Engine"
        }
        _ => "",
    };
    let message = format!("{}{advice}", error.explain());
    let raised = class.bind(py).call1((message,))?;
    raised.setattr("kind", error.kind().name())?;
    raised.setattr("file", error.file())?;
    raised.setattr("line", error.location().map(|place| place.line))?;
    raised.setattr("column", error.location().map(|place| place.column))?;
    raised.setattr("code", error.code())?;
    Ok(PyErr::from_value(raised))
}

fn simple(py: Python<'_>, kind: ErrorKind, message: String) -> PyErr {
    let make = || {
        let all = classes(py)?;
        let class = match kind {
            ErrorKind::Io => &all.file,
            _ => &all.option,
        };
        let raised = class.bind(py).call1((message,))?;
        raised.setattr("kind", kind.name())?;
        PyResult::Ok(PyErr::from_value(raised))
    };
    match make() {
        Ok(raised) | Err(raised) => raised,
    }
}

/// `OptionError`, for a value that is not possible
pub(crate) fn wrong_value(py: Python<'_>, message: impl Into<String>) -> PyErr {
    simple(py, ErrorKind::Options, message.into())
}

/// `FileError`, for something that does not exist
pub(crate) fn no_file(py: Python<'_>, message: impl Into<String>) -> PyErr {
    simple(py, ErrorKind::Io, message.into())
}
