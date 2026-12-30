//! Text elements.
//!
//! A `<text>` element keeps the text searchable and selectable. Every group of
//! characters that belong together has a place of its own in the attribute `x`, so the
//! letters are where layout has put them, also in a viewer that shows another font.
//!
//! Browsers join the letters of Arabic and similar scripts, and put the parts of an
//! Indian syllable together, only if there are no such places between them. There each
//! word has one place.

use super::{color_attribute, escape_xml, fill, language_attribute};
use crate::paint::{compatible_families, number, readable, Item, TextRun};
use fop_fonts::{FaceRecord, FontKey, FontSet, PlacedGlyph, ShapedRun, Slant, Stretch};
use fop_types::font_metrics::StandardFont;
use fop_types::Length;
use std::fmt::Write;

/// Characters with places, all in one font
struct Span {
    /// Attributes of the font
    font: String,
    /// Other attributes
    more: &'static str,
    letter_spacing: Length,
    /// Whether the characters are one group with one place
    is_group: bool,
    text: String,
    places: Vec<f64>,
}

/// What a run from right to left needs: places are the left edges there, too, and
/// brackets are mirrored whatever is next to them.
const BACKWARDS: &str = r#" direction="rtl" unicode-bidi="bidi-override" text-anchor="end""#;
/// The same for a run from left to right next to one from right to left
const FORWARDS: &str = r#" direction="ltr" unicode-bidi="bidi-override""#;
/// The character for objects in a text has no appearance.
const INVISIBLE: &str = r#" fill="none""#;

/// The element for a line of text. `language` is that of the text if it is another one than that
/// of the document. Viewers choose among the forms of Chinese and Japanese characters by it.
pub(super) fn text_element(run: &TextRun<'_>, set: &FontSet, language: Option<&str>) -> String {
    // The spans of each run with the place of the run in the text
    let mut runs: Vec<(u32, Vec<Span>)> = Vec::new();
    let mut spans = Spans::default();
    let is_mixed = run.line.runs.iter().any(|run| run.level % 2 == 1);
    run.items(|item| match item {
        Item::Run { run: shaped, .. } => {
            runs.extend(spans.take());
            spans = Spans {
                start: shaped.range.start,
                font: font_attributes(run, shaped, set),
                more: match (shaped.level % 2 == 1, is_mixed) {
                    (true, _) => BACKWARDS,
                    (false, true) => FORWARDS,
                    (false, false) => "",
                },
                letter_spacing: shaped.letter_spacing,
                hyphen: hyphen(shaped, set),
                clusters: Vec::new(),
            };
        }
        Item::Cluster(glyphs, text) => {
            // The text has a soft hyphen there, which is invisible in a viewer.
            let text = match spans.hyphen {
                Some(hyphen) => hyphen.to_string(),
                None => readable(text).into_owned(),
            };
            spans.clusters.push(Cluster {
                x: run.x + left_edge(glyphs),
                text,
                is_accent: glyphs.iter().all(|glyph| glyph.advance == Length::ZERO),
            });
        }
        Item::Hint(x, text) if text.chars().any(changes_glyphs) => {
            spans.clusters.push(Cluster {
                x: run.x + x.to_pt(),
                text: text.to_string(),
                // It belongs to the letter before it.
                is_accent: true,
            });
        }
        Item::Hint(..) => {}
        Item::Object { at, x, font, size } => {
            runs.extend(spans.take());
            let object = Span {
                font: family_attributes(run, font, true, set) + &size_attribute(size),
                more: INVISIBLE,
                letter_spacing: Length::ZERO,
                is_group: true,
                text: "\u{FFFC}".to_string(),
                places: vec![run.x + x.to_pt()],
            };
            runs.push((at, vec![object]));
        }
    });
    runs.extend(spans.take());
    // In the order of reading, so that a copy of the text is right
    runs.sort_by_key(|(start, _)| *start);
    let spans: Vec<Span> = runs.into_iter().flat_map(|(_, spans)| spans).collect();
    element(run, &spans, language)
}

