//! Fonts that the document brings with it.
//!
//! A font that is not one of the standard ones is written as fonts of type 3
//! (PostScript Language Reference, 5.7): a procedure for each glyph draws its outline.
//! Every printer of level 2 understands them. The names of the glyphs follow the rules
//! of the Adobe Glyph List, so that programs find the text.

use super::encoding::{self, Encoding};
use crate::engine::Conversion;
use crate::paint::{
    has_objects, items, number, outline_of, readable, Drawing, FontProblems, Item, Lines, Segment,
};
use fop_fonts::{
    embedding, postscript_name, Embedding, FontKey, GlyphId, LoadedFace, PlacedGlyph, Restriction,
    ShapedLine,
};
use fop_layout::AreaTree;
use fop_types::font_metrics::StandardFont;
use fop_types::{Length, Result};
use read_fonts::{FontRef, TableProvider};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::{Display, Formatter};
use std::sync::Arc;

/// Codes of one font
const CODES: usize = 256;

/// Longest text that is put into the name of a glyph, in units of UTF-16. A name has at
/// most 127 characters.
const MAX_NAMED: usize = 8;

/// Segments of an outline in one procedure, which can have 65535 elements
const MAX_SEGMENTS: usize = 5000;

/// A font of the page, by which its name is known
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum PsFont {
    Standard(StandardFont, Encoding),
    /// Number of an [`EmbeddedFont`]
    Embedded(usize),
}

/// What shows a glyph
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Code {
    pub font: PsFont,
    pub byte: u8,
    /// Advance in the font as a part of the font size. It is not known for letters of
    /// the standard fonts outside of Windows-1252.
    pub width: Option<f64>,
}

/// Up to 256 glyphs of a font
#[derive(Debug)]
pub(super) struct EmbeddedFont {
    pub name: String,
    /// Whether the licence forbids to leave out a part of the font
    pub is_part_of_whole: bool,
    units_per_em: u16,
    glyphs: Vec<(String, Arc<Drawing>)>,
}

/// The fonts for a document
#[derive(Debug, Default)]
pub(super) struct Fonts {
    pub embedded: Vec<EmbeddedFont>,
    codes: HashMap<(FontKey, GlyphId), Code>,
    /// The outlines that are known; `None` for a damaged glyph, which was reported
    drawings: HashMap<(FontKey, GlyphId), Option<Arc<Drawing>>>,
    problems: FontProblems,
    /// The fonts that must not be embedded, which was reported
    forbidden: HashSet<FontKey>,
    /// Whether it was reported that a text has the character for objects
    has_object: bool,
}

/// The glyphs of a face with their texts, in the order of their numbers
type Wanted = BTreeMap<GlyphId, String>;

/// The glyphs of some lines by their fonts
#[derive(Debug, Default)]
struct Glyphs {
    fonts: BTreeMap<FontKey, Wanted>,
    has_object: bool,
}

impl Glyphs {
    /// Adds those of a line and returns whether one of them is missing.
    fn add(&mut self, line: &ShapedLine, has_objects: bool) -> bool {
        let (mut is_missing, mut is_backwards) = (false, false);
        items(line, has_objects, |item| match item {
            Item::Run { backwards, .. } => is_backwards = backwards,
            Item::Hint(..) => {}
            Item::Object { .. } => self.has_object = true,
            Item::Cluster(glyphs, text) => {
                for (index, glyph) in glyphs.iter().enumerate() {
                    if glyph.missing {
                        is_missing |= extended(glyphs, index, text, is_backwards).is_none();
                    } else if matches!(glyph.font, FontKey::Face(_)) {
                        let wanted = self.fonts.entry(glyph.font).or_default();
                        // The shortest text is that of the plain character.
                        let text = match glyphs {
                            [_] => readable(text),
                            _ => "".into(),
                        };
                        let known = wanted.entry(glyph.glyph).or_default();
                        let is_better = known.is_empty() || text.len() < known.len();
                        if !text.is_empty() && is_better {
                            *known = text.into_owned();
                        }
                    }
                }
            }
        });
        is_missing
    }
}

impl Fonts {
    /// The fonts for all texts of an area tree
    ///
    /// # Errors
    ///
    /// Fails if the job is stopped.
    pub fn collect(lines: &Lines, tree: &AreaTree) -> Result<Self> {
        let services = lines.conversion().services();
        let mut fonts = Self::default();
        let mut wanted = Glyphs::default();
        for (_, area, line) in lines.iter(tree) {
            services.ctx.checkpoint()?;
            let is_missing = wanted.add(line, has_objects(area));
            fonts.problems.check_text(services, area, is_missing)?;
        }
        fonts.add(lines.conversion(), wanted, "")?;
        Ok(fonts)
    }

