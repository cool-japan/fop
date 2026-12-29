//! `fop.Engine`: conversions with fonts, resources, limits and events

use crate::error::fop_error_to_py;
use fop_context::{Action, CancelToken, CollectSink, Context, Event, EventSink, Limits, Severity};
use fop_fonts::{events::UNREADABLE, FontSetBuilder};
use fop_render::job::{self, Document, Format};
use fop_render::{OutputFile, StagedFile};
use fop_resources::{
    AccessPolicy, ChainResolver, PolicyResolver, ResourceData, ResourceError, ResourceKind,
    ResourceRequest, ResourceResolver, Uri, UriError,
};
use pyo3::exceptions::{PyOSError, PyOverflowError, PyRuntimeError, PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::pybacked::PyBackedBytes;
use pyo3::types::{PyBytes, PyDict, PyMapping, PyString};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

/// Converts XSL-FO documents with fonts, resources and limits of its own
///
/// ```python
/// import fop
///
/// engine = fop.Engine(
///     fonts=["NotoSansJP-Regular.ttf"],
///     allow=["pictures"],
///     limits={"max_pages": 100},
///     timeout=30,
///     on_event=lambda event: print(event["message"]),
/// )
/// pdf = engine.convert(fo, base_url="pictures/")
/// ```
///
/// Reading the fonts takes some time, so use one engine for many documents. Several
/// threads can use it at once.
#[pyclass(frozen, module = "fop")]
pub struct Engine {
    /// The fonts and the limits
    engine: fop_render::Engine,
    /// `data:` and the files that are allowed
    files: Arc<PolicyResolver>,
    resolver: Option<Py<PyAny>>,
    on_event: Option<Py<PyAny>>,
    base: Option<Uri>,
    timeout: Option<Duration>,
}

#[pymethods]
impl Engine {
    /// Args:
    ///     fonts: paths of TrueType or OpenType files and collections, or their bytes
    ///     font_dirs: directories with fonts, searched recursively
    ///     system_fonts: whether to use the fonts that are installed
    ///     base_url: what relative references are relative to: a URI, a file or a
    ///         directory
    ///     allow: files, and directories below which documents may read files
    ///     resolver: called with a URI and "image"; returns bytes, or None if it does
    ///         not have the resource
    ///     limits: a dictionary such as {"strict": True, "max_pages": 100}
    ///     timeout: seconds for one conversion
    ///     on_event: called with a dictionary for each problem; False stops the
    ///         conversion
    #[new]
    #[pyo3(signature = (*, fonts=Vec::new(), font_dirs=Vec::new(), system_fonts=true,
        base_url=None, allow=Vec::new(), resolver=None, limits=None, timeout=None,
        on_event=None))]
    #[allow(clippy::too_many_arguments)]
    fn new(
        py: Python<'_>,
        fonts: Vec<Bound<'_, PyAny>>,
        font_dirs: Vec<PathBuf>,
        system_fonts: bool,
        base_url: Option<&Bound<'_, PyAny>>,
        allow: Vec<PathBuf>,
        resolver: Option<Py<PyAny>>,
        limits: Option<&Bound<'_, PyMapping>>,
        timeout: Option<f64>,
        on_event: Option<Py<PyAny>>,
    ) -> PyResult<Self> {
        let limits = limits.map_or_else(|| Ok(Limits::default()), limits_from)?;
        let timeout = timeout.map(timeout_from).transpose()?;
        let base = base_url.map(base_from).transpose()?;
        for (name, callback) in [("resolver", &resolver), ("on_event", &on_event)] {
            if callback.as_ref().is_some_and(|c| !c.bind(py).is_callable()) {
                return Err(PyTypeError::new_err(format!("{name} is not callable")));
            }
        }
        let files = PolicyResolver::new(&AccessPolicy::below(allow), [])
            .map_err(|error| PyOSError::new_err(error.to_string()))?;

        let fonts: Vec<OwnFont> = fonts.iter().map(OwnFont::from).collect::<PyResult<_>>()?;
        if let Some(directory) = font_dirs.iter().find(|directory| !directory.is_dir()) {
            return Err(PyOSError::new_err(format!(
                "there is no font directory {}",
                directory.display()
            )));
        }

        let job = Callbacks::new(py, on_event.as_ref());
        let fonts = py.detach(|| {
            check_fonts(OwnFont::builder(&fonts), &limits)?;
            let mut own = OwnFont::builder(&fonts);
            for directory in &font_dirs {
                own = own.add_directory(directory, true);
            }
            let context = Context::builder()
                .limits(limits.clone())
                .sink(Arc::clone(&job) as _)
                .build()
                .map_err(|error| PyRuntimeError::new_err(error.to_string()))?;
            own.system_fonts(system_fonts)
                .build(&context)
                .map_err(|reason| fop_error_to_py(reason.into()))
        });
        Ok(Self {
            engine: fop_render::Engine::new(job.finish(fonts)?).with_limits(limits),
            files: Arc::new(files),
            resolver,
            on_event,
            base,
            timeout,
        })
    }

    /// Convert a document
    ///
    /// Args:
    ///     fo: the XSL-FO document as str, or as bytes in the encoding that it declares
    ///     format: "pdf", "svg" or "text"
    ///     base_url: replaces the one of the engine for this document
    ///
    /// Returns:
    ///     the output as bytes; SVG and text are UTF-8
    #[pyo3(signature = (fo, format="pdf", *, base_url=None))]
    fn convert<'py>(
        &self,
        fo: &Bound<'py, PyAny>,
        format: &str,
        base_url: Option<&Bound<'py, PyAny>>,
    ) -> PyResult<Bound<'py, PyBytes>> {
        let py = fo.py();
        let format = Format::from_name(format).ok_or_else(|| {
            PyValueError::new_err(format!(
                "unknown format \"{format}\"; there are \"pdf\", \"svg\" and \"text\""
            ))
        })?;
        let base = base_url.map(base_from).transpose()?;
        let base = base.or_else(|| self.base.clone());
        let output = if let Ok(text) = fo.cast::<PyString>() {
            self.run(
                py,
                Document::Text(&text.to_cow()?),
                base,
                (format, Vec::new()),
            )
        } else {
            let bytes: PyBackedBytes = fo.extract()?;
            self.run(py, Document::Bytes(&bytes), base, (format, Vec::new()))
        }?;
        Ok(PyBytes::new(py, &output))
    }

    /// Convert a file to another file
    ///
    /// References in the document are relative to the input file, unless the engine has
    /// a base_url. The document can read only the files that the engine allows.
    ///
    /// Args:
    ///     input_path: the XSL-FO file
    ///     output_path: the extension .svg or .txt selects the format; anything else
    ///         is PDF. The file is written only if the conversion succeeds.
    fn convert_file(
        &self,
        py: Python<'_>,
        input_path: PathBuf,
        output_path: PathBuf,
    ) -> PyResult<()> {
        convert_file(&input_path, &output_path, |document, file, output| {
            let base = self.base.clone().map_or_else(|| uri_of_file(file), Ok)?;
            self.run(py, document, Some(base), output)
        })
    }

    /// The families of the fonts of this engine, without the standard ones
    fn font_families(&self) -> Vec<String> {
        self.engine.fonts().families().map(str::to_owned).collect()
    }

    fn __repr__(&self) -> String {
        format!("Engine({} fonts)", self.engine.fonts().faces().len())
    }
}

