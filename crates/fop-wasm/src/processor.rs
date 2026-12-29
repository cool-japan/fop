//! `FopProcessor`: conversions with fonts, resources, limits and events
//!
//! What JavaScript calls is a thin layer. The rest has no JavaScript types, so that
//! native tests can use it.

use crate::js;
use fop::{CollectSink, Context, Event, EventSink, Format, Input, Limits, Output};
use fop_fonts::{events::UNREADABLE, FontSet, FontSetBuilder};
use fop_resources::{
    AccessPolicy, MemoryResolver, PolicyResolver, ResourceData, ResourceError, ResourceRequest,
    ResourceResolver, Uri,
};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;
use wasm_bindgen::prelude::*;

/// What references are relative to until the program sets something else
const DEFAULT_BASE: &str = "memory:/";

/// Converts XSL-FO documents with fonts, resources and limits of its own
///
/// ```js
/// const processor = new FopProcessor();
/// processor.addFont(new Uint8Array(await (await fetch('NotoSansJP.ttf')).arrayBuffer()));
/// processor.addResource('logo.png', logoBytes);
/// processor.setLimits({ strict: true, maxPages: 100 });
/// processor.setTimeout(10000);
/// processor.onEvent((event) => console.warn(event.line, event.message));
/// const pdf = processor.convert(foXmlString, 'pdf');
/// ```
#[wasm_bindgen]
#[derive(Default)]
pub struct FopProcessor {
    fonts: Vec<Arc<[u8]>>,
    /// All fonts together, until another one is added
    font_set: Option<Arc<FontSet>>,
    /// References as the program has written them
    resources: BTreeMap<String, Arc<[u8]>>,
    base: Option<Uri>,
    limits: Limits,
    timeout: Option<Duration>,
    on_event: Option<js_sys::Function>,
}

#[wasm_bindgen]
impl FopProcessor {
    /// A processor that has the 14 standard fonts of PDF only
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a TrueType or OpenType font or collection, and returns the names of its
    /// families for `font-family`. Throws a string if it cannot be used.
    #[wasm_bindgen(js_name = addFont)]
    pub fn add_font(&mut self, bytes: &[u8]) -> Result<Vec<String>, JsValue> {
        self.add_font_bytes(bytes).map_err(to_js)
    }

    /// Adds a file that documents can name, such as a picture. `uri` can be relative to
    /// the base URI. The processor never loads anything by itself.
    #[wasm_bindgen(js_name = addResource)]
    pub fn add_resource(&mut self, uri: &str, bytes: &[u8]) -> Result<(), JsValue> {
        self.add_resource_bytes(uri, bytes).map_err(to_js)
    }

    /// Sets the absolute URI that references are relative to: that of the document, or a
    /// directory with a slash at the end. `undefined` removes it.
    #[wasm_bindgen(js_name = setBaseUri)]
    pub fn set_base_uri(&mut self, uri: Option<String>) -> Result<(), JsValue> {
        self.set_base(uri.as_deref()).map_err(to_js)
    }

    /// Replaces the limits. `strict` starts from low ones, for documents of strangers;
    /// `null` removes a single one.
    #[wasm_bindgen(js_name = setLimits)]
    pub fn set_limits(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "FopLimits")] limits: JsValue,
    ) -> Result<(), JsValue> {
        let limits =
            serde_wasm_bindgen::from_value(limits).map_err(|error| to_js(error.to_string()))?;
        self.set_limit_values(limits).map_err(to_js)
    }

    /// Sets the greatest number of milliseconds for one conversion. `undefined` removes
    /// it.
    #[wasm_bindgen(js_name = setTimeout)]
    pub fn set_timeout(&mut self, milliseconds: Option<f64>) -> Result<(), JsValue> {
        self.set_timeout_milliseconds(milliseconds).map_err(to_js)
    }

    /// Sets a function that is called for each problem. The conversion stops if it
    /// returns `false` or throws; what it throws reaches the caller of `convert`.
    /// `undefined` removes it.
    #[wasm_bindgen(js_name = onEvent)]
    pub fn on_event(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "((event: FopEvent) => unknown) | undefined")]
        callback: Option<js_sys::Function>,
    ) {
        self.on_event = callback;
    }

    /// Converts a document to `pdf`, which is the default, `svg` or `text`. The last two
    /// are in UTF-8. Throws a string if it does not work.
    pub fn convert(
        &mut self,
        fo_xml: &str,
        #[wasm_bindgen(unchecked_optional_param_type = "\"pdf\" | \"svg\" | \"text\"")]
        format: Option<String>,
    ) -> Result<Vec<u8>, JsValue> {
        let format = format.as_deref().unwrap_or("pdf");
        let Some(callback) = &self.on_event else {
            let sink = Arc::new(CollectSink::default());
            return self.convert_with(fo_xml, format, sink).map_err(to_js);
        };
        let sink = Arc::new(js::CallbackSink::new(callback.clone()));
        let result = self.convert_with(fo_xml, format, Arc::clone(&sink) as _);
        match sink.take_thrown() {
            Some(thrown) => Err(thrown),
            None => result.map_err(to_js),
        }
    }
}

