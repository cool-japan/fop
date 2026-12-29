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

/// The bytes of an `ArrayBuffer` or a view of one, also from another window
fn bytes(value: &JsValue) -> Option<Vec<u8>> {
    if js_sys::ArrayBuffer::is_view(value) {
        let property = |name: &str| Reflect::get(value, &name.into()).ok();
        let number = |name: &str| property(name).and_then(|number| number.as_f64());
        // These are never negative and fit into the memory.
        let (offset, length) = (number("byteOffset")? as u32, number("byteLength")? as u32);
        let buffer = property("buffer")?;
        return Some(Uint8Array::new_with_byte_offset_and_length(&buffer, offset, length).to_vec());
    }
    let buffer = value.dyn_ref::<js_sys::ArrayBuffer>()?;
    Some(Uint8Array::new(buffer).to_vec())
}

fn failure(name: &str, what: &str) -> Failure {
    Failure::options(format!("{name} cannot be {what}"))
}

fn value_of(name: &str, value: &JsValue, depth: usize) -> Result<Value, Failure> {
    if value.is_null() || value.is_undefined() {
        return Ok(Value::Null);
    }
    if let Some(flag) = value.as_bool() {
        return Ok(flag.into());
    }
    if let Some(text) = value.as_string() {
        return Ok(text.into());
    }
    let date = value.dyn_ref::<js_sys::Date>().map(js_sys::Date::get_time);
    if let Some(number) = value.as_f64().or(date) {
        if number.fract() == 0.0 && number.abs() <= MAX_SAFE_INTEGER {
            return Ok((number as i64).into());
        }
        let number = serde_json::Number::from_f64(number).map(Value::Number);
        return number.ok_or_else(|| failure(name, "NaN, infinite or an invalid Date"));
    }
    if depth == MAX_DEPTH {
        return Err(failure(name, "an object inside of so many others"));
    }
    if let Some(array) = value.dyn_ref::<Array>() {
        let values = array.iter();
        let values: Result<_, _> = values
            .map(|item| value_of(name, &item, depth + 1))
            .collect();
        return Ok(Value::Array(values?));
    }
    if bytes(value).is_some() {
        return Err(failure(name, "a Uint8Array"));
    }
    let mut map = serde_json::Map::new();
    for (key, item) in entries(name, value)? {
        let about = format!("{name}.{key}");
        map.insert(key, value_of(&about, &item, depth + 1)?);
    }
    Ok(Value::Object(map))
}

fn entries(name: &str, value: &JsValue) -> Result<Vec<(String, JsValue)>, Failure> {
    let object = value.dyn_ref::<Object>().filter(|_| !value.is_function());
    let object = object.ok_or_else(|| failure(name, "a value of this kind"))?;
    let entries = Object::entries(object);
    let entries = entries.iter().map(|entry| {
        let entry: Array = entry.unchecked_into();
        (entry.get(0).as_string().unwrap_or_default(), entry.get(1))
    });
    Ok(entries.collect())
}

/// An object with values that JSON has
pub(crate) fn values(name: &str, object: &JsValue) -> Result<Vec<(String, Value)>, Failure> {
    let entries = entries(name, object)?.into_iter();
    let value = |(key, item): (String, JsValue)| {
        let value = value_of(&key, &item, 0)?;
        Ok((key, value))
    };
    entries.map(value).collect()
}

/// A text or bytes
pub(crate) fn item(name: &str, value: &JsValue) -> Result<Item, Failure> {
    match bytes(value) {
        Some(bytes) => Ok(Item::Bytes(bytes)),
        None => value_of(name, value, 0).map(Item::Value),
    }
}

/// The name of a format, an object with options, or nothing
pub(crate) fn options(given: &JsValue) -> Result<Options, Failure> {
    let items = if given.is_null() || given.is_undefined() {
        Vec::new()
    } else if let Some(format) = given.as_string() {
        vec![("format".to_string(), Value::from(format).into())]
    } else {
        let read = |(name, value): (String, JsValue)| {
            let item = item(&name, &value)?;
            Ok((name, item))
        };
        let entries = entries("the options", given)?.into_iter();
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
        Item::Value(_) => Err(Failure::options(
            "the document must be a string or a Uint8Array",
        )),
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
