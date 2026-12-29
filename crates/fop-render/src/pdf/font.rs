//! The fonts of a PDF document: standard faces and embedded font programs.
//!
//! ## Codes
//!
//! Text in a standard font is shown with the one-byte codes of its encoding.
//! Text in an embedded font is shown with two-byte CIDs (`Identity-H`), which
//! [`FontSubset`] assigns: glyphs are numbered in the order of their first use, so
//! the code of a glyph is known as soon as it is used, and
//!
//! > **CID == glyph number in the embedded font program,**
//!
//! except in a CID-keyed CFF font that has to be embedded as a whole. `/W` and the
//! ToUnicode CMap are keyed by the same CIDs.
//!
//! All widths and metrics are in the glyph space of PDF, a thousandth of the
//! font size (ISO 32000-1, 9.2.4), and always read from the original font.

use fop_fonts::{
    postscript_name, EmbedError, FaceId, FontKey, FontMetrics, FontSet, FontSubset, GlyphId,
    LoadedFace, ProgramKind, Slant,
};
use fop_types::font_metrics::StandardFont;
use fop_types::Result;
use read_fonts::types::Tag;
use read_fonts::FontRef;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

mod objects;
mod truetype;
pub(super) use objects::FontObjects;
pub(super) use truetype::{CffWidths, TrueTypeProgram};

/// Bits of `/Flags` in a font descriptor (ISO 32000-1, table 123)
mod flags {
    pub const FIXED_PITCH: u32 = 1;
    pub const SERIF: u32 = 1 << 1;
    pub const SYMBOLIC: u32 = 1 << 2;
    pub const SCRIPT: u32 = 1 << 3;
    pub const NONSYMBOLIC: u32 = 1 << 5;
    pub const ITALIC: u32 = 1 << 6;
}

/// The code that shows a glyph and its advance.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glyph {
    /// One byte for a standard font, two for an embedded one
    pub code: u16,
    /// Advance in thousandths of the font size, as it is in the file
    pub width: f64,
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
    Standard(StandardFont, BTreeMap<u16, String>),
    Embedded(Box<Program>),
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
}

/// A font program to embed.
#[derive(Debug, Clone)]
struct Program {
    face: Arc<LoadedFace>,
    subset: FontSubset,
    codes: HashMap<GlyphId, Glyph>,
    /// What the ToUnicode CMap says about them
    texts: HashMap<GlyphId, String>,
    damaged: HashMap<GlyphId, EmbedError>,
    /// The result for the glyphs so far, if it is known
    finished: Option<fop_fonts::EmbeddedProgram>,
}

/// A width as it is written: with two decimals, which is exact enough for lines of
/// thousands of glyphs.
fn written(width: f64) -> f64 {
    (width * 100.0).round() / 100.0
}

impl PdfFont {
    /// A font that layout has chosen
    fn of_set(set: &FontSet, id: FaceId) -> std::result::Result<Self, EmbedError> {
        let unreadable = || EmbedError::Damaged("its file cannot be read any more".to_string());
        let face = set.face(id).ok_or_else(unreadable)?;
        let record = set.record(id).ok_or_else(unreadable)?;
        let mut font_flags = 0;
        let metrics = set.metrics(FontKey::Face(id));
        let is_script = FontRef::from_index(face.data(), face.index())
            .ok()
            .and_then(|tables| tables.table_data(Tag::new(b"OS/2")))
            .is_some_and(|os2| is_script(os2.as_bytes()));
        for (is_set, flag) in [
            (metrics.fixed_pitch, flags::FIXED_PITCH),
            (record.serif == Some(true), flags::SERIF),
            (is_script, flags::SCRIPT),
            (
                record.slant != Slant::Normal || metrics.italic_angle != 0.0,
                flags::ITALIC,
            ),
        ] {
            if is_set {
                font_flags |= flag;
            }
        }
        // OpenType fonts do not state the width of the stems; this is the usual
        // estimate from the weight, about 95 for a regular and 169 for a bold face.
        let weight = u32::from(record.weight.clamp(100, 1000));
        Ok(Self {
            font_name: postscript_name(&face),
            metrics: Metrics::new(
                &metrics,
                font_flags,
                (10 + 220 * (weight - 50) / 900) as u16,
            ),
            source: Source::Embedded(Box::new(Program {
                subset: FontSubset::new(Arc::clone(&face))?,
                face,
                codes: HashMap::new(),
                texts: HashMap::new(),
                damaged: HashMap::new(),
                finished: None,
            })),
        })
    }

    fn standard(font: StandardFont) -> Self {
        let mut font_flags = if font.is_symbolic() {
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
                font_flags |= flag;
            }
        }
        let metrics = FontSet::standard_only().metrics(FontKey::Standard(font));
        Self {
            font_name: font.name().to_string(),
            metrics: Metrics::new(&metrics, font_flags, font.stem_v()),
            source: Source::Standard(font, BTreeMap::new()),
        }
    }
}

/// Class 10 of the IBM font classes is script, and so is the kind 3 of PANOSE.
fn is_script(os2: &[u8]) -> bool {
    let class = os2.get(30).copied().unwrap_or(0);
    class == 10 || class == 0 && os2.get(32) == Some(&3)
}

impl Metrics {
    fn new(metrics: &FontMetrics, flags: u32, stem_v: u16) -> Self {
        let units = f64::from(metrics.units_per_em.max(1));
        let scale = |value: i32| (f64::from(value) * 1000.0 / units).round() as i32;
        Self {
            flags,
            bbox: metrics.bbox.map(scale),
            italic_angle: metrics.italic_angle,
            ascent: scale(metrics.ascent),
            descent: scale(metrics.descent),
            cap_height: scale(metrics.cap_height),
            stem_v,
        }
    }
}

