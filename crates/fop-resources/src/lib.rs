//! External resources of a document: URIs, access policy, loading and images
//!
//! An [`AccessPolicy`] says what a document may read, a [`ResourceResolver`] loads
//! it, and an [`ImageStore`] recognises, measures and decodes the images of one job.
//! The [`events`] are what this crate reports.

mod data_uri;
pub mod events;
mod image;
mod policy;
mod resolver;
mod uri;

pub use self::{data_uri::*, image::*, policy::*, resolver::*, uri::*};
