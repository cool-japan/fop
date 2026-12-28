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

use fop_context::{CollectSink, Context};
use fop_fonts::{
    postscript_name, EmbedError, FaceId, FontKey, FontMetrics, FontSet, FontSetBuilder, FontSubset,
    GlyphId, LoadedFace, ProgramKind, Slant,
};
use fop_types::font_metrics::{StandardFont, StandardGlyph};
use fop_types::{FopError, Result};
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;
use std::sync::Arc;
use ttf_parser::{RawFace, Tag};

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
    /// The glyphs in use in the order of their first use
    used: Vec<GlyphId>,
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

/// A context for fonts that a caller gives as data. Problems are errors there.
fn quiet() -> (Context, Arc<CollectSink>) {
    let sink = Arc::new(CollectSink::default());
    let context = Context::builder().sink(Arc::<CollectSink>::clone(&sink));
    // Only a deadline without a clock could fail.
    (context.build().unwrap_or_default(), sink)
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
        let (context, problems) = quiet();
        let set = FontSetBuilder::new()
            .add_bytes(font_data.into())
            .build(&context)?;
        let face = set.faces().find(|(_, face)| face.index == index);
        let Some((id, _)) = face else {
            let problems = problems.take();
            let reason = problems.iter().find_map(|event| event.param("reason"));
            let reason = reason.unwrap_or("there is no face with this index");
            return Err(FopError::Font(format!("cannot read the font: {reason}")));
        };
        Self::of_set(&set, id).map_err(|error| {
            let name = set.face(id).map(|face| postscript_name(&face));
            let name = name.unwrap_or_default();
            FopError::Font(format!("the font {name} cannot be used: {error}"))
        })
    }

    /// A font that layout has chosen
    fn of_set(set: &FontSet, id: FaceId) -> std::result::Result<Self, EmbedError> {
        let unreadable = || EmbedError::Damaged("its file cannot be read any more".to_string());
        let face = set.face(id).ok_or_else(unreadable)?;
        let record = set.record(id).ok_or_else(unreadable)?;
        let mut font_flags = 0;
        let metrics = set.metrics(FontKey::Face(id));
        let is_script = RawFace::parse(face.data(), face.index())
            .ok()
            .and_then(|tables| tables.table(Tag::from_bytes(b"OS/2")))
            .is_some_and(is_script);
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
                used: Vec::new(),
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

    /// Whether the font program is part of the document.
    pub fn is_embedded(&self) -> bool {
        matches!(self.source, Source::Embedded(_))
    }

    /// The part of a line that the font takes up above and below the baseline in
    /// thousandths, the latter as a negative number. What is left of the line
    /// height is leading.
    pub fn vertical_extent(&self) -> (i32, i32) {
        (self.metrics.ascent, self.metrics.descent)
    }

    /// Advance of `c` in thousandths of the font size, `None` if the font does
    /// not have the character.
    pub fn char_width(&self, c: char) -> Option<f64> {
        match &self.source {
            Source::Standard(font, _) => font.own_glyph(c).map(|glyph| glyph.width().into()),
            Source::Embedded(program) => Some(program.width(program.glyph(c)?)),
        }
    }

    /// Width of `text` at `font_size_pt`; characters that the font does not have
    /// are as wide as its `.notdef` glyph, or not counted in a standard font.
    pub fn measure_text(&self, text: &str, font_size_pt: f64) -> f64 {
        let missing = match &self.source {
            Source::Standard(..) => 0.0,
            Source::Embedded(program) => program.width(GlyphId(0)),
        };
        let widths = text.chars().map(|c| self.char_width(c).unwrap_or(missing));
        widths.sum::<f64>() / 1000.0 * font_size_pt
    }

    /// Mark the characters of `text` as used and return their glyphs, `None` for
    /// those that the font does not have.
    fn use_chars(&mut self, text: impl Iterator<Item = char>) -> Vec<Option<Glyph>> {
        match &mut self.source {
            Source::Standard(font, used) => text
                .map(|c| match font.own_glyph(c)? {
                    StandardGlyph::Painted { code, width, .. } => {
                        let code = u16::from(code);
                        used.entry(code).or_insert_with(|| c.to_string());
                        Some(Glyph {
                            code,
                            width: width.into(),
                        })
                    }
                    _ => None,
                })
                .collect(),
            Source::Embedded(program) => {
                let glyphs: Vec<_> = text
                    .map(|c| Some((program.glyph(c)?, c.to_string())))
                    .collect();
                let present: Vec<_> = glyphs.iter().flatten().cloned().collect();
                program.use_glyphs(&present);
                let code = |(glyph, _)| program.codes.get(&glyph).copied();
                glyphs.into_iter().map(|glyph| code(glyph?)).collect()
            }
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
    /// The glyph of `c` unless it is missing
    fn glyph(&self, c: char) -> Option<GlyphId> {
        self.face.glyph(c).filter(|&glyph| glyph != GlyphId(0))
    }

    fn width(&self, glyph: GlyphId) -> f64 {
        let units = f64::from(self.face.units_per_em().max(1));
        written(f64::from(self.face.advance(glyph)) * 1000.0 / units)
    }

    /// Marks glyphs as used, each with the text of its code, or an empty one. Those
    /// that are damaged get no code.
    fn use_glyphs(&mut self, glyphs: &[(GlyphId, String)]) {
        let mut unknown: Vec<GlyphId> = Vec::new();
        for &(glyph, _) in glyphs {
            let known = self.codes.contains_key(&glyph) || self.damaged.contains_key(&glyph);
            if !known && !unknown.contains(&glyph) {
                unknown.push(glyph);
            }
        }
        if !unknown.is_empty() {
            // Together with the others, because it can be one too many.
            let all: Vec<GlyphId> = self.used.iter().chain(&unknown).copied().collect();
            self.damaged.extend(self.subset.damaged_glyphs(&all));
        }
        for (glyph, text) in glyphs {
            if self.damaged.contains_key(glyph) {
                continue;
            }
            let is_known = self.codes.contains_key(glyph);
            if is_known && (text.is_empty() || self.texts.contains_key(glyph)) {
                continue;
            }
            if !is_known {
                self.used.push(*glyph);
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
/// `/F{i + 2}`, because `/F1` is always Helvetica in WinAnsiEncoding.
#[derive(Debug, Default)]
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
        self.fonts.iter().map(FontObjects::new).collect()
    }
}

#[cfg(test)]
mod tests;
