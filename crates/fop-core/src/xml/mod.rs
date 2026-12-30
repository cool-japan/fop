//! XML parsing utilities for XSL-FO documents

mod dtd;
mod limits;
mod namespace;
mod parser;
mod source;

pub use limits::ParseLimits;
pub use namespace::Namespace;
pub use parser::XmlParser;
