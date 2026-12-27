//! A font that is loaded and ready for use

use crate::GlyphId;
use read_fonts::model::{Blob, Font};
use read_fonts::TableProvider;
use std::fmt;
use std::sync::Arc;

/// One face with all its tables
///
/// The faces of a collection share the bytes of the file.
pub struct LoadedFace {
    data: Arc<[u8]>,
    index: u32,
    font: Font,
}

/// `Blob` asks for a type of known size
struct SharedBytes(Arc<[u8]>);

impl AsRef<[u8]> for SharedBytes {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

impl fmt::Debug for LoadedFace {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LoadedFace")
            .field("bytes", &self.data.len())
            .field("index", &self.index)
            .finish_non_exhaustive()
    }
}

impl LoadedFace {
    pub(crate) fn new(data: Arc<[u8]>, index: u32) -> Option<Self> {
        let blob = Blob::Shared(Arc::new(SharedBytes(Arc::clone(&data))));
        let font = Font::new(blob, index)?;
        Some(Self { data, index, font })
    }

    /// The bytes of the complete file
    #[must_use = "the result should be used"]
    pub fn data(&self) -> &Arc<[u8]> {
        &self.data
    }

    /// Position of the face in a collection, 0 for other files
    #[must_use = "the result should be used"]
    pub fn index(&self) -> u32 {
        self.index
    }

    /// The parsed font. Not public, because `read-fonts` changes often.
    pub(crate) fn font(&self) -> &Font {
        &self.font
    }

    /// Font units per em. 1000 if the value in the font is not allowed.
    #[must_use = "the result should be used"]
    pub fn units_per_em(&self) -> u16 {
        self.font().units_per_em()
    }

    /// The glyph for a character without shaping
    #[must_use = "the result should be used"]
    pub fn glyph(&self, c: char) -> Option<GlyphId> {
        let glyph = self.font().charmap().map_unicode(c)?.to_u32();
        let exists = glyph < self.font().num_glyphs();
        u16::try_from(glyph).ok().filter(|_| exists).map(GlyphId)
    }

    /// Horizontal advance of a glyph in font units, 0 if there is no such glyph
    #[must_use = "the result should be used"]
    pub fn advance(&self, glyph: GlyphId) -> i32 {
        if u32::from(glyph.0) >= self.font().num_glyphs() {
            return 0;
        }
        let metrics = self.font().glyph_metrics();
        metrics.h_advance_exact(glyph.0.into()).to_i32()
    }

    /// Whether the tables `GSUB` or `GPOS` have a feature for any script
    pub(crate) fn has_feature(&self, tag: [u8; 4]) -> bool {
        let tables = self.font().tables();
        let lists = [
            tables.gsub().and_then(|table| table.feature_list()),
            tables.gpos().and_then(|table| table.feature_list()),
        ];
        let mut records = lists
            .iter()
            .flatten()
            .flat_map(|list| list.feature_records());
        records.any(|record| record.feature_tag().to_be_bytes() == tag)
    }
}
