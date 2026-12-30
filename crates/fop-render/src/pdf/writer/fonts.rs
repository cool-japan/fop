//! The glyphs of a document, and the codes that show them.
//!
//! Layout has chosen the fonts and placed the glyphs. What is left is to put the
//! glyphs into the document and to see to it that their text can be read back.

use crate::engine::Conversion;
use crate::paint::{items, other_fonts, readable, win_ansi_char, FontProblems, Item};
use crate::pdf::document::PdfDocument;
use crate::pdf::font::Glyph;
use fop_fonts::{
    postscript_name, EmbedError, FontKey, FontSet, GlyphFlags, GlyphId, PlacedGlyph, RunKind,
    ShapedLine, ShapedRun,
};
use fop_types::font_metrics::StandardFont;
use fop_types::{Length, NumberMap, Result};
use std::collections::{BTreeMap, HashMap};
use unicode_normalization::UnicodeNormalization;

/// What shows a glyph
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Code {
    /// Number of the font resource `/F{font}`
    pub font: usize,
    /// Whether codes have two bytes
    pub composite: bool,
    pub code: u16,
    /// Advance in thousandths of the font size, as the file says
    pub width: f64,
    /// What a reader takes the code for
    pub text: Option<String>,
}

impl Code {
    /// The space of `/F1`, which every document can have without a font program
    fn space() -> Self {
        Self {
            font: 1,
            composite: false,
            code: 32,
            width: StandardFont::Helvetica.widths()[32].into(),
            text: Some(" ".to_string()),
        }
    }
}

/// The glyphs of all texts of a document.
///
/// They are added to the document before the pages are painted. Then the collection
/// can be shared by threads.
#[derive(Debug, Default)]
pub(in crate::pdf) struct TextFonts {
    /// `None` for a glyph that cannot be in a document
    codes: NumberMap<(FontKey, GlyphId), Option<Code>>,
    /// Invisible glyphs that carry the text of a mark
    placeholders: HashMap<FontKey, Code>,
    /// The spaces that texts have had so far
    spaces: HashMap<FontKey, Code>,
    problems: FontProblems,
}

/// The glyphs of a font that a document needs, each once, with the best text
#[derive(Debug, Default)]
struct Wanted {
    glyphs: Vec<(GlyphId, String)>,
    positions: HashMap<GlyphId, usize>,
    /// The text of the user, for messages
    shown: HashMap<GlyphId, String>,
    needs_placeholder: bool,
}

/// The glyphs of some lines by their fonts
#[derive(Debug, Default)]
struct Glyphs {
    fonts: BTreeMap<FontKey, Wanted>,
    /// Whether a line has the character for objects
    has_object: bool,
}

impl Wanted {
    /// A code can stand for one text only. The shortest one is that of the plain
    /// character; others have a joiner or a variation selector in addition.
    fn add(&mut self, glyph: GlyphId, text: &str, shown: &str) {
        match self.positions.get(&glyph) {
            Some(&position) => {
                let known = &mut self.glyphs[position].1;
                if !text.is_empty() && (known.is_empty() || text.len() < known.len()) {
                    *known = text.to_string();
                }
            }
            None => {
                self.positions.insert(glyph, self.glyphs.len());
                self.glyphs.push((glyph, text.to_string()));
                self.shown.insert(glyph, shown.to_string());
            }
        }
    }
}