impl Program {
    fn width(&self, glyph: GlyphId) -> f64 {
        let units = f64::from(self.face.units_per_em().max(1));
        written(f64::from(self.face.advance(glyph)) * 1000.0 / units)
    }

    /// Marks glyphs as used, each with the text of its code, or an empty one. Those
    /// that are damaged get no code.
    fn use_glyphs(&mut self, glyphs: &[(GlyphId, String)]) {
        let mut seen = HashSet::new();
        let unknown = glyphs.iter().map(|&(glyph, _)| glyph).filter(|glyph| {
            let known = self.codes.contains_key(glyph) || self.damaged.contains_key(glyph);
            !known && seen.insert(*glyph)
        });
        let unknown: Vec<GlyphId> = unknown.collect();
        if !unknown.is_empty() {
            self.damaged.extend(self.subset.damaged_glyphs(&unknown));
        }
        for (glyph, text) in glyphs {
            if self.damaged.contains_key(glyph) {
                continue;
            }
            let is_known = self.codes.contains_key(glyph);
            if is_known && (text.is_empty() || self.texts.contains_key(glyph)) {
                continue;
            }
            let used = self.subset.use_glyph(*glyph, text);
            let code = Glyph {
                code: used.cid,
                width: self.width(*glyph),
            };
            self.codes.insert(*glyph, code);
            if !used.needs_actual_text {
                self.texts.insert(*glyph, text.clone());
            }
            self.finished = None;
        }
    }

    /// The font program with the glyphs that are used now
    fn finish(&self) -> std::result::Result<fop_fonts::EmbeddedProgram, EmbedError> {
        match &self.finished {
            Some(finished) => Ok(finished.clone()),
            None => self.subset.clone().finish(),
        }
    }
}

/// The glyphs of a face in a document, after [`FontManager::use_face`]
#[derive(Debug, Clone)]
pub(super) struct UsedFace {
    /// The index of the font
    pub index: usize,
    /// For each glyph the code and the text that the file gives for it, or why no
    /// document can contain the glyph
    pub glyphs: Vec<std::result::Result<(Glyph, Option<String>), EmbedError>>,
}

/// The fonts of a document in the order of their resource names: font `i` is
/// `/F{i + 2}`, because `/F1` is always Helvetica in WinAnsiEncoding. It is in the
/// file if a page uses it.
#[derive(Debug, Clone, Default)]
pub struct FontManager {
    fonts: Vec<PdfFont>,
    /// The indices of fonts that layout has chosen
    faces: HashMap<FaceId, usize>,
}

impl FontManager {
    /// Create a new font manager
    pub fn new() -> Self {
        Self::default()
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

    /// Mark glyphs of a face as used, each with the text that its code stands for, or
    /// an empty one. The face is embedded at its first use; all calls for a document
    /// have to be with the same set.
    ///
    /// # Errors
    ///
    /// Fails if the font cannot be embedded. Then the document does not have it.
    pub(super) fn use_face(
        &mut self,
        set: &FontSet,
        id: FaceId,
        glyphs: &[(GlyphId, String)],
    ) -> std::result::Result<UsedFace, EmbedError> {
        let known = self.faces.get(&id).copied();
        let mut new = None;
        let font = match known.and_then(|index| self.fonts.get_mut(index)) {
            Some(font) => font,
            None => new.insert(PdfFont::of_set(set, id)?),
        };
        let mut codes = Vec::new();
        if let Source::Embedded(program) = &mut font.source {
            program.use_glyphs(glyphs);
            if known.is_none() {
                // Later there would be no way back.
                program.finished = Some(program.finish()?);
            }
            codes.extend(glyphs.iter().map(|(glyph, _)| {
                let code = program.codes.get(glyph).copied();
                let code = code.map(|code| (code, program.texts.get(glyph).cloned()));
                code.ok_or_else(|| {
                    let error = program.damaged.get(glyph).cloned();
                    error.unwrap_or_else(|| EmbedError::Damaged("it lacks a glyph".to_string()))
                })
            }));
        }
        let index = known.unwrap_or(self.fonts.len());
        if let Some(font) = new {
            self.fonts.push(font);
            self.faces.insert(id, index);
        }
        Ok(UsedFace {
            index,
            glyphs: codes,
        })
    }

    /// Mark a code of a standard font as used for `text`. This matters for symbolic
    /// fonts only, because the document has to say what their codes mean. Returns
    /// the text that the code stands for.
    pub(super) fn use_code(&mut self, index: usize, code: u16, text: &str) -> Option<&str> {
        match &mut self.fonts.get_mut(index)?.source {
            Source::Standard(_, used) => Some(
                used.entry(code)
                    .or_insert_with(|| text.to_string())
                    .as_str(),
            ),
            Source::Embedded(_) => None,
        }
    }

    /// Number of fonts besides Helvetica (`/F1`), standard fonts included
    pub fn font_count(&self) -> usize {
        self.fonts.len()
    }

    /// What is to be written about each font, in the order of their indices.
    ///
    /// # Errors
    ///
    /// Fails if a font cannot be reduced to the glyphs in use.
    pub(super) fn font_objects(&self) -> Result<Vec<FontObjects>> {
        self.fonts.iter().map(FontObjects::new).collect()
    }
}

#[cfg(test)]
mod by_hand;
#[cfg(test)]
mod tests;
