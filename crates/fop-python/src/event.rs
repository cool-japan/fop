//! What a conversion tells

use pyo3::prelude::*;
use pyo3::types::PyDict;
use std::path::PathBuf;

/// Something that the author of a document should know
#[pyclass(frozen, eq, module = "fop")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event(fop::Event);

impl From<&fop::Event> for Event {
    fn from(event: &fop::Event) -> Self {
        Self(event.clone())
    }
}

impl Event {
    /// The name of the level of `logging`
    pub(crate) fn level(&self) -> &'static str {
        match self.0.severity {
            fop::Severity::Info => "INFO",
            fop::Severity::Warning => "WARNING",
            fop::Severity::Error => "ERROR",
            fop::Severity::Fatal => "CRITICAL",
        }
    }
}

#[pymethods]
impl Event {
    /// The kind of event, such as "resources.not-found"
    #[getter]
    fn id(&self) -> &str {
        self.0.id.as_str()
    }

    /// "info", "warning", "error" or "fatal"
    #[getter]
    fn severity(&self) -> String {
        self.0.severity.to_string()
    }

    /// Description for people
    #[getter]
    fn message(&self) -> &str {
        &self.0.message
    }

    /// The file that the place is in, or None if that is the document
    #[getter]
    fn file(&self) -> Option<&str> {
        let param = |name| self.0.param(name);
        param("stylesheet").or(param("path"))
    }

    /// The line in the document or in `file`, or None
    #[getter]
    fn line(&self) -> Option<usize> {
        self.0.location.map(|place| place.line)
    }

    /// The column in that line, or None
    #[getter]
    fn column(&self) -> Option<usize> {
        self.0.location.map(|place| place.column)
    }

    /// Names and values that depend on the kind of event
    #[getter]
    fn params<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let params = PyDict::new(py);
        for (name, value) in &self.0.params {
            params.set_item(name, value)?;
        }
        Ok(params)
    }

    /// The place and the message
    fn __str__(&self) -> String {
        match self.file().filter(|_| self.0.location.is_some()) {
            Some(file) => format!("{} (in {file})", self.0),
            None => self.0.to_string(),
        }
    }

    fn __repr__(&self) -> String {
        format!(
            "<fop.Event {} {}: {}>",
            self.0.severity,
            self.0.id,
            self.__str__()
        )
    }
}

/// What a conversion to files or to a stream has done
#[pyclass(frozen, get_all, module = "fop")]
pub struct Result {
    /// Number of pages
    pages: usize,
    /// Size of the output in bytes
    bytes: u64,
    /// The files that were written, one for all pages or one for each
    files: Vec<PathBuf>,
    /// Everything that happened, in order
    events: Vec<Py<Event>>,
}

impl Result {
    pub(crate) fn new(py: Python<'_>, report: fop::Report) -> PyResult<Self> {
        let events = report.events.iter();
        Ok(Self {
            pages: report.pages,
            bytes: report.bytes,
            files: report.files,
            events: events
                .map(|event| Py::new(py, Event::from(event)))
                .collect::<PyResult<_>>()?,
        })
    }

    pub(crate) fn into_events(self) -> Vec<Py<Event>> {
        self.events
    }
}

#[pymethods]
impl Result {
    fn __repr__(&self) -> String {
        format!(
            "<fop.Result pages={} bytes={} files={} events={}>",
            self.pages,
            self.bytes,
            self.files.len(),
            self.events.len()
        )
    }
}

/// Ends conversions from another thread
///
/// It stays cancelled, so use a new one for the next conversion.
#[pyclass(frozen, module = "fop")]
#[derive(Default)]
pub struct CancelToken(fop::CancelToken);

impl CancelToken {
    pub(crate) fn token(&self) -> fop::CancelToken {
        self.0.clone()
    }
}

#[pymethods]
impl CancelToken {
    #[new]
    fn new() -> Self {
        Self::default()
    }

    /// End the conversions with this token; they raise CancelledError.
    fn cancel(&self) {
        self.0.cancel();
    }

    /// Whether cancel() was called
    #[getter]
    fn cancelled(&self) -> bool {
        self.0.is_cancelled()
    }

    fn __repr__(&self) -> String {
        format!("<fop.CancelToken cancelled={}>", self.0.is_cancelled())
    }
}
