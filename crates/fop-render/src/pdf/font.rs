//! The fonts of a PDF document: standard faces and embedded font programs.
//!
//! ## Codes
//!
//! Text in a standard font is shown with the one-byte codes of its encoding.
//! Text in an embedded font is shown with two-byte CIDs (`Identity-H`), and
//!
//! > **CID == glyph number in the embedded font program.**
//!
//! That holds for TrueType outlines, with `/CIDToGIDMap /Identity`, as well as
//! for CFF outlines, where a CID always goes through the font program itself.
//! Glyphs are numbered in the order of their first use, so that the code of a
//! character is known as soon as the character is used and the numbers stay
//! small. `/W` and the ToUnicode CMap are keyed by the same CIDs.
//!
//! All widths and metrics are in the glyph space of PDF, a thousandth of the
//! font size (ISO 32000-1, 9.2.4), and always read from the original font: the
//! subset has no character map any more.

use super::font_config::decode_name;
use super::font_subset::{cff_table, single_face, subset_font};
use fop_types::font_metrics::{StandardFont, StandardGlyph};
use fop_types::{FopError, Result};
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;
use ttf_parser::{name_id, Face, GlyphId, Tag};

mod objects;
pub(super) use objects::FontObjects;

/// Bits of `/Flags` in a font descriptor (ISO 32000-1, table 123)
mod flags {
    pub const FIXED_PITCH: u32 = 1;
    pub const SERIF: u32 = 1 << 1;
    pub const SYMBOLIC: u32 = 1 << 2;
    pub const SCRIPT: u32 = 1 << 3;
    pub const NONSYMBOLIC: u32 = 1 << 5;
    pub const ITALIC: u32 = 1 << 6;
}

/// The code that shows a character and its advance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Glyph {
    /// One byte for a standard font, two for an embedded one
    pub code: u16,
    /// Advance in thousandths of the font size
    pub width: u16,
}

/// A font of a document.
#[derive(Debug, Clone)]
pub struct PdfFont {
    /// PostScript name, without the tag of a subset
    pub font_name: String,
    metrics: Metrics,
    source: Source,
}

#[derive(Debug, Clone)]
enum Source {
    /// The reader has the font; the characters shown by code
    Standard(StandardFont, BTreeMap<u8, char>),
    Embedded(Program),
}

/// Entries of the font descriptor.
#[derive(Debug, Clone, Copy)]
struct Metrics {
    flags: u32,
    bbox: [i32; 4],
    italic_angle: f32,
    ascent: i32,
    descent: i32,
    cap_height: i32,
    stem_v: u16,
    /// What the font takes up of a line above and below the baseline
    extent: (i32, i32),
    /// Centre and thickness of the underline
    underline: (i32, i32),
    /// Height of a line through the middle of lowercase letters
    strikeout: i32,
}

/// A font program to embed.
#[derive(Debug, Clone)]
struct Program {
    /// The complete font file
    data: Vec<u8>,
    /// The face in a collection
    index: u32,
    is_cff: bool,
    /// Whether the font may be reduced to the glyphs in use
    subset: bool,
    units_per_em: u16,
    /// The glyphs in use in the order of their first use
    used: Vec<UsedGlyph>,
    by_char: HashMap<char, usize>,
    by_glyph: HashMap<u16, usize>,
}

#[derive(Debug, Clone, Copy)]
struct UsedGlyph {
    /// Number in the original font
    original: u16,
    cid: u16,
    width: u16,
    /// The first character that is shown with the glyph
    character: char,
}

fn scaled(value: i32, units_per_em: u16) -> i32 {
    (f64::from(value) * 1000.0 / f64::from(units_per_em.max(1))).round() as i32
}

impl PdfFont {
    /// Read the first face of a TrueType or OpenType font.
    ///
    /// # Errors
    ///
    /// See [`FontManager::embed_font_face`].
    pub fn from_ttf_data(font_data: Vec<u8>) -> Result<Self> {
        Self::from_face(font_data, 0)
    }