    /// Replaces the fonts of the document by those for the lines of one page. `page` becomes
    /// a part of their names, because each page has other glyphs of a font.
    ///
    /// # Errors
    ///
    /// Fails if the job is stopped.
    pub fn collect_page<'l>(
        &mut self,
        conversion: &Conversion,
        lines: impl Iterator<Item = &'l ShapedLine>,
        page: usize,
    ) -> Result<()> {
        self.embedded.clear();
        self.codes.clear();
        let mut wanted = Glyphs::default();
        for line in lines {
            wanted.add(line, true);
        }
        self.add(conversion, wanted, &format!("Page{page}-"))
    }

    /// Adds what more lines of the page need.
    ///
    /// # Errors
    ///
    /// Fails if the job is stopped.
    pub fn collect_more(
        &mut self,
        conversion: &Conversion,
        lines: &[ShapedLine],
        page: usize,
    ) -> Result<()> {
        let mut wanted = Glyphs::default();
        for line in lines {
            wanted.add(line, true);
        }
        for (key, glyphs) in &mut wanted.fonts {
            glyphs.retain(|glyph, _| !self.codes.contains_key(&(*key, *glyph)));
        }
        wanted.fonts.retain(|_, glyphs| !glyphs.is_empty());
        self.add(conversion, wanted, &format!("Page{page}-"))
    }

    fn add(&mut self, conversion: &Conversion, wanted: Glyphs, prefix: &str) -> Result<()> {
        if wanted.has_object && !std::mem::replace(&mut self.has_object, true) {
            FontProblems::report_object(conversion.context())?;
        }
        for (key, wanted) in wanted.fonts {
            self.add_face(conversion, key, wanted, prefix)?;
        }
        Ok(())
    }

    fn add_face(
        &mut self,
        conversion: &Conversion,
        key: FontKey,
        mut wanted: Wanted,
        prefix: &str,
    ) -> Result<()> {
        let (ctx, set) = (
            conversion.context(),
            conversion.services().fonts.fonts().set(),
        );
        let FontKey::Face(id) = key else {
            return Ok(());
        };
        let (Some(face), Some(record)) = (set.face(id), set.record(id)) else {
            // The file is gone, which the session has reported.
            return Ok(());
        };
        let name = postscript_name(&face);
        let used: HashSet<GlyphId> = wanted.keys().copied().collect();
        let mut is_part_of_whole = false;
        match embedding(&face) {
            Embedding::Subset => {}
            Embedding::CompleteOnly => {
                is_part_of_whole = true;
                for glyph in 0..glyph_count(&face) {
                    wanted.entry(GlyphId(glyph)).or_default();
                }
            }
            Embedding::Forbidden(restriction) => {
                let reason = match restriction {
                    Restriction::License => "forbids embedding",
                    Restriction::BitmapsOnly => "allows embedding of bitmaps only",
                };
                let reason = format!("the licence of the font {reason} (fsType in the table OS/2)");
                if self.forbidden.insert(key) {
                    FontProblems::report_font(ctx, record, &name, &reason, true)?;
                }
                return Ok(());
            }
        }
        let units_per_em = face.units_per_em().max(1);
        let mut glyphs = Vec::new();
        let mut names = HashSet::new();
        for (glyph, text) in wanted {
            ctx.checkpoint()?;
            let known = self.drawings.get(&(key, glyph));
            let drawing = match known {
                Some(drawing) => drawing.clone(),
                None => {
                    let drawing = match outline_of(&face, glyph, &text) {
                        Ok(drawing) => Some(Arc::new(drawing)),
                        Err(reason) if used.contains(&glyph) => {
                            let glyph = (key, glyph);
                            (self.problems).report_glyph(ctx, &name, glyph, &text, &reason)?;
                            None
                        }
                        Err(_) => None,
                    };
                    self.drawings.insert((key, glyph), drawing.clone());
                    drawing
                }
            };
            if let Some(drawing) = drawing {
                glyphs.push((glyph, (glyph_name(glyph, &text, &mut names), drawing)));
            }
        }
        while !glyphs.is_empty() {
            let rest = glyphs.split_off(glyphs.len().min(CODES));
            let font = PsFont::Embedded(self.embedded.len());
            let mut content = Vec::with_capacity(glyphs.len());
            for (byte, (glyph, (name, drawing))) in (0..=u8::MAX).zip(glyphs) {
                let width = Some(drawing.advance / f64::from(units_per_em));
                self.codes.insert((key, glyph), Code { font, byte, width });
                content.push((name, drawing));
            }
            self.embedded.push(EmbeddedFont {
                // Two faces can have the same name.
                name: format!("{name}-{prefix}Fop{}", self.embedded.len() + 1),
                is_part_of_whole,
                units_per_em,
                glyphs: content,
            });
            glyphs = rest;
        }
        Ok(())
    }

    /// The code for a glyph of a cluster; `None` if a mark is painted in its place
    pub fn code(
        &self,
        glyphs: &[PlacedGlyph<'_>],
        index: usize,
        text: &str,
        backwards: bool,
    ) -> Option<Code> {
        let glyph = glyphs.get(index)?;
        if glyph.missing {
            return extended(glyphs, index, text, backwards);
        }
        match glyph.font {
            FontKey::Standard(font) => {
                let encoding = if font.is_symbolic() {
                    Encoding::BuiltIn
                } else {
                    Encoding::WinAnsi
                };
                // Its glyphs are numbered by the codes, which have one byte.
                let byte = glyph.glyph.0.to_be_bytes()[1];
                let width = f64::from(font.widths()[usize::from(byte)]) / 1000.0;
                Some(Code {
                    font: PsFont::Standard(font, encoding),
                    byte,
                    width: Some(width),
                })
            }
            FontKey::Face(_) => self.codes.get(&(glyph.font, glyph.glyph)).copied(),
        }
    }
}

