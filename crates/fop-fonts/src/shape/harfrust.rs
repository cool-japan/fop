//! Shaping through the crate `harfrust`

use super::{has_no_width, is_word_space, mirrored};
use super::{Direction, FontFeature, GlyphFlags, Script, ShapeItem, ShapedGlyph, TextShaper};
use crate::{FontError, GlyphId, LanguageTag, LoadedFace};
use harfrust::{Buffer, ClusterLevel, Feature, Language, ShapeOptions, ShapePlan, ShaperFont, Tag};
use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

/// Plans that are kept. A document has a few; only a hostile one has more.
const MAX_PLANS: usize = 256;

/// Shapes text with `harfrust`, a port of HarfBuzz
///
/// It keeps the plans that it makes, because a paragraph can have many runs in the
/// same font.
#[derive(Default)]
pub struct HarfrustShaper {
    plans: Mutex<HashMap<PlanKey, Plan>>,
}

/// What a plan depends on
#[derive(PartialEq, Eq, Hash)]
struct PlanKey {
    /// Address of the file in memory, which stays the same because [`Plan`] holds
    /// the file
    file: usize,
    face: u32,
    script: Script,
    language: Option<LanguageTag>,
    features: Box<[FontFeature]>,
    direction: Direction,
}

#[derive(Clone)]
struct Plan {
    plan: Arc<ShapePlan>,
    _file: Arc<[u8]>,
}

impl fmt::Debug for HarfrustShaper {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HarfrustShaper").finish_non_exhaustive()
    }
}

impl HarfrustShaper {
    /// A shaper without any plan
    #[must_use = "this returns a new value without modifying anything"]
    pub fn new() -> Self {
        Self::default()
    }

    fn plan(&self, item: &ShapeItem<'_>, make: impl FnOnce() -> ShapePlan) -> Arc<ShapePlan> {
        let file = item.font.data();
        let key = PlanKey {
            file: Arc::as_ptr(file).cast::<u8>() as usize,
            face: item.font.index(),
            script: item.script,
            language: item.language.cloned(),
            features: item.features.into(),
            direction: item.direction,
        };
        let plans = || self.plans.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(known) = plans().get(&key) {
            return Arc::clone(&known.plan);
        }
        // Not under the lock, so that other threads need not wait
        let made = Plan {
            plan: Arc::new(make()),
            _file: Arc::clone(file),
        };
        let mut plans = plans();
        if plans.len() >= MAX_PLANS {
            plans.clear();
        }
        Arc::clone(&plans.entry(key).or_insert(made).plan)
    }
}

impl TextShaper for HarfrustShaper {
    fn shape(&self, item: &ShapeItem<'_>, out: &mut Vec<ShapedGlyph>) -> Result<(), FontError> {
        let parts = (
            item.text.get(..item.range.start),
            item.text.get(item.range.clone()),
            item.text.get(item.range.end..),
        );
        let (Some(before), Some(text), Some(after)) = parts else {
            return Err(FontError::Other(format!(
                "bytes {:?} are not a part of the text to shape",
                item.range
            )));
        };
        let start = u32::try_from(item.range.start)
            .ok()
            .filter(|_| u32::try_from(item.range.end).is_ok());
        let start = start.ok_or_else(|| FontError::Other("the text is too long".into()))?;

        let direction = match item.direction {
            Direction::LeftToRight => harfrust::Direction::LeftToRight,
            Direction::RightToLeft => harfrust::Direction::RightToLeft,
            Direction::TopToBottom => harfrust::Direction::TopToBottom,
        };
        let script = harfrust::Script::from_iso15924_tag(Tag::new(&item.script.0));
        let language = item
            .language
            .and_then(|language| Language::new(language.to_string()));
        let features: Vec<Feature> = item
            .features
            .iter()
            .map(|feature| Feature::new(Tag::new(&feature.tag), feature.value, ..))
            .collect();

        let mut buffer = Buffer::new();
        buffer.set_cluster_level(ClusterLevel::MonotoneCharacters);
        buffer.reserve(text.len());
        for (at, c) in text.char_indices() {
            buffer.push(shaped_as(c).into(), start + at as u32);
        }
        buffer.set_pre_context(before);
        buffer.set_post_context(after);
        buffer.set_direction(direction);
        buffer.set_script(script);
        buffer.set_language(language.clone());

        let font = item.font.font();
        let plan = self.plan(item, || {
            ShapePlan::new(font, direction, script, language.as_ref(), &features)
        });
        let options = ShapeOptions::new().plan(Some(&plan)).features(&features);
        harfrust::shape(&ShaperFont::new(font), &mut buffer, options)
            .map_err(|error| FontError::Other(format!("text cannot be shaped: {error}")))?;
        if !buffer.allocation_successful() {
            log::warn!("a font needs too much work to shape a text; it is set without shaping");
            one_by_one(item.font, text, start, item.direction, out);
            return Ok(());
        }

        let glyphs = buffer.glyph_infos().iter().zip(buffer.glyph_positions());
        out.extend(glyphs.map(|(info, position)| {
            let glyph = GlyphId(u16::try_from(info.glyph_id).unwrap_or(0));
            let unsafe_to_break = info.unsafe_to_break();
            ShapedGlyph {
                x_advance: position.x_advance,
                y_advance: position.y_advance,
                x_offset: position.x_offset,
                y_offset: position.y_offset,
                flags: flags(item, info.cluster, glyph, unsafe_to_break),
                glyph,
                cluster: info.cluster,
            }
        }));
        Ok(())
    }
}

/// Controls have no glyph in a font. HarfBuzz hides the zero-width space, but
/// would show a control as a missing character.
fn shaped_as(c: char) -> char {
    match c {
        '\t' => ' ',
        _ if has_no_width(c) && (c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')) => {
            '\u{200B}'
        }
        _ => c,
    }
}

fn flags(item: &ShapeItem<'_>, cluster: u32, glyph: GlyphId, unsafe_to_break: bool) -> GlyphFlags {
    let c = item
        .text
        .get(cluster as usize..)
        .and_then(|text| text.chars().next());
    let mut flags = GlyphFlags::default();
    if unsafe_to_break {
        flags = flags | GlyphFlags::UNSAFE_TO_BREAK;
    }
    if glyph == GlyphId(0) && !c.is_some_and(has_no_width) {
        flags = flags | GlyphFlags::MISSING;
    } else if c.is_some_and(is_word_space) {
        flags = flags | GlyphFlags::SPACE;
    }
    flags
}

/// The glyphs of the characters without any rule of the font
fn one_by_one(
    font: &LoadedFace,
    text: &str,
    start: u32,
    direction: Direction,
    out: &mut Vec<ShapedGlyph>,
) {
    let first = out.len();
    let backwards = direction == Direction::RightToLeft;
    out.extend(text.char_indices().map(|(at, c)| {
        let invisible = has_no_width(c);
        let shown = match c {
            _ if invisible => ' ',
            _ if backwards => mirrored(shaped_as(c)),
            _ => shaped_as(c),
        };
        let glyph = font.glyph(shown);
        let mut flags = GlyphFlags::default();
        if glyph.is_none() && !invisible {
            flags = GlyphFlags::MISSING;
        } else if is_word_space(c) {
            flags = GlyphFlags::SPACE;
        }
        let glyph = glyph.unwrap_or(GlyphId(0));
        ShapedGlyph {
            glyph,
            cluster: start + at as u32,
            x_advance: if invisible { 0 } else { font.advance(glyph) },
            y_advance: 0,
            x_offset: 0,
            y_offset: 0,
            flags,
        }
    }));
    if backwards {
        out[first..].reverse();
    }
}
