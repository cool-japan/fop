//! Layout engine of COOLJAPAN FOP
//!
//! [`DocumentLayout`] turns the formatting object tree of `fop-core` into pages with
//! positioned areas, and hands each page to a [`PageSink`] as soon as it is finished. The
//! renderers of `fop-render` are such sinks. What it cannot do or has to do in another way
//! it reports; see [`events`]. [`check_references`] only looks for names that do not exist.
//!
//! # Example
//!
//! ```
//! use fop_context::Context;
//! use fop_core::FoTreeBuilder;
//! use fop_fonts::{FontPolicy, FontSession, FontSet, StandardFonts};
//! use fop_layout::area::{PageArea, PageNode, PageSink};
//! use fop_layout::hyphenation::Hyphenator;
//! use fop_layout::{DocumentLayout, Services};
//! use fop_resources::{DenyAll, ImageStore, ImageStoreOptions};
//! use std::sync::Arc;
//!
//! struct Count(usize);
//!
//! impl PageSink for Count {
//!     fn page(&mut self, _: PageArea) -> fop_layout::Result<()> {
//!         self.0 += 1;
//!         Ok(())
//!     }
//!
//!     fn late(&mut self, _: u32, _: u32, _: Vec<PageNode>) -> fop_layout::Result<()> {
//!         Ok(())
//!     }
//! }
//!
//! # fn main() -> fop_types::Result<()> {
//! let document = r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
//!   <fo:layout-master-set>
//!     <fo:simple-page-master master-name="page"><fo:region-body/></fo:simple-page-master>
//!   </fo:layout-master-set>
//!   <fo:page-sequence master-reference="page">
//!     <fo:flow flow-name="xsl-region-body"><fo:block>Hello</fo:block></fo:flow>
//!   </fo:page-sequence>
//! </fo:root>"#;
//! let tree = FoTreeBuilder::new().parse_str(document)?;
//! let policy = FontPolicy {
//!     need_embedding: false,
//!     standard_fonts: StandardFonts::ByName,
//! };
//! let services = Services {
//!     ctx: &Context::default(),
//!     fonts: &FontSession::new(FontSet::standard_only(), policy),
//!     images: &ImageStore::new(Arc::new(DenyAll), ImageStoreOptions::default()),
//!     base: None,
//!     hyphenation: Hyphenator::built_in(),
//! };
//! let mut pages = Count(0);
//! DocumentLayout::new(&tree, services).run(&mut pages)?;
//! assert_eq!(pages.0, 1);
//! # Ok(())
//! # }
//! ```

pub mod area;
pub mod events;
pub mod flow;
pub mod hyphenation;
mod services;

pub use area::{PageArea, PageNode, PageNodeKind, PageSink};
pub use flow::{check_references, DocumentLayout};
pub use fop_types::{FopError, Result};
pub use services::Services;

/// The examples of the README are tests.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
