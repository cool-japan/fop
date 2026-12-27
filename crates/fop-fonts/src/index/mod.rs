//! The available fonts

mod builder;
mod coverage;
mod names;
mod record;
#[cfg(feature = "system-fonts")]
mod scan;
mod set;
#[cfg(feature = "woff")]
mod woff;

// A module that is still empty makes its re-export an unused import.
#[allow(unused_imports)]
pub use self::{builder::*, record::*, set::*};
