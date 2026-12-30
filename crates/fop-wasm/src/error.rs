//! Errors for JavaScript

use std::fmt;
use wasm_bindgen::prelude::*;

/// Why a call has no result. JavaScript gets an `Error` with these properties.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    /// That of [`fop::ErrorKind::name`], or `internal` if the call has ended abnormally
    pub kind: &'static str,
    /// The message with all causes
    pub message: String,
    /// A name for programs, see [`fop::Error::code`]
    pub code: Option<String>,
    /// The file that the place is in, if it is not the document
    pub file: Option<String>,
    /// Line and column
    pub place: Option<(usize, usize)>,
}

const INTERNAL: &str = "internal";

impl Failure {
    fn new(kind: &'static str, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            code: None,
            file: None,
            place: None,
        }
    }

    /// A value that is not possible
    pub(crate) fn options(message: impl Into<String>) -> Self {
        Self::new(fop::ErrorKind::Options.name(), message)
    }

    /// Something that the program has not handed over
    #[cfg(any(feature = "config", feature = "xslt"))]
    pub(crate) fn missing(message: impl Into<String>) -> Self {
        Self::new(fop::ErrorKind::Io.name(), message)
    }

    /// The call has not come to its end
    #[cfg(target_arch = "wasm32")]
    pub(crate) fn internal(message: impl Into<String>) -> Self {
        Self::new(INTERNAL, message)
    }

    pub(crate) fn is_internal(&self) -> bool {
        self.kind == INTERNAL
    }
}

impl From<fop::Error> for Failure {
    fn from(error: fop::Error) -> Self {
        let advice = match error.code() {
            Some(fop::Error::FONT_MISSING) => "; add the font with addFont",
            Some("stylesheet-memory") => "; the limit maxStylesheetMemory sets another maximum",
            _ => "",
        };
        Self {
            kind: error.kind().name(),
            message: format!("{}{advice}", error.explain()),
            code: error.code().map(str::to_string),
            file: error.file().map(str::to_string),
            place: error.location().map(|place| (place.line, place.column)),
        }
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Failure {}

impl From<Failure> for JsValue {
    fn from(failure: Failure) -> Self {
        let error = js_sys::Error::new(&failure.message);
        error.set_name("FopError");
        let number = |number: Option<usize>| number.map_or(Self::NULL, |n| Self::from(n as f64));
        let text = |text: Option<String>| text.map_or(Self::NULL, Self::from);
        for (name, value) in [
            ("kind", failure.kind.into()),
            ("code", text(failure.code)),
            ("file", text(failure.file)),
            ("line", number(failure.place.map(|(line, _)| line))),
            ("column", number(failure.place.map(|(_, column)| column))),
        ] {
            // Only a frozen object refuses properties, and this one is new.
            let _ = js_sys::Reflect::set(&error, &name.into(), &value);
        }
        error.into()
    }
}
