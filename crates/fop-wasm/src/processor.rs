//! `FopProcessor`: conversions with fonts, resources, options, limits and events
//!
//! What JavaScript calls is a thin layer. The rest has no JavaScript types, so that
//! native tests can use it.

use crate::error::Failure;
use crate::guard::{self, guarded};
use crate::js;
use crate::options::{self, Options, XmlFile};
use fop::{Context, Event, EventSink, Input, Limits, Output, Report, Severity};
use fop_context::CollectSink;
use fop_fonts::{events::UNREADABLE, FontSetBuilder};
use fop_resources::{
    AccessPolicy, MemoryResolver, PolicyResolver, ResourceData, ResourceError, ResourceKind,
    ResourceRequest, ResourceResolver, Uri,
};
use serde_json::Value;
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;
use wasm_bindgen::prelude::*;

/// What references are relative to until the program sets something else
const DEFAULT_BASE: &str = "memory:/";

/// Converts XSL-FO documents, or XML documents with a stylesheet, with fonts, other files
/// and limits of its own
///
/// ```js
/// const processor = new FopProcessor();
/// processor.addFont(new Uint8Array(await (await fetch('NotoSansJP.ttf')).arrayBuffer()));
/// processor.addResource('logo.png', logoBytes);
/// processor.addResource('invoice.xsl', stylesheetBytes);
/// processor.setLimits({ strict: true, maxPages: 100 });
/// processor.setTimeout(10000);
/// const pdf = processor.convert(xml, { stylesheet: 'invoice.xsl', pdfa: '2b' });
/// const { files, events } = processor.process(foXml, { format: 'png', resolution: 150 });
/// ```
#[wasm_bindgen]
#[derive(Default)]
pub struct FopProcessor {
    fonts: Vec<Arc<[u8]>>,
    /// References as the program has written them
    resources: BTreeMap<String, Arc<[u8]>>,
    base: Option<Uri>,
    configuration: Option<XmlFile>,
    /// Languages, and the references of files with patterns
    hyphenation: BTreeMap<String, String>,
    limits: Limits,
    timeout: Option<Duration>,
    severities: Vec<(String, Severity)>,
    abort_on: Option<Severity>,
    strict_validation: Option<bool>,
    on_event: Option<js_sys::Function>,
    /// Made of all others, and with the fonts that are read already. Every method that
    /// changes one of them removes it.
    context: RefCell<Option<Context>>,
}

/// What is converted
#[derive(Debug, Clone)]
pub enum Document<'a> {
    /// A text that is decoded
    Text(Cow<'a, str>),
    /// The content of a file, in the encoding that it declares
    Bytes(Cow<'a, [u8]>),
}

impl<'a> From<&'a str> for Document<'a> {
    fn from(text: &'a str) -> Self {
        Self::Text(text.into())
    }
}

