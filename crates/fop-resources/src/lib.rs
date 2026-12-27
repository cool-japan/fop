//! External resources of a document: URIs, access policy, loading and images
//!
//! This crate is being built. It declares its modules, its features and the names
//! of its [`events`]; the modules without content follow.

mod data_uri;
pub mod events;
mod image;
mod policy;
mod resolver;
mod uri;

// A module that is still empty makes its re-export an unused import.
#[allow(unused_imports)]
pub use self::{data_uri::*, image::*, policy::*, resolver::*, uri::*};