fn element(run: &TextRun<'_>, spans: &[Span], language: Option<&str>) -> String {
    let mut out = String::new();
    let whole: String = spans.iter().map(|span| span.text.as_str()).collect();
    if whole.is_empty() {
        return out;
    }
    let color = fill(&run.color);
    let _ = write!(out, r#"<text y="{}"{color}"#, number(run.baseline));
    if let Some(language) = language {
        out.push_str(&language_attribute(language));
    }
    // Kerning is in the places. That of the viewer would come in addition. A group alone has
    // its own `style`, and an element can have only one.
    if !matches!(spans, [span] if is_kerned(span)) {
        out.push_str(r#" style="font-kerning:none""#);
    }
    if whole.starts_with(' ') || whole.ends_with(' ') || whole.contains("  ") {
        // Otherwise the viewer drops these spaces.
        out.push_str(r#" xml:space="preserve""#);
    }
    if let [span] = spans {
        let _ = write!(
            out,
            "{}>{}</text>",
            attributes(span),
            escape_xml(&span.text)
        );
        return out;
    }
    out.push('>');
    for span in spans {
        let _ = write!(
            out,
            "<tspan{}>{}</tspan>",
            attributes(span),
            escape_xml(&span.text)
        );
    }
    out.push_str("</text>");
    out
}

/// Whether the viewer finds the places of the letters itself
fn is_kerned(span: &Span) -> bool {
    span.is_group && span.text.chars().nth(1).is_some()
}

fn attributes(span: &Span) -> String {
    let places: Vec<String> = span.places.iter().map(|&x| number(x)).collect();
    let mut out = format!(r#" x="{}"{}{}"#, places.join(" "), span.font, span.more);
    if is_kerned(span) {
        out.push_str(r#" style="font-kerning:auto""#);
        if span.letter_spacing != Length::ZERO {
            let spacing = number(span.letter_spacing.to_pt());
            let _ = write!(out, r#" letter-spacing="{spacing}""#);
        }
    }
    out
}

/// Characters that layout has put into one place
struct Cluster {
    /// Left edge
    x: f64,
    text: String,
    /// Whether it has no width and is over its neighbour
    is_accent: bool,
}

/// Collects the spans of a run.
#[derive(Default)]
struct Spans {
    start: u32,
    font: String,
    more: &'static str,
    letter_spacing: Length,
    hyphen: Option<char>,
    /// From left to right
    clusters: Vec<Cluster>,
}

impl Spans {
    /// The run in the order of reading, with its place in the text
    fn take(&mut self) -> Option<(u32, Vec<Span>)> {
        let mut clusters = std::mem::take(&mut self.clusters);
        if clusters.is_empty() {
            return None;
        }
        if self.more == BACKWARDS {
            clusters.reverse();
        }
        // A viewer puts an accent on the letter before it, and has no place for it alone.
        clusters.dedup_by(|next, letter| {
            if next.is_accent {
                letter.text.push_str(&next.text);
            }
            next.is_accent
        });
        let mut spans: Vec<Span> = Vec::new();
        // An accent-like character without a letter before it belongs to the next one.
        let is_word = |text: &str| text.chars().any(is_joining) || text.chars().all(changes_glyphs);
        let mut in_word = false;
        for Cluster { x, text, .. } in clusters {
            let was_in_word = std::mem::replace(&mut in_word, is_word(&text));
            // A character above U+FFFF counts as two for some viewers.
            let is_group = in_word || text.encode_utf16().nth(1).is_some();
            match spans.last_mut() {
                Some(span) if in_word && was_in_word => {
                    span.text.push_str(&text);
                    for place in &mut span.places {
                        *place = place.min(x);
                    }
                }
                Some(span) if !is_group && !span.is_group => {
                    span.text.push_str(&text);
                    span.places.push(x);
                }
                _ => spans.push(Span {
                    font: self.font.clone(),
                    more: self.more,
                    letter_spacing: self.letter_spacing,
                    is_group,
                    text,
                    places: vec![x],
                }),
            }
        }
        Some((self.start, spans))
    }
}

/// Where a group of glyphs begins: an accent can be to the left of its letter.
fn left_edge(glyphs: &[PlacedGlyph<'_>]) -> f64 {
    let wide = glyphs.iter().find(|glyph| glyph.advance > Length::ZERO);
    let first = wide.or(glyphs.first());
    first.map_or(0.0, |glyph| glyph.x.to_pt())
}

/// Whether a letter changes its form or its place next to another one: the blocks of the
/// scripts with letters of these kinds in ArabicShaping.txt, and with viramas or vowels
/// before the consonant in IndicSyllabicCategory.txt. In Thai and Lao these are letters
/// of their own.
fn is_joining(c: char) -> bool {
    matches!(c,
        '\u{0620}'..='\u{065F}' | '\u{066E}'..='\u{06D3}' | '\u{06D5}'..='\u{06EF}'
        | '\u{06FA}'..='\u{06FF}' // Arabic without its digits and punctuation
        | '\u{0710}'..='\u{07BF}' // Syriac, Arabic Supplement, Thaana
        | '\u{07CA}'..='\u{07F5}' // N'Ko
        | '\u{0840}'..='\u{085B}' | '\u{0860}'..='\u{08FF}' // Mandaic, Syriac, Arabic
        | '\u{0900}'..='\u{0963}' | '\u{0970}'..='\u{0DFF}' // India and Sri Lanka
        | '\u{0F00}'..='\u{109F}' // Tibetan, Myanmar
        | '\u{1700}'..='\u{17D3}' // Philippines, Khmer
        | '\u{1900}'..='\u{1AAF}' | '\u{1B00}'..='\u{1C4F}' // Limbu to Lepcha
        | '\u{1CD0}'..='\u{1CFF}'
        | '\u{A800}'..='\u{A82F}' | '\u{A880}'..='\u{A8FF}' | '\u{A930}'..='\u{A95F}'
        | '\u{A980}'..='\u{AA7F}' | '\u{AAE0}'..='\u{AAFF}' | '\u{ABC0}'..='\u{ABFF}'
        | '\u{10A00}'..='\u{10A5F}' // Kharoshthi
        | '\u{11000}'..='\u{11FFF}' // Brahmi and scripts that come from it
        | '\u{1807}' | '\u{180A}'..='\u{180F}' | '\u{1820}'..='\u{18AA}' // Mongolian
        | '\u{A840}'..='\u{A873}' // Phags-pa
        | '\u{FB50}'..='\u{FD3D}' | '\u{FD50}'..='\u{FDFB}' | '\u{FE70}'..='\u{FEFC}'
        | '\u{10AC0}'..='\u{10AEF}' // Manichaean
        | '\u{10B80}'..='\u{10BAF}' // Psalter Pahlavi
        | '\u{10D00}'..='\u{10D27}' // Hanifi Rohingya
        | '\u{10EC0}'..='\u{10EFF}' // Arabic Extended-C
        | '\u{10F30}'..='\u{10FCB}' // Sogdian, Old Uyghur, Chorasmian
        | '\u{1E900}'..='\u{1E94B}' // Adlam
    )
}

/// Whether an invisible character has an effect on the glyphs next to it: grapheme joiner,
/// joiner and non-joiner, variation selectors and tags. The viewer needs them as layout
/// did. It does not need places to break a line or the order of the text.
fn changes_glyphs(c: char) -> bool {
    matches!(c,
        '\u{034F}' | '\u{180B}'..='\u{180D}' | '\u{180F}' | '\u{200C}' | '\u{200D}'
        | '\u{FE00}'..='\u{FE0F}' | '\u{E0020}'..='\u{E007F}' | '\u{E0100}'..='\u{E01EF}')
}

/// The character for the hyphen at the end of a line, if this run is one. Fonts can have
/// only one of the two signs for it.
fn hyphen(run: &ShapedRun, set: &FontSet) -> Option<char> {
    let is_shown = |c: char| match run.font {
        FontKey::Standard(_) => c == '-',
        FontKey::Face(id) => {
            let glyph = set.face(id).and_then(|face| face.glyph(c));
            glyph.is_some() && glyph == run.glyphs.first().map(|glyph| glyph.glyph)
        }
    };
    let signs = ['\u{2010}', '-'];
    let hyphen = run.hyphen?;
    let shown = signs.into_iter().find(|&c| is_shown(c));
    Some(shown.filter(|_| signs.contains(&hyphen)).unwrap_or(hyphen))
}

fn font_attributes(run: &TextRun<'_>, shaped: &ShapedRun, set: &FontSet) -> String {
    let is_own = shaped.font == shaped.primary;
    let mut out = size_attribute(shaped.size) + &family_attributes(run, shaped.font, is_own, set);
    if run.is_small_caps {
        out.push_str(r#" font-variant="small-caps""#);
    }
    out
}

fn size_attribute(size: Length) -> String {
    format!(r#" font-size="{}""#, number(size.to_pt()))
}

/// The font by its name. `is_own` says that it is the first font of the style, and not
/// one for characters that this lacks.
fn family_attributes(run: &TextRun<'_>, font: FontKey, is_own: bool, set: &FontSet) -> String {
    let own = &*run.families;
    let (families, weight, slanted, stretch) = match font {
        FontKey::Standard(font) => {
            let families = standard_families(own, font, is_own);
            (families, run.weight, run.is_slanted, None)
        }
        FontKey::Face(id) => {
            // The face that was used, or the viewer would thicken or slant it.
            let record = set.record(id);
            let families = face_families(own, record, set.metrics(font).fixed_pitch);
            let weight = record.map_or(400, |record| record.weight);
            let slanted = record.is_some_and(|record| record.slant != Slant::Normal);
            let stretch = record.and_then(|record| stretch_name(record.stretch));
            (families, weight, slanted, stretch)
        }
    };
    let mut out = format!(r#" font-family="{}""#, escape_xml(&families));
    if weight != 400 {
        let _ = write!(out, r#" font-weight="{weight}""#);
    }
    if slanted {
        out.push_str(r#" font-style="italic""#);
    }
    if let Some(stretch) = stretch {
        let _ = write!(out, r#" font-stretch="{stretch}""#);
    }
    out
}

fn stretch_name(stretch: Stretch) -> Option<&'static str> {
    Some(match stretch {
        Stretch::UltraCondensed => "ultra-condensed",
        Stretch::ExtraCondensed => "extra-condensed",
        Stretch::Condensed => "condensed",
        Stretch::SemiCondensed => "semi-condensed",
        Stretch::Normal => return None,
        Stretch::SemiExpanded => "semi-expanded",
        Stretch::Expanded => "expanded",
        Stretch::ExtraExpanded => "extra-expanded",
        Stretch::UltraExpanded => "ultra-expanded",
    })
}

/// The families of the document, and fonts with the widths that layout has used. These
/// come first if the font of the document lacks the characters.
fn standard_families(own: &str, font: StandardFont, is_own: bool) -> String {
    let (compatible, generic) = compatible_families(font);
    let own = own.split(',');
    let compatible = compatible.iter().copied();
    if is_own {
        family_list(own.chain(compatible), generic)
    } else {
        family_list(compatible.chain(own), generic)
    }
}

/// The font that layout has used, and then the families of the document
fn face_families(own: &str, record: Option<&FaceRecord>, is_fixed_pitch: bool) -> String {
    let used = record.and_then(|record| record.families.first());
    let generic = match record.and_then(|record| record.serif) {
        _ if is_fixed_pitch => "monospace",
        Some(true) => "serif",
        _ => "sans-serif",
    };
    let used = used.map(|name| &**name).into_iter();
    family_list(used.chain(own.split(',')), generic)
}

/// A list of families, each once. Generic names of the document are left out: the font
/// behind them is rarely the one that was measured.
fn family_list<'a>(names: impl Iterator<Item = &'a str>, generic: &str) -> String {
    const GENERIC: [&str; 4] = ["serif", "sans-serif", "monospace", "any"];
    let mut list: Vec<String> = Vec::new();
    for name in names {
        let name = name.replace(['\'', '"', '\\'], "").trim().to_string();
        let is = |other: &str| name.eq_ignore_ascii_case(other);
        if !name.is_empty() && !GENERIC.into_iter().any(is) && !list.iter().any(|n| is(n)) {
            list.push(name);
        }
    }
    let quoted = list.into_iter().map(|name| {
        if name.chars().all(|c| c.is_ascii_alphabetic() || c == '-') {
            name
        } else {
            format!("'{name}'")
        }
    });
    let mut list: Vec<String> = quoted.collect();
    list.push(generic.to_string());
    list.join(", ")
}

/// The bars of `text-decoration`. The attribute of this name would leave gaps between
/// letters with places of their own, and depend on the font of the viewer.
pub(super) fn decoration_elements(run: &TextRun<'_>) -> Vec<String> {
    let frames = run.decoration_frames().into_iter();
    let rect = |(frame, color)| {
        let color = color_attribute("fill", &color);
        format!("<rect {}{color} />", super::frame_attributes(frame))
    };
    frames.map(rect).collect()
}
