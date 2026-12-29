//! The font programs of a document, read again to check them

use read_fonts::ps::cff::CffFontRef;
use read_fonts::types::GlyphId;
use read_fonts::{FontRef, ReadError, TableProvider};
use std::collections::{BTreeSet, HashMap};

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

/// The widths in a bare CFF program for `/FontFile3`
pub(in crate::pdf) struct CffWidths<'a> {
    font: CffFontRef<'a>,
    /// The glyphs by CID, if the font has CIDs of its own: the charset of a CID-keyed font has
    /// them (ISO 32000-1, 9.7.4.2). In other fonts, CIDs are glyph numbers.
    glyphs: Option<HashMap<u16, GlyphId>>,
}

impl<'a> CffWidths<'a> {
    /// `None` if the program cannot be read
    pub fn new(data: &'a [u8]) -> Option<Self> {
        let font = CffFontRef::new_cff(data, 0, None).ok()?;
        let glyphs = if font.is_cid() {
            let charset = font.charset()?;
            Some(
                charset
                    .iter()
                    .map(|(glyph, cid)| (cid.to_u16(), glyph))
                    .collect(),
            )
        } else {
            None
        };
        Some(Self { font, glyphs })
    }

    /// All CIDs that have a glyph
    pub fn cids(&self) -> BTreeSet<u16> {
        match &self.glyphs {
            Some(glyphs) => glyphs.keys().copied().collect(),
            None => (0..self.font.num_glyphs())
                .filter_map(|glyph| u16::try_from(glyph).ok())
                .collect(),
        }
    }

    pub fn glyph(&self, cid: u16) -> Option<GlyphId> {
        let glyph = match &self.glyphs {
            Some(glyphs) => glyphs.get(&cid).copied()?,
            None => GlyphId::from(cid),
        };
        (glyph.to_u32() < self.font.num_glyphs()).then_some(glyph)
    }

    /// Width of the glyph for a CID in thousandths of the font size, `None` if the program does
    /// not have it
    pub fn of(&self, cid: u16) -> Option<f64> {
        let glyph = self.glyph(cid)?;
        let subfont = self
            .font
            .subfont(self.font.subfont_index(glyph)?, &[])
            .ok()?;
        let width = self.font.evaluate_width(&subfont, glyph, &[]).ok()?;
        // Without a value in the font, defaultWidthX is 0 (CFF, table 23).
        let width = width.map_or(0.0, |width| width.to_f64());
        Some(width * 1000.0 / f64::from(self.font.upem().max(1)))
    }
}
