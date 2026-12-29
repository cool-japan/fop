//! Core types of the fop XSL-FO processor
//!
//! This crate provides foundational types used throughout the FOP system:
//! - Length: Dimensional measurements with various units
//! - Color: RGBA color values
//! - Geometry: Points, rectangles, and sizes
//! - Errors: Base error types
//! - Diagnostics: Collected warnings about a document
//! - Number maps: Quick maps whose keys no document can choose
//! - Events: Names of events, limited resources and reasons to stop a job

pub mod color;
pub mod diagnostics;
pub mod error;
pub mod event;
pub mod expression;
pub mod font_metrics;
pub mod geometry;
pub mod gradient;
pub mod length;
pub mod number_map;
pub mod percentage;

pub use color::Color;
pub use diagnostics::{Diagnostic, DiagnosticCode, Diagnostics};
pub use error::{FopError, Location, Result};
pub use event::{EventId, Resource, StopReason};
pub use expression::{EvalContext, Expression};
pub use font_metrics::{FontMetrics, StandardFont};
pub use geometry::{Point, Rect, Size};
pub use gradient::{ColorStop, Gradient};
pub use length::{FontContext, Length, LengthUnit, Mpt};
pub use number_map::{NumberMap, NumberSet};
pub use percentage::Percentage;