#[wasm_bindgen]
impl FopProcessor {
    /// A processor that has the 14 standard fonts of PDF only
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a TrueType or OpenType font or collection, and returns the names of its
    /// families for `font-family`. Throws a `FopError` if it cannot be used, as all methods
    /// do.
    #[wasm_bindgen(js_name = addFont)]
    pub fn add_font(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "Uint8Array | ArrayBuffer")] bytes: &JsValue,
    ) -> Result<Vec<String>, JsValue> {
        guarded(|| self.add_font_bytes(&js::file("the font", bytes)?))
            .flatten()
            .map_err(JsValue::from)
    }

    /// Adds a file that documents can name, such as a picture or a stylesheet. `uri` can be
    /// relative to the base URI. The processor never loads anything by itself.
    #[wasm_bindgen(js_name = addResource)]
    pub fn add_resource(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "string")] uri: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "Uint8Array | ArrayBuffer")] bytes: &JsValue,
    ) -> Result<(), JsValue> {
        guarded(|| {
            let uri = js::text("the URI", uri)?;
            let bytes = js::file(&uri, bytes)?;
            self.add_resource_bytes(&uri, &bytes)
        })
        .flatten()
        .map_err(JsValue::from)
    }

    /// Sets the absolute URI that references are relative to: that of the document, or a
    /// directory with a slash at the end. `undefined` removes it.
    #[wasm_bindgen(js_name = setBaseUri)]
    pub fn set_base_uri(
        &mut self,
        #[wasm_bindgen(unchecked_optional_param_type = "string | null")] uri: &JsValue,
    ) -> Result<(), JsValue> {
        let uri = js::optional_text("the base URI", uri)?;
        self.set_base(uri.as_deref()).map_err(JsValue::from)
    }

    /// Uses a configuration file of Apache FOP (`fop.xconf`): the name of a resource, or its
    /// content, which begins with `<` if it is a string. Fonts and patterns that it names
    /// have to be resources. `undefined` removes it.
    #[wasm_bindgen(js_name = setConfiguration)]
    pub fn set_configuration(
        &mut self,
        #[wasm_bindgen(unchecked_optional_param_type = "string | Uint8Array | ArrayBuffer | null")]
        file: &JsValue,
    ) -> Result<(), JsValue> {
        let file = if file.is_undefined() || file.is_null() {
            None
        } else {
            let name = "the configuration";
            Some(js::item(name, file).and_then(|item| XmlFile::from_item(name, item))?)
        };
        let before = self.configuration.clone();
        let result = guarded(|| self.set_configuration_file(file));
        if result.is_err() {
            self.configuration = before;
            self.forget_context();
        }
        result.flatten().map_err(JsValue::from)
    }

    /// Uses a resource with patterns for hyphenation, in the format of Apache FOP or of TeX,
    /// for a language such as `de` or `de-CH`.
    #[wasm_bindgen(js_name = addHyphenation)]
    pub fn add_hyphenation(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "string")] language: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "string")] uri: &JsValue,
    ) -> Result<(), JsValue> {
        let language = js::text("the language", language)?;
        let uri = js::text("the URI", uri)?;
        self.add_patterns(&language, &uri).map_err(JsValue::from)
    }

    /// Replaces the limits. `strict` starts from low ones, for documents of strangers;
    /// `null` removes a single one.
    #[wasm_bindgen(js_name = setLimits)]
    pub fn set_limits(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "FopLimits")] limits: &JsValue,
    ) -> Result<(), JsValue> {
        let limits = js::values("the limits", limits)?.into_iter().collect();
        self.set_limit_values(&limits).map_err(JsValue::from)
    }

    /// Sets the greatest number of milliseconds for one conversion. `undefined` removes
    /// it.
    #[wasm_bindgen(js_name = setTimeout)]
    pub fn set_timeout(
        &mut self,
        #[wasm_bindgen(unchecked_optional_param_type = "number | null")] milliseconds: &JsValue,
    ) -> Result<(), JsValue> {
        let milliseconds = js::optional_number("the timeout", milliseconds)?;
        self.set_timeout_milliseconds(milliseconds)
            .map_err(JsValue::from)
    }

    /// Sets a function that is called for each problem. The conversion stops if it
    /// returns `false` or throws; what it throws reaches the caller of `convert`.
    /// `undefined` removes it.
    #[wasm_bindgen(js_name = onEvent)]
    pub fn on_event(
        &mut self,
        #[wasm_bindgen(unchecked_optional_param_type = "((event: FopEvent) => unknown) | null")]
        callback: &JsValue,
    ) -> Result<(), JsValue> {
        self.on_event = js::optional_function("what gets the events", callback)?;
        Ok(())
    }

    /// Replaces the severities of events: the keys are their names, or the beginning of
    /// names up to a dot, such as `"fonts"`.
    #[wasm_bindgen(js_name = setSeverities)]
    pub fn set_severities(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "Record<string, FopSeverity>")] severities: &JsValue,
    ) -> Result<(), JsValue> {
        let severities = js::values("the severities", severities)?;
        self.set_severity_values(&severities).map_err(JsValue::from)
    }

    /// Sets the severity of events that stop the conversion, `"fatal"` by default.
    #[wasm_bindgen(js_name = setAbortOn)]
    pub fn set_abort_on(
        &mut self,
        #[wasm_bindgen(unchecked_optional_param_type = "FopSeverity | null")] severity: &JsValue,
    ) -> Result<(), JsValue> {
        let severity = js::optional_text("the severity", severity)?;
        self.set_abort_severity(severity.as_deref())
            .map_err(JsValue::from)
    }

    /// Sets whether documents with wrong nesting, unknown elements and properties, or
    /// repeated ids are refused. `undefined` leaves that to the configuration file.
    #[wasm_bindgen(js_name = setStrictValidation)]
    pub fn set_strict_validation(
        &mut self,
        #[wasm_bindgen(unchecked_optional_param_type = "boolean | null")] enabled: &JsValue,
    ) -> Result<(), JsValue> {
        let enabled = js::optional_flag("strict validation", enabled)?;
        self.set_strictness(enabled);
        Ok(())
    }

    /// Converts a document and returns one file. The options are the name of a format,
    /// or an object; without them, it is PDF. SVG has the pages below each other. PNG and
    /// JPEG are possible for a document of one page; `process` has all pages.
    pub fn convert(
        &self,
        #[wasm_bindgen(unchecked_param_type = "string | Uint8Array | ArrayBuffer")]
        document: &JsValue,
        #[wasm_bindgen(unchecked_optional_param_type = "FopFormat | FopOptions")] options: &JsValue,
    ) -> Result<Vec<u8>, JsValue> {
        self.call(document, options, |document, options, sink| {
            self.convert_with(document, options, sink)
        })
    }

    /// Converts a document and returns all files with the number of pages and the events.
    /// SVG, PNG and JPEG have one file for each page.
    #[wasm_bindgen(unchecked_return_type = "FopResult")]
    pub fn process(
        &self,
        #[wasm_bindgen(unchecked_param_type = "string | Uint8Array | ArrayBuffer")]
        document: &JsValue,
        #[wasm_bindgen(unchecked_optional_param_type = "FopFormat | FopOptions")] options: &JsValue,
    ) -> Result<js_sys::Object, JsValue> {
        self.call(document, options, |document, options, sink| {
            let format = options.output.format();
            let (report, files) = self.process_with(document, options, sink)?;
            Ok(js::result(format, report.pages, files, &report.events))
        })
    }

    /// Reads a document, and applies the stylesheet if there is one, without converting it.
    /// Returns the events, and throws what prevents a conversion.
    #[wasm_bindgen(unchecked_return_type = "FopEvent[]")]
    pub fn check(
        &self,
        #[wasm_bindgen(unchecked_param_type = "string | Uint8Array | ArrayBuffer")]
        document: &JsValue,
        #[wasm_bindgen(unchecked_optional_param_type = "FopFormat | FopOptions")] options: &JsValue,
    ) -> Result<js_sys::Array, JsValue> {
        self.call(document, options, |document, options, sink| {
            let report = self.check_with(document, options, sink)?;
            Ok(js::events(&report.events))
        })
    }

    fn call<T>(
        &self,
        document: &JsValue,
        options: &JsValue,
        work: impl FnOnce(Document<'_>, Options, Arc<dyn EventSink>) -> Result<T, Failure>,
    ) -> Result<T, JsValue> {
        let work = |sink| {
            // An object can have getters, which are functions of the program.
            let options = guard::outside(|| js::options(options))?;
            work(js::document(document)?, options, sink)
        };
        let run = |sink| {
            let result = guarded(|| work(sink)).flatten();
            if guard::is_reliable() && result.as_ref().is_err_and(Failure::is_internal) {
                // Something in it may be locked for ever.
                self.forget_context();
            }
            result
        };
        let Some(callback) = &self.on_event else {
            return Ok(run(Arc::new(CollectSink::default()))?);
        };
        let sink = Arc::new(js::CallbackSink::new(callback.clone()));
        let result = run(Arc::clone(&sink) as _);
        match sink.take_thrown() {
            Some(thrown) => Err(thrown),
            None => Ok(result?),
        }
    }
}