impl Engine {
    /// Converts without the GIL. An exception in a callback ends the conversion.
    fn run<W: Write + Send>(
        &self,
        py: Python<'_>,
        document: Document<'_>,
        base: Option<Uri>,
        output: (Format, W),
    ) -> PyResult<W> {
        let job = Callbacks::new(py, self.on_event.as_ref());
        let mut resolvers: Vec<Arc<dyn ResourceResolver>> = Vec::new();
        if let Some(resolver) = &self.resolver {
            resolvers.push(Arc::new(PythonResolver {
                resolver: resolver.clone_ref(py),
                job: Arc::clone(&job),
            }));
        }
        resolvers.push(Arc::clone(&self.files) as _);
        // An engine is cheap, and this resolver knows to which job an exception belongs.
        let engine = fop_render::Engine::new(self.engine.fonts())
            .with_resolver(Arc::new(ChainResolver::new(resolvers)));
        let mut context = self.engine.context().cancel_token(job.token.clone());
        if let Some(timeout) = self.timeout {
            context = context.deadline(timeout);
        }
        let sink = Arc::clone(&job) as _;
        let result = py.detach(|| job::convert(&engine, context, sink, document, base, output));
        job.finish(result.map_err(fop_error_to_py))
    }
}

/// The engine of the functions that take no options: the fonts of the system, and no
/// files that documents name
pub(crate) fn default_engine() -> PyResult<&'static fop_render::Engine> {
    static ENGINE: OnceLock<fop_render::Engine> = OnceLock::new();
    if let Some(engine) = ENGINE.get() {
        return Ok(engine);
    }
    let sink = Arc::new(CollectSink::default());
    let context = Context::builder().sink(sink).build().unwrap_or_default();
    let fonts = FontSetBuilder::new().system_fonts(true).build(&context);
    let fonts = fonts.map_err(|reason| fop_error_to_py(reason.into()))?;
    let resolver = PolicyResolver::new(&AccessPolicy::deny_all(), [])
        .map_err(|error| PyOSError::new_err(error.to_string()))?;
    let engine = fop_render::Engine::new(fonts).with_resolver(Arc::new(resolver));
    Ok(ENGINE.get_or_init(|| engine))
}