impl TextFonts {
    /// Adds the glyphs of lines on finished pages. Codes that are known stay as they are,
    /// because pages with them may be written already.
    ///
    /// # Errors
    ///
    /// Fails if the job is stopped, or if the lines have fonts that the conversion does not
    /// know.
    pub(in crate::pdf) fn collect_lines<'l>(
        &mut self,
        conversion: &Conversion,
        lines: impl Iterator<Item = &'l ShapedLine>,
        doc: &mut PdfDocument,
    ) -> Result<()> {
        let mut wanted = Glyphs::default();
        for line in lines {
            self.want_line(conversion, line, &mut wanted);
        }
        for (key, wanted) in &mut wanted.fonts {
            wanted.needs_placeholder &= !self.placeholders.contains_key(key);
        }
        self.add(conversion, wanted, doc)
    }

    /// Notes the glyphs of a line that have no code yet.
    fn want_line(&mut self, conversion: &Conversion, line: &ShapedLine, wanted: &mut Glyphs) {
        let set = conversion.services().fonts.fonts().set();
        let codes = &self.codes;
        let is_known = |run: &ShapedRun| {
            let mut glyphs = run.glyphs.iter();
            run.kind == RunKind::Text
                && glyphs.all(|glyph| {
                    !glyph.flags.contains(GlyphFlags::MISSING)
                        && codes.contains_key(&(run.font, glyph.glyph))
                })
        };
        if line.runs.iter().all(is_known) {
            // Nearly all lines after those of the first page
            return;
        }
        let is_wanted = |glyph: &PlacedGlyph<'_>| {
            glyph.missing || !codes.contains_key(&(glyph.font, glyph.glyph))
        };
        items(line, |item| match item {
            Item::Run { .. } => {}
            Item::Cluster(glyphs, text) => {
                want(&mut wanted.fonts, (set, is_wanted), glyphs, text);
            }
            Item::Hint(..) => {}
            Item::Object { font, .. } => {
                wanted.has_object = true;
                wanted.fonts.entry(font).or_default().needs_placeholder = true;
            }
        });
    }

    fn add(
        &mut self,
        conversion: &Conversion,
        wanted: Glyphs,
        doc: &mut PdfDocument,
    ) -> Result<()> {
        if wanted.has_object {
            FontProblems::report_object(conversion.context())?;
        }
        for (key, wanted) in wanted.fonts {
            if wanted.glyphs.is_empty() && !wanted.needs_placeholder {
                continue;
            }
            match key {
                FontKey::Standard(font) => self.add_standard(doc, font, wanted),
                FontKey::Face(_) => self.add_face(conversion, doc, key, wanted)?,
            }
        }
        Ok(())
    }

    fn add_standard(&mut self, doc: &mut PdfDocument, font: StandardFont, wanted: Wanted) {
        let key = FontKey::Standard(font);
        let widths = font.widths();
        if wanted.needs_placeholder {
            self.placeholders.insert(key, Code::space());
        }
        for (glyph, text) in wanted.glyphs {
            let index =
                (font != StandardFont::Helvetica).then(|| doc.font_manager.standard_font(font));
            // Its glyphs are numbered by the codes, which have one byte.
            let code = glyph.0.to_be_bytes()[1];
            let text = match index {
                Some(index) if font.is_symbolic() => {
                    let known = doc.font_manager.use_code(index, glyph.0, &text);
                    known.map(str::to_string)
                }
                _ => win_ansi_char(code).map(String::from),
            };
            let code = Code {
                font: index.map_or(1, |index| index + 2),
                composite: false,
                code: code.into(),
                width: widths[usize::from(code)].into(),
                text,
            };
            self.codes.insert((key, glyph), Some(code));
        }
    }

    fn add_face(
        &mut self,
        conversion: &Conversion,
        doc: &mut PdfDocument,
        key: FontKey,
        wanted: Wanted,
    ) -> Result<()> {
        let services = conversion.services();
        let set = services.fonts.fonts().set();
        let FontKey::Face(id) = key else {
            return Ok(());
        };
        let Some(record) = set.record(id) else {
            return Err(other_fonts());
        };
        let face = set.face(id);
        let name = match &face {
            Some(face) => postscript_name(face),
            None => record
                .families
                .first()
                .map_or_else(String::new, |f| f.to_string()),
        };
        let used = match doc.font_manager.use_face(set, id, &wanted.glyphs) {
            Ok(used) => used,
            Err(error) => {
                let is_forbidden = matches!(error, EmbedError::Forbidden(_));
                let reason = error.to_string();
                FontProblems::report_font(services.ctx, record, &name, &reason, is_forbidden)?;
                for (glyph, _) in wanted.glyphs {
                    self.codes.insert((key, glyph), None);
                }
                return Ok(());
            }
        };
        let mut has_marks = false;
        for ((glyph, _), result) in wanted.glyphs.iter().zip(used.glyphs) {
            let code = match result {
                Ok((glyph, text)) => Some(embedded(used.index, glyph, text)),
                Err(error) => {
                    has_marks = true;
                    let text = wanted.shown.get(glyph).map_or("", String::as_str);
                    let reason = error.to_string();
                    let glyph = (key, *glyph);
                    self.problems
                        .report_glyph(services.ctx, &name, glyph, text, &reason)?;
                    None
                }
            };
            let space = code
                .as_ref()
                .filter(|code| code.text.as_deref() == Some(" "));
            if let Some(space) = space {
                self.spaces.insert(key, space.clone());
            }
            self.codes.insert((key, *glyph), code);
        }
        if wanted.needs_placeholder || has_marks {
            let space = face.and_then(|face| face.glyph(' '));
            let candidates = space.map(|space| (space, " ".to_string()));
            let candidates: Vec<_> = candidates
                .into_iter()
                .chain([(GlyphId(0), String::new())])
                .collect();
            let used = doc.font_manager.use_face(set, id, &candidates);
            let code = used.ok().and_then(|used| {
                let (glyph, text) = used.glyphs.into_iter().find_map(|glyph| glyph.ok())?;
                Some(embedded(used.index, glyph, text))
            });
            if let Some(code) = code {
                self.placeholders.insert(key, code);
            }
        }
        Ok(())
    }

    /// The code of a glyph; `None` if a mark is painted in its place
    pub(super) fn code(&self, glyph: &PlacedGlyph<'_>) -> Option<&Code> {
        if glyph.missing {
            return None;
        }
        self.codes.get(&(glyph.font, glyph.glyph))?.as_ref()
    }

    /// A space in the font of a glyph, if the document has one there
    pub(super) fn space(&self, glyph: &PlacedGlyph<'_>) -> Option<Code> {
        match glyph.font {
            FontKey::Standard(font) => Some(Code {
                font: self.code(glyph)?.font,
                code: 32,
                width: font.widths()[32].into(),
                text: Some(" ".to_string()),
                composite: false,
            }),
            key => self.spaces.get(&key).cloned(),
        }
    }

    /// An invisible glyph of the same font, if possible, for the text of a mark
    pub(super) fn placeholder(&self, font: FontKey) -> Code {
        let code = self.placeholders.get(&font).cloned();
        code.unwrap_or_else(Code::space)
    }
}

