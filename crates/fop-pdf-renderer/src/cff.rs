//! Glyphs of fonts with CFF outlines (Adobe Technical Notes 5176 and 5177)

use crate::face::InvalidGlyph;
use crate::font::CidToGid;
use crate::glyph::OutlinePathBuilder;
use read_fonts::model::Error;
use read_fonts::ps::cff::index::Index;
use read_fonts::ps::cff::CffFontRef;
use read_fonts::ps::charstring::{
    evaluate, CharstringContext, CharstringKind, NopFilterSink, TransformSink,
};
use read_fonts::ps::PredefinedEncoding;
use read_fonts::types::GlyphId;
use std::cell::Cell;

/// Most bytes of charstrings that are interpreted for one glyph, subroutines counted as
/// often as they are called. They may call each other exponentially often.
pub(crate) const MAX_CHARSTRING_BYTES: usize = 100_000;

/// A CFF program, as it is in `/FontFile3` or in the table `CFF ` of an OpenType font
pub(crate) struct CffFace<'a> {
    font: CffFontRef<'a>,
}

/// The outline of a glyph
pub(crate) struct CffOutline {
    /// In design units, y up; `None` if it is empty
    pub path: Option<tiny_skia::Path>,
    /// How many bytes of charstrings were interpreted for it
    pub work: usize,
}

impl<'a> CffFace<'a> {
    /// `units_per_em` comes from the table `head` if there is one; otherwise the matrix of
    /// the program gives it.
    pub(crate) fn parse(data: &'a [u8], units_per_em: Option<u16>) -> Result<Self, String> {
        let font = CffFontRef::new_cff(data, 0, units_per_em.map(i32::from))
            .map_err(|e| format!("the CFF program cannot be read: {e}"))?;
        if font.num_glyphs() == 0 {
            return Err("the CFF program has no glyphs".to_string());
        }
        if !(16..=16384).contains(&font.upem()) {
            return Err("the matrix of the CFF program is out of range".to_string());
        }
        Ok(Self { font })
    }

    pub(crate) fn units_per_em(&self) -> u16 {
        u16::try_from(self.font.upem()).unwrap_or(1000)
    }

    pub(crate) fn glyph_count(&self) -> u16 {
        u16::try_from(self.font.num_glyphs()).unwrap_or(u16::MAX)
    }

    /// How CIDs lead to glyphs (ISO 32000-1, 9.7.4.2): by the charset of a CID-keyed
    /// program; in any other the CID is the number of the glyph.
    pub(crate) fn cid_to_gid(&self) -> CidToGid {
        let Some(charset) = self.font.charset().filter(|_| self.font.is_cid()) else {
            return CidToGid::Identity;
        };
        let mut map = Vec::new();
        let mut is_identity = true;
        for (glyph, cid) in charset.iter().take(usize::from(self.glyph_count())) {
            let (cid, glyph) = (cid.to_u16(), glyph.to_u32());
            is_identity &= u32::from(cid) == glyph;
            let place = usize::from(cid);
            if map.len() <= place {
                map.resize(place + 1, 0);
            }
            map[place] = u16::try_from(glyph).unwrap_or(0);
        }
        if is_identity {
            CidToGid::Identity
        } else {
            CidToGid::Map(map)
        }
    }

    /// The outline of a glyph
    pub(crate) fn outline(&self, glyph: u16) -> Result<CffOutline, InvalidGlyph> {
        let glyph = GlyphId::from(glyph);
        let index = self.font.subfont_index(glyph).ok_or(InvalidGlyph)?;
        let subfont = self.font.subfont(index, &[]).map_err(|_| InvalidGlyph)?;
        let subrs = match usize::try_from(subfont.subrs_offset()) {
            Ok(0) => Index::Empty,
            Ok(offset) => {
                let data = self.font.data().get(offset..).ok_or(InvalidGlyph)?;
                Index::new(data, false).map_err(|_| InvalidGlyph)?
            }
            Err(_) => return Err(InvalidGlyph),
        };
        let program = Program {
            font: &self.font,
            subrs: &subrs,
            left: Cell::new(MAX_CHARSTRING_BYTES),
        };
        let charstring = (self.font.charstrings().get(glyph.to_u32() as usize))
            .ok_or(InvalidGlyph)
            .and_then(|data| program.count(data).map_err(|_| InvalidGlyph))?;
        let mut builder = OutlinePathBuilder {
            builder: tiny_skia::PathBuilder::new(),
        };
        let mut without_hints = NopFilterSink::new(&mut builder);
        let transform = self.font.transform(&subfont, None);
        let mut sink = TransformSink::new(&mut without_hints, transform);
        evaluate(&program, None, charstring, &mut sink).map_err(|_| InvalidGlyph)?;
        Ok(CffOutline {
            work: MAX_CHARSTRING_BYTES - program.left.get(),
            path: builder.builder.finish(),
        })
    }
}

/// Hands out the charstrings for a glyph until they are too many bytes
struct Program<'a, 'f> {
    font: &'f CffFontRef<'a>,
    subrs: &'f Index<'a>,
    left: Cell<usize>,
}

impl Program<'_, '_> {
    fn count<'d>(&self, data: &'d [u8]) -> Result<&'d [u8], Error> {
        // One more, so that empty subroutines have a cost as well
        let left = self.left.get().checked_sub(data.len() + 1);
        self.left.set(left.ok_or(Error::LimitExceeded)?);
        Ok(data)
    }

    fn subroutine<'i>(&self, index: &'i Index<'_>, number: i32) -> Result<&'i [u8], Error> {
        let number = number.checked_add(index.subr_bias());
        let number = number.and_then(|number| usize::try_from(number).ok());
        let data = number.and_then(|number| index.get(number));
        self.count(data.ok_or(Error::Malformed)?)
    }
}

impl CharstringContext for Program<'_, '_> {
    fn kind(&self) -> CharstringKind {
        CharstringKind::Type2
    }

    fn seac_components(&self, base: i32, accent: i32) -> Result<[&[u8]; 2], Error> {
        // An accented letter made of two glyphs, by their codes in StandardEncoding
        let charset = self.font.charset().ok_or(Error::MissingResource)?;
        let glyph = |code: i32| {
            let code = u8::try_from(code).map_err(|_| Error::Malformed)?;
            let sid = PredefinedEncoding::Standard.sid(code);
            let glyph = sid.and_then(|sid| charset.glyph_id(sid));
            let glyph = glyph.ok_or(Error::Malformed)?;
            let data = self.font.charstrings().get(glyph.to_u32() as usize);
            self.count(data.ok_or(Error::Malformed)?)
        };
        Ok([glyph(base)?, glyph(accent)?])
    }

    fn global_subr(&self, index: i32) -> Result<&[u8], Error> {
        self.subroutine(self.font.global_subrs(), index)
    }

    fn subr(&self, index: i32) -> Result<&[u8], Error> {
        self.subroutine(self.subrs, index)
    }
}