/// Reads and writes the files of a conversion. The second argument of `convert` is the
/// path of the input. The output gets its name only if it is complete; until then an older
/// file stays as it is.
pub(crate) fn convert_file(
    input: &Path,
    output: &Path,
    convert: impl FnOnce(Document<'_>, &Path, (Format, StagedFile)) -> PyResult<StagedFile>,
) -> PyResult<()> {
    let failed = |verb: &str, path: &Path, error: std::io::Error| {
        PyOSError::new_err(format!("Failed to {verb} {}: {error}", path.display()))
    };
    let document = std::fs::read(input).map_err(|error| failed("read", input, error))?;
    let format = match output.extension().and_then(|extension| extension.to_str()) {
        Some("svg") => Format::Svg,
        Some("txt") => Format::Text,
        _ => Format::Pdf,
    };
    let file = OutputFile::new(output).and_then(OutputFile::create);
    let file = file.map_err(|error| failed("write", output, error))?;
    let file = convert(Document::Bytes(&document), input, (format, file))?;
    let written = file.commit();
    written
        .map(|_| ())
        .map_err(|error| failed("write", output, error))
}

/// A font that was handed over by itself
enum OwnFont {
    Bytes(Arc<[u8]>),
    File(PathBuf),
}

impl OwnFont {
    fn from(font: &Bound<'_, PyAny>) -> PyResult<Self> {
        Ok(match font.extract::<PyBackedBytes>() {
            Ok(bytes) => Self::Bytes(Arc::from(&bytes[..])),
            Err(_) => Self::File(font.extract()?),
        })
    }

    fn builder(fonts: &[Self]) -> FontSetBuilder {
        fonts
            .iter()
            .fold(FontSetBuilder::new(), |builder, font| match font {
                Self::Bytes(bytes) => builder.add_bytes(Arc::clone(bytes)),
                Self::File(path) => builder.add_file(path),
            })
    }
}

/// A font that was handed over is there for a reason, so it is an error if it cannot be
/// used. Those in directories give an event.
fn check_fonts(fonts: FontSetBuilder, limits: &Limits) -> PyResult<()> {
    let sink = Arc::new(CollectSink::default());
    let context = Context::builder()
        .limits(limits.clone())
        .sink(Arc::clone(&sink) as _)
        .build()
        .map_err(|error| PyRuntimeError::new_err(error.to_string()))?;
    fonts
        .build(&context)
        .map_err(|reason| fop_error_to_py(reason.into()))?;
    match sink.take().iter().find(|event| event.id == UNREADABLE) {
        Some(event) => Err(PyValueError::new_err(event.message.clone())),
        None => Ok(()),
    }
}

/// The callbacks of one job, and the exception that one of them has raised
struct Callbacks {
    on_event: Option<Py<PyAny>>,
    raised: Mutex<Option<PyErr>>,
    token: CancelToken,
}

impl Callbacks {
    fn new(py: Python<'_>, on_event: Option<&Py<PyAny>>) -> Arc<Self> {
        Arc::new(Self {
            on_event: on_event.map(|callback| callback.clone_ref(py)),
            raised: Mutex::default(),
            token: CancelToken::default(),
        })
    }

    /// Stops the job because of an exception.
    fn raise(&self, error: PyErr) {
        self.token.cancel();
        let mut raised = self.raised.lock().unwrap_or_else(PoisonError::into_inner);
        raised.get_or_insert(error);
    }

    fn finish<T>(&self, result: PyResult<T>) -> PyResult<T> {
        let raised = self
            .raised
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        raised.map_or(result, Err)
    }
}

impl EventSink for Callbacks {
    fn on_event(&self, event: &Event) -> Action {
        // What follows from an exception is not a problem of the document.
        if self.token.is_cancelled() {
            return Action::Abort;
        }
        let Some(on_event) = &self.on_event else {
            return Action::Continue;
        };
        let answer = Python::attach(|py| {
            let answer = on_event.bind(py).call1((event_dict(py, event)?,))?;
            // Everything but False goes on, so that a function need not return anything.
            Ok(answer.extract::<bool>().unwrap_or(true))
        });
        match answer {
            Ok(true) => Action::Continue,
            Ok(false) => Action::Abort,
            Err(error) => {
                self.raise(error);
                Action::Abort
            }
        }
    }
}

fn event_dict<'py>(py: Python<'py>, event: &Event) -> PyResult<Bound<'py, PyDict>> {
    let params = PyDict::new(py);
    for (name, value) in &event.params {
        params.set_item(name, value)?;
    }
    let dict = PyDict::new(py);
    dict.set_item("id", event.id.as_str())?;
    dict.set_item("severity", event.severity.to_string())?;
    dict.set_item("message", &event.message)?;
    dict.set_item("line", event.location.map(|place| place.line))?;
    dict.set_item("column", event.location.map(|place| place.column))?;
    dict.set_item("params", params)?;
    Ok(dict)
}

