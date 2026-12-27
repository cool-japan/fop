//! Selection of the font for every character of a document.

use super::text::is_dot_leader;
use crate::pdf::document::PdfDocument;
use crate::pdf::font_config::{FontConfig, FontFace};
use fop_layout::area::{FontStyle, TraitSet};
use fop_layout::AreaTree;
use fop_types::font_metrics::{font_families, is_bold, is_invisible, StandardFont, StandardGlyph};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;

/// The font properties that select a face.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct StyleKey {
    families: Option<String>,
    weight: Option<u16>,
    slanted: bool,
}

impl StyleKey {
    fn of(traits: &TraitSet) -> Self {
        Self {
            families: traits.font_family.clone(),
            weight: traits.font_weight,
            slanted: matches!(
                traits.font_style,
                Some(FontStyle::Italic | FontStyle::Oblique)
            ),
        }
    }
}

/// What is painted for a character.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::pdf) enum Mark {
    Glyph {
        /// Number of the font resource `/F{font}`
        font: usize,
        /// Whether codes have two bytes
        composite: bool,
        code: u16,
        /// Advance in thousandths of the font size
        width: u16,
    },
    /// Nothing is visible, and the character takes no space.
    Nothing,
    /// No font has the character; a box stands in for it.
    Missing { width: u16 },
}

/// The fonts of a text with certain font properties.
#[derive(Debug, Clone)]
pub(in crate::pdf) struct StyledFont {
    marks: HashMap<char, Mark>,
    /// Metrics of the primary font in thousandths of the font size
    pub(in crate::pdf) ascent: i32,
    pub(in crate::pdf) descent: i32,
    /// Centre and thickness of the underline
    pub(in crate::pdf) underline: (i32, i32),
    /// Position of a line through the text
    pub(in crate::pdf) strikeout: i32,
}

impl StyledFont {
    /// What is painted for `c`, which must be in an area that was collected.
    pub(in crate::pdf) fn mark(&self, c: char) -> Mark {
        self.marks.get(&c).copied().unwrap_or(Mark::Nothing)
    }
}

/// The fonts of all texts of a document by their font properties.
///
/// Fonts are added to the document while texts are collected, so this happens
/// before the pages are painted. Then the collection can be shared by threads.
#[derive(Debug, Default)]
pub struct TextFonts {
    styles: HashMap<StyleKey, StyledFont>,
    /// Index in the document of every configured face that was tried, `None` if
    /// it cannot be used
    loaded: HashMap<(PathBuf, u32), Option<usize>>,
    /// Characters that no font has; each is reported once
    absent: BTreeSet<char>,
    /// Lists of families of which none is available; each is reported once
    unknown: BTreeSet<String>,
}

/// A font in which characters are looked up.
#[derive(Debug, Clone, Copy)]
enum Candidate {
    /// Only the characters that the standard font has itself
    Standard(StandardFont),
    /// With the substitutes from other standard fonts
    StandardWithFallback(StandardFont),
    /// The font with this index in the document
    Embedded(usize),
}

impl TextFonts {
    /// Select fonts for the texts of `area_tree` and add those that are not yet
    /// there to `doc`.
    pub(in crate::pdf) fn collect(
        &mut self,
        config: &FontConfig,
        area_tree: &AreaTree,
        doc: &mut PdfDocument,
    ) {
        let mut texts: BTreeMap<StyleKey, BTreeSet<char>> = BTreeMap::new();
        for (_, node) in area_tree.iter() {
            if let Some(text) = node.area.text_content() {
                let traits = &node.area.traits;
                // A leader can have very many dots, but they are all the same.
                let count = if is_dot_leader(traits) { 1 } else { usize::MAX };
                texts
                    .entry(StyleKey::of(traits))
                    .or_default()
                    .extend(text.chars().take(count));
            }
        }
        let mut new = String::new();
        for (key, chars) in texts {
            let missing = self.select(config, doc, key, chars);
            new.extend(missing.into_iter().filter(|&c| self.absent.insert(c)));
        }
        if !new.is_empty() {
            log::warn!(
                "no available font has the characters {new:?}; boxes are printed in their \
                 place. Configure a font that has them"
            );
        }
    }

