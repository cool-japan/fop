//! The available fonts

mod builder;
mod coverage;
mod names;
mod record;
#[cfg(feature = "system-fonts")]
mod scan;
mod set;
mod sfnt;
#[cfg(feature = "woff")]
mod woff;

pub(crate) use self::names::normalise;
pub(crate) use self::set::Tier;
pub use self::{builder::FontSetBuilder, record::*, set::FontSet};
