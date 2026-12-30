//! `fop.Engine`: conversions with fonts, resources, limits and events

use crate::caller::{self, Caller, Receiver};
use crate::error::{no_file, to_python, wrong_value};
use crate::event::{Event, Result as Report};
use crate::options::{
    self, base_from, entries, flag, list, paths, text, timeout_from, wrong_type, Options,
};
use crate::source::{format_from, page_receiver, Destination, Source, Stream};
use fop::{AccessPolicy, Context, Format, Input, Limits, Output, OutputOptions, Severity, Uri};
use fop_fonts::{events::UNREADABLE, FontSetBuilder};
use fop_resources::{
    ChainResolver, PolicyResolver, ResourceData, ResourceError, ResourceKind, ResourceRequest,
    ResourceResolver,
};
use pyo3::exceptions::{PyOverflowError, PyTypeError};
use pyo3::prelude::*;
use pyo3::pybacked::PyBackedBytes;
use pyo3::types::{PyBool, PyBytes, PyDict, PyMapping};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// Converts documents with fonts, resources and limits of its own
///
/// ```python
/// import fop
///
/// engine = fop.Engine(
///     fonts=["NotoSansJP-Regular.ttf"],
///     allow=["pictures"],
///     limits={"max_pages": 100},
///     timeout=30,
///     on_event=lambda event: print(event.line, event.message),
/// )
/// pdf = engine.convert(fo, base_url="pictures/", title="Report")
/// ```
///
/// Reading the fonts takes some time, so use one engine for many documents. Several
/// threads can use it at once.
#[pyclass(frozen, module = "fop")]
pub struct Engine {
    context: Context,
    /// `data:` and the files that are allowed
    files: Arc<PolicyResolver>,
    /// The files with patterns that the caller has named
    patterns: Arc<PatternFiles>,
    resolver: Option<Py<PyAny>>,
    receiver: Receiver,
    base: Option<Uri>,
    timeout: Option<Duration>,
}

/// One conversion
struct Job<'py> {
    source: Source,
    name: Option<String>,
    stylesheet: Option<(Source, Option<String>)>,
    options: Options<'py>,
    output: OutputOptions,
}

