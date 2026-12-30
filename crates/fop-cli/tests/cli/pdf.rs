//! The PDF reader of the integration tests, which shares no code with FOP
#![allow(dead_code)]

#[path = "../../../../tests/support/content.rs"]
pub mod content;
#[path = "../../../../tests/support/flate.rs"]
pub mod flate;
#[path = "../../../../tests/support/font.rs"]
pub mod font;
#[path = "../../../../tests/support/object.rs"]
pub mod object;
#[path = "../../../../tests/support/probe.rs"]
pub mod probe;
#[path = "../../../../tests/support/std14.rs"]
pub mod std14;