    /// Read the face `index` of a font file or collection.
    ///
    /// # Errors
    ///
    /// See [`FontManager::embed_font_face`].
    pub fn from_face(font_data: Vec<u8>, index: u32) -> Result<Self> {
        let face = Face::parse(&font_data, index)
            .map_err(|e| FopError::Generic(format!("cannot read the font: {e}")))?;
        let font_name = postscript_name(&face);
        let refuse = |why: &str| {
            Err(FopError::Generic(format!(
                "the font {font_name} cannot be embedded: {why}"
            )))
        };
        let tables = face.tables();
        let is_cff = tables.cff.is_some();
        if !is_cff && tables.glyf.is_none() {
            return refuse("it has neither TrueType nor CFF outlines");
        }
        let os2 = face
            .raw_face()
            .table(Tag::from_bytes(b"OS/2"))
            .unwrap_or_default();
        let subset = match embedding_licence(os2) {
            Licence::Restricted => {
                return refuse("its licence forbids embedding (OS/2 fsType)");
            }
            Licence::BitmapsOnly => {
                return refuse("its licence allows embedding of bitmaps only (OS/2 fsType)");
            }
            Licence::Complete => false,
            Licence::Subset => true,
        };

        let program = Program {
            is_cff,
            subset,
            index,
            units_per_em: face.units_per_em(),
            used: Vec::new(),
            by_char: HashMap::new(),
            by_glyph: HashMap::new(),
            data: Vec::new(),
        };
        let metrics = Metrics::of_face(&face, os2);
        Ok(Self {
            font_name,
            metrics,
            source: Source::Embedded(Program {
                data: font_data,
                ..program
            }),
        })
    }

    fn standard(font: StandardFont) -> Self {
        Self {
            font_name: font.name().to_string(),
            metrics: Metrics::of_standard(font),
            source: Source::Standard(font, BTreeMap::new()),
        }
    }

    /// Whether the font program is part of the document.
    pub fn is_embedded(&self) -> bool {
        matches!(self.source, Source::Embedded(_))
    }

    /// The part of a line that the font takes up above and below the baseline in
    /// thousandths, the latter as a negative number. What is left of the line
    /// height is leading.
    pub fn vertical_extent(&self) -> (i32, i32) {
        self.metrics.extent
    }

    /// Position of the centre of the underline and its thickness.
    pub(super) fn underline(&self) -> (i32, i32) {
        self.metrics.underline
    }

    pub(super) fn strikeout(&self) -> i32 {
        self.metrics.strikeout
    }

    /// Advance of `c` in thousandths of the font size, `None` if the font does
    /// not have the character.
    pub fn char_width(&self, c: char) -> Option<u16> {
        match &self.source {
            Source::Standard(font, _) => font.own_glyph(c).map(StandardGlyph::width),
            Source::Embedded(program) => {
                let face = Face::parse(&program.data, program.index).ok()?;
                let glyph = present(&face, c)?;
                Some(program.width(&face, glyph))
            }
        }
    }

    /// Width of `text` at `font_size_pt`; characters that the font does not have
    /// are as wide as its `.notdef` glyph, or not counted in a standard font.
    pub fn measure_text(&self, text: &str, font_size_pt: f64) -> f64 {
        let missing = match &self.source {
            Source::Standard(..) => 0,
            Source::Embedded(program) => program.notdef_width(),
        };
        let units: u64 = text
            .chars()
            .map(|c| u64::from(self.char_width(c).unwrap_or(missing)))
            .sum();
        units as f64 / 1000.0 * font_size_pt
    }

    /// Mark the characters of `text` as used and return their glyphs, `None` for
    /// those that the font does not have.
    fn use_chars(&mut self, text: impl Iterator<Item = char>) -> Vec<Option<Glyph>> {
        match &mut self.source {
            Source::Standard(font, used) => text
                .map(|c| match font.own_glyph(c)? {
                    StandardGlyph::Painted { code, width, .. } => {
                        used.entry(code).or_insert(c);
                        Some(Glyph {
                            code: u16::from(code),
                            width,
                        })
                    }
                    _ => None,
                })
                .collect(),
            Source::Embedded(program) => program.use_chars(text),
        }
    }
}

/// What the vendor of a font allows.
enum Licence {
    /// No embedding
    Restricted,
    /// No embedding of outlines, and this writer embeds nothing else
    BitmapsOnly,
    /// Embedding of the complete font only
    Complete,
    Subset,
}

/// The licence according to `fsType` in the `OS/2` table. A font without the
/// table, for which `os2` is empty, predates the restrictions.
///
/// "Preview & Print" and "Editable" embedding both allow a PDF file.
fn embedding_licence(os2: &[u8]) -> Licence {
    let field = |at: usize| {
        os2.get(at..at + 2)
            .map_or(0, |b| u16::from_be_bytes([b[0], b[1]]))
    };
    let (version, fs_type) = (field(0), field(8));
    // Up to version 2 the least restrictive bit counts; later ones allow only one.
    if fs_type & 0x0002 != 0 && fs_type & 0x000C == 0 {
        Licence::Restricted
    } else if version >= 2 && fs_type & 0x0200 != 0 {
        Licence::BitmapsOnly
    } else if version >= 2 && fs_type & 0x0100 != 0 {
        Licence::Complete
    } else {
        Licence::Subset
    }
}

