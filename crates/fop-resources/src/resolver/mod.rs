//! Loading resources: the interface, and its implementations

mod chain;
mod deny;
#[cfg(feature = "fs")]
mod directory;
mod memory;

// A module that is still empty makes its re-export an unused import.
#[allow(unused_imports)]
pub use self::{chain::*, deny::*, memory::*};
#[cfg(feature = "fs")]
#[allow(unused_imports)]
pub use directory::*;