/// The glyph that a font shows for a space in a cluster of several characters is
/// there for a joiner or the like, which nobody sees.
pub(super) fn is_filler(glyph: &PlacedGlyph<'_>, cluster: &[PlacedGlyph<'_>], code: &Code) -> bool {
    cluster.len() > 1 && glyph.advance == Length::ZERO && code.text.as_deref() == Some(" ")
}

fn embedded(index: usize, glyph: Glyph, text: Option<String>) -> Code {
    Code {
        font: index + 2,
        composite: true,
        code: glyph.code,
        width: glyph.width,
        text,
    }
}

/// Notes the glyphs of a cluster that meet a condition.
fn want(
    wanted: &mut BTreeMap<FontKey, Wanted>,
    (set, is_wanted): (&FontSet, impl Fn(&PlacedGlyph<'_>) -> bool),
    glyphs: &[PlacedGlyph<'_>],
    text: &str,
) {
    // The text of the group is stated with it. For readers that do not know that, the glyph of a
    // single character says so itself.
    let mut own_texts = None;
    for (number, glyph) in glyphs.iter().enumerate() {
        if !is_wanted(glyph) {
            continue;
        }
        let fonts = wanted.entry(glyph.font).or_default();
        if glyph.missing {
            fonts.needs_placeholder = true;
            continue;
        }
        let shown = readable(text);
        if glyphs.len() == 1 {
            fonts.add(glyph.glyph, &shown, &shown);
            continue;
        }
        let own_texts = own_texts.get_or_insert_with(|| texts_of(set, glyphs, &shown));
        let own = own_texts.get(number).map_or("", String::as_str);
        fonts.add(glyph.glyph, own, &shown);
    }
}

/// What each glyph of a group shows, as far as the font tells. If it does not tell that of one
/// of them, that is what the others leave of the text.
fn texts_of(set: &FontSet, glyphs: &[PlacedGlyph<'_>], text: &str) -> Vec<String> {
    let own = glyphs.iter().map(|glyph| {
        let FontKey::Face(id) = glyph.font else {
            return None;
        };
        let face = set.face(id).filter(|_| !glyph.missing)?;
        let is_own = |c: &char| face.glyph(*c) == Some(glyph.glyph);
        // A character can also have two glyphs of its parts, as in Thai: U+0E33 has those of
        // U+0E4D and U+0E32.
        text.chars()
            .find(is_own)
            .or_else(|| text.nfkd().find(is_own))
    });
    let own: Vec<Option<char>> = own.collect();
    let is_open = |own: &&Option<char>| own.is_none();
    let rest = if own.iter().filter(is_open).count() == 1 {
        without(text, own.iter().flatten())
    } else {
        String::new()
    };
    let texts = own.into_iter();
    texts
        .map(|own| own.map_or_else(|| rest.clone(), String::from))
        .collect()
}

/// What is left of a text without these characters, each of which can also be a part of one
fn without<'c>(text: &str, characters: impl Iterator<Item = &'c char>) -> String {
    let mut rest: Vec<char> = text.chars().collect();
    for c in characters {
        if let Some(at) = rest.iter().position(|other| other == c) {
            rest.remove(at);
            continue;
        }
        let whole = rest
            .iter()
            .position(|other| other.nfkd().any(|part| part == *c));
        if let Some(at) = whole {
            let mut parts: Vec<char> = rest[at].nfkd().collect();
            if let Some(part) = parts.iter().position(|part| part == c) {
                parts.remove(part);
            }
            rest.splice(at..=at, parts);
        }
    }
    rest.into_iter().collect()
}

#[cfg(test)]
mod tests;
