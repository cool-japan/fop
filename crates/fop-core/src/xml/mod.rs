//! XML parsing utilities for XSL-FO documents

mod dtd;
mod limits;
pub mod namespace;
pub mod parser;
mod source;

pub use limits::ParseLimits;
pub use namespace::Namespace;
pub use parser::{EntityResolver, ProcessingInstruction, XmlParser};
