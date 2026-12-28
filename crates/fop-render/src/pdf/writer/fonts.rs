//! The glyphs of a document, and the codes that show them.
//!
//! Layout has chosen the fonts and placed the glyphs. What is left is to put the
//! glyphs into the document and to see to it that their text can be read back.

use crate::engine::Conversion;
use crate::pdf::document::PdfDocument;
use crate::pdf::font::Glyph;
use fop_context::{Event, Severity};
use fop_fonts::{
    events, postscript_name, EmbedError, FontKey, FontMetrics, FontSet, GlyphId, PlacedGlyph,
    RunKind, ShapedLine, TextStyle,
};
use fop_layout::area::Area;
use fop_layout::{area_line, text_style, AreaId, AreaTree};
use fop_types::font_metrics::{is_invisible, win_ansi_code, StandardFont};
use fop_types::{FopError, Length, Result};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

/// Stands for an image or the like in the text of a paragraph. In the text of a user
/// it is a character without any appearance.
const OBJECT: char = '\u{FFFC}';

/// So many damaged glyphs of a font are reported one by one, as with missing ones.
const MAX_REPORTED: usize = 20;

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
    /// The space of `/F1`, which every document has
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
pub struct TextFonts {
    /// `None` for a glyph that cannot be in a document
    codes: HashMap<(FontKey, GlyphId), Option<Code>>,
    /// Invisible glyphs that carry the text of a mark
    placeholders: HashMap<FontKey, Code>,
    /// Sizes of the fonts that set the baseline
    metrics: HashMap<FontKey, FontMetrics>,
    /// How many damaged glyphs of a font were found
    damaged: HashMap<FontKey, usize>,
    /// The lines of areas that came with a string
    lines: HashMap<AreaId, Arc<ShapedLine>>,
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

/// A part of a line that has a text of its own
pub(super) enum Item<'a> {
    /// The beginning of a run
    Run {
        /// The room that most of its glyphs have after them
        room: Length,
        /// Whether it is read from right to left
        backwards: bool,
    },
    /// Glyphs that belong together. Their places count from the start of the line.
    Cluster(&'a [PlacedGlyph<'a>], &'a str),
    /// The character for an object in the text of the user, with its place and a font
    /// that is near it
    Object {
        x: Length,
        font: FontKey,
        size: Length,
    },
}