/// Writes events to `sys.stderr`
pub(crate) struct StderrSink;

impl EventSink for StderrSink {
    fn on_event(&self, event: &Event) -> Action {
        if event.severity > Severity::Info {
            let line = format!("{}: {event} [{}]\n", event.severity, event.id);
            // There is nobody to tell if this fails.
            let _ = Python::attach(|py| {
                let stderr = py.import("sys")?.getattr("stderr")?;
                stderr.call_method1("write", (line,)).map(|_| ())
            });
        }
        Action::Continue
    }
}

struct PythonResolver {
    resolver: Py<PyAny>,
    job: Arc<Callbacks>,
}

impl ResourceResolver for PythonResolver {
    fn resolve(&self, request: &ResourceRequest<'_>) -> Result<ResourceData, ResourceError> {
        if request.uri.scheme() == "data" {
            return Err(ResourceError::NotFound);
        }
        let kind = match request.kind {
            ResourceKind::Image => "image",
            ResourceKind::Font => "font",
            ResourceKind::Stylesheet => "stylesheet",
            ResourceKind::Entity => "entity",
            ResourceKind::Hyphenation => "hyphenation",
            ResourceKind::ColorProfile => "color-profile",
            ResourceKind::EmbeddedFile => "embedded-file",
        };
        let answer = Python::attach(|py| -> PyResult<_> {
            let answer = self.resolver.bind(py).call1((request.uri.as_str(), kind))?;
            let bytes = answer.extract::<Option<PyBackedBytes>>()?;
            Ok(bytes.map(|bytes| Arc::from(&bytes[..])))
        });
        match answer {
            Ok(Some(bytes)) => Ok(ResourceData {
                bytes,
                media_type: None,
            }),
            Ok(None) => Err(ResourceError::NotFound),
            Err(error) => {
                self.job.raise(error);
                Err(ResourceError::Io(std::io::ErrorKind::Other))
            }
        }
    }
}

