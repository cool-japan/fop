//! Documents and outputs as Python programs have them

use crate::caller::Caller;
use crate::error::wrong_value;
use fop::{Format, Input, Stylesheet};
use pyo3::exceptions::{PyOSError, PyTypeError};
use pyo3::prelude::*;
use pyo3::pybacked::PyBackedBytes;
use pyo3::types::{PyMemoryView, PyString};
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::Arc;

/// An XSL-FO document, an XML document or a stylesheet
pub(crate) enum Source {
    Text(String),
    Bytes(PyBackedBytes),
    File(PathBuf),
}

impl Source {
    /// Takes a `str` with the document, `bytes` or another buffer, a path as `os.PathLike`, or an object with
    /// `read()`. The second value is the name of that object, if it has one.
    pub fn new(source: &Bound<'_, PyAny>) -> PyResult<(Self, Option<String>)> {
        if let Some(source) = Self::data(source)? {
            return Ok((source, None));
        }
        if source.hasattr("read")? {
            let name = source.getattr("name").ok();
            let name = name.and_then(|name| name.extract::<String>().ok());
            let data = source.call_method0("read")?;
            let content = Self::data(&data)?;
            let content = content.ok_or_else(|| {
                PyTypeError::new_err("read() of the document has returned neither str nor bytes")
            })?;
            return Ok((content, name));
        }
        if let Ok(path) = source.extract::<PathBuf>() {
            return Ok((Self::File(path), None));
        }
        let kind = source.get_type();
        Err(PyTypeError::new_err(format!(
            "a document must be a str or bytes with its content, a pathlib.Path or a file \
             object, not {}",
            kind.name()?
        )))
    }

    fn data(source: &Bound<'_, PyAny>) -> PyResult<Option<Self>> {
        if let Ok(text) = source.cast::<PyString>() {
            return Ok(Some(Self::Text(text.to_cow()?.into_owned())));
        }
        if let Ok(bytes) = source.extract::<PyBackedBytes>() {
            return Ok(Some(Self::Bytes(bytes)));
        }
        // Any other object with a buffer, such as a memoryview or a mapped file
        let Ok(view) = PyMemoryView::from(source) else {
            return Ok(None);
        };
        let bytes = view.call_method0("tobytes")?;
        Ok(Some(Self::Bytes(bytes.extract::<PyBackedBytes>()?)))
    }

    pub fn input(&self) -> Input<'_> {
        match self {
            Self::Text(text) => Input::text(text),
            Self::Bytes(bytes) => Input::bytes(&bytes[..]),
            Self::File(path) => Input::file(path),
        }
    }

    pub fn stylesheet(&self) -> Stylesheet<'_> {
        match self {
            Self::Text(text) => Stylesheet::text(text),
            Self::Bytes(bytes) => Stylesheet::bytes(&bytes[..]),
            Self::File(path) => Stylesheet::file(path),
        }
    }
}

/// Where the output goes
pub(crate) enum Destination {
    File(PathBuf),
    /// An object with `write()`
    Stream(Py<PyAny>),
    /// Called with the number of each page and its bytes
    Function(Py<PyAny>),
}

impl Destination {
    pub fn new(output: &Bound<'_, PyAny>) -> PyResult<Self> {
        if let Ok(path) = output.extract::<PathBuf>() {
            Ok(Self::File(path))
        } else if output.hasattr("write")? {
            Ok(Self::Stream(output.clone().unbind()))
        } else if output.is_callable() {
            Ok(Self::Function(output.clone().unbind()))
        } else {
            Err(PyTypeError::new_err(format!(
                "output must be a path, a file object or a function, not {}",
                output.get_type().name()?
            )))
        }
    }

    /// The format that was asked for, or else that of the name of the file
    pub fn format(&self, py: Python<'_>, name: Option<&str>) -> PyResult<Format> {
        if let Some(name) = name {
            return format_from(py, name);
        }
        let Self::File(path) = self else {
            let message = "format is necessary, because the output has no name that says it";
            return Err(wrong_value(py, message));
        };
        let Some(extension) = path.extension() else {
            return Ok(Format::Pdf);
        };
        let extension = extension.to_string_lossy();
        Format::from_extension(&extension).ok_or_else(|| {
            let message = format!(
                "the extension \".{extension}\" is that of no format; use .pdf, .ps, .svg, \
                 .png, .jpg or .txt, or name the format"
            );
            wrong_value(py, message)
        })
    }
}

pub(crate) fn format_from(py: Python<'_>, name: &str) -> PyResult<Format> {
    Format::from_name(name).ok_or_else(|| {
        let names = Format::ALL.map(|format| format!("\"{}\"", format.keyword()));
        let message = format!("unknown format \"{name}\"; there are {}", names.join(", "));
        wrong_value(py, message)
    })
}

/// So many bytes are collected for one call.
const BUFFER: usize = 1 << 16;

/// Writes to an object with `write()`.
pub(crate) struct Stream {
    object: Arc<Py<PyAny>>,
    caller: Arc<Caller>,
    buffer: Vec<u8>,
}

impl Stream {
    pub fn new(object: Py<PyAny>, caller: &Arc<Caller>) -> Self {
        Self {
            object: Arc::new(object),
            caller: Arc::clone(caller),
            buffer: Vec::new(),
        }
    }

    fn hand_over(&mut self) -> io::Result<()> {
        if self.buffer.is_empty() {
            return Ok(());
        }
        let data = std::mem::take(&mut self.buffer);
        let object = Arc::clone(&self.object);
        let written = self.caller.call(move |py| {
            // Like a raw stream, it may take less than everything.
            let mut rest = &data[..];
            while !rest.is_empty() {
                let bytes = pyo3::types::PyBytes::new(py, rest);
                let object = object.bind(py);
                let taken = object.call_method1("write", (bytes,))?;
                match taken.extract::<i64>().map(usize::try_from) {
                    Ok(Ok(taken @ 1..)) if taken < rest.len() => rest = &rest[taken..],
                    Ok(Ok(1..)) => break,
                    Ok(_) => return Err(takes_nothing()),
                    // A raw stream says so that it is not ready. Others need not return
                    // anything.
                    Err(_) if taken.is_none() && is_raw(object)? => return Err(takes_nothing()),
                    Err(_) => break,
                }
            }
            Ok(())
        });
        written.ok_or_else(|| io::Error::other("the stream does not take the output"))
    }
}

fn takes_nothing() -> PyErr {
    PyOSError::new_err("write() of the output has taken nothing")
}

fn is_raw(stream: &Bound<'_, PyAny>) -> PyResult<bool> {
    let class = stream.py().import("io")?.getattr("RawIOBase")?;
    stream.is_instance(&class)
}

impl Write for Stream {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.buffer.extend_from_slice(data);
        if self.buffer.len() >= BUFFER {
            self.hand_over()?;
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.hand_over()
    }
}

/// Hands pages to a function.
pub(crate) fn page_receiver(
    function: Py<PyAny>,
    caller: &Arc<Caller>,
) -> impl FnMut(usize, Vec<u8>) -> io::Result<()> + Send {
    let function = Arc::new(function);
    let caller = Arc::clone(caller);
    move |number, page| {
        let function = Arc::clone(&function);
        let called = caller.call(move |py| {
            let page = pyo3::types::PyBytes::new(py, &page);
            function.bind(py).call1((number, page)).map(|_| ())
        });
        called.ok_or_else(|| io::Error::other("the function does not take the page"))
    }
}