#[pymethods]
impl Engine {
    /// Args:
    ///     fonts: paths of TrueType or OpenType files and collections, or their bytes
    ///     font_dirs: directories with fonts, searched recursively
    ///     system_fonts: whether to use the fonts that are installed
    ///     config: a configuration file of Apache FOP
    ///     base_url: what relative references are relative to: a URI, a file or a
    ///         directory
    ///     allow: files, and directories below which documents may read files
    ///     resolver: called with a URI and a kind such as "image"; returns bytes, or
    ///         None if it does not have the resource
    ///     catalogs: XML catalogs for stylesheets and XML documents
    ///     hyphenation: a dictionary of languages and files with patterns
    ///     limits: a dictionary such as {"strict": True, "max_pages": 100}
    ///     timeout: seconds for one conversion
    ///     on_event: called with an Event for each problem; False stops the
    ///         conversion. Without it, events go to logging.getLogger("fop")
    ///     severities: a dictionary such as {"fonts": "error"}
    ///     abort_on: the severity of events that stop the conversion
    ///     strict_validation: whether to refuse documents with wrong nesting, unknown
    ///         elements and properties, and references to what does not exist
    #[new]
    #[pyo3(signature = (*, fonts=None, font_dirs=None, system_fonts=true,
        config=None, base_url=None, allow=None, resolver=None, catalogs=None,
        hyphenation=None, limits=None, timeout=None, on_event=None, severities=None,
        abort_on="fatal", strict_validation=None))]
    #[allow(clippy::too_many_arguments)]
    fn new(
        py: Python<'_>,
        fonts: Option<&Bound<'_, PyAny>>,
        font_dirs: Option<&Bound<'_, PyAny>>,
        system_fonts: bool,
        config: Option<PathBuf>,
        base_url: Option<&Bound<'_, PyAny>>,
        allow: Option<&Bound<'_, PyAny>>,
        resolver: Option<Py<PyAny>>,
        catalogs: Option<&Bound<'_, PyAny>>,
        hyphenation: Option<&Bound<'_, PyMapping>>,
        limits: Option<&Bound<'_, PyMapping>>,
        timeout: Option<&Bound<'_, PyAny>>,
        on_event: Option<Py<PyAny>>,
        severities: Option<&Bound<'_, PyMapping>>,
        abort_on: &str,
        strict_validation: Option<bool>,
    ) -> PyResult<Self> {
        let limits = limits.map_or_else(|| Ok(Limits::default()), limits_from)?;
        let timeout = timeout.map(timeout_from).transpose()?;
        let base = base_url.map(base_from).transpose()?;
        for (name, callback) in [("resolver", &resolver), ("on_event", &on_event)] {
            if callback.as_ref().is_some_and(|c| !c.bind(py).is_callable()) {
                return Err(PyTypeError::new_err(format!("{name} is not callable")));
            }
        }
        let files = PolicyResolver::new(&AccessPolicy::below(paths("allow", allow)?), [])
            .map_err(|error| no_file(py, format!("allow: {error}")))?;

        let mut context = Context::new()
            .with_limits(limits)
            .with_system_fonts(system_fonts)
            .with_abort_on(severity_from(py, "abort_on", abort_on)?);
        let fonts = list("fonts", fonts)?.into_iter().enumerate();
        let fonts: Vec<OwnFont> = fonts.map(OwnFont::from).collect::<PyResult<_>>()?;
        for font in &fonts {
            context = match font {
                OwnFont::Bytes(bytes) => context.with_font_bytes(Arc::clone(bytes)),
                OwnFont::File(path) => context.with_font_file(path),
            };
        }
        for directory in &paths("font_dirs", font_dirs)? {
            if !directory.is_dir() {
                let directory = directory.display();
                return Err(no_file(
                    py,
                    format!("there is no font directory {directory}"),
                ));
            }
            context = context.with_font_directory(directory);
        }
        for file in paths("catalogs", catalogs)? {
            context = context.with_catalog(file);
        }
        if let Some(file) = config {
            context = context.with_configuration_file(file);
        }
        if let Some(enabled) = strict_validation {
            context = context.with_strict_validation(enabled);
        }
        for (name, value) in items("severities", severities)? {
            let about = format!("severities[\"{name}\"]");
            let severity = severity_from(py, &about, &text(&about, &value)?)?;
            context = context.with_severity(name, severity);
        }
        let mut patterns = Vec::new();
        for (language, file) in items("hyphenation", hyphenation)? {
            let about = || wrong_type(&format!("hyphenation[\"{language}\"]"), "a path", &file);
            let file: PathBuf = file.extract().map_err(|_| about())?;
            if !file.is_file() {
                let file = file.display();
                return Err(no_file(
                    py,
                    format!("there is no file with patterns {file}"),
                ));
            }
            let added = context.with_hyphenation(&language, &file);
            context = added.map_err(|error| to_python(py, &error))?;
            patterns.push(file);
        }

        let patterns = PolicyResolver::new(&AccessPolicy::below(patterns), [])
            .map_err(|error| no_file(py, format!("hyphenation: {error}")))?;

        let engine = Self {
            context,
            files: Arc::new(files),
            patterns: Arc::new(PatternFiles(patterns)),
            resolver,
            receiver: on_event.map_or(Receiver::Logger, Receiver::Function),
            base,
            timeout,
        };
        py.detach(|| check_fonts(&fonts))
            .map_err(|message| wrong_value(py, message))?;
        engine.load_fonts(py)?;
        Ok(engine)
    }

    /// Convert a document
    ///
    /// Args:
    ///     source: the document as str, as bytes in the encoding that it declares, as a
    ///         pathlib.Path, or a file object
    ///     format: "pdf", "ps", "svg", "png", "jpeg" or "text"
    ///     options: see the documentation of the package
    ///
    /// Returns:
    ///     the output as bytes; SVG and text are UTF-8. PNG and JPEG are possible for a
    ///     document of one page; for others there is convert_pages().
    #[pyo3(signature = (source, format="pdf", **options))]
    fn convert<'py>(
        &self,
        source: &Bound<'py, PyAny>,
        format: &str,
        options: Option<&Bound<'py, PyDict>>,
    ) -> PyResult<Bound<'py, PyBytes>> {
        let py = source.py();
        let format = format_from(py, format)?;
        let job = Job::new("convert", source, format, options)?;
        let output = self.run(py, job, |options, _, convert| {
            let mut data = Vec::new();
            convert(Output::to_writer(options, &mut data))?;
            Ok(data)
        })?;
        Ok(PyBytes::new(py, &output))
    }

    /// Convert a document to one picture for each page
    ///
    /// Args:
    ///     source: see convert()
    ///     format: "svg", "png" or "jpeg"
    ///     options: see the documentation of the package
    ///
    /// Returns:
    ///     a list with the bytes of each page
    #[pyo3(signature = (source, format="png", **options))]
    fn convert_pages<'py>(
        &self,
        source: &Bound<'py, PyAny>,
        format: &str,
        options: Option<&Bound<'py, PyDict>>,
    ) -> PyResult<Vec<Bound<'py, PyBytes>>> {
        let py = source.py();
        let format = format_from(py, format)?;
        let job = Job::new("convert_pages", source, format, options)?;
        let pages = self.run(py, job, |options, _, convert| {
            let mut pages = Vec::new();
            let mut add = |_, page| {
                pages.push(page);
                Ok(())
            };
            convert(Output::to_pages(options, &mut add))?;
            Ok(pages)
        })?;
        Ok(pages.iter().map(|page| PyBytes::new(py, page)).collect())
    }

    /// Convert a document to a file or a stream
    ///
    /// Args:
    ///     source: see convert()
    ///     output: a path, an object with write(), or a function that gets the number
    ///         and the bytes of each page of SVG, PNG and JPEG
    ///     format: see convert(). Without it, the extension of the file selects it.
    ///     options: see the documentation of the package
    ///
    /// Returns:
    ///     a Result with the number of pages, the files and the events. SVG, PNG and
    ///     JPEG have a file for each page: out.png, out-page2.png and so on. Files are
    ///     written only if the conversion succeeds.
    #[pyo3(signature = (source, output, format=None, **options))]
    fn write<'py>(
        &self,
        source: &Bound<'py, PyAny>,
        output: &Bound<'py, PyAny>,
        format: Option<&str>,
        options: Option<&Bound<'py, PyDict>>,
    ) -> PyResult<Report> {
        let destination = Destination::new(output)?;
        let format = destination.format(source.py(), format)?;
        let job = Job::new("write", source, format, options)?;
        self.write_to(source.py(), job, destination)
    }

    /// Convert a file to another file
    ///
    /// The same as write() with two paths, which can be str here. References in the
    /// document are relative to the input file, unless there is a base_url. The document
    /// can read only the files that the engine allows.
    #[pyo3(signature = (input_path, output_path, format=None, **options))]
    fn convert_file<'py>(
        &self,
        py: Python<'py>,
        input_path: PathBuf,
        output_path: PathBuf,
        format: Option<&str>,
        options: Option<&Bound<'py, PyDict>>,
    ) -> PyResult<Report> {
        let destination = Destination::File(output_path);
        let format = destination.format(py, format)?;
        let source = Source::File(input_path);
        let job = Job::of(py, "convert_file", (source, None), format, options)?;
        self.write_to(py, job, destination)
    }

    /// Read a document without converting it
    ///
    /// Args:
    ///     source: see convert()
    ///     options: those of convert() for PDF, such as stylesheet and parameters
    ///
    /// Returns:
    ///     a list of events: what is ignored or wrong, and references to page masters,
    ///     regions and ids that do not exist. What only layout can find is not in it. What
    ///     prevents a conversion raises an exception.
    #[pyo3(signature = (source, **options))]
    fn check<'py>(
        &self,
        source: &Bound<'py, PyAny>,
        options: Option<&Bound<'py, PyDict>>,
    ) -> PyResult<Vec<Py<Event>>> {
        let py = source.py();
        let job = Job::new("check", source, Format::Pdf, options)?;
        let report = self.with_input(py, job, |input, _, _, context| fop::check(input, context))?;
        Ok(Report::new(py, report)?.into_events())
    }

    /// The families of the fonts of this engine, without the standard ones
    ///
    /// If the configuration file has fonts, these are those for PDF.
    fn font_families(&self, py: Python<'_>) -> PyResult<Vec<String>> {
        let fonts = self.load_fonts(py)?;
        Ok(fonts.families().map(str::to_owned).collect())
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        let fonts = self.load_fonts(py)?;
        Ok(format!("Engine({} fonts)", fonts.faces().len()))
    }
}

