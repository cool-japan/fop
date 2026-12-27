//! Whether and how a face may be put into a document

use crate::{FontError, LoadedFace};
use read_fonts::model::name::Names;
use read_fonts::types::{NameId, Tag};
use read_fonts::FontRef;
use thiserror::Error;

/// What the maker of a font allows, according to `fsType` in its table `OS/2`
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Embedding {
    /// The glyphs in use may be taken out of the font
    Subset,
    /// Only the font as a whole may be embedded
    CompleteOnly,
    /// The outlines of the font may not be embedded
    Forbidden(Restriction),
}

/// Why a font may not be embedded
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Restriction {
    /// The font needs the permission of its owner
    License,
    /// Only the bitmaps of the font may be embedded
    BitmapsOnly,
}

/// Why a font cannot be embedded
#[derive(Clone, Debug, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum EmbedError {
    /// The licence does not allow it
    #[error("the licence of the font {} (fsType in the table OS/2)", match .0 {
        Restriction::License => "forbids embedding",
        Restriction::BitmapsOnly => "allows embedding of bitmaps only",
    })]
    Forbidden(Restriction),
    /// The font is correct, but uses something that cannot be embedded
    #[error("the font cannot be embedded, because it has {0}")]
    Unsupported(&'static str),
    /// The font is damaged
    #[error("the font is damaged: {0}")]
    Damaged(String),
}

impl From<EmbedError> for FontError {
    fn from(error: EmbedError) -> Self {
        Self::Other(error.to_string())
    }
}

pub(crate) fn damaged(what: impl Into<String>) -> EmbedError {
    EmbedError::Damaged(what.into())
}

/// The permission that a font gives
///
/// "Preview & Print" and "Editable" both allow a PDF file. If a font has several
/// of the bits, the one that restricts least counts, as the specification says
/// for old fonts; the later ones should have one bit only. The bits "no
/// subsetting" and "bitmap embedding only" exist since version 2 of the table. A
/// font without the table predates the restrictions.
#[must_use = "the result should be used"]
pub fn embedding(face: &LoadedFace) -> Embedding {
    let os2 = tables(face)
        .ok()
        .and_then(|tables| tables.table_data(Tag::new(b"OS/2")))
        .map(|table| table.as_bytes())
        // The first version of the table has 68 bytes on Apple systems.
        .filter(|table| table.len() >= 68);
    os2.map_or(Embedding::Subset, permission)
}

fn permission(os2: &[u8]) -> Embedding {
    let version = u16_at(os2, 0).unwrap_or(0);
    let bits = u16_at(os2, 8).unwrap_or(0);
    let has = |bit: u16| bits & bit != 0;
    if has(0x0002) && !has(0x0004) && !has(0x0008) {
        Embedding::Forbidden(Restriction::License)
    } else if version >= 2 && has(0x0200) {
        Embedding::Forbidden(Restriction::BitmapsOnly)
    } else if version >= 2 && has(0x0100) {
        Embedding::CompleteOnly
    } else {
        Embedding::Subset
    }
}

/// The PostScript name of a face, for `/BaseFont` and `/FontName`
///
/// It has only characters that a name in PDF and PostScript may contain without
/// escapes, and it is never empty.
#[must_use = "the result should be used"]
pub fn postscript_name(face: &LoadedFace) -> String {
    let names: Names<'_> = face.font().names();
    [
        NameId::POSTSCRIPT_NAME,
        NameId::FULL_NAME,
        NameId::FAMILY_NAME,
    ]
    .into_iter()
    .filter_map(|id| names.get(id)?.english_or_first())
    .map(|name| {
        let allowed = |c: &char| c.is_ascii_graphic() && !"()<>[]{}/%#+".contains(*c);
        // The specification allows 63 characters, a name in PDF 1.x 127.
        name.name()
            .chars()
            .filter(allowed)
            .take(63)
            .collect::<String>()
    })
    .find(|name| !name.is_empty())
    .unwrap_or_else(|| "UnnamedFont".to_owned())
}

/// The tables of the face in its file
pub(crate) fn tables(face: &LoadedFace) -> Result<FontRef<'_>, EmbedError> {
    FontRef::from_index(face.data(), face.index()).map_err(|error| damaged(error.to_string()))
}

pub(crate) fn u16_at(data: &[u8], offset: usize) -> Option<u16> {
    let bytes = data.get(offset..offset.checked_add(2)?)?;
    Some(u16::from_be_bytes([bytes[0], bytes[1]]))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// OpenType 1.9.1, OS/2, fsType: 0x0002 restricted, 0x0004 preview and
    /// print, 0x0008 editable, 0x0100 no subsetting, 0x0200 bitmaps only.
    #[test]
    fn the_bits_of_fs_type() {
        use Embedding::{CompleteOnly, Forbidden, Subset};
        let license = Forbidden(Restriction::License);
        let bitmaps = Forbidden(Restriction::BitmapsOnly);
        for (version, bits, expected) in [
            (4, 0x0000, Subset),
            (4, 0x0002, license),
            (4, 0x0004, Subset),
            (4, 0x0008, Subset),
            // Several permissions in an old font
            (2, 0x0006, Subset),
            (0, 0x000A, Subset),
            (4, 0x0100, CompleteOnly),
            (4, 0x0104, CompleteOnly),
            (4, 0x0102, license),
            (4, 0x0200, bitmaps),
            (4, 0x0208, bitmaps),
            (4, 0x0300, bitmaps),
            (2, 0x0100, CompleteOnly),
            // Bits that these versions do not have
            (1, 0x0100, Subset),
            (1, 0x0200, Subset),
            // Reserved bits
            (4, 0x0001, Subset),
            (4, 0xFCF1, Subset),
        ] {
            let mut os2 = vec![0; 96];
            os2[..2].copy_from_slice(&u16::to_be_bytes(version));
            os2[8..10].copy_from_slice(&u16::to_be_bytes(bits));
            assert_eq!(permission(&os2), expected, "{version} {bits:#06x}");
        }
    }

    #[test]
    fn messages() {
        let error = EmbedError::Forbidden(Restriction::License);
        assert_eq!(
            FontError::from(error),
            FontError::Other(
                "the licence of the font forbids embedding (fsType in the table OS/2)".into()
            )
        );
    }
}
