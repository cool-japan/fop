//! XSLT for documents that become XSL-FO only by a stylesheet
//!
//! A stylesheet and the XML document go into [`Transformation::run`]; the
//! [`FoResult`] gives the tree for the layout, without writing XML and parsing it
//! again, or the XSL-FO document as text.
//!
//! Stylesheets are XSLT 1.0, with the essentials of 2.0 and 3.0. What a stylesheet
//! reads with `xsl:import`, `xsl:include`, `document()` and the like goes through the
//! [`ResourceResolver`](fop_resources::ResourceResolver) of the job, so its access
//! policy holds. So does what the XML document brings in as external entities, with the
//! kind [`InputEntity`](fop_resources::ResourceKind::InputEntity): one that is not read is an
//! [error](XsltError::EntityRefused), except for a document type definition, which is left out
//! with an event. Nothing else is read, no process is started, and nothing is written.
//! The limits, the deadline and the cancellation of the
//! [`Context`](fop_context::Context) hold too, and messages of the stylesheet are
//! [events].
//!
//! ```
//! use fop_context::Context;
//! use fop_resources::DenyAll;
//! use fop_xslt::{Source, Transformation};
//! use std::sync::Arc;
//!
//! let stylesheet = br#"<xsl:stylesheet version="1.0"
//!     xmlns:xsl="http://www.w3.org/1999/XSL/Transform"
//!     xmlns:fo="http://www.w3.org/1999/XSL/Format">
//!   <xsl:param name="size"/>
//!   <xsl:template match="/">
//!     <fo:root font-size="{$size}"/>
//!   </xsl:template>
//! </xsl:stylesheet>"#;
//! let result = Transformation::new(Source::new("style.xsl", stylesheet))
//!     .with_parameter("size", "12pt")
//!     .with_resolver(Arc::new(DenyAll))
//!     .run(&Context::default(), Source::new("data.xml", b"<data/>"))?;
//! let tree = result.fo_tree(Default::default())?;
//! assert_eq!(tree.len(), 1);
//! # Ok::<(), fop_xslt::XsltError>(())
//! ```
//!
//! On `wasm32-unknown-unknown` the transformation runs on the thread of the caller. That
//! target has no clock: [`set_time_source`] has to give one, and the job needs one of its own
//! for a deadline.

mod catalog;
mod clock;
mod error;
pub mod events;
mod loader;
mod names;
mod parameters;
mod result;
mod text;
mod transform;

pub use catalog::{CatalogError, Catalogs};
pub use clock::{set_time_source, TimeSourceIsSet};
pub use error::XsltError;
pub use result::{FoResult, Origins};
pub use transform::{Source, Transformation};

/// The examples of the README are tests.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