/// The part without JavaScript types
impl FopProcessor {
    /// [`add_font`](Self::add_font)
    pub fn add_font_bytes(&mut self, bytes: &[u8]) -> Result<Vec<String>, Failure> {
        let bytes: Arc<[u8]> = bytes.into();
        // By itself first, so that it is clear which font is not usable.
        let families = families(&bytes, &self.limits)?;
        self.fonts.push(bytes);
        self.forget_context();
        Ok(families)
    }

    /// [`add_resource`](Self::add_resource)
    pub fn add_resource_bytes(&mut self, uri: &str, bytes: &[u8]) -> Result<(), Failure> {
        // Another base can come later, but a reference is right or wrong with any.
        self.uri_of(uri)?;
        self.resources.insert(uri.to_owned(), bytes.into());
        self.forget_context();
        Ok(())
    }

    /// [`set_base_uri`](Self::set_base_uri)
    pub fn set_base(&mut self, uri: Option<&str>) -> Result<(), Failure> {
        let uri = uri.map(Uri::parse).transpose();
        self.base = uri.map_err(|error| Failure::options(error.to_string()))?;
        self.forget_context();
        Ok(())
    }

    /// [`set_configuration`](Self::set_configuration). A file with an error changes nothing.
    pub fn set_configuration_file(&mut self, file: Option<XmlFile>) -> Result<(), Failure> {
        let before = std::mem::replace(&mut self.configuration, file);
        self.forget_context();
        let read = self.context().and_then(|context| {
            context.configuration(None)?;
            Ok(())
        });
        if read.is_err() {
            self.configuration = before;
            self.forget_context();
        }
        read
    }

