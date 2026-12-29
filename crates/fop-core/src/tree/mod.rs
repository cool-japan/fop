//! The FO tree
//!
//! [`FoTreeBuilder`] reads an XSL-FO document and builds an [`FoTree`]. Nodes are
//! addressed by a [`NodeId`], and each has its
//! [`ComputedStyle`](crate::style::ComputedStyle).
//!
//! ```
//! use fop_core::{FoNodeData, FoTreeBuilder};
//!
//! let document = r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
//!   <fo:layout-master-set>
//!     <fo:simple-page-master master-name="A4">
//!       <fo:region-body/>
//!     </fo:simple-page-master>
//!   </fo:layout-master-set>
//!   <fo:page-sequence master-reference="A4">
//!     <fo:flow flow-name="xsl-region-body">
//!       <fo:block>Hello</fo:block>
//!     </fo:flow>
//!   </fo:page-sequence>
//! </fo:root>"#;
//! let tree = FoTreeBuilder::new().parse_str(document)?;
//!
//! assert!(tree.diagnostics.is_empty());
//! let (_, last) = tree.iter().next_back().expect("a root");
//! assert_eq!(last.data, FoNodeData::Text("Hello".to_string()));
//! assert_eq!(last.location.line, 9);
//! # Ok::<(), fop_core::FopError>(())
//! ```

mod accessibility;
mod builder;
mod extensions;
mod fo_tree;
mod id_registry;
mod node;
mod validation;

pub use accessibility::Accessibility;
pub use builder::{ElementStart, FoEvents, FoTreeBuilder};
pub use extensions::{EmbeddedFile, Extensions, NamedDestination, PdfEntry, PdfEntryValue};
pub use fo_tree::{FirstLineStyles, FoTree, NodeId};
pub use id_registry::IdRegistry;
pub use node::{
    BlankOrNotBlank, FoNode, FoNodeData, OddOrEven, PagePosition, RetrieveBoundary,
    RetrieveBoundaryWithinTable, RetrievePosition, RetrievePositionWithinTable,
};
