//! Test support shared by the integration tests and the acceptance corpus.
//!
//! The PDF side is an independent reader written from ISO 32000-1. It must not
//! use `fop-pdf-renderer` or FOP's font metrics, because both are under test.
//! `tests/corpus/harness_tests.rs` proves it on hand-written PDF files.

pub mod content;
pub mod flate;
pub mod font;
pub mod object;
pub mod pipeline;
pub mod probe;
pub mod std14;
pub mod toml;
