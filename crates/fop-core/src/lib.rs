//! Reads XSL-FO documents into a tree of formatting objects
//!
//! - [`FoTreeBuilder`] parses a document and builds an [`FoTree`]. Problems that
//!   do not make the document useless are collected in
//!   [`FoTree::diagnostics`], with the line and column.
//! - [`style`] has the computed values of the properties. Shorthands,
//!   expressions, inheritance and relative units are dealt with while the tree
//!   is built, so layout does not have to look anything up.
//! - [`xml`] is the XML parser underneath, with limits for hostile input.
//!
//! ```no_run
//! use fop_core::FoTreeBuilder;
//! use std::fs::File;
//! use std::io::BufReader;
//!
//! let document = BufReader::new(File::open("document.fo")?);
//! let tree = FoTreeBuilder::new().parse(document)?;
//! for warning in &tree.diagnostics {
//!     eprintln!("{warning}");
//! }
//! for (id, node) in tree.iter() {
//!     println!("{id}: {}, {}", node.data.element_name(), node.style.font.size);
//! }
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

pub mod style;
pub mod tree;
pub mod xml;

pub use fop_types::{Color, ColorStop, FopError, Gradient, Length, Point, Result};
pub use style::ComputedStyle;
pub use tree::{FirstLineStyles, FoNode, FoNodeData, FoTree, FoTreeBuilder, IdRegistry, NodeId};
pub use xml::XmlParser;

/// The examples of the README are tests.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