    /// The fonts of a text with `traits`.
    pub(in crate::pdf) fn get(&self, traits: &TraitSet) -> Option<&StyledFont> {
        self.styles.get(&StyleKey::of(traits))
    }

    /// Select a font for each of `chars` and return the characters that no font
    /// has.
    fn select(
        &mut self,
        config: &FontConfig,
        doc: &mut PdfDocument,
        key: StyleKey,
        mut chars: BTreeSet<char>,
    ) -> BTreeSet<char> {
        let weight = key.weight.unwrap_or(400);
        let families = key.families.as_deref();
        let last_resort = StandardFont::resolve(families, key.weight, key.slanted);
        let mut styled = self.styles.remove(&key);
        let mut is_available = families.is_none() || styled.is_some();
        if let Some(styled) = &styled {
            chars.retain(|c| !styled.marks.contains_key(c));
        }
        let mut marks: HashMap<char, Mark> = HashMap::new();
        chars.retain(|&c| {
            if is_invisible(c) {
                marks.insert(c, Mark::Nothing);
            }
            !is_invisible(c)
        });

        // The first usable font is the primary one. Its metrics count even if it has
        // none of the characters (XSL-FO 1.1, 7.9.1).
        for name in font_families(families.unwrap_or_default()) {
            if chars.is_empty() && styled.is_some() {
                break;
            }
            let configured = config
                .find_face(name, weight, key.slanted)
                .and_then(|face| self.embed(doc, face));
            let candidate = configured.map(Candidate::Embedded).or_else(|| {
                StandardFont::named(name, is_bold(weight), key.slanted).map(Candidate::Standard)
            });
            if let Some(candidate) = candidate {
                is_available = true;
                styled.get_or_insert_with(|| StyledFont::new(doc, candidate));
                look_up(doc, candidate, &mut chars, &mut marks);
            }
        }
        if let Some(families) = families.filter(|_| !is_available) {
            if self.unknown.insert(families.to_string()) {
                log::warn!(
                    "the font {families} is not available; {} is used instead",
                    last_resort.name()
                );
            }
        }
        let candidate = Candidate::StandardWithFallback(last_resort);
        let mut styled = styled.unwrap_or_else(|| StyledFont::new(doc, candidate));
        look_up(doc, candidate, &mut chars, &mut marks);
        // What no font had for another text need not be searched for again.
        let mut wanted: BTreeSet<char> = chars.difference(&self.absent).copied().collect();
        if !wanted.is_empty() {
            for (face, covered) in config.faces_with(&wanted, weight, key.slanted) {
                // A better font may have had all of these characters.
                if covered.is_disjoint(&wanted) {
                    continue;
                }
                if let Some(index) = self.embed(doc, &face) {
                    look_up(doc, Candidate::Embedded(index), &mut wanted, &mut marks);
                }
                if wanted.is_empty() {
                    break;
                }
            }
            chars.retain(|c| !marks.contains_key(c));
        }
        for &c in &chars {
            let width = last_resort.glyph(c).width();
            marks.insert(c, Mark::Missing { width });
        }
        styled.marks.extend(marks);
        self.styles.insert(key, styled);
        chars
    }

    /// The index in the document of a configured face, which is embedded on its
    /// first use, or `None` if that is not possible.
    fn embed(&mut self, doc: &mut PdfDocument, face: &FontFace) -> Option<usize> {
        let key = (face.path.clone(), face.index);
        *self.loaded.entry(key).or_insert_with(|| {
            let result = std::fs::read(&face.path)
                .map_err(|e| format!("cannot read {}: {e}", face.path.display()))
                .and_then(|data| {
                    doc.font_manager
                        .embed_font_face(data, face.index)
                        .map_err(|e| format!("{}: {e}", face.path.display()))
                });
            result
                .map_err(|e| log::warn!("{e}; another font is used"))
                .ok()
        })
    }
}

