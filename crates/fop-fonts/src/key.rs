//! Names for fonts and glyphs that measuring, painting and embedding share

use fop_types::font_metrics::StandardFont;

/// One font for measuring, painting and embedding
///
/// A key is valid within the [`FontSet`](crate::FontSet) that made it. A set
/// does not change, so a key keeps its meaning for the whole job.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FontKey {
    /// One of the 14 fonts that every PDF reader has
    Standard(StandardFont),
    /// A face of a font file
    Face(FaceId),
}

/// The number of a face in a [`FontSet`](crate::FontSet)
///
/// The numbers follow the order in which fonts were added and the sorted names
/// of the files, so equal inputs give equal numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FaceId(u32);

impl FaceId {
    /// The number of the face at `position`; a set never holds more than
    /// `u32::MAX` faces.
    pub(crate) fn new(position: usize) -> Self {
        Self(u32::try_from(position).unwrap_or(u32::MAX))
    }

    /// Position of the face in the set, from 0
    #[must_use = "the result should be used"]
    pub fn position(self) -> usize {
        self.0 as usize
    }
}

/// A glyph of a font
///
/// For [`FontKey::Face`] this is the glyph index, for [`FontKey::Standard`] the
/// code in the encoding of the font.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GlyphId(pub u16);