/// The standard fonts have letters that the layout does not know the widths of, and
/// counts as missing.
fn extended(glyphs: &[PlacedGlyph<'_>], index: usize, text: &str, backwards: bool) -> Option<Code> {
    let glyph = glyphs.get(index)?;
    let FontKey::Standard(font) = glyph.font else {
        return None;
    };
    // One glyph for each character
    if text.chars().count() != glyphs.len() {
        return None;
    }
    let index = if backwards {
        glyphs.len() - 1 - index
    } else {
        index
    };
    let font = if font.is_symbolic() {
        StandardFont::Helvetica
    } else {
        font
    };
    Some(Code {
        font: PsFont::Standard(font, Encoding::Extended),
        byte: encoding::extended_code(text.chars().nth(index)?)?,
        width: None,
    })
}

fn glyph_count(face: &LoadedFace) -> u16 {
    let tables = FontRef::from_index(face.data(), face.index());
    let maxp = tables.and_then(|tables| tables.maxp());
    maxp.map_or(0, |maxp| maxp.num_glyphs())
}

/// The name for a glyph: `uni` and the text in UTF-16. What follows a full stop does not
/// count, so it tells glyphs with the same text apart (Adobe Glyph List Specification,
/// section 2).
fn glyph_name(glyph: GlyphId, text: &str, names: &mut HashSet<String>) -> String {
    let units: Vec<u16> = text.encode_utf16().collect();
    let name = if glyph == GlyphId(0) {
        ".notdef".to_string()
    } else if units.is_empty() || units.len() > MAX_NAMED {
        format!("g{}", glyph.0)
    } else if let (Some(c), None) = (text.chars().next(), text.chars().nth(1)) {
        // Surrogates are not allowed after "uni".
        match u32::from(c) {
            code @ 0..=0xFFFF => format!("uni{code:04X}"),
            code => format!("u{code:X}"),
        }
    } else if text.chars().all(|c| u32::from(c) <= 0xFFFF) {
        let codes = units.iter().map(|unit| format!("{unit:04X}"));
        format!("uni{}", codes.collect::<String>())
    } else {
        let codes = text.chars().map(|c| format!("u{:04X}", u32::from(c)));
        codes.collect::<Vec<_>>().join("_")
    };
    if names.insert(name.clone()) {
        return name;
    }
    format!("{name}.g{}", glyph.0)
}

/// The definition of the font
impl Display for EmbeddedFont {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        let boxes = self.glyphs.iter().map(|(_, drawing)| drawing.bounds());
        let bounds = boxes.reduce(|a, b| {
            [
                a[0].min(b[0]),
                a[1].min(b[1]),
                a[2].max(b[2]),
                a[3].max(b[3]),
            ]
        });
        let bounds = outwards(bounds.unwrap_or_default());
        writeln!(f, "/{} {} [{bounds}] [", self.name, self.units_per_em)?;
        for (name, _) in &self.glyphs {
            writeln!(f, "/{name}")?;
        }
        writeln!(f, "{} {{ /.notdef }} repeat ]", CODES - self.glyphs.len())?;
        writeln!(f, "{} dict begin", self.glyphs.len() + 1)?;
        if !self.glyphs.iter().any(|(name, _)| name == ".notdef") {
            writeln!(f, "/.notdef {{ 0 0 0 0 0 CD }} def")?;
        }
        for (name, drawing) in &self.glyphs {
            write_glyph(f, name, drawing)?;
        }
        writeln!(f, "currentdict end T3")
    }
}

