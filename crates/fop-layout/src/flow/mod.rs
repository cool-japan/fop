//! The layout engine that will replace [`layout`](crate::layout)
//!
//! Generators turn formatting objects into boxes. What is between two boxes is
//! a [`Joint`](element::Joint), which follows from the [frames](frame::Frame)
//! that close and open there. The breakers for [lines](inline::breaker) and
//! [pages](page::breaker) work on the same [`List`](element::List).
//!
//! The front ends do not use this module yet.

pub mod axes;
pub mod block;
pub mod build;
pub mod compat;
pub mod element;
pub mod frame;
pub mod inline;
pub mod page;
pub mod reference;
pub mod style;
#[cfg(test)]
mod tests;
pub mod tree;

use fop_core::FoTree;
pub use fop_types::Mpt;
use page::inserts::Inserts;

/// What the generators and breakers of one page sequence share
#[derive(Debug)]
pub struct LayoutContext<'d> {
    /// The document
    pub tree: &'d FoTree,
    /// Footnotes and floats of the page sequence
    pub inserts: &'d mut Inserts,
}
