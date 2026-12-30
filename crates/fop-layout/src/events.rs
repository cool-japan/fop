//! Ids of the events that layout reports

use fop_context::EventId;

/// Content is larger than the area that it is in.
pub const CONTENT_OVERFLOW: EventId = EventId::new("layout.content-overflow");

/// A word is wider than its line and is broken where the rules allow no line end.
pub const WORD_BROKEN: EventId = EventId::new("layout.word-broken");

/// Text with `hyphenate="true"` has no language, or one without patterns for hyphenation.
pub const HYPHENATION_LANGUAGE: EventId = EventId::new("layout.hyphenation-language");

/// Words are hyphenated with the patterns for another country.
pub const HYPHENATION_VARIANT: EventId = EventId::new("layout.hyphenation-variant");

/// A file with patterns for hyphenation cannot be used.
pub const HYPHENATION_FILE: EventId = EventId::new("layout.hyphenation-file");

/// A part of a file with patterns for hyphenation has no effect.
pub const HYPHENATION_PART: EventId = EventId::new("layout.hyphenation-part");

/// More lines in a row than `hyphenation-ladder-count` allows end with a hyphen.
pub const HYPHENATION_LADDER: EventId = EventId::new("layout.hyphenation-ladder");

/// A page, column or line ends where a keep condition forbids it.
pub const KEEP_BROKEN: EventId = EventId::new("layout.keep-broken");

/// A table header or footer leaves no room for rows and is not repeated.
pub const HEADER_NOT_REPEATED: EventId = EventId::new("layout.header-not-repeated");

/// There are too many ways to divide text among columns to find the best one.
pub const MANY_COLUMNS: EventId = EventId::new("layout.many-columns");

/// A block that is not a child of the flow asks for `span="all"`.
pub const SPAN_IGNORED: EventId = EventId::new("layout.span-ignored");

/// A citation refers to an id that no object has.
pub const UNRESOLVED_REFERENCE: EventId = EventId::new("layout.unresolved-reference");

/// A footnote or before-float is where the page has no place for one. It is laid out in the
/// flow.
pub const MISPLACED_NOTE: EventId = EventId::new("layout.misplaced-note");

/// A footnote begins on a page after that of its citation.
pub const LATE_FOOTNOTE: EventId = EventId::new("layout.late-footnote");

/// A page break is asked for inside of a footnote or before-float.
pub const BREAK_IGNORED: EventId = EventId::new("layout.break-ignored");

/// A page ends where fewer lines than `orphans` or `widows` are on one side.
pub const TOO_FEW_LINES: EventId = EventId::new("layout.too-few-lines");

/// The end of the text does not fit the page master for the last page.
pub const LAST_PAGE_TOO_SMALL: EventId = EventId::new("layout.last-page-too-small");

/// Cells of a table overlap, or a row or column has no room for them.
pub const TABLE_STRUCTURE: EventId = EventId::new("layout.table-structure");

/// The columns of a table are wider than the area that it is in.
pub const TABLE_TOO_WIDE: EventId = EventId::new("layout.table-too-wide");

/// A page sequence has more than one `fo:static-content` for a region.
pub const REPEATED_FLOW_NAME: EventId = EventId::new("layout.repeated-flow-name");

/// All page masters of a sequence are used up, or none of the alternatives fits a page.
pub const NO_MASTER_LEFT: EventId = EventId::new("layout.no-page-master-left");

/// A page sequence refers to a page master that does not exist, so that its pages are A4 (an
/// error), or its page sequence master does, which goes on without it (a warning).
pub const UNKNOWN_MASTER: EventId = EventId::new("layout.unknown-page-master");

/// Two page masters or page sequence masters have the same name.
pub const REPEATED_MASTER: EventId = EventId::new("layout.repeated-page-master");

/// The `flow-name` of an `fo:flow` is not the `region-name` of the region body.
pub const UNKNOWN_FLOW_NAME: EventId = EventId::new("layout.unknown-flow-name");
