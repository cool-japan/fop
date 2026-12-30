//! Core types of the fop XSL-FO processor
//!
//! This crate provides foundational types used throughout the FOP system:
//! - Length: Dimensional measurements
//! - Color: RGBA color values
//! - Geometry: Points
//! - Errors: Base error types
//! - Diagnostics: Collected warnings about a document
//! - Number maps: Quick maps whose keys no document can choose
//! - Events: Names of events, limited resources and reasons to stop a job

pub mod color;
pub mod diagnostics;
pub mod error;
pub mod event;
pub mod font_metrics;
pub mod geometry;
pub mod gradient;
pub mod length;
pub mod number_map;

pub use color::Color;
pub use diagnostics::{Diagnostic, DiagnosticCode, Diagnostics};
pub use error::{FopError, Location, Result};
pub use event::{EventId, Resource, StopReason};
pub use font_metrics::StandardFont;
pub use geometry::Point;
pub use gradient::{ColorStop, Gradient};
pub use length::{Length, Mpt};
pub use number_map::{NumberMap, NumberSet};

/// The examples of the README are tests.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