/// The glyph of `c` unless it is missing.
fn present(face: &Face, c: char) -> Option<GlyphId> {
    face.glyph_index(c).filter(|glyph| glyph.0 != 0)
}

/// The PostScript name of a face, reduced to characters that a PDF name may have
/// without escapes.
fn postscript_name(face: &Face) -> String {
    [
        name_id::POST_SCRIPT_NAME,
        name_id::FULL_NAME,
        name_id::FAMILY,
    ]
    .into_iter()
    .find_map(|id| {
        face.names()
            .into_iter()
            .filter(|record| record.name_id == id)
            .filter_map(|record| decode_name(&record))
            .map(|name| {
                name.chars()
                    .filter(|c| c.is_ascii_graphic() && !"()<>[]{}/%#+".contains(*c))
                    .collect::<String>()
            })
            .find(|name| !name.is_empty())
    })
    .unwrap_or_else(|| "UnnamedFont".to_string())
}

impl Metrics {
    fn of_face(face: &Face, os2: &[u8]) -> Self {
        let units = face.units_per_em();
        let scale = |value: i16| scaled(i32::from(value), units);
        let bbox = face.global_bounding_box();
        let ascent = scale(face.ascender());
        // Older fonts do not state the height of letters; then measure one.
        let height = |stated: Option<i16>, letter: char| {
            stated
                .or_else(|| Some(face.glyph_bounding_box(present(face, letter)?)?.y_max))
                .filter(|&height| height > 0)
                .map(scale)
        };
        let cap_height = height(face.capital_height(), 'H').unwrap_or(ascent * 7 / 10);
        let x_height = height(face.x_height(), 'x').unwrap_or(cap_height * 7 / 10);
        // The position in the font is that of the upper edge.
        let underline = face
            .underline_metrics()
            .filter(|line| line.thickness > 0)
            .map_or((-100, 50), |line| {
                let thickness = scale(line.thickness);
                (scale(line.position) - thickness / 2, thickness)
            });

        // The typographic values add up to about the font size, like those of the
        // standard fonts. The others include the leading, very much of it in
        // fonts for East Asian text.
        let extent = face
            .typographic_ascender()
            .zip(face.typographic_descender())
            .filter(|&(up, down)| up > 0 && up > down)
            .unwrap_or((face.ascender(), face.descender()));

        let mut flags = 0;
        if face.is_monospaced() {
            flags |= flags::FIXED_PITCH;
        }
        if face.style() != ttf_parser::Style::Normal || face.italic_angle() != 0.0 {
            flags |= flags::ITALIC;
        }
        // Class 1 to 5 and 7 of the IBM font classes are serif faces, 10 is
        // script; in PANOSE 2 to 10 are the serif styles of Latin text.
        let class = os2.get(30).copied().unwrap_or(0);
        let panose = (
            os2.get(32).copied().unwrap_or(0),
            os2.get(33).copied().unwrap_or(0),
        );
        if matches!(class, 1..=5 | 7) || class == 0 && matches!(panose, (2, 2..=10)) {
            flags |= flags::SERIF;
        }
        if class == 10 || class == 0 && panose.0 == 3 {
            flags |= flags::SCRIPT;
        }

        // OpenType fonts do not state the width of the stems; this is the usual
        // estimate from the weight, about 95 for a regular and 169 for a bold face.
        let weight = u32::from(face.weight().to_number().clamp(100, 1000));
        Self {
            flags,
            bbox: [bbox.x_min, bbox.y_min, bbox.x_max, bbox.y_max].map(scale),
            italic_angle: face.italic_angle(),
            ascent,
            // Some fonts give the depth as a positive number.
            descent: -scale(face.descender()).abs(),
            cap_height,
            extent: (scale(extent.0), -scale(extent.1).abs()),
            stem_v: (10 + 220 * (weight - 50) / 900) as u16,
            underline,
            strikeout: x_height / 2,
        }
    }

