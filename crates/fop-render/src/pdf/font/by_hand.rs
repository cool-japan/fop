//! Fonts and texts that tests give themselves, without a layout

use super::*;
use fop_context::{CollectSink, Context};
use fop_fonts::FontSetBuilder;
use fop_types::font_metrics::StandardGlyph;
use fop_types::FopError;
use std::fmt::Write;

/// A context for fonts that a caller gives as data. Problems are errors there.
fn quiet() -> (Context, Arc<CollectSink>) {
    let sink = Arc::new(CollectSink::default());
    let context = Context::builder().sink(Arc::<CollectSink>::clone(&sink));
    // Only a deadline without a clock could fail.
    (context.build().unwrap_or_default(), sink)
}

impl PdfFont {
    /// Whether the font program is part of the document.
    pub fn is_embedded(&self) -> bool {
        matches!(self.source, Source::Embedded(_))
    }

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

impl Program {
    /// The glyph of `c` unless it is missing
    fn glyph(&self, c: char) -> Option<GlyphId> {
        self.face.glyph(c).filter(|&glyph| glyph != GlyphId(0))
    }
}

impl FontManager {
    /// Get all fonts
    pub fn fonts(&self) -> &[PdfFont] {
        &self.fonts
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

    /// The index of the font with this PostScript name, ignoring case.
    pub fn find_by_name(&self, name: &str) -> Option<usize> {
        self.fonts
            .iter()
            .position(|font| font.font_name.eq_ignore_ascii_case(name))
    }
}
