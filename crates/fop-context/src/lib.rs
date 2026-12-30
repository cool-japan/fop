//! The context of one job
//!
//! Every step of a conversion gets a [`Context`]. It asks the context now and
//! then whether to go on ([`Context::checkpoint`]), counts what it uses against
//! the [`Limits`] ([`Context::charge`]), and tells the caller about the document
//! ([`Context::report`]). Each of the three can answer with a [`StopReason`],
//! which the step returns to its caller at once.
//!
//! State that outlives a job, such as an index of fonts, is not in the context.

mod apache;
mod cancel;
mod clock;
mod context;
mod event;
mod limits;
mod policy;
mod sink;

pub use apache::apache_key;
pub use cancel::CancelToken;
pub use clock::Clock;
pub use context::{Context, ContextBuilder, ContextError, EventSummary};
pub use event::{Event, Severity};
pub use fop_types::{EventId, Location, Resource, StopReason};
pub use limits::Limits;
pub use policy::EventPolicy;
pub use sink::{Action, CollectSink, EventSink, LogSink, TeeSink};

/// The examples of the README are tests.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