/// Reads `{"strict": bool, "max_pages": int | None, ...}`.
fn limits_from(options: &Bound<'_, PyMapping>) -> PyResult<Limits> {
    let strict = options.contains("strict")? && options.get_item("strict")?.extract()?;
    let mut limits = if strict {
        Limits::strict()
    } else {
        Limits::default()
    };
    for item in options.items()? {
        let (name, value): (String, Bound<'_, PyAny>) = item.extract()?;
        if name == "strict" {
            continue;
        }
        let maximum: Option<u64> = value.extract().map_err(|error: PyErr| {
            if error.is_instance_of::<PyOverflowError>(options.py()) {
                PyValueError::new_err(format!("{name}: {value} is not a number from 0 up"))
            } else {
                error
            }
        })?;
        limits = match name.as_str() {
            "max_input_bytes" => limits.with_max_input_bytes(maximum),
            "max_nodes" => limits.with_max_nodes(maximum),
            "max_depth" => {
                // Layout calls itself for every level, and this is what its stack is
                // known to be enough for.
                let greatest = Limits::default().max_depth.unwrap_or(u64::MAX);
                if maximum.is_none_or(|depth| depth > greatest) {
                    let message = format!("max_depth can be {greatest} at most");
                    return Err(PyValueError::new_err(message));
                }
                limits.with_max_depth(maximum)
            }
            "max_pages" => limits.with_max_pages(maximum),
            "max_areas" => limits.with_max_areas(maximum),
            "max_image_pixels" => limits.with_max_image_pixels(maximum),
            "max_resource_bytes" => limits.with_max_resource_bytes(maximum),
            "max_output_bytes" => limits.with_max_output_bytes(maximum),
            _ => return Err(PyValueError::new_err(format!("unknown limit \"{name}\""))),
        };
    }
    Ok(limits)
}

fn timeout_from(seconds: f64) -> PyResult<Duration> {
    Duration::try_from_secs_f64(seconds)
        .ok()
        .filter(|timeout| !timeout.is_zero())
        .ok_or_else(|| PyValueError::new_err("timeout must be a number of seconds above 0"))
}

/// A URI, or the path of a file or directory as `str` or `os.PathLike`
fn base_from(base: &Bound<'_, PyAny>) -> PyResult<Uri> {
    if let Ok(text) = base.extract::<String>() {
        match Uri::parse(&text) {
            Err(UriError::Relative) if text.trim().is_empty() => {
                return Err(PyValueError::new_err("base_url is empty"));
            }
            Err(UriError::Relative) => {}
            result => {
                return result.map_err(|error| PyValueError::new_err(format!("base_url: {error}")))
            }
        }
    }
    let path: PathBuf = base.extract()?;
    // Without the separator at the end, the name of the directory would be replaced, as
    // that of a file is.
    uri_of_file(&if path.is_dir() { path.join("") } else { path })
}

pub(crate) fn uri_of_file(path: &Path) -> PyResult<Uri> {
    let path = std::path::absolute(path)?;
    Uri::from_file_path(&path)
        .map_err(|error| PyValueError::new_err(format!("{} has no URI: {error}", path.display())))
}
