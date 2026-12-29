//! Errors for JavaScript

use wasm_bindgen::JsValue;

/// The message of an error, as the string that is thrown
pub fn error_to_js<E: std::fmt::Display>(err: E) -> JsValue {
    JsValue::from_str(&err.to_string())
}