impl StyledFont {
    fn new(doc: &PdfDocument, candidate: Candidate) -> Self {
        let mut styled = Self {
            marks: HashMap::new(),
            ascent: 0,
            descent: 0,
            underline: (-100, 50),
            strikeout: 250,
        };
        match candidate {
            Candidate::Standard(font) | Candidate::StandardWithFallback(font) => {
                let (position, thickness) = font.underline();
                styled.ascent = i32::from(font.ascender());
                styled.descent = i32::from(font.descender());
                styled.underline = (i32::from(position), i32::from(thickness));
                styled.strikeout = i32::from(font.x_height()) / 2;
            }
            Candidate::Embedded(index) => {
                if let Some(font) = doc.font_manager.get_font(index) {
                    (styled.ascent, styled.descent) = font.vertical_extent();
                    styled.underline = font.underline();
                    styled.strikeout = font.strikeout();
                }
            }
        }
        styled
    }
}

/// Move the characters that the candidate has from `chars` to `marks`.
fn look_up(
    doc: &mut PdfDocument,
    candidate: Candidate,
    chars: &mut BTreeSet<char>,
    marks: &mut HashMap<char, Mark>,
) {
    match candidate {
        Candidate::Standard(font) => chars.retain(|&c| {
            let glyph = font.own_glyph(c);
            let mark = glyph.and_then(|glyph| standard_mark(doc, c, glyph));
            marks.extend(mark.map(|mark| (c, mark)));
            mark.is_none()
        }),
        Candidate::StandardWithFallback(font) => chars.retain(|&c| {
            let mark = standard_mark(doc, c, font.glyph(c));
            marks.extend(mark.map(|mark| (c, mark)));
            mark.is_none()
        }),
        Candidate::Embedded(index) => {
            let wanted: Vec<char> = chars.iter().copied().collect();
            // Tabs and line feeds that are left in a text are spaces.
            let glyphs = doc.font_manager.use_chars(
                index,
                wanted.iter().map(|&c| if c.is_control() { ' ' } else { c }),
            );
            for (c, glyph) in wanted.into_iter().zip(glyphs) {
                if let Some(glyph) = glyph {
                    chars.remove(&c);
                    marks.insert(
                        c,
                        Mark::Glyph {
                            font: index + 2,
                            composite: true,
                            code: glyph.code,
                            width: glyph.width,
                        },
                    );
                }
            }
        }
    }
}