/// Calls `each` for the visible parts of a line from left to right.
pub(super) fn items(line: &ShapedLine, area: &Area, mut each: impl FnMut(Item<'_>)) {
    let text = area.text_content().unwrap_or_default();
    // Layout has taken the ones for images out of it.
    let has_objects = text.contains(OBJECT);
    let texts = line.runs.iter().find(|run| run.kind == RunKind::Text);
    let mut start = Length::ZERO;
    for (number, run) in line.runs.iter().enumerate() {
        if run.kind == RunKind::Object {
            if has_objects {
                let font = texts.map_or(run.primary, |run| run.font);
                each(Item::Object {
                    x: start,
                    font,
                    size: run.size,
                });
            }
            continue;
        }
        let part = line.part(number..number + 1);
        let mut glyphs: Vec<PlacedGlyph<'_>> = part.positions().collect();
        for glyph in &mut glyphs {
            glyph.x += start;
        }
        each(Item::Run {
            room: usual_room(&glyphs),
            backwards: run.level % 2 == 1,
        });
        for cluster in glyphs.chunk_by(|_, next| !next.first_of_cluster) {
            let Some(first) = cluster.first() else {
                continue;
            };
            let text = first.cluster_text;
            // A soft hyphen stands here for the hyphen at the end of the line.
            let is_hyphen = run.range.is_empty();
            let is_hint = !is_hyphen && text.chars().all(is_invisible);
            if !is_hint || cluster.iter().any(|glyph| glyph.missing) {
                each(Item::Cluster(cluster, text));
            }
        }
        start += line.run_width(number);
    }
}

/// The room after most glyphs of a run: that of letter-spacing, of the dots of a
/// leader, or of justified ideographs. Spaces have another one. It is zero if no value
/// has the majority, as with kerning.
fn usual_room(glyphs: &[PlacedGlyph<'_>]) -> Length {
    let mut counts: BTreeMap<i64, usize> = BTreeMap::new();
    let is_space = |glyph: &PlacedGlyph<'_>| glyph.cluster_text.chars().all(char::is_whitespace);
    for pair in glyphs.windows(2) {
        if pair.iter().any(is_space) {
            continue;
        }
        let room = pair[1].x - pair[0].x - pair[0].advance;
        *counts.entry(room.to_mpt()).or_default() += 1;
    }
    let all: usize = counts.values().sum();
    let most = counts.into_iter().find(|&(_, count)| 2 * count > all);
    most.map_or(Length::ZERO, |(room, _)| Length::from_mpt(room))
}

/// The text of a cluster as a reader should find it: what is left of line ends and
/// tabs after the treatment of white space is a space.
pub(super) fn readable(text: &str) -> String {
    text.replace(['\t', '\n', '\r'], " ")
}

impl TextFonts {
    /// Adds the glyphs for the texts of `area_tree` to `doc`.
    ///
    /// Lines that layout has shaped are taken as they are; `conversion` has to be the
    /// one of the layout then. Every problem with a font is reported once.
    ///
    /// # Errors
    ///
    /// Fails if the job is stopped, or if the lines have fonts that the conversion
    /// does not know.
    pub(in crate::pdf) fn collect(
        &mut self,
        conversion: &Conversion,
        area_tree: &AreaTree,
        doc: &mut PdfDocument,
    ) -> Result<()> {
        let services = conversion.services();
        let set = services.fonts.fonts().set();
        self.lines.clear();
        let mut wanted: BTreeMap<FontKey, Wanted> = BTreeMap::new();
        let mut styles: HashSet<TextStyle> = HashSet::new();
        let mut has_object = false;
        for (id, node) in area_tree.iter() {
            let area = &node.area;
            let Some(line) = area_line(area, services)? else {
                continue;
            };
            services.ctx.checkpoint()?;
            let mut is_missing = false;
            for run in &line.runs {
                let primary = self.metrics.entry(run.primary);
                primary.or_insert_with(|| set.metrics(run.primary));
            }
            items(&line, area, |item| match item {
                Item::Run { .. } => {}
                Item::Cluster(glyphs, text) => {
                    is_missing |= glyphs.iter().any(|glyph| glyph.missing);
                    want(&mut wanted, set, glyphs, text);
                }
                Item::Object { font, .. } => {
                    has_object = true;
                    wanted.entry(font).or_default().needs_placeholder = true;
                }
            });
            // A layout engine without services does not report what its fonts lack.
            // If it had these services, they know that it is reported; so this has to be
            // the same text, in which the same characters belong together.
            let style = text_style(&area.traits, services);
            if let Some(text) = area.text_content().filter(|_| is_missing) {
                services.fonts.shape_line(services.ctx, text, &style)?;
            }
            if !styles.contains(&style) {
                services.fonts.shape_line(services.ctx, " ", &style)?;
                styles.insert(style);
            }
            if area.shaped_line().is_none() {
                self.lines.insert(id, line);
            }
        }
        if has_object {
            let message = "the character U+FFFC (object replacement) of a text has no \
                           appearance; it is in the text of the document only";
            let event = Event::new(events::GLYPH_MISSING, Severity::Warning, message);
            services.ctx.report(event.with_param("subject", "U+FFFC"))?;
        }
        for (key, wanted) in wanted {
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
            return Err(FopError::Font(
                "the areas were laid out with other fonts than those of the renderer; both have \
                 to work with the same conversion"
                    .to_string(),
            ));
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
                let message =
                    format!("{error}; its characters are printed as boxes. The font is {name}");
                let forbidden = matches!(error, EmbedError::Forbidden(_));
                let id = if forbidden {
                    events::EMBEDDING_FORBIDDEN
                } else {
                    events::UNREADABLE
                };
                let family = record
                    .families
                    .first()
                    .map_or(name.as_str(), |family| family);
                // The name comes first, because the faces of a family are problems of
                // their own.
                let event = Event::new(id, Severity::Warning, message)
                    .with_param("subject", name.as_str())
                    .with_param("family", family)
                    .with_param("reason", error.to_string());
                services.ctx.report(event)?;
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
                    let count = self.damaged.entry(key).or_default();
                    *count += 1;
                    if *count == MAX_REPORTED + 1 {
                        let message = format!(
                            "more than {MAX_REPORTED} glyphs of the font {name} cannot be used; \
                             the others are not reported"
                        );
                        let event = Event::new(events::GLYPH_DAMAGED, Severity::Warning, message)
                            .with_param("subject", format!("other glyphs of {name}"));
                        services.ctx.report(event)?;
                    }
                    if *count > MAX_REPORTED {
                        self.codes.insert((key, *glyph), None);
                        continue;
                    }
                    let text = wanted.shown.get(glyph).map_or("", String::as_str);
                    let message = format!(
                        "the glyph for \"{}\" in the font {name} cannot be used, and a box is \
                         printed in its place: {error}",
                        text.escape_debug()
                    );
                    let event = Event::new(events::GLYPH_DAMAGED, Severity::Warning, message)
                        .with_param("subject", format!("glyph {} of {name}", glyph.0))
                        .with_param("character", text)
                        .with_param("reason", error.to_string());
                    services.ctx.report(event)?;
                    None
                }
            };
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

    /// An invisible glyph of the same font, if possible, for the text of a mark
    pub(super) fn placeholder(&self, font: FontKey) -> Code {
        let code = self.placeholders.get(&font).cloned();
        code.unwrap_or_else(Code::space)
    }

    /// The sizes of the first font of the style, on which the baseline depends even
    /// if it has none of the characters (XSL-FO 1.1, 7.9.1)
    pub(super) fn metrics(&self, line: &ShapedLine) -> Option<&FontMetrics> {
        self.metrics.get(&line.runs.first()?.primary)
    }

    /// The line that an area shows
    pub(super) fn line<'a>(&'a self, id: AreaId, area: &'a Area) -> Option<&'a ShapedLine> {
        let own = area.shaped_line();
        own.or_else(|| self.lines.get(&id)).map(|line| &**line)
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

/// Notes the glyphs of a cluster.
fn want(
    wanted: &mut BTreeMap<FontKey, Wanted>,
    set: &FontSet,
    glyphs: &[PlacedGlyph<'_>],
    text: &str,
) {
    for glyph in glyphs {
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
        // The text of the group is stated with it. For readers that do not know that,
        // the glyph of a single character says so itself.
        let face = match glyph.font {
            FontKey::Face(id) => set.face(id),
            FontKey::Standard(_) => None,
        };
        let is_own = |c: &char| {
            face.as_ref()
                .is_some_and(|f| f.glyph(*c) == Some(glyph.glyph))
        };
        let own = shown.chars().find(is_own).map(String::from);
        fonts.add(glyph.glyph, &own.unwrap_or_default(), &shown);
    }
}

/// The character of a code in WinAnsiEncoding
fn win_ansi_char(code: u8) -> Option<char> {
    match code {
        0x20..=0x7E | 0xA0..=0xFF => Some(char::from(code)),
        // From Œ to ™
        0x80..=0x9F => ('\u{152}'..='\u{2122}').find(|&c| win_ansi_code(c) == Some(code)),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
