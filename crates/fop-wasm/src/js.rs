//! What the conversion needs from JavaScript

use crate::error::Failure;
use crate::guard::outside;
use crate::options::{Item, Options};
use crate::processor::{event_value, Document};
use fop::{Action, Event, EventSink, Format, Severity};
use js_sys::{Array, Object, Reflect, Uint8Array};
use serde_json::Value;
use std::sync::{Mutex, PoisonError};
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;

/// Objects in options are not deeper than this; without it, one that contains itself would
/// not end.
const MAX_DEPTH: usize = 3;

/// The greatest whole number up to which all others are numbers of JavaScript too
const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;

/// Operations that can run code of the program, or fail, and throw then. An exception that
/// is not caught here would end the whole call.
mod checked {
    use wasm_bindgen::prelude::*;

    #[wasm_bindgen]
    extern "C" {
        /// `[object Date]`, for example, also for objects of another window
        #[wasm_bindgen(catch, js_namespace = ["Object", "prototype", "toString"], js_name = call)]
        pub(super) fn tag(value: &JsValue) -> Result<String, JsValue>;
        #[wasm_bindgen(catch, js_namespace = Object, js_name = entries)]
        pub(super) fn entries(value: &JsValue) -> Result<js_sys::Array, JsValue>;
        #[wasm_bindgen(catch, js_namespace = Object, js_name = getPrototypeOf)]
        pub(super) fn prototype(value: &JsValue) -> Result<JsValue, JsValue>;
        #[wasm_bindgen(catch, js_namespace = ["Date", "prototype", "getTime"], js_name = call)]
        pub(super) fn time(value: &JsValue) -> Result<f64, JsValue>;

        #[wasm_bindgen(extends = js_sys::Uint8Array)]
        pub(super) type Uint8Array;
        /// Fails if the buffer was transferred to a worker.
        #[wasm_bindgen(catch, constructor)]
        pub(super) fn new(buffer: &JsValue, from: f64, len: f64) -> Result<Uint8Array, JsValue>;
        #[wasm_bindgen(catch, constructor, js_name = Uint8Array)]
        pub(super) fn new_whole(buffer: &JsValue) -> Result<Uint8Array, JsValue>;
    }
}

/// An error because of something that was thrown while `name` was read
fn unreadable(name: &str, thrown: &JsValue) -> Failure {
    let error = thrown.dyn_ref::<js_sys::Error>();
    let text = error.map(|error| String::from(error.message()));
    let text = text.or_else(|| thrown.as_string());
    let text = text.unwrap_or_else(|| "it has thrown something".into());
    Failure::options(format!("{name} cannot be read: {text}"))
}

/// The class of a value, such as `Date`
fn class(name: &str, value: &JsValue) -> Result<String, Failure> {
    let tag = checked::tag(value).map_err(|thrown| unreadable(name, &thrown))?;
    let class = tag.strip_prefix("[object ");
    let class = class.and_then(|class| class.strip_suffix(']'));
    Ok(class.unwrap_or(&tag).to_string())
}

/// The bytes of an `ArrayBuffer` or a view of one, also from another window
fn bytes(name: &str, value: &JsValue) -> Result<Option<Vec<u8>>, Failure> {
    let buffer = if js_sys::ArrayBuffer::is_view(value) {
        let property =
            |of: &str| Reflect::get(value, &of.into()).map_err(|thrown| unreadable(name, &thrown));
        // They are numbers in every view.
        let number = |of| property(of).map(|number| number.as_f64().unwrap_or_default());
        checked::Uint8Array::new(
            &property("buffer")?,
            number("byteOffset")?,
            number("byteLength")?,
        )
    } else if value.is_object()
        && ["ArrayBuffer", "SharedArrayBuffer"].contains(&class(name, value)?.as_str())
    {
        checked::Uint8Array::new_whole(value)
    } else {
        return Ok(None);
    };
    let buffer = buffer.map_err(|thrown| unreadable(name, &thrown))?;
    Ok(Some(buffer.to_vec()))
}

/// The content of a file
pub(crate) fn file(name: &str, value: &JsValue) -> Result<Vec<u8>, Failure> {
    bytes(name, value)?.ok_or_else(|| {
        let text = if value.is_string() {
            "; TextEncoder makes one of a string"
        } else {
            ""
        };
        failure(name, &format!("a Uint8Array or an ArrayBuffer{text}"))
    })
}

fn is_nothing(value: &JsValue) -> bool {
    value.is_null() || value.is_undefined()
}

/// An argument that can be left out
fn optional<T>(
    value: &JsValue,
    read: impl FnOnce(&JsValue) -> Option<T>,
    error: impl FnOnce() -> Failure,
) -> Result<Option<T>, Failure> {
    if is_nothing(value) {
        return Ok(None);
    }
    read(value).map(Some).ok_or_else(error)
}

pub(crate) fn optional_text(name: &str, value: &JsValue) -> Result<Option<String>, Failure> {
    optional(value, JsValue::as_string, || failure(name, "a string"))
}