    /// [`add_hyphenation`](Self::add_hyphenation)
    pub fn add_patterns(&mut self, language: &str, uri: &str) -> Result<(), Failure> {
        // What is wrong is an error here, not in the first conversion.
        Context::new().with_hyphenation_uri(language, self.uri_of(uri)?)?;
        self.hyphenation.insert(language.into(), uri.into());
        self.forget_context();
        Ok(())
    }

    /// [`set_limits`](Self::set_limits)
    pub fn set_limit_values(&mut self, values: &BTreeMap<String, Value>) -> Result<(), Failure> {
        let mut limits = match values.get("strict") {
            None | Some(Value::Null | Value::Bool(false)) => Limits::default(),
            Some(Value::Bool(true)) => Limits::strict(),
            Some(value) => {
                let message = format!("strict: {value} is neither true nor false");
                return Err(Failure::options(message));
            }
        };
        for (name, value) in values {
            let maximum = match value {
                Value::Null => None,
                _ if name == "strict" => continue,
                value => Some(value.as_u64().ok_or_else(|| {
                    Failure::options(format!("{name}: {value} is not a whole number from 0 up"))
                })?),
            };
            limits = match name.as_str() {
                "strict" => limits,
                "maxInputBytes" => limits.with_max_input_bytes(maximum),
                "maxNodes" => limits.with_max_nodes(maximum),
                "maxDepth" => {
                    // Layout calls itself for every level, and this is what its stack
                    // is known to be enough for.
                    let greatest = Limits::default().max_depth.unwrap_or(u64::MAX);
                    if maximum.is_none_or(|depth| depth > greatest) {
                        let message = format!("maxDepth can be {greatest} at most");
                        return Err(Failure::options(message));
                    }
                    limits.with_max_depth(maximum)
                }
                "maxPages" => limits.with_max_pages(maximum),
                "maxAreas" => limits.with_max_areas(maximum),
                "maxImagePixels" => limits.with_max_image_pixels(maximum),
                "maxResourceBytes" => limits.with_max_resource_bytes(maximum),
                "maxOutputBytes" => limits.with_max_output_bytes(maximum),
                "maxStylesheetMemory" => limits.with_max_stylesheet_memory(maximum),
                _ => return Err(Failure::options(format!("there is no limit {name}"))),
            };
        }
        self.limits = limits;
        self.forget_context();
        Ok(())
    }

