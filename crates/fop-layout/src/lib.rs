//! Layout engine of COOLJAPAN FOP
//!
//! [`DocumentLayout`] turns the formatting object tree of `fop-core` into pages with
//! positioned areas, and hands each page to a [`PageSink`](area::page::PageSink) as soon as it
//! is finished. The renderers of `fop-render` are such sinks.
//!
//! [`LayoutEngine`], [`AreaTree`] and the modules below [`layout`] are the former engine,
//! which nothing uses any more. They will be removed before version 0.2.0 is released.
//!
//! # Example
//!
//! ```
//! use fop_context::Context;
//! use fop_core::FoTreeBuilder;
//! use fop_fonts::{FontPolicy, FontSession, FontSet, StandardFonts};
//! use fop_layout::area::page::{PageArea, PageNode, PageSink};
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
//! };
//! let mut pages = Count(0);
//! DocumentLayout::new(&tree, services).run(&mut pages)?;
//! assert_eq!(pages.0, 1);
//! # Ok(())
//! # }
//! ```

pub mod area;
#[doc(hidden)]
pub mod flow;
pub mod layout;
mod services;

pub use area::{Area, AreaId, AreaTree, AreaType};
pub use flow::DocumentLayout;
pub use fop_types::{FopError, Result};
pub use layout::properties::{area_line, measure_text_width, text_style};
pub use layout::{
    ColumnWidth, KnuthPlassBreaker, LayoutEngine, ListLayout, ListMarkerStyle, PageBreaker,
    TableLayout,
};
pub use services::Services;
