//! Fonts: finding, choosing, shaping, measuring and embedding them
//!
//! This crate is being built. It declares its modules, its features, its error
//! type and the names of its [`events`]; the modules without content follow.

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

// A module that is still empty makes its re-export an unused import.
#[allow(unused_imports)]
pub use self::{
    embed::*, face::*, fallback::*, index::*, itemize::*, key::*, line::*, matching::*, metrics::*,
    outline::*, paragraph::*, request::*, segment::*, session::*, shape::*, subset::*,
    substitute::*,
};