/// The part without JavaScript types
impl FopProcessor {
    /// [`add_font`](Self::add_font)
    pub fn add_font_bytes(&mut self, bytes: &[u8]) -> Result<Vec<String>, String> {
        let bytes: Arc<[u8]> = bytes.into();
        // By itself first, so that it is clear which font is not usable.
        let families = self.build_fonts([&bytes])?;
        let families = families.families().map(str::to_owned).collect();
        self.fonts.push(bytes);
        self.font_set = None;
        Ok(families)
    }

    /// [`add_resource`](Self::add_resource)
    pub fn add_resource_bytes(&mut self, uri: &str, bytes: &[u8]) -> Result<(), String> {
        // Another base can come later, but a reference is right or wrong with any.
        self.base()?.join(uri).map_err(|error| error.to_string())?;
        self.resources.insert(uri.to_owned(), bytes.into());
        Ok(())
    }

    /// [`set_base_uri`](Self::set_base_uri)
    pub fn set_base(&mut self, uri: Option<&str>) -> Result<(), String> {
        let uri = uri.map(Uri::parse).transpose();
        self.base = uri.map_err(|error| error.to_string())?;
        Ok(())
    }

    /// [`set_limits`](Self::set_limits)
    pub fn set_limit_values(&mut self, values: BTreeMap<String, Value>) -> Result<(), String> {
        let mut limits = match values.get("strict") {
            None | Some(Value::Null | Value::Bool(false)) => Limits::default(),
            Some(Value::Bool(true)) => Limits::strict(),
            Some(value) => return Err(format!("strict: {value} is neither true nor false")),
        };
        for (name, value) in &values {
            let maximum =
                match value {
                    Value::Null => None,
                    _ if name == "strict" => continue,
                    value => Some(value.as_u64().ok_or_else(|| {
                        format!("{name}: {value} is not a whole number from 0 up")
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
                        return Err(format!("maxDepth can be {greatest} at most"));
                    }
                    limits.with_max_depth(maximum)
                }
                "maxPages" => limits.with_max_pages(maximum),
                "maxAreas" => limits.with_max_areas(maximum),
                "maxImagePixels" => limits.with_max_image_pixels(maximum),
                "maxResourceBytes" => limits.with_max_resource_bytes(maximum),
                "maxOutputBytes" => limits.with_max_output_bytes(maximum),
                _ => return Err(format!("there is no limit {name}")),
            };
        }
        self.limits = limits;
        Ok(())
    }

    /// [`set_timeout`](Self::set_timeout)
    pub fn set_timeout_milliseconds(&mut self, timeout: Option<f64>) -> Result<(), String> {
        self.timeout = match timeout {
            None => None,
            Some(milliseconds) => Some(
                Duration::try_from_secs_f64(milliseconds / 1000.0)
                    .ok()
                    .filter(|timeout| !timeout.is_zero())
                    .ok_or("the timeout must be a number of milliseconds above 0")?,
            ),
        };
        Ok(())
    }

    /// Converts a document to the format with this name, and gives the events to `sink`.
    pub fn convert_with(
        &mut self,
        fo_xml: &str,
        name: &str,
        sink: Arc<dyn EventSink>,
    ) -> Result<Vec<u8>, String> {
        let known = [Format::Pdf, Format::Svg, Format::Text];
        let format = Format::from_name(name).filter(|format| known.contains(format));
        let format = format.ok_or_else(|| {
            format!("there is no format \"{name}\", only \"pdf\", \"svg\" and \"text\"")
        })?;
        let fonts = match &self.font_set {
            Some(fonts) => Arc::clone(fonts),
            None => Arc::clone(self.font_set.insert(self.build_fonts(&self.fonts)?)),
        };
        let base = self.base()?;
        let mut memory = MemoryResolver::new();
        for (reference, bytes) in &self.resources {
            let uri = base.join(reference).map_err(|error| error.to_string())?;
            memory.insert(&uri, Arc::clone(bytes));
        }
        let context = context(fonts, memory)?
            .with_limits(self.limits.clone())
            .with_timeout(self.timeout)
            .with_event_receiver(sink);
        convert(Input::text(fo_xml).with_base(base), format, &context)
    }

    fn base(&self) -> Result<Uri, String> {
        match &self.base {
            Some(base) => Ok(base.clone()),
            None => Uri::parse(DEFAULT_BASE).map_err(|error| error.to_string()),
        }
    }

    fn build_fonts<'a>(
        &self,
        fonts: impl IntoIterator<Item = &'a Arc<[u8]>>,
    ) -> Result<Arc<FontSet>, String> {
        let sink = Arc::new(CollectSink::default());
        let context = fop_context::Context::builder()
            .limits(self.limits.clone())
            .sink(Arc::clone(&sink) as _)
            .build()
            .map_err(|error| error.to_string())?;
        let fonts = fonts
            .into_iter()
            .fold(FontSetBuilder::new(), |builder, font| {
                builder.add_bytes(Arc::clone(font))
            })
            .build(&context)
            .map_err(|reason| reason.to_string())?;
        match sink.take().into_iter().find(|event| event.id == UNREADABLE) {
            Some(event) => Err(event.message),
            None => Ok(fonts),
        }
    }
}

