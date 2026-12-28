//! The TrueType programs of a document, read again to check them

use read_fonts::types::GlyphId;
use read_fonts::{FontRef, ReadError, TableProvider};

/// A font file for `/FontFile2` whose tables `head`, `hhea` and `maxp` can be read
pub(in crate::pdf) struct TrueTypeProgram<'a> {
    font: FontRef<'a>,
    pub units_per_em: u16,
    pub glyph_count: u16,
}

impl<'a> TrueTypeProgram<'a> {
    pub fn parse(data: &'a [u8]) -> Result<Self, ReadError> {
        let font = FontRef::new(data)?;
        font.hhea()?;
        let units_per_em = font.head()?.units_per_em();
        let glyph_count = font.maxp()?.num_glyphs();
        // OpenType, table head: 16 to 16384. The glyph .notdef has to be there.
        if !(16..=16384).contains(&units_per_em) {
            return Err(ReadError::MalformedData("unitsPerEm is not allowed"));
        }
        if glyph_count == 0 {
            return Err(ReadError::MalformedData("it has no glyphs"));
        }
        Ok(Self {
            font,
            units_per_em,
            glyph_count,
        })
    }

    /// Advance of a glyph in font units, `None` if the font does not have it
    pub fn advance(&self, glyph: u16) -> Option<u16> {
        if glyph >= self.glyph_count {
            return None;
        }
        self.font.hmtx().ok()?.advance(GlyphId::from(glyph))
    }
}