/// Whole numbers around a box
fn outwards([left, bottom, right, top]: [f64; 4]) -> String {
    let [left, bottom] = [left, bottom].map(|side| number(side.floor()));
    let [right, top] = [right, top].map(|side| number(side.ceil()));
    format!("{left} {bottom} {right} {top}")
}

fn write_glyph(f: &mut Formatter<'_>, name: &str, drawing: &Drawing) -> std::fmt::Result {
    let bounds = outwards(drawing.bounds());
    writeln!(f, "/{name} {{ {} {bounds} CD", number(drawing.advance))?;
    let is_long = drawing.segments.len() > MAX_SEGMENTS;
    for part in drawing.segments.chunks(MAX_SEGMENTS) {
        if is_long {
            writeln!(f, "{{")?;
        }
        for segment in part {
            let point = |(x, y): (f64, f64)| format!("{} {}", number(x), number(y));
            match *segment {
                Segment::Move(p) => writeln!(f, "{} M", point(p))?,
                Segment::Line(p) => writeln!(f, "{} L", point(p))?,
                Segment::Curve(a, b, p) => {
                    writeln!(f, "{} {} {} C", point(a), point(b), point(p))?;
                }
                Segment::Close => writeln!(f, "CP")?,
            }
        }
        if is_long {
            writeln!(f, "}} exec")?;
        }
    }
    writeln!(f, "fill }} def")
}

/// The places of a text in one font at one height
#[derive(Debug)]
pub(super) struct Shown {
    pub font: PsFont,
    pub size: Length,
    /// Start of each glyph, with a last one that is the end of the text
    pub places: Vec<f64>,
    pub y: f64,
    pub bytes: Vec<u8>,
    /// Advances of the font in points; `None` for one glyph that has to be fitted
    pub widths: Option<Vec<f64>>,
}

impl Shown {
    /// The distances between the glyphs, unless they are those of the font
    pub fn distances(&self) -> Option<Vec<f64>> {
        // Layout rounds each place to a thousandth of a point.
        const TOLERANCE: f64 = 0.0011;
        let start = self.places.first()?;
        let mut pen = *start;
        let is_natural = self.widths.as_ref().is_some_and(|widths| {
            self.places.iter().zip(widths).all(|(place, width)| {
                let is_near = (pen - place).abs() <= TOLERANCE;
                pen += width;
                is_near
            })
        });
        let distance = |pair: &[f64]| pair[1] - pair[0];
        (!is_natural).then(|| self.places.windows(2).map(distance).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Adobe Glyph List Specification, section 2
    #[test]
    fn names_of_glyphs_tell_the_text() {
        let mut names = HashSet::new();
        for (glyph, text, expected) in [
            (0, "", ".notdef"),
            (3, "A", "uni0041"),
            (4, "\u{65e5}", "uni65E5"),
            (5, "fi", "uni00660069"),
            (6, "\u{20bb7}", "u20BB7"),
            (7, "\u{20bb7}a", "u20BB7_u0061"),
            (8, "A", "uni0041.g8"),
            (9, "", "g9"),
            (10, "abcdefghi", "g10"),
        ] {
            assert_eq!(glyph_name(GlyphId(glyph), text, &mut names), expected);
        }
    }

    #[test]
    fn places_of_the_font_are_not_repeated() {
        let mut shown = Shown {
            font: PsFont::Embedded(0),
            size: Length::from_pt(10.0),
            places: vec![5.0, 10.0, 17.0],
            y: 0.0,
            bytes: vec![1, 2],
            widths: Some(vec![5.0, 7.0]),
        };
        assert_eq!(shown.distances(), None);
        shown.places = vec![5.0, 10.25, 17.25];
        assert_eq!(shown.distances(), Some(vec![5.25, 7.0]));
        shown.widths = None;
        assert!(shown.distances().is_some());
    }

    #[test]
    fn long_outlines_are_divided() {
        let line = Segment::Line((1.0, 2.0));
        let font = EmbeddedFont {
            name: "Test".to_string(),
            is_part_of_whole: false,
            units_per_em: 1000,
            glyphs: vec![(
                "uni0041".to_string(),
                Arc::new(Drawing {
                    segments: vec![line; MAX_SEGMENTS + 1],
                    advance: 500.0,
                }),
            )],
        };
        let program = font.to_string();
        assert_eq!(program.matches("} exec\n").count(), 2);
        assert_eq!(program.matches("1 2 L\n").count(), MAX_SEGMENTS + 1);
        assert!(program.contains("255 { /.notdef } repeat ]"));
        assert_eq!(program.matches('{').count(), program.matches('}').count());
    }
}