/// The settings for documents that can use `data:` URIs and these resources, with a clock,
/// which the standard library does not have in WebAssembly
pub(crate) fn context(fonts: Arc<FontSet>, memory: MemoryResolver) -> Result<Context, String> {
    let data = PolicyResolver::new(&AccessPolicy::deny_all(), []).map_err(|e| e.to_string())?;
    let context = Context::new()
        .with_font_set(fonts)
        .with_resolver(Arc::new(Resources { memory, data }));
    #[cfg(target_arch = "wasm32")]
    let context = context.with_clock(Arc::new(js::PerformanceClock));
    Ok(context)
}

/// Converts a document. The error is a text with all causes.
pub(crate) fn convert(
    input: Input<'_>,
    format: Format,
    context: &Context,
) -> Result<Vec<u8>, String> {
    let mut output = Vec::new();
    let result = fop::process(input, Output::to_writer(format, &mut output), context);
    result.map_err(|error| error.explain())?;
    Ok(output)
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
            self.memory.resolve(request)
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
        "line": event.location.map(|place| place.line),
        "column": event.location.map(|place| place.column),
    })
}

fn to_js(message: String) -> JsValue {
    JsValue::from_str(&message)
}

#[wasm_bindgen(typescript_custom_section)]
const TYPES: &str = r#"
/** A problem that a conversion reports */
export interface FopEvent {
    /** For example "resources.not-found" */
    id: string;
    severity: "info" | "warning" | "error" | "fatal";
    message: string;
    params: Record<string, string>;
    /** Where it is in the document, or null if that is not known */
    line: number | null;
    column: number | null;
}

/** Limits of a conversion. null removes one. */
export interface FopLimits {
    /** Whether the other limits are low if they are not given */
    strict?: boolean;
    maxInputBytes?: number | null;
    maxNodes?: number | null;
    /** 200 at most */
    maxDepth?: number;
    maxPages?: number | null;
    maxAreas?: number | null;
    maxImagePixels?: number | null;
    maxResourceBytes?: number | null;
    maxOutputBytes?: number | null;
}
"#;
