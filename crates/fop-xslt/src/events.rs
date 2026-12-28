//! What a transformation reports

use fop_context::EventId;

/// A stylesheet says something with `xsl:message`. The parameters are the `number` of
/// the message, counted from 1, and the `stylesheet` in which it is written; the
/// location is the place in that file.
pub const MESSAGE: EventId = EventId::new("xslt.message");

/// The external part of a document type, or a parameter entity, cannot be read. The
/// parameters are its `uri` and the `reason`.
pub const DTD_NOT_READ: EventId = EventId::new("xslt.dtd-not-read");

/// A document of `xsl:result-document` is not written. The parameter is its `uri`.
pub const SECONDARY_RESULT: EventId = EventId::new("xslt.secondary-result");

/// A catalog that another one names cannot be read. The parameter is its `uri`.
pub const CATALOG_NOT_READ: EventId = EventId::new("xslt.catalog-not-read");