    fn of_standard(font: StandardFont) -> Self {
        let mut flags = if font.is_symbolic() {
            flags::SYMBOLIC
        } else {
            flags::NONSYMBOLIC
        };
        for (is_set, flag) in [
            (font.is_fixed_pitch(), flags::FIXED_PITCH),
            (font.is_serif(), flags::SERIF),
            (font.italic_angle() != 0.0, flags::ITALIC),
        ] {
            if is_set {
                flags |= flag;
            }
        }
        let (position, thickness) = font.underline();
        Self {
            flags,
            bbox: font.bbox().map(i32::from),
            italic_angle: font.italic_angle(),
            ascent: i32::from(font.ascender()),
            descent: i32::from(font.descender()),
            cap_height: i32::from(font.cap_height()),
            stem_v: font.stem_v(),
            extent: (i32::from(font.ascender()), i32::from(font.descender())),
            underline: (i32::from(position), i32::from(thickness)),
            strikeout: i32::from(font.x_height()) / 2,
        }
    }
}

impl Program {
    fn width(&self, face: &Face, glyph: GlyphId) -> u16 {
        let advance = i32::from(face.glyph_hor_advance(glyph).unwrap_or(0));
        u16::try_from(scaled(advance, self.units_per_em)).unwrap_or(u16::MAX)
    }

    fn notdef_width(&self) -> u16 {
        Face::parse(&self.data, self.index).map_or(0, |face| self.width(&face, GlyphId(0)))
    }

    fn use_chars(&mut self, text: impl Iterator<Item = char>) -> Vec<Option<Glyph>> {
        // The font was read before, so this does not fail.
        let data = std::mem::take(&mut self.data);
        let glyphs = match Face::parse(&data, self.index) {
            Ok(face) => text.map(|c| self.use_char(&face, c)).collect(),
            Err(_) => text.map(|_| None).collect(),
        };
        self.data = data;
        glyphs
    }

    fn use_char(&mut self, face: &Face, c: char) -> Option<Glyph> {
        let slot = match self.by_char.get(&c) {
            Some(&slot) => slot,
            None => {
                let glyph = present(face, c)?;
                let slot = match self.by_glyph.get(&glyph.0) {
                    Some(&slot) => slot,
                    None => {
                        let slot = self.used.len();
                        let used = UsedGlyph {
                            original: glyph.0,
                            cid: self.cid(face, glyph, slot)?,
                            width: self.width(face, glyph),
                            character: c,
                        };
                        self.used.push(used);
                        self.by_glyph.insert(glyph.0, slot);
                        slot
                    }
                };
                self.by_char.insert(c, slot);
                slot
            }
        };
        let used = self.used[slot];
        Some(Glyph {
            code: used.cid,
            width: used.width,
        })
    }

    /// The CID of a glyph: its number in the font program that will be embedded.
    /// A complete CFF program that is CID-keyed has a numbering of its own.
    fn cid(&self, face: &Face, glyph: GlyphId, slot: usize) -> Option<u16> {
        if self.subset {
            return u16::try_from(slot + 1).ok();
        }
        let own = face.tables().cff.and_then(|cff| cff.glyph_cid(glyph));
        Some(own.unwrap_or(glyph.0))
    }

    /// The font program as it is embedded. The glyphs in use must not change
    /// after this.
    fn embeddable(&self) -> Result<Vec<u8>> {
        let missing = || FopError::Generic("the subset font has no outlines".to_string());
        if self.subset {
            let glyphs: Vec<u16> = self.used.iter().map(|glyph| glyph.original).collect();
            let subset = subset_font(&self.data, self.index, &glyphs)?;
            return if self.is_cff {
                cff_table(&subset, 0)
                    .map(<[u8]>::to_vec)
                    .ok_or_else(missing)
            } else {
                Ok(subset)
            };
        }
        if self.is_cff {
            cff_table(&self.data, self.index)
                .map(<[u8]>::to_vec)
                .ok_or_else(missing)
        } else {
            single_face(&self.data, self.index)
        }
    }

    /// Six letters that tell this subset from others of the same font
    /// (ISO 32000-1, 9.6.4). They depend on the glyphs only, so that equal
    /// documents give equal files.
    fn tag(&self, position: usize) -> String {
        let mut hash = 0xCBF2_9CE4_8422_2325u64;
        let position = u16::try_from(position).unwrap_or(u16::MAX);
        for value in self.used.iter().map(|g| g.original).chain([position]) {
            for byte in value.to_be_bytes() {
                hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01B3);
            }
        }
        (0..6)
            .map(|_| {
                let letter = b'A' + (hash % 26) as u8;
                hash /= 26;
                char::from(letter)
            })
            .collect()
    }
}

/// The fonts of a document in the order of their resource names: font `i` is
/// `/F{i + 2}`, because `/F1` is always Helvetica in WinAnsiEncoding.
#[derive(Debug, Default)]
pub struct FontManager {
    fonts: Vec<PdfFont>,
}

impl FontManager {
    /// Create a new font manager
    pub fn new() -> Self {
        Self::default()
    }