pub(crate) fn optional_flag(name: &str, value: &JsValue) -> Result<Option<bool>, Failure> {
    optional(value, JsValue::as_bool, || failure(name, "true or false"))
}

pub(crate) fn optional_number(name: &str, value: &JsValue) -> Result<Option<f64>, Failure> {
    optional(value, JsValue::as_f64, || failure(name, "a number"))
}

pub(crate) fn optional_function(
    name: &str,
    value: &JsValue,
) -> Result<Option<js_sys::Function>, Failure> {
    let function = |value: &JsValue| value.is_function().then(|| value.clone().unchecked_into());
    optional(value, function, || failure(name, "a function"))
}

pub(crate) fn text(name: &str, value: &JsValue) -> Result<String, Failure> {
    let text = value.as_string();
    text.ok_or_else(|| failure(name, "a string"))
}

fn failure(name: &str, expected: &str) -> Failure {
    Failure::options(format!("{name} must be {expected}"))
}

fn impossible(name: &str, what: &str) -> Failure {
    Failure::options(format!("{name} cannot be {what}"))
}

fn value_of(name: &str, value: &JsValue, depth: usize) -> Result<Value, Failure> {
    if is_nothing(value) {
        return Ok(Value::Null);
    }
    if let Some(flag) = value.as_bool() {
        return Ok(flag.into());
    }
    if let Some(text) = value.as_string() {
        return Ok(text.into());
    }
    let class = class(name, value)?;
    let number = match class.as_str() {
        // The class can be a pretence.
        "Date" => Some(checked::time(value).map_err(|thrown| unreadable(name, &thrown))?),
        _ => value.as_f64(),
    };
    if let Some(number) = number {
        if number.fract() == 0.0 && number.abs() <= MAX_SAFE_INTEGER {
            return Ok((number as i64).into());
        }
        let number = serde_json::Number::from_f64(number).map(Value::Number);
        return number.ok_or_else(|| impossible(name, "NaN, infinite or an invalid Date"));
    }
    if depth == MAX_DEPTH {
        return Err(impossible(name, "an object inside of so many others"));
    }
    let is_plain = is_plain(name, value)?;
    if !(is_plain || Array::is_array(value)) {
        return Err(impossible(name, &format!("of the type {class}")));
    }
    let entries = entries(name, value)?.into_iter();
    if !is_plain {
        let values = entries.map(|(_, item)| value_of(name, &item, depth + 1));
        return Ok(Value::Array(values.collect::<Result<_, _>>()?));
    }
    let entry = |(key, item): (String, JsValue)| {
        let about = format!("{name}.{key}");
        value_of(&about, &item, depth + 1).map(|value| (key, value))
    };
    Ok(Value::Object(entries.map(entry).collect::<Result<_, _>>()?))
}

/// Whether this is an object without a class of its own. What a `Map` or an object with
/// getters in its class holds would be lost.
fn is_plain(name: &str, value: &JsValue) -> Result<bool, Failure> {
    if !value.is_object() {
        return Ok(false);
    }
    let prototype = |of: &JsValue| {
        let prototype = checked::prototype(of);
        prototype.map_err(|thrown| unreadable(name, &thrown))
    };
    let parent = prototype(value)?;
    // `Object.prototype` of this or another window, or nothing
    Ok(parent.is_null() || prototype(&parent)?.is_null())
}

fn entries(name: &str, value: &JsValue) -> Result<Vec<(String, JsValue)>, Failure> {
    let entries = checked::entries(value).map_err(|thrown| unreadable(name, &thrown))?;
    let entries = entries.iter().map(|entry| {
        let entry: Array = entry.unchecked_into();
        (entry.get(0).as_string().unwrap_or_default(), entry.get(1))
    });
    Ok(entries.collect())
}

fn plain_entries(name: &str, value: &JsValue) -> Result<Vec<(String, JsValue)>, Failure> {
    if !is_plain(name, value)? {
        return Err(failure(name, "a plain object"));
    }
    entries(name, value)
}

/// An object with values that JSON has
pub(crate) fn values(name: &str, object: &JsValue) -> Result<Vec<(String, Value)>, Failure> {
    let entries = plain_entries(name, object)?.into_iter();
    let value = |(key, item): (String, JsValue)| {
        let value = value_of(&key, &item, 0)?;
        Ok((key, value))
    };
    entries.map(value).collect()
}

/// A text or bytes
pub(crate) fn item(name: &str, value: &JsValue) -> Result<Item, Failure> {
    match bytes(name, value)? {
        Some(bytes) => Ok(Item::Bytes(bytes)),
        None => value_of(name, value, 0).map(Item::Value),
    }
}