/// The mark for a glyph of a standard font, which is added to the document.
fn standard_mark(doc: &mut PdfDocument, c: char, glyph: StandardGlyph) -> Option<Mark> {
    match glyph {
        StandardGlyph::Painted { font, code, width } => {
            let resource = if font == StandardFont::Helvetica {
                1
            } else {
                let index = doc.font_manager.standard_font(font);
                if font.is_symbolic() {
                    // The document has to say which characters the codes mean.
                    doc.font_manager.use_chars(index, std::iter::once(c));
                }
                index + 2
            };
            Some(Mark::Glyph {
                font: resource,
                composite: false,
                code: u16::from(code),
                width,
            })
        }
        StandardGlyph::Nothing => Some(Mark::Nothing),
        StandardGlyph::Missing { .. } => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fop_layout::Area;
    use fop_types::{Length, Rect};

    fn tree(texts: &[(&str, &str, Option<u16>)]) -> AreaTree {
        let mut tree = AreaTree::new();
        for &(text, family, weight) in texts {
            let rect = Rect::new(Length::ZERO, Length::ZERO, Length::ZERO, Length::ZERO);
            tree.add_area(Area::text(rect, text.to_string()).with_traits(TraitSet {
                font_family: Some(family.to_string()),
                font_weight: weight,
                ..TraitSet::default()
            }));
        }
        tree
    }

    fn fonts_for(texts: &[(&str, &str, Option<u16>)]) -> (TextFonts, PdfDocument) {
        let mut doc = PdfDocument::new();
        let mut fonts = TextFonts::default();
        fonts.collect(&FontConfig::new(), &tree(texts), &mut doc);
        (fonts, doc)
    }

    fn names(doc: &PdfDocument) -> Vec<&str> {
        let fonts = doc.font_manager.fonts();
        fonts.iter().map(|font| font.font_name.as_str()).collect()
    }

    #[test]
    fn helvetica_needs_no_font_of_its_own() {
        let (_, doc) = fonts_for(&[("abc", "sans-serif", None)]);
        assert!(names(&doc).is_empty());
        let (_, doc) = fonts_for(&[("abc", "serif", Some(700)), ("d", "Courier", None)]);
        assert_eq!(names(&doc), ["Courier", "Times-Bold"]);
        assert!(!doc.font_manager.has_font_streams());
    }

    /// XSL-FO 1.1, 7.9.2: the families are tried in order for each character.
    #[test]
    fn each_character_takes_the_first_family_that_has_it() {
        let (fonts, doc) = fonts_for(&[("aα✓", "Unknown, Courier, Symbol", None)]);
        assert_eq!(names(&doc), ["Courier", "Symbol", "ZapfDingbats"]);
        let traits = TraitSet {
            font_family: Some("Unknown, Courier, Symbol".to_string()),
            ..TraitSet::default()
        };
        let styled = fonts.get(&traits).expect("test: collected style");
        let font_of = |c| match styled.mark(c) {
            Mark::Glyph { font, .. } => font,
            other => panic!("{c:?} is {other:?}"),
        };
        assert_eq!(['a', 'α', '✓'].map(font_of), [2, 3, 4]);
        assert_eq!((styled.ascent, styled.descent), (629, -157));
    }

    /// Only the fonts that contribute a glyph are embedded, although others have
    /// the same characters and one character is in none of them.
    #[test]
    fn fallback_fonts_are_embedded_only_if_they_are_needed() {
        let mut config = FontConfig::new();
        for style in ["", "-Bold"] {
            let path = format!("/usr/share/fonts/truetype/dejavu/DejaVuSans{style}.ttf");
            config
                .add_font_file(std::path::Path::new(&path))
                .expect("DejaVu Sans is needed; install fonts-dejavu-core");
        }
        let mut doc = PdfDocument::new();
        let mut fonts = TextFonts::default();
        fonts.collect(
            &config,
            &tree(&[("Ж\u{E000}", "Helvetica", None)]),
            &mut doc,
        );
        assert_eq!(names(&doc), ["DejaVuSans"]);
        assert_eq!(fonts.absent, BTreeSet::from(['\u{E000}']));
    }

    /// The family that is asked for is not replaced silently; each list is
    /// reported once, and only if nothing in it is available.
    #[test]
    fn unavailable_families_are_noted() {
        let (fonts, _) = fonts_for(&[
            ("a", "Lato", None),
            ("b", "Lato", Some(700)),
            ("c", "Lato, serif", None),
            ("d", "Arial", None),
        ]);
        assert_eq!(fonts.unknown, BTreeSet::from(["Lato".to_string()]));
    }

    #[test]
    fn characters_without_a_glyph_are_marked_and_invisible_ones_are_not() {
        let (fonts, _) = fonts_for(&[("字\u{200B}Ж", "serif", None)]);
        let traits = TraitSet {
            font_family: Some("serif".to_string()),
            ..TraitSet::default()
        };
        let styled = fonts.get(&traits).expect("test: collected style");
        assert_eq!(styled.mark('字'), Mark::Missing { width: 1000 });
        assert_eq!(styled.mark('Ж'), Mark::Missing { width: 500 });
        assert_eq!(styled.mark('\u{200B}'), Mark::Nothing);
        assert_eq!(fonts.absent.iter().collect::<String>(), "Ж字");
    }
}