    /// [`set_timeout`](Self::set_timeout)
    pub fn set_timeout_milliseconds(&mut self, timeout: Option<f64>) -> Result<(), Failure> {
        self.timeout = match timeout {
            None => None,
            Some(milliseconds) => Some(
                Duration::try_from_secs_f64(milliseconds / 1000.0)
                    .ok()
                    .filter(|timeout| !timeout.is_zero())
                    .ok_or_else(|| {
                        Failure::options("the timeout must be a number of milliseconds above 0")
                    })?,
            ),
        };
        self.forget_context();
        Ok(())
    }

    /// [`set_severities`](Self::set_severities)
    pub fn set_severity_values(&mut self, values: &[(String, Value)]) -> Result<(), Failure> {
        let severity = |(name, value): &(String, Value)| {
            let severity = options::severity(name, value)?;
            Ok((name.clone(), severity))
        };
        self.severities = values
            .iter()
            .map(severity)
            .collect::<Result<_, Failure>>()?;
        self.forget_context();
        Ok(())
    }

    /// [`set_abort_on`](Self::set_abort_on)
    pub fn set_abort_severity(&mut self, severity: Option<&str>) -> Result<(), Failure> {
        let severity = severity.map(|name| options::severity("abortOn", &name.into()));
        self.abort_on = severity.transpose()?;
        self.forget_context();
        Ok(())
    }

    /// [`set_strict_validation`](Self::set_strict_validation)
    pub fn set_strictness(&mut self, enabled: Option<bool>) {
        self.strict_validation = enabled;
        self.forget_context();
    }

    /// [`convert`](Self::convert), with the events for `sink`
    pub fn convert_with(
        &self,
        document: Document<'_>,
        options: Options,
        sink: Arc<dyn EventSink>,
    ) -> Result<Vec<u8>, Failure> {
        let mut output = Vec::new();
        let target = Output::to_writer(options.output.clone(), &mut output);
        let input = self.input(document, options)?;
        let context = self.context()?.with_event_receiver(sink);
        fop::process(input, target, &context)?;
        Ok(output)
    }

    /// [`process`](Self::process), with the events for `sink` too
    pub fn process_with(
        &self,
        document: Document<'_>,
        options: Options,
        sink: Arc<dyn EventSink>,
    ) -> Result<(Report, Vec<Vec<u8>>), Failure> {
        let output = options.output.clone();
        let input = self.input(document, options)?;
        let context = self.context()?.with_event_receiver(sink);
        if !output.format().has_a_file_per_page() {
            let mut file = Vec::new();
            let report = fop::process(input, Output::to_writer(output, &mut file), &context)?;
            return Ok((report, vec![file]));
        }
        let mut files = Vec::new();
        let mut add = |_, page| {
            files.push(page);
            Ok(())
        };
        let report = fop::process(input, Output::to_pages(output, &mut add), &context)?;
        Ok((report, files))
    }

    /// [`check`](Self::check), with the events for `sink` too
    pub fn check_with(
        &self,
        document: Document<'_>,
        options: Options,
        sink: Arc<dyn EventSink>,
    ) -> Result<Report, Failure> {
        let input = self.input(document, options)?;
        let context = self.context()?.with_event_receiver(sink);
        Ok(fop::check(input, &context)?)
    }

