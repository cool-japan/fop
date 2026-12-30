//! The fonts of the job for the texts in SVG images
//!
//! The reader of SVG places the glyphs itself and wants the files of the fonts for it.
//! The standard fonts have none here, so it gets one with their widths, whose glyphs are
//! boxes that nobody sees.

use crate::engine::Conversion;
use fop_fonts::{
    FontError, FontKey, FontRequest, GlyphFlags, GlyphId, RunKind, ShapedGlyph, ShapedLine,
    ShapedRun, Slant, Stretch, TextStyle,
};
use fop_types::font_metrics::{StandardFont, StandardGlyph};
use fop_types::{FopError, Length, StopReason};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

/// How a font was asked for
#[derive(Debug, PartialEq)]
pub(crate) struct FontUse {
    pub style: TextStyle,
    pub families: String,
    pub is_slanted: bool,
}

/// Finds the fonts for one image
pub(super) struct Fonts<'a> {
    conversion: &'a Conversion,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// The keys of the reader are the numbers here.
    keys: Vec<(FontKey, Arc<FontUse>)>,
    /// The files for the reader. A font can have several numbers.
    files: HashMap<FontKey, Arc<[u8]>>,
    /// Why the job has to end
    error: Option<FopError>,
}

impl<'a> Fonts<'a> {
    pub fn new(conversion: &'a Conversion) -> Self {
        Self {
            conversion,
            state: Mutex::default(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn find(&self, key: usvg::FontKey) -> Option<(FontKey, Arc<FontUse>)> {
        let number = usize::try_from(key.0).ok()?;
        self.state().keys.get(number).cloned()
    }

    /// Keeps the first reason to end the job.
    pub fn stop(&self, reason: StopReason) {
        self.state().error.get_or_insert(reason.into());
    }

    pub fn error(&self) -> Option<FopError> {
        self.state().error.take()
    }

    /// The font of a style, or the one that it has for a character
    fn shape(&self, font: &usvg::Font, character: Option<char>) -> Option<usvg::FontKey> {
        if self.state().error.is_some() {
            return None;
        }
        let used = Arc::new(request(font));
        let services = self.conversion.services();
        let text = character.unwrap_or(' ').to_string();
        let line = match services.fonts.shape_line(services.ctx, &text, &used.style) {
            Ok(line) => line,
            Err(FontError::Stopped(reason)) => {
                self.stop(reason);
                return None;
            }
            // It has been reported.
            Err(_) => return None,
        };
        let run = line.runs.first()?;
        let key = match character {
            None => run.primary,
            Some(_) => {
                let is_there = |glyph: &ShapedGlyph| !glyph.flags.contains(GlyphFlags::MISSING);
                run.glyphs.iter().all(is_there).then_some(run.font)?
            }
        };
        let mut state = self.state();
        // Two styles can have the same file, but look different: one of them is bold or
        // slanted only because the painter makes it so.
        let is_same = |(known, of): &(FontKey, Arc<FontUse>)| *known == key && *of == used;
        let known = state.keys.iter().position(is_same);
        let number = known.unwrap_or_else(|| {
            state.keys.push((key, used));
            state.keys.len() - 1
        });
        Some(usvg::FontKey(number as u64))
    }
}

pub(super) fn request(font: &usvg::Font) -> FontUse {
    let families: Vec<String> = font
        .families()
        .iter()
        .map(|family| match family {
            // Quotes keep a name from being a keyword or two names.
            usvg::FontFamily::Named(name) if name.contains('\'') => format!("\"{name}\""),
            usvg::FontFamily::Named(name) => format!("'{name}'"),
            other => other.to_string(),
        })
        .collect();
    let families = families.join(", ");
    let mut wanted = FontRequest::new(&families);
    wanted.weight = font.weight().clamp(1, 1000);
    wanted.slant = match font.style() {
        usvg::FontStyle::Normal => Slant::Normal,
        usvg::FontStyle::Italic => Slant::Italic,
        usvg::FontStyle::Oblique => Slant::Oblique,
    };
    wanted.stretch = match font.stretch() {
        usvg::FontStretch::UltraCondensed => Stretch::UltraCondensed,
        usvg::FontStretch::ExtraCondensed => Stretch::ExtraCondensed,
        usvg::FontStretch::Condensed => Stretch::Condensed,
        usvg::FontStretch::SemiCondensed => Stretch::SemiCondensed,
        usvg::FontStretch::Normal => Stretch::Normal,
        usvg::FontStretch::SemiExpanded => Stretch::SemiExpanded,
        usvg::FontStretch::Expanded => Stretch::Expanded,
        usvg::FontStretch::ExtraExpanded => Stretch::ExtraExpanded,
        usvg::FontStretch::UltraExpanded => Stretch::UltraExpanded,
    };
    let names = font.families().iter().map(|family| match family {
        usvg::FontFamily::Named(name) => name.clone(),
        other => other.to_string(),
    });
    FontUse {
        style: TextStyle::new(wanted, Length::from_pt(12.0)),
        families: names.collect::<Vec<_>>().join(", "),
        is_slanted: font.style() != usvg::FontStyle::Normal,
    }
}

impl usvg::FontResolver for Fonts<'_> {
    fn select_font(&self, font: &usvg::Font) -> Option<usvg::FontKey> {
        self.shape(font, None)
    }

    fn select_fallback(
        &self,
        c: char,
        font: &usvg::Font,
        used: &[usvg::FontKey],
    ) -> Option<usvg::FontKey> {
        self.shape(font, Some(c)).filter(|key| !used.contains(key))
    }

    fn load(&self, key: usvg::FontKey) -> Option<usvg::FontData> {
        match self.find(key)?.0 {
            FontKey::Standard(font) => Some(usvg::FontData::new(standard_file(font), 0)),
            FontKey::Face(id) => {
                let services = self.conversion.services();
                let face = services.fonts.fonts().set().face(id)?;
                let mut state = self.state();
                let file = state.files.entry(FontKey::Face(id));
                let file = file.or_insert_with(|| without_pictures(face.data(), face.index()));
                Some(usvg::FontData::new(Arc::clone(file), face.index()))
            }
        }
    }
}

/// The file without its table `SVG `. The reader would look for the files that a picture in
/// it refers to, which is not allowed to a font.
fn without_pictures(file: &Arc<[u8]>, index: u32) -> Arc<[u8]> {
    let number = |at: usize| {
        let bytes = file.get(at..at + 4)?;
        Some(u32::from_be_bytes(bytes.try_into().ok()?) as usize)
    };
    let find = || {
        let start = if file.starts_with(b"ttcf") {
            number(12 + 4 * index as usize)?
        } else {
            0
        };
        let count = number(start + 4)? >> 16;
        let records = (0..count).map(|record| start + 12 + 16 * record);
        let mut records = records.filter(|at| file.get(*at..at + 4) == Some(b"SVG "));
        records.next()
    };
    let Some(at) = find() else {
        return Arc::clone(file);
    };
    let mut file = file.to_vec();
    file[at..at + 4].copy_from_slice(b"none");
    file.into()
}

/// A file with the widths of a standard font. Its glyphs have the numbers of the codes.
fn standard_file(font: StandardFont) -> Arc<[u8]> {
    static FILES: OnceLock<Mutex<HashMap<StandardFont, Arc<[u8]>>>> = OnceLock::new();
    let files = FILES.get_or_init(Mutex::default);
    let mut files = files.lock().unwrap_or_else(PoisonError::into_inner);
    let file = files.entry(font).or_insert_with(|| make_file(font).into());
    Arc::clone(file)
}

fn make_file(font: StandardFont) -> Vec<u8> {
    const GLYPHS: u16 = 256;
    let bytes = |values: &[i32]| -> Vec<u8> {
        let values = values.iter();
        values
            .flat_map(|value| (*value as i16).to_be_bytes())
            .collect()
    };
    let [left, bottom, right, top] = font.bbox().map(i32::from);
    let (ascent, descent) = (i32::from(font.ascender()), i32::from(font.descender()));
    let widths = font.widths();
    let widest = widths.iter().copied().max().unwrap_or_default();
    let (underline, thickness) = font.underline();
    let (underline, thickness) = (i32::from(underline), i32::from(thickness));
    let height = i32::from(font.x_height());

    let mut head = vec![0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0x5F, 0x0F, 0x3C, 0xF5];
    head.extend(bytes(&[0, 1000]));
    head.extend([0; 16]);
    head.extend(bytes(&[left, bottom, right, top, 0, 8, 2, 1, 0]));
    let mut hhea = bytes(&[1, 0, ascent, descent, 0, i32::from(widest)]);
    hhea.extend(bytes(&[0, 0, i32::from(widest), 1, 0, 0, 0, 0, 0, 0, 0]));
    hhea.extend(GLYPHS.to_be_bytes());
    let mut maxp = vec![0, 1, 0, 0];
    maxp.extend(GLYPHS.to_be_bytes());
    maxp.extend(bytes(&[4, 1, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0]));
    let hmtx: Vec<u8> = (widths.iter())
        .flat_map(|width| bytes(&[i32::from(*width), 0]))
        .collect();

    // A box for each letter, and nothing for a space
    let (mut glyf, mut loca) = (Vec::new(), vec![0; 4]);
    for (code, width) in widths.iter().enumerate() {
        let is_space = matches!(code, 32 | 160) && !font.is_symbolic();
        if *width > 0 && !is_space && code != 32 {
            let side = i32::from(*width);
            glyf.extend(bytes(&[1, 0, 0, side, height, 3, 0]));
            glyf.extend([1; 4]);
            glyf.extend(bytes(&[0, 0, side, 0, 0, height, 0, -height]));
        }
        loca.extend((glyf.len() as u32).to_be_bytes());
    }

    // Format 12, with a group for each character
    let mut groups = Vec::new();
    for c in (' '..='\u{FFFF}').filter(|c| !c.is_control()) {
        if let Some(StandardGlyph::Painted { font: of, code, .. }) = font.own_glyph(c) {
            if of == font && code > 0 {
                let c = u32::from(c);
                groups.extend([c, c, code.into()].map(u32::to_be_bytes).concat());
            }
        }
    }
    let count = (groups.len() / 12) as u32;
    let mut cmap = bytes(&[0, 1, 3, 10, 0, 12, 12, 0]);
    cmap.extend([16 + 12 * count, 0, count].map(u32::to_be_bytes).concat());
    cmap.extend(groups);

    let mut os2 = bytes(&[4, i32::from(widest) / 2, 400, 5, 0]);
    let raise = [650, 600, 0, 75, 650, 600, 0, 350];
    os2.extend(bytes(&raise));
    os2.extend(bytes(&[thickness, height / 2 + thickness / 2, 0]));
    os2.extend([0; 10 + 16 + 4]);
    os2.extend(bytes(&[0x40, 0x20, 0xFFFF]));
    os2.extend(bytes(&[ascent, descent, 0, ascent, -descent]));
    os2.extend([0; 8]);
    os2.extend(bytes(&[height, i32::from(font.cap_height()), 0, 32, 1]));
    let mut post = vec![0, 3, 0, 0, 0, 0, 0, 0];
    // The place in this table is that of the middle of the line.
    post.extend(bytes(&[underline, thickness]));
    post.extend([0; 20]);

    let tables: [(&[u8; 4], Vec<u8>); 9] = [
        (b"OS/2", os2),
        (b"cmap", cmap),
        (b"glyf", glyf),
        (b"head", head),
        (b"hhea", hhea),
        (b"hmtx", hmtx),
        (b"loca", loca),
        (b"maxp", maxp),
        (b"post", post),
    ];
    let mut file = vec![0, 1, 0, 0, 0, 9, 0, 128, 0, 3, 0, 16];
    let mut content = Vec::new();
    for (tag, table) in tables {
        let start = 12 + 9 * 16 + content.len() as u32;
        file.extend(tag);
        let numbers = [0, start, table.len() as u32];
        file.extend(numbers.map(u32::to_be_bytes).concat());
        content.extend(table);
        content.resize(content.len().next_multiple_of(4), 0);
    }
    file.extend(content);
    file
}

/// Glyphs of one font on one straight line
#[derive(Debug, Clone)]
pub(crate) struct Letters {
    pub font: FontKey,
    pub used: Arc<FontUse>,
    pub units_per_em: u16,
    pub text: String,
    pub glyphs: Vec<ShapedGlyph>,
    /// Distances from the first glyph, in units of the image
    pub places: Vec<f64>,
    pub size: f64,
    pub is_backwards: bool,
}

impl Letters {
    /// The line with a font size that is `scale` times as large
    pub fn line(&self, conversion: &Conversion, scale: f64) -> ShapedLine {
        let metrics = conversion.services().fonts.fonts().set().metrics(self.font);
        let run = ShapedRun {
            kind: RunKind::Text,
            font: self.font,
            primary: self.font,
            size: Length::from_pt(self.size * scale),
            units_per_em: self.units_per_em,
            range: 0..u32::try_from(self.text.len()).unwrap_or(u32::MAX),
            level: self.is_backwards.into(),
            span: 0,
            letter_spacing: Length::ZERO,
            word_spacing: Length::ZERO,
            glyphs: self.glyphs.as_slice().into(),
            hyphen: None,
        };
        let places = self.places.iter();
        let places: Vec<Length> = places.map(|x| Length::from_pt(x * scale)).collect();
        ShapedLine::of_glyphs(self.text.as_str().into(), run, &places, &metrics)
    }
}

/// Whether a text is written from right to left
fn is_from_right(text: &str) -> bool {
    text.chars().any(|c| {
        matches!(u32::from(c),
            0x590..=0x8FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF | 0x10800..=0x10FFF
            | 0x1E800..=0x1EFFF)
    })
}

/// A glyph of the reader
#[derive(Debug)]
pub(super) struct Placed<'t> {
    pub glyph: GlyphId,
    pub x: f64,
    /// Upwards, in font units
    pub y: i32,
    pub advance: i32,
    pub text: &'t str,
}

/// The text and the glyphs with their clusters. All of them are written in one direction.
pub(super) fn clusters(placed: &[Placed<'_>]) -> (String, Vec<ShapedGlyph>, bool) {
    let is_backwards = placed.iter().any(|glyph| is_from_right(glyph.text));
    let mut text = String::new();
    let mut glyphs: Vec<ShapedGlyph> = Vec::with_capacity(placed.len());
    // Of several glyphs for the same characters, the last one in the direction of the text
    // has them.
    let mut add = |placed: &Placed<'_>| {
        let missing = if placed.glyph.0 == 0 {
            GlyphFlags::MISSING
        } else {
            GlyphFlags::default()
        };
        glyphs.push(ShapedGlyph {
            glyph: placed.glyph,
            cluster: text.len() as u32,
            x_advance: placed.advance,
            y_advance: 0,
            x_offset: 0,
            y_offset: placed.y,
            flags: missing,
        });
        text.push_str(placed.text);
    };
    if is_backwards {
        placed.iter().rev().for_each(&mut add);
        glyphs.reverse();
    } else {
        placed.iter().for_each(&mut add);
    }
    (text, glyphs, is_backwards)
}

/// Whether a glyph has to be in a run from right to left, or in one from left to right.
/// `None` if it can be in both.
pub(super) fn direction(text: &str) -> Option<bool> {
    let is_strong = text.chars().any(char::is_alphanumeric);
    is_strong.then(|| is_from_right(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The reader finds the characters and the widths of Helvetica (AFM: A is 667 wide).
    #[test]
    fn standard_fonts_have_a_file() {
        for font in [StandardFont::Helvetica, StandardFont::Symbol] {
            let file = usvg::FontData::new(standard_file(font), 0);
            let file: &[u8] = file.as_bytes();
            let font_file = read_fonts::FontRef::new(file).expect("test: a font");
            use read_fonts::TableProvider as _;
            let cmap = font_file.cmap().expect("test: cmap");
            let glyph = |c: char| cmap.map_codepoint(c).map(|glyph| glyph.to_u32());
            let hmtx = font_file.hmtx().expect("test: hmtx");
            let width = |c: char| {
                let glyph = read_fonts::types::GlyphId::new(glyph(c)?);
                hmtx.advance(glyph)
            };
            if font == StandardFont::Helvetica {
                assert_eq!((glyph('A'), width('A')), (Some(65), Some(667)));
                assert_eq!((glyph('é'), width('é')), (Some(0xE9), Some(556)));
                assert_eq!(glyph('α'), None);
            } else {
                assert_eq!((glyph('α'), width('α')), (Some(0x61), Some(631)));
            }
        }
    }

    #[test]
    fn pictures_are_taken_out_of_fonts() {
        let mut file = vec![0, 1, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0];
        for tag in [b"OS/2", b"SVG "] {
            file.extend(tag);
            file.extend([0; 12]);
        }
        let file: Arc<[u8]> = file.into();
        let without = without_pictures(&file, 0);
        assert_eq!(
            (&without[12..16], &without[28..32]),
            (&b"OS/2"[..], &b"none"[..])
        );
        let plain: Arc<[u8]> = file[..28].into();
        assert_eq!(without_pictures(&plain, 0), plain);
        assert_eq!(without_pictures(&Arc::from(*b"ttcf"), 7)[..], b"ttcf"[..]);
    }

    /// Two glyphs for "é" and one for "a"; the first glyph of the two has no text.
    #[test]
    fn glyphs_share_their_text() {
        let placed = |glyph, text| Placed {
            glyph: GlyphId(glyph),
            x: 0.0,
            y: 0,
            advance: 500,
            text,
        };
        let (text, glyphs, is_backwards) =
            clusters(&[placed(1, ""), placed(2, "é"), placed(3, "a")]);
        assert_eq!((text.as_str(), is_backwards), ("éa", false));
        let numbers: Vec<u32> = glyphs.iter().map(|glyph| glyph.cluster).collect();
        assert_eq!(numbers, [0, 0, 2]);
        // From the left: the last letter first
        let (text, glyphs, is_backwards) = clusters(&[placed(1, "ב"), placed(2, "א")]);
        assert_eq!((text.as_str(), is_backwards), ("אב", true));
        let numbers: Vec<u32> = glyphs.iter().map(|glyph| glyph.cluster).collect();
        assert_eq!(numbers, [2, 0]);
    }
}
