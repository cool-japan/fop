//! Fonts: finding, choosing, shaping, measuring and embedding them
//!
//! A [`FontSetBuilder`] collects the fonts for all jobs of a program. A
//! [`FontSession`] chooses, shapes and measures those of one document, and layout and
//! renderer use the same one. The [`events`] are what this crate reports.

mod embed;
mod error;
pub mod events;
mod face;
mod fallback;
mod index;
mod itemize;
mod key;
mod line;
mod matching;
mod metrics;
mod outline;
mod paragraph;
mod request;
mod segment;
mod session;
mod shape;
mod subset;
mod substitute;

pub use error::*;

pub use self::{
    embed::*, face::*, fallback::*, index::*, key::*, line::*, matching::*, metrics::*, outline::*,
    paragraph::*, request::*, segment::*, session::*, shape::*, subset::*, substitute::*,
};
