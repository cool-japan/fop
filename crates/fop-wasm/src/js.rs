//! What the conversion needs from JavaScript

use crate::processor::event_value;
use fop_context::{Action, Event, EventSink, Severity};
use std::sync::{Mutex, PoisonError};
use wasm_bindgen::prelude::*;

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
    fn on_event(&self, event: &Event) -> Action {
        let answer = js_sys::JSON::parse(&event_value(event).to_string())
            .and_then(|event| self.callback.call1(&JsValue::UNDEFINED, &event));
        match answer {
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
impl fop_context::Clock for PerformanceClock {
    fn now(&self) -> std::time::Duration {
        std::time::Duration::try_from_secs_f64(global::now() / 1000.0).unwrap_or_default()
    }
}