    fn input<'a>(&self, document: Document<'a>, options: Options) -> Result<Input<'a>, Failure> {
        let input = match document {
            Document::Text(text) => Input::text(text),
            Document::Bytes(bytes) => Input::bytes(bytes),
        };
        let mut input = input.with_base(self.base()?);
        if let Some(name) = &options.name {
            input = input.with_name(name);
        }
        let Some(stylesheet) = options.stylesheet else {
            if !options.parameters.is_empty() {
                return Err(Failure::options("parameters need a stylesheet"));
            }
            return Ok(input);
        };
        self.with_stylesheet(input, stylesheet, options.parameters)
    }

    #[cfg(feature = "xslt")]
    fn with_stylesheet<'a>(
        &self,
        input: Input<'a>,
        stylesheet: XmlFile,
        parameters: Vec<(String, String)>,
    ) -> Result<Input<'a>, Failure> {
        use fop::Stylesheet;

        // Another program that has set one is right too.
        #[cfg(target_arch = "wasm32")]
        let _ = fop::set_time_source(js::since_1970);
        let stylesheet = match stylesheet {
            XmlFile::Text(text) => Stylesheet::text(text).with_uri(self.base()?),
            XmlFile::Bytes(bytes) => Stylesheet::bytes(bytes).with_uri(self.base()?),
            XmlFile::Name(name) => {
                let (uri, bytes) = self.resource("stylesheet", &name)?;
                Stylesheet::bytes(bytes.to_vec())
                    .with_uri(uri)
                    .with_name(name)
            }
        };
        let set = |stylesheet: Stylesheet<'a>, (name, value): (String, String)| {
            stylesheet.with_parameter(name, value)
        };
        let stylesheet = parameters.into_iter().fold(stylesheet, set);
        Ok(input.with_stylesheet(stylesheet))
    }

    #[cfg(not(feature = "xslt"))]
    fn with_stylesheet<'a>(
        &self,
        _: Input<'a>,
        _: XmlFile,
        _: Vec<(String, String)>,
    ) -> Result<Input<'a>, Failure> {
        Err(Failure::options(
            "a stylesheet is not possible: this module was built without the feature xslt",
        ))
    }

    #[cfg(feature = "config")]
    fn with_configuration(&self, context: Context) -> Result<Context, Failure> {
        let base = self.base()?;
        Ok(match &self.configuration {
            None => context,
            Some(XmlFile::Text(text)) => {
                // A text is decoded, and its declaration may say something else.
                let text = without_declaration(text);
                context.with_configuration_text("configuration", text.as_bytes(), base)
            }
            Some(XmlFile::Bytes(bytes)) => {
                context.with_configuration_text("configuration", bytes.as_slice(), base)
            }
            Some(XmlFile::Name(name)) => {
                let (uri, bytes) = self.resource("configuration file", name)?;
                context.with_configuration_text(name, bytes, uri)
            }
        })
    }

    #[cfg(not(feature = "config"))]
    fn with_configuration(&self, context: Context) -> Result<Context, Failure> {
        match &self.configuration {
            None => Ok(context),
            Some(_) => Err(Failure::options(
                "a configuration file is not possible: this module was built without the \
                 feature config",
            )),
        }
    }

    fn base(&self) -> Result<Uri, Failure> {
        match &self.base {
            Some(base) => Ok(base.clone()),
            None => Uri::parse(DEFAULT_BASE).map_err(|error| Failure::options(error.to_string())),
        }
    }

    fn uri_of(&self, reference: &str) -> Result<Uri, Failure> {
        let uri = self.base()?.join(reference);
        uri.map_err(|error| Failure::options(format!("{reference}: {error}")))
    }

    /// A resource by its reference, or by another one that leads to the same URI
    #[cfg(any(feature = "config", feature = "xslt"))]
    fn resource(&self, what: &str, reference: &str) -> Result<(Uri, Arc<[u8]>), Failure> {
        let uri = self.uri_of(reference)?;
        for (other, bytes) in &self.resources {
            if self.uri_of(other)? == uri {
                return Ok((uri, Arc::clone(bytes)));
            }
        }
        Err(Failure::missing(format!(
            "there is no {what} {reference}; addResource has to add it first"
        )))
    }

    fn forget_context(&self) {
        let context = self.context.replace(None);
        drop(context);
    }

    fn context(&self) -> Result<Context, Failure> {
        if let Some(context) = &*self.context.borrow() {
            return Ok(context.clone());
        }
        let mut memory = MemoryResolver::new();
        for (reference, bytes) in &self.resources {
            memory.insert(&self.uri_of(reference)?, Arc::clone(bytes));
        }
        let mut context = context(memory)?
            .with_limits(self.limits.clone())
            .with_timeout(self.timeout);
        context = self.with_configuration(context)?;
        for font in &self.fonts {
            context = context.with_font_bytes(Arc::clone(font));
        }
        for (language, file) in &self.hyphenation {
            context = context.with_hyphenation_uri(language, self.uri_of(file)?)?;
        }
        for (name, severity) in &self.severities {
            context = context.with_severity(name, *severity);
        }
        if let Some(severity) = self.abort_on {
            context = context.with_abort_on(severity);
        }
        if let Some(is_strict) = self.strict_validation {
            context = context.with_strict_validation(is_strict);
        }
        self.context.replace(Some(context.clone()));
        Ok(context)
    }
}