    /// Embed the first face of a font file and return its index.
    ///
    /// # Errors
    ///
    /// See [`Self::embed_font_face`].
    pub fn embed_font(&mut self, font_data: Vec<u8>) -> Result<usize> {
        self.embed_font_face(font_data, 0)
    }

    /// Embed the face `index` of a font file or collection and return the index
    /// of the font in the document.
    ///
    /// Only the glyphs in use are embedded, unless the font forbids that.
    ///
    /// # Errors
    ///
    /// Fails if the data is not a TrueType or OpenType font with TrueType or CFF
    /// outlines, or if the embedding permissions of the font (`fsType` in its
    /// `OS/2` table) rule out embedding.
    pub fn embed_font_face(&mut self, font_data: Vec<u8>, index: u32) -> Result<usize> {
        self.fonts.push(PdfFont::from_face(font_data, index)?);
        Ok(self.fonts.len() - 1)
    }

    /// The index of a standard font, which is added on its first use.
    pub fn standard_font(&mut self, font: StandardFont) -> usize {
        let known = self
            .fonts
            .iter()
            .position(|f| matches!(f.source, Source::Standard(known, _) if known == font));
        known.unwrap_or_else(|| {
            self.fonts.push(PdfFont::standard(font));
            self.fonts.len() - 1
        })
    }

    /// Mark the characters of `text` as used with a font, so that their glyphs
    /// are embedded.
    pub fn record_text(&mut self, font_index: usize, text: &str) {
        self.use_chars(font_index, text.chars());
    }

    /// Mark characters as used and return the glyph of each, `None` for those
    /// that the font does not have.
    pub fn use_chars(
        &mut self,
        font_index: usize,
        chars: impl Iterator<Item = char>,
    ) -> Vec<Option<Glyph>> {
        match self.fonts.get_mut(font_index) {
            Some(font) => font.use_chars(chars),
            None => chars.map(|_| None).collect(),
        }
    }

    /// Mark the characters of `text` as used and return the string that shows
    /// it, in the hexadecimal notation of PDF.
    ///
    /// Characters that the font does not have are reported through the `log`
    /// crate and shown as `.notdef`, or as a space in a standard font.
    pub fn encode_text(&mut self, font_index: usize, text: &str) -> String {
        let glyphs = self.use_chars(font_index, text.chars());
        let missing: String = text
            .chars()
            .zip(&glyphs)
            .filter_map(|(c, glyph)| glyph.is_none().then_some(c))
            .collect();
        let font = self.fonts.get(font_index);
        if !missing.is_empty() {
            log::warn!(
                "the font {} has no glyphs for {missing:?}",
                font.map_or("(none)", |font| font.font_name.as_str())
            );
        }
        let mut out = String::from("<");
        for glyph in glyphs {
            let _ = if font.is_some_and(PdfFont::is_embedded) {
                write!(out, "{:04X}", glyph.map_or(0, |glyph| glyph.code))
            } else {
                write!(out, "{:02X}", glyph.map_or(0x20, |glyph| glyph.code))
            };
        }
        out.push('>');
        out
    }

    /// Get a font by index
    pub fn get_font(&self, index: usize) -> Option<&PdfFont> {
        self.fonts.get(index)
    }

    /// Get all fonts
    pub fn fonts(&self) -> &[PdfFont] {
        &self.fonts
    }

    /// Number of fonts besides Helvetica (`/F1`), standard fonts included
    pub fn font_count(&self) -> usize {
        self.fonts.len()
    }

    /// Whether readers have to read streams to show or extract text: embedded
    /// font programs, or the character maps of symbolic fonts. Encryption has to
    /// cover these streams.
    pub fn has_font_streams(&self) -> bool {
        self.fonts.iter().any(|font| match &font.source {
            Source::Standard(font, _) => font.is_symbolic(),
            Source::Embedded(_) => true,
        })
    }

    /// The index of the font with this PostScript name, ignoring case.
    pub fn find_by_name(&self, name: &str) -> Option<usize> {
        self.fonts
            .iter()
            .position(|font| font.font_name.eq_ignore_ascii_case(name))
    }

    /// What is to be written about each font, in the order of their indices.
    ///
    /// # Errors
    ///
    /// Fails if a font cannot be reduced to the glyphs in use.
    pub(super) fn font_objects(&self) -> Result<Vec<FontObjects>> {
        let fonts = self.fonts.iter().enumerate();
        fonts
            .map(|(position, font)| FontObjects::new(font, position))
            .collect()
    }
}

#[cfg(test)]
mod tests;