/// The name of a format, an object with options, or nothing
pub(crate) fn options(given: &JsValue) -> Result<Options, Failure> {
    let items = if is_nothing(given) {
        Vec::new()
    } else if let Some(format) = given.as_string() {
        vec![("format".to_string(), Value::from(format).into())]
    } else {
        let read = |(name, value): (String, JsValue)| {
            let item = item(&name, &value)?;
            Ok((name, item))
        };
        let entries = plain_entries("the options", given)?.into_iter();
        entries.map(read).collect::<Result<_, Failure>>()?
    };
    Ok(with_date(Options::from_items(items)?))
}

/// Gives PDF files the time of the conversion, for which there is no other clock.
pub(crate) fn with_date(mut options: Options) -> Options {
    if let fop::OutputOptions::Pdf(pdf) = &mut options.output {
        let now = std::time::UNIX_EPOCH.checked_add(since_1970());
        pdf.produced_at = pdf.produced_at.or(now);
    }
    options
}

pub(crate) fn document(given: &JsValue) -> Result<Document<'static>, Failure> {
    match item("the document", given)? {
        Item::Bytes(bytes) => Ok(Document::Bytes(bytes.into())),
        Item::Value(Value::String(text)) => Ok(Document::Text(text.into())),
        Item::Value(_) => Err(failure("the document", "a string or a Uint8Array")),
    }
}

/// `FopResult` for JavaScript
pub(crate) fn result(
    format: Format,
    pages: usize,
    files: Vec<Vec<u8>>,
    events: &[Event],
) -> Object {
    let result = Object::new();
    let files: Array = files
        .iter()
        .map(|file| JsValue::from(Uint8Array::from(file.as_slice())))
        .collect();
    for (name, value) in [
        ("format", format.keyword().into()),
        ("mimeType", format.mime_type().into()),
        ("pages", (pages as f64).into()),
        ("files", files.into()),
        ("events", self::events(events).into()),
    ] {
        // Only a frozen object refuses properties, and this one is new.
        let _ = Reflect::set(&result, &name.into(), &value);
    }
    result
}

/// `FopEvent[]` for JavaScript
pub(crate) fn events(events: &[Event]) -> Array {
    events.iter().map(event).collect()
}

fn event(event: &Event) -> JsValue {
    // This is always JSON.
    js_sys::JSON::parse(&event_value(event).to_string()).unwrap_or(JsValue::NULL)
}

/// The time since 1970-01-01 in UTC
pub(crate) fn since_1970() -> std::time::Duration {
    // Whole milliseconds, which are never negative in practice
    std::time::Duration::from_millis(js_sys::Date::now() as u64)
}

/// Gives events to a function of the program
pub(crate) struct CallbackSink {
    callback: js_sys::Function,
    thrown: Mutex<Option<JsValue>>,
}

impl CallbackSink {
    pub(crate) fn new(callback: js_sys::Function) -> Self {
        Self {
            callback,
            thrown: Mutex::default(),
        }
    }

    /// What the function has thrown
    pub(crate) fn take_thrown(&self) -> Option<JsValue> {
        self.thrown
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }
}

impl EventSink for CallbackSink {
    fn on_event(&self, given: &Event) -> Action {
        let event = event(given);
        match outside(|| self.callback.call1(&JsValue::UNDEFINED, &event)) {
            Ok(answer) if answer == JsValue::FALSE => Action::Abort,
            Ok(_) => Action::Continue,
            Err(thrown) => {
                *self.thrown.lock().unwrap_or_else(PoisonError::into_inner) = Some(thrown);
                Action::Abort
            }
        }
    }
}

/// Writes events to the console
pub(crate) struct ConsoleSink;

impl EventSink for ConsoleSink {
    fn on_event(&self, event: &Event) -> Action {
        let line = format!("{event} [{}]", event.id);
        #[cfg(target_arch = "wasm32")]
        match event.severity {
            Severity::Info => global::info(&line),
            Severity::Warning => global::warn(&line),
            _ => global::error(&line),
        }
        #[cfg(not(target_arch = "wasm32"))]
        if event.severity > Severity::Info {
            eprintln!("{line}");
        }
        Action::Continue
    }
}

#[cfg(target_arch = "wasm32")]
mod global {
    use wasm_bindgen::prelude::*;

    #[wasm_bindgen]
    extern "C" {
        #[wasm_bindgen(js_namespace = console)]
        pub(super) fn info(text: &str);
        #[wasm_bindgen(js_namespace = console)]
        pub(super) fn warn(text: &str);
        #[wasm_bindgen(js_namespace = console)]
        pub(super) fn error(text: &str);
        #[wasm_bindgen(js_namespace = performance)]
        pub(super) fn now() -> f64;
    }
}

/// `performance.now()`, which browsers, workers and Node.js have
#[cfg(target_arch = "wasm32")]
pub(crate) struct PerformanceClock;

#[cfg(target_arch = "wasm32")]
impl fop::Clock for PerformanceClock {
    fn now(&self) -> std::time::Duration {
        std::time::Duration::try_from_secs_f64(global::now() / 1000.0).unwrap_or_default()
    }
}
