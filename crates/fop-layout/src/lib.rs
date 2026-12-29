//! Layout engine of COOLJAPAN FOP
//!
//! This crate implements the layout algorithms that transform the FO tree
//! into an area tree suitable for rendering.
//!
//! # Architecture
//!
//! The layout process follows these steps:
//!
//! 1. **Area Tree Generation**: Convert FO tree to area tree
//! 2. **Block Layout**: Position block-level areas vertically
//! 3. **Inline Layout**: Position inline-level areas horizontally with line breaking
//! 4. **Page Breaking**: Split content across pages
//!
//! # Example
//!
//! ```
//! use fop_core::FoTreeBuilder;
//! use fop_layout::LayoutEngine;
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
//! let area_tree = LayoutEngine::new().layout(&tree)?;
//! assert!(!area_tree.is_empty());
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