impl<'py> Job<'py> {
    fn new(
        function: &str,
        source: &Bound<'py, PyAny>,
        format: Format,
        given: Option<&Bound<'py, PyDict>>,
    ) -> PyResult<Self> {
        Self::of(source.py(), function, Source::new(source)?, format, given)
    }

    fn of(
        py: Python<'py>,
        function: &str,
        (source, name): (Source, Option<String>),
        format: Format,
        given: Option<&Bound<'py, PyDict>>,
    ) -> PyResult<Self> {
        let (options, output) = options::read(py, function, format, given)?;
        if options.stylesheet.is_none() && !options.parameters.is_empty() {
            return Err(wrong_value(py, "parameters are for a stylesheet"));
        }
        let stylesheet = options.stylesheet.as_ref().map(Source::new).transpose()?;
        Ok(Self {
            source,
            name: options.name.clone().or(name),
            stylesheet,
            options,
            output,
        })
    }
}

type Convert<'c> = &'c mut dyn FnMut(Output<'_>) -> fop::Result<fop::Report>;

impl Engine {
    /// The engine of the functions that take no options: the fonts of the system, and no
    /// files that documents name
    pub(crate) fn simple(receiver: Receiver) -> Self {
        static CONTEXT: std::sync::OnceLock<Context> = std::sync::OnceLock::new();
        let context = CONTEXT.get_or_init(|| Context::new().with_system_fonts(true));
        Self {
            context: context.clone(),
            files: Arc::default(),
            patterns: Arc::default(),
            resolver: None,
            receiver,
            base: None,
            timeout: None,
        }
    }

    /// The fonts for PDF. Only the first call reads them, and reports their problems.
    fn load_fonts(&self, py: Python<'_>) -> PyResult<Arc<fop_fonts::FontSet>> {
        caller::run(py, None, |caller| {
            self.context_for(caller).load_fonts(Format::Pdf)
        })
    }

    fn context_for(&self, caller: &Arc<Caller>) -> Context {
        let sink = Python::attach(|py| self.receiver.sink(py, caller));
        self.context
            .clone()
            .with_cancel_token(caller.token.clone())
            .with_event_receiver(sink)
    }

    /// Converts without the GIL. An exception in a callback ends the conversion.
    fn run<T: Send>(
        &self,
        py: Python<'_>,
        job: Job<'_>,
        work: impl FnOnce(OutputOptions, &Arc<Caller>, Convert<'_>) -> fop::Result<T> + Send,
    ) -> PyResult<T> {
        self.with_input(py, job, |input, output, caller, context| {
            let mut input = Some(input);
            work(output, caller, &mut |output| match input.take() {
                Some(input) => fop::process(input, output, context),
                None => Ok(fop::Report::default()),
            })
        })
    }

    /// Does something with the document of a job, without the GIL.
    fn with_input<T: Send>(
        &self,
        py: Python<'_>,
        job: Job<'_>,
        work: impl FnOnce(Input<'_>, OutputOptions, &Arc<Caller>, &Context) -> fop::Result<T> + Send,
    ) -> PyResult<T> {
        let Job {
            source,
            name,
            stylesheet,
            options,
            output,
        } = job;
        let Options {
            base,
            parameters,
            timeout,
            cancel,
            ..
        } = options;
        let base = base.or_else(|| self.base.clone());
        caller::run(py, cancel.as_ref(), |caller| {
            let mut resolvers: Vec<Arc<dyn ResourceResolver>> =
                vec![Arc::clone(&self.patterns) as _];
            if let Some(resolver) = &self.resolver {
                resolvers.push(Arc::new(PythonResolver {
                    resolver: Python::attach(|py| Arc::new(resolver.clone_ref(py))),
                    caller: Arc::clone(caller),
                }));
            }
            resolvers.push(Arc::clone(&self.files) as _);
            let context = self
                .context_for(caller)
                .with_resolver(Arc::new(ChainResolver::new(resolvers)))
                .with_timeout(timeout.or(self.timeout));
            let mut input = source.input();
            if let Some(name) = name {
                input = input.with_name(name);
            }
            if let Some(base) = base {
                input = input.with_base(base);
            }
            if let Some((source, name)) = &stylesheet {
                let mut stylesheet = source.stylesheet();
                if let Some(name) = name {
                    stylesheet = stylesheet.with_name(name);
                }
                for (name, value) in parameters {
                    stylesheet = stylesheet.with_parameter(name, value);
                }
                input = input.with_stylesheet(stylesheet);
            }
            work(input, output, caller, &context)
        })
    }

    fn write_to(&self, py: Python<'_>, job: Job<'_>, destination: Destination) -> PyResult<Report> {
        let report = self.run(py, job, |options, caller, convert| match destination {
            Destination::File(path) => convert(Output::to_file(options, path)),
            Destination::Stream(object) => {
                convert(Output::to_writer(options, &mut Stream::new(object, caller)))
            }
            Destination::Function(function) => convert(Output::to_pages(
                options,
                &mut page_receiver(function, caller),
            )),
        })?;
        Report::new(py, report)
    }

    /// For the functions with fewer options
    pub(crate) fn convert_simply(
        &self,
        py: Python<'_>,
        document: &str,
        format: Format,
    ) -> PyResult<Vec<u8>> {
        caller::run(py, None, |caller| {
            let mut data = Vec::new();
            let output = Output::to_writer(format, &mut data);
            fop::process(
                fop::Input::text(document),
                output,
                &self.context_for(caller),
            )?;
            Ok(data)
        })
    }

    pub(crate) fn convert_file_simply(
        &self,
        py: Python<'_>,
        input: PathBuf,
        output: PathBuf,
        format: Format,
    ) -> PyResult<()> {
        caller::run(py, None, |caller| {
            let output = Output::to_file(format, output);
            fop::process(fop::Input::file(input), output, &self.context_for(caller)).map(|_| ())
        })
    }
}

/// A font that was handed over by itself
enum OwnFont {
    Bytes(Arc<[u8]>),
    File(PathBuf),
}

impl OwnFont {
    fn from((index, font): (usize, Bound<'_, PyAny>)) -> PyResult<Self> {
        if let Ok(bytes) = font.extract::<PyBackedBytes>() {
            return Ok(Self::Bytes(Arc::from(&bytes[..])));
        }
        let wrong = |_| wrong_type(&format!("fonts[{index}]"), "a path or bytes", &font);
        font.extract().map(Self::File).map_err(wrong)
    }
}

/// A font that was handed over is there for a reason, so it is an error if it cannot be
/// used. Those in directories give an event.
fn check_fonts(fonts: &[OwnFont]) -> Result<(), String> {
    let sink = Arc::new(fop::CollectSink::default());
    let context = fop_context::Context::builder()
        .sink(Arc::clone(&sink) as _)
        .build()
        .map_err(|error| error.to_string())?;
    let builder = FontSetBuilder::new();
    let builder = fonts.iter().fold(builder, |builder, font| match font {
        OwnFont::Bytes(bytes) => builder.add_bytes(Arc::clone(bytes)),
        OwnFont::File(path) => builder.add_file(path),
    });
    builder
        .build(&context)
        .map_err(|reason| reason.to_string())?;
    match sink.take().into_iter().find(|event| event.id == UNREADABLE) {
        Some(event) => Err(event.message),
        None => Ok(()),
    }
}

/// The files of the option `hyphenation`. Nothing else can read them because of that.
#[derive(Default)]
struct PatternFiles(PolicyResolver);

impl ResourceResolver for PatternFiles {
    fn resolve(&self, request: &ResourceRequest<'_>) -> Result<ResourceData, ResourceError> {
        if request.kind != ResourceKind::Hyphenation || request.uri.scheme() == "data" {
            return Err(ResourceError::NotFound);
        }
        self.0.resolve(request).map_err(|error| match error {
            ResourceError::Denied => ResourceError::NotFound,
            other => other,
        })
    }
}

struct PythonResolver {
    resolver: Arc<Py<PyAny>>,
    caller: Arc<Caller>,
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
            ResourceKind::InputEntity => "input-entity",
            ResourceKind::Hyphenation => "hyphenation",
            ResourceKind::ColorProfile => "color-profile",
            ResourceKind::EmbeddedFile => "embedded-file",
        };
        let uri = request.uri.as_str().to_string();
        let resolver = Arc::clone(&self.resolver);
        let answer = self.caller.call(move |py| {
            let answer = resolver.bind(py).call1((uri, kind))?;
            let bytes = answer.extract::<Option<PyBackedBytes>>()?;
            Ok(bytes.map(|bytes| Arc::from(&bytes[..])))
        });
        match answer {
            Some(Some(bytes)) => Ok(ResourceData {
                bytes,
                media_type: None,
            }),
            Some(None) => Err(ResourceError::NotFound),
            None => Err(ResourceError::Io(std::io::ErrorKind::Other)),
        }
    }
}

fn items<'py>(
    about: &str,
    mapping: Option<&Bound<'py, PyMapping>>,
) -> PyResult<Vec<(String, Bound<'py, PyAny>)>> {
    mapping.map_or_else(|| Ok(Vec::new()), |mapping| entries(about, mapping))
}

fn severity_from(py: Python<'_>, about: &str, name: &str) -> PyResult<Severity> {
    Ok(match name {
        "info" => Severity::Info,
        "warning" => Severity::Warning,
        "error" => Severity::Error,
        "fatal" => Severity::Fatal,
        _ => {
            let message = format!(
                "{about}: there is no \"{name}\", only \"info\", \"warning\", \"error\" and \
                 \"fatal\""
            );
            return Err(wrong_value(py, message));
        }
    })
}

/// Reads `{"strict": bool, "max_pages": int | None, ...}`.
fn limits_from(options: &Bound<'_, PyMapping>) -> PyResult<Limits> {
    let py = options.py();
    let strict =
        options.contains("strict")? && flag("limits[\"strict\"]", &options.get_item("strict")?)?;
    let mut limits = if strict {
        Limits::strict()
    } else {
        Limits::default()
    };
    for (name, value) in entries("limits", options)? {
        if name == "strict" {
            continue;
        }
        let wrong = || wrong_type(&format!("limits[\"{name}\"]"), "an int or None", &value);
        // Python takes True for 1.
        if value.is_instance_of::<PyBool>() {
            return Err(wrong());
        }
        let maximum: Option<u64> = value.extract().map_err(|error: PyErr| {
            if error.is_instance_of::<PyOverflowError>(py) {
                wrong_value(py, format!("{name}: {value} is not a number from 0 up"))
            } else {
                wrong()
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
                    return Err(wrong_value(py, message));
                }
                limits.with_max_depth(maximum)
            }
            "max_pages" => limits.with_max_pages(maximum),
            "max_areas" => limits.with_max_areas(maximum),
            "max_image_pixels" => limits.with_max_image_pixels(maximum),
            "max_resource_bytes" => limits.with_max_resource_bytes(maximum),
            "max_output_bytes" => limits.with_max_output_bytes(maximum),
            "max_stylesheet_memory" => limits.with_max_stylesheet_memory(maximum),
            _ => return Err(wrong_value(py, format!("unknown limit \"{name}\""))),
        };
    }
    Ok(limits)
}