/// The families of a font or collection
fn families(font: &Arc<[u8]>, limits: &Limits) -> Result<Vec<String>, Failure> {
    let sink = Arc::new(CollectSink::default());
    let services = fop_context::Context::builder()
        .limits(limits.clone())
        .sink(Arc::clone(&sink) as _)
        .build()
        .map_err(|error| Failure::options(error.to_string()))?;
    let fonts = FontSetBuilder::new()
        .add_bytes(Arc::clone(font))
        .build(&services)
        .map_err(|reason| Failure::options(reason.to_string()))?;
    match sink.take().into_iter().find(|event| event.id == UNREADABLE) {
        Some(event) => Err(Failure::options(event.message)),
        None => Ok(fonts.families().map(str::to_owned).collect()),
    }
}

/// The text without `<?xml ... ?>`
#[cfg(feature = "config")]
fn without_declaration(text: &str) -> &str {
    let text = text.trim_start_matches('\u{FEFF}');
    let declaration = text.strip_prefix("<?xml").filter(|rest| {
        // Not `<?xml-stylesheet ... ?>`
        rest.starts_with([' ', '\t', '\r', '\n'])
    });
    match declaration.and_then(|rest| rest.split_once("?>")) {
        Some((_, rest)) => rest,
        None => text,
    }
}

/// The settings for documents that can use `data:` URIs and these resources, with a clock,
/// which the standard library does not have in WebAssembly
pub(crate) fn context(memory: MemoryResolver) -> Result<Context, Failure> {
    let data = PolicyResolver::new(&AccessPolicy::deny_all(), []);
    let data = data.map_err(|error| Failure::options(error.to_string()))?;
    let context = Context::new().with_resolver(Arc::new(Resources { memory, data }));
    #[cfg(target_arch = "wasm32")]
    let context = context.with_clock(Arc::new(js::PerformanceClock));
    Ok(context)
}

struct Resources {
    memory: MemoryResolver,
    data: PolicyResolver,
}

impl ResourceResolver for Resources {
    fn resolve(&self, request: &ResourceRequest<'_>) -> Result<ResourceData, ResourceError> {
        if request.uri.scheme() == "data" {
            self.data.resolve(request)
        } else {
            let found = self.memory.resolve(request);
            found.map_err(|error| match (request.kind, error) {
                // The page has to allow what a document wants to bring in.
                (ResourceKind::InputEntity, ResourceError::NotFound) => {
                    ResourceError::Invalid("addResource has to add it first".into())
                }
                (_, error) => error,
            })
        }
    }
}

/// An event as JavaScript gets it
pub fn event_value(event: &Event) -> Value {
    let params = event.params.iter();
    let params: serde_json::Map<_, _> = params
        .map(|(name, value)| (name.to_string(), Value::from(value.to_string())))
        .collect();
    serde_json::json!({
        "id": event.id.as_str(),
        "severity": event.severity.to_string(),
        "message": event.message,
        "params": params,
        "file": event.param("stylesheet").or(event.param("path")),
        "line": event.location.map(|place| place.line),
        "column": event.location.map(|place| place.column),
    })
}

#[wasm_bindgen(typescript_custom_section)]
const TYPES: &str = include_str!("types.d.ts");
