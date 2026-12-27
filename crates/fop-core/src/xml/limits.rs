//! Limits that keep hostile input from exhausting the stack or the memory

/// Limits applied while parsing a document
///
/// Exceeding one is an error, never a crash. The defaults leave ample room for
/// real documents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParseLimits {
    /// Greatest number of elements that may be open at once
    ///
    /// Layout recurses once per level, so this also protects its stack. At the
    /// default, laying out nested blocks takes up to 1 MiB of stack in an
    /// optimized build and up to 4 MiB in a debug build.
    pub max_element_depth: usize,
    /// Greatest nesting of entities declared in the document type declaration
    pub max_entity_depth: usize,
    /// Greatest number of references to declared entities that are expanded, on
    /// top of one for each byte of the document
    ///
    /// The document's own references never exceed this, however many
    /// `&nbsp;` a long report has. References inside of entities do when they
    /// multiply.
    pub max_entity_expansions: usize,
    /// Greatest total size of the expanded entities in bytes, on top of ten times
    /// the size of the document
    ///
    /// The attribute values that the document type declaration supplies are
    /// limited in the same way, separately.
    pub max_expanded_entity_bytes: usize,
}

impl ParseLimits {
    /// How many bytes of expansion each byte of the document allows
    const EXPANSION_RATIO: usize = 10;

    /// The greatest number of expansions in the first `read` bytes of a document
    pub(super) fn expansions_after(&self, read: usize) -> usize {
        self.max_entity_expansions.saturating_add(read)
    }

    /// The greatest size of the expansions in the first `read` bytes
    pub(super) fn expanded_bytes_after(&self, read: usize) -> usize {
        self.max_expanded_entity_bytes
            .saturating_add(read.saturating_mul(Self::EXPANSION_RATIO))
    }
}

impl Default for ParseLimits {
    fn default() -> Self {
        Self {
            max_element_depth: 200,
            max_entity_depth: 16,
            max_entity_expansions: 100_000,
            max_expanded_entity_bytes: 1024 * 1024,
        }
    }
}
