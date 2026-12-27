//! The tree and the property lists that layout read before styles were computed
//!
//! `fop-layout` turns a [`FoTree`](crate::FoTree) into a [`FoArena`] and lays out
//! that. This module exists only for the time until layout reads
//! [`ComputedStyle`](crate::style::ComputedStyle) itself. Nothing else may use
//! it.

mod arena;
mod node;
mod properties;

pub use crate::tree::{
    BlankOrNotBlank, FoTree, FoTreeBuilder, NodeId, OddOrEven, PagePosition, RetrieveBoundary,
    RetrievePosition,
};
pub use arena::FoArena;
pub use fop_types::{Color, Length};
pub use node::{FoNode, FoNodeData};
pub use properties::*;
