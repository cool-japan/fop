//! The fonts of one job, and the entry to shaping

use crate::events::{GLYPH_MISSING, NOT_SHAPED, UNREADABLE};
use crate::paragraph::{HyphenGlyph, RunInfo};
use crate::request::excerpt;
use crate::shape::{has_no_width, shape_standard};
use crate::{
    BaseDirection, ChosenFonts, Direction, FontError, FontFeature, FontKey, FontMetrics,
    FontPolicy, FontRequest, FontSet, FontSetView, GlyphFlags, GlyphId, HarfrustShaper,
    LineBreakRule, LineEnd, LineMetrics, ParagraphInput, ShapeItem, ShapedGlyph, ShapedLine,
    ShapedParagraph, ShapedRun, StandardFonts, TextShaper, TextSpan, TextStyle,
};
use fop_context::{CollectSink, Context, Event, Severity};
use fop_types::font_metrics::{StandardFont, StandardGlyph};
use fop_types::{Length, StopReason};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::ops::Range;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Bytes of lines that [`FontSession::shape_line`] keeps
const MAX_LINE_BYTES: usize = 8 << 20;
/// Requests whose fonts are kept. A document has a few; only a hostile one has more.
const MAX_REQUESTS: usize = 1 << 12;

/// Shapes the text of one job with the fonts that its output can use
///
/// It is shared between threads. The fonts for a request and the lines of
/// [`FontSession::shape_line`] are kept, so a job should have one session.
pub struct FontSession {
    fonts: FontSetView,
    shaper: Box<dyn TextShaper>,
    chosen: Mutex<HashMap<FontRequest, Arc<ChosenFonts>>>,
    /// Sizes of the first font of a request
    metrics: Mutex<HashMap<FontRequest, FontMetrics>>,
    lines: Mutex<LineCache>,
    /// Characters whose lack was found while shaping
    reported: Mutex<HashSet<char>>,
}

#[derive(Default)]
struct LineCache {
    lines: HashMap<TextStyle, HashMap<Box<str>, Arc<ShapedLine>>>,
    bytes: usize,
}

impl fmt::Debug for FontSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FontSession")
            .field("fonts", &self.fonts)
            .finish_non_exhaustive()
    }
}

/// What is in a cache is complete at any time, so a panic in another thread does
/// no harm to it.
fn lock<T>(cache: &Mutex<T>) -> MutexGuard<'_, T> {
    cache.lock().unwrap_or_else(PoisonError::into_inner)
}

impl FontSession {
    /// A session for the fonts of `set` that an output with this policy can use
    #[must_use = "the result should be used"]
    pub fn new(set: Arc<FontSet>, policy: FontPolicy) -> Self {
        Self::with_shaper(set, policy, Box::new(HarfrustShaper::new()))
    }

    /// A session with another shaper than [`HarfrustShaper`]. The standard fonts do
    /// not go through it.
    #[must_use = "the result should be used"]
    pub fn with_shaper(set: Arc<FontSet>, policy: FontPolicy, shaper: Box<dyn TextShaper>) -> Self {
        Self {
            fonts: FontSetView::new(set, policy),
            shaper,
            chosen: Mutex::default(),
            metrics: Mutex::default(),
            lines: Mutex::default(),
            reported: Mutex::default(),
        }
    }

    /// The fonts and what the output allows
    #[must_use = "the result should be used"]
    pub fn fonts(&self) -> &FontSetView {
        &self.fonts
    }

    /// Chooses the fonts for a paragraph, shapes it and finds the places where a
    /// line can end.
    ///
    /// # Errors
    ///
    /// Fails if the job is stopped, if the spans do not cover the text, or if the
    /// output must contain its fonts and there is none for the text.
    pub fn shape_paragraph(
        &self,
        ctx: &Context,
        input: &ParagraphInput<'_>,
    ) -> Result<ShapedParagraph, FontError> {
        ShapedParagraph::new(self, ctx, input, true)
    }

    /// Shapes a text in one style as one line, for headers, leaders and numbers. The
    /// first letter decides on the direction.
    ///
    /// # Errors
    ///
    /// Fails like [`Self::shape_paragraph`].
    pub fn shape_line(
        &self,
        ctx: &Context,
        text: &str,
        style: &TextStyle,
    ) -> Result<Arc<ShapedLine>, FontError> {
        ctx.checkpoint()?;
        let known = lock(&self.lines)
            .lines
            .get(style)
            .and_then(|lines| lines.get(text).cloned());
        if let Some(line) = known {
            return Ok(line);
        }
        let length = u32::try_from(text.len());
        let length = length.map_err(|_| FontError::Other("a line has over 4 GiB".into()))?;
        let spans = [TextSpan {
            range: 0..length,
            style: Arc::new(style.clone()),
        }];
        let input = ParagraphInput {
            text,
            spans: &spans,
            base_direction: BaseDirection::Auto,
            line_break: LineBreakRule::Strict,
            word_breaks: &[],
        };
        let paragraph = ShapedParagraph::new(self, ctx, &input, false)?;
        let line = Arc::new(paragraph.line(self, 0..length, LineEnd::Plain)?);
        lock(&self.lines).add(text, style, &line);
        Ok(line)
    }

    /// Heights of the first available font of a request, for the height of lines,
    /// for `ex` and for baselines
    ///
    /// Fonts that are missing are not reported here, but when a text uses them. If
    /// there is no font at all, the result has usual values.
    #[must_use = "the result should be used"]
    pub fn primary_metrics(&self, request: &FontRequest, size: Length) -> LineMetrics {
        let known = lock(&self.metrics).get(request).copied();
        let metrics = known.unwrap_or_else(|| {
            let metrics = self.metrics_of(request);
            let mut kept = lock(&self.metrics);
            if kept.len() >= MAX_REQUESTS {
                kept.clear();
            }
            kept.insert(request.clone(), metrics);
            metrics
        });
        LineMetrics::of(&metrics, size)
    }

    fn metrics_of(&self, request: &FontRequest) -> FontMetrics {
        let chosen = self.quiet_fonts(request);
        chosen.map_or_else(FontMetrics::default, |fonts| {
            self.fonts.set().metrics(fonts.primary())
        })
    }

    /// Whether the first available font of a request has an OpenType feature, for at
    /// least one script, such as `smcp` for `font-variant="small-caps"`. A caller that
    /// gets `false` has to imitate the feature. The standard fonts have none.
    ///
    /// Like [`Self::primary_metrics`], this reports nothing.
    #[must_use = "the result should be used"]
    pub fn has_feature(&self, request: &FontRequest, tag: [u8; 4]) -> bool {
        let primary = self.quiet_fonts(request).map(|fonts| fonts.primary());
        match primary {
            Some(FontKey::Face(id)) => {
                let face = self.fonts.set().face(id);
                face.is_some_and(|face| face.has_feature(tag))
            }
            _ => false,
        }
    }

    /// The fonts for a request, without events: these belong to the text that asks
    /// for the fonts. `None` if there is no font for the output.
    fn quiet_fonts(&self, request: &FontRequest) -> Option<Arc<ChosenFonts>> {
        self.known_fonts(request).or_else(|| {
            let sink = Arc::new(CollectSink::default());
            let quiet = Context::builder().sink(sink).build().ok()?;
            self.fonts.choose(&quiet, request).ok().map(Arc::new)
        })
    }

    fn known_fonts(&self, request: &FontRequest) -> Option<Arc<ChosenFonts>> {
        lock(&self.chosen).get(request).cloned()
    }

    /// The fonts for a request. They are chosen once, so that they are reported
    /// once.
    pub(crate) fn fonts_for(
        &self,
        ctx: &Context,
        request: &FontRequest,
    ) -> Result<Arc<ChosenFonts>, FontError> {
        if let Some(known) = self.known_fonts(request) {
            return Ok(known);
        }
        let chosen = Arc::new(self.fonts.choose(ctx, request)?);
        let mut kept = lock(&self.chosen);
        if kept.len() >= MAX_REQUESTS {
            kept.clear();
        }
        let kept = kept.entry(request.clone()).or_insert(chosen);
        Ok(Arc::clone(kept))
    }

    /// The glyphs for a part of a run, from left to right
    pub(crate) fn shape(
        &self,
        text: &str,
        run: &ShapedRun,
        info: &RunInfo,
        part: Range<u32>,
    ) -> Result<Vec<ShapedGlyph>, FontError> {
        let range = part.start as usize..part.end as usize;
        let backwards = run.level % 2 == 1;
        let mut glyphs = Vec::new();
        match run.font {
            FontKey::Standard(font) => {
                shape_standard(font, text, range, backwards, &mut glyphs);
            }
            FontKey::Face(id) => match self.fonts.set().face(id) {
                Some(face) => {
                    let style = &info.style;
                    let mut features = Vec::new();
                    if style.letter_spacing != Length::ZERO {
                        // The letters of a ligature could not be spaced.
                        features
                            .extend([*b"liga", *b"clig"].map(|tag| FontFeature { tag, value: 0 }));
                    }
                    features.extend_from_slice(&style.features);
                    let item = ShapeItem {
                        font: &face,
                        text,
                        range,
                        direction: if backwards {
                            Direction::RightToLeft
                        } else {
                            Direction::LeftToRight
                        },
                        script: info.script,
                        language: style.font.language.as_ref(),
                        features: &features,
                    };
                    self.shaper.shape(&item, &mut glyphs)?;
                }
                None => without_font(text, range, backwards, &mut glyphs),
            },
        }
        check_clusters(text, &part, backwards, &glyphs)?;
        // A mark that nobody could see would hide the loss.
        for glyph in &mut glyphs {
            if glyph.flags.contains(GlyphFlags::MISSING) && glyph.x_advance == 0 {
                glyph.x_advance = i32::from(run.units_per_em) / 2;
            }
        }
        Ok(glyphs)
    }

    /// Reports characters that turned out to have no glyph although the index of
    /// the font has them, or because the file of the font is gone.
    pub(crate) fn report_missing(
        &self,
        ctx: &Context,
        text: &str,
        style: &TextStyle,
        glyphs: &[ShapedGlyph],
    ) -> Result<(), StopReason> {
        let missing = glyphs
            .iter()
            .filter(|glyph| glyph.flags.contains(GlyphFlags::MISSING));
        for glyph in missing {
            let rest = text.get(glyph.cluster as usize..);
            if let Some(c) = rest.and_then(|rest| rest.chars().next()) {
                self.report_character(ctx, c, style)?;
            }
        }
        Ok(())
    }

    pub(crate) fn report_character(
        &self,
        ctx: &Context,
        c: char,
        style: &TextStyle,
    ) -> Result<(), StopReason> {
        if !lock(&self.reported).insert(c) {
            return Ok(());
        }
        let families = style.font.family_list();
        let families = excerpt(&families);
        let code = format!("U+{:04X}", u32::from(c));
        let message = format!(
            "no font shows \"{}\" ({code}) of text in \"{families}\"",
            c.escape_debug()
        );
        let event = Event::new(GLYPH_MISSING, Severity::Warning, message)
            .with_param("subject", format!("{code} in {families}"))
            .with_param("character", c.to_string())
            .with_param("code", code)
            .with_param("families", families.into_owned());
        ctx.report(event)
    }

    /// Reports a face whose file cannot be read any more.
    pub(crate) fn report_unreadable(&self, ctx: &Context, font: FontKey) -> Result<(), StopReason> {
        let FontKey::Face(id) = font else {
            return Ok(());
        };
        let set = self.fonts.set();
        if set.face(id).is_some() {
            return Ok(());
        }
        let family = self.family(font);
        let message = format!("the file of the font \"{family}\" cannot be read any more");
        let event = Event::new(UNREADABLE, Severity::Warning, message);
        ctx.report(event.with_param("family", family))
    }

    /// Reports a text that the rules of its font were not applied to.
    pub(crate) fn report_not_shaped(
        &self,
        ctx: &Context,
        font: FontKey,
        glyphs: &[ShapedGlyph],
    ) -> Result<(), StopReason> {
        let is_shaped = |glyph: &ShapedGlyph| !glyph.flags.contains(GlyphFlags::NOT_SHAPED);
        if glyphs.iter().all(is_shaped) {
            return Ok(());
        }
        let family = self.family(font);
        let message = format!(
            "the font \"{family}\" needs too much work to shape a text, which is set without \
             ligatures, kerning and joined letters"
        );
        let event = Event::new(NOT_SHAPED, Severity::Warning, message);
        ctx.report(event.with_param("family", family))
    }

    /// The name of a font for messages
    fn family(&self, font: FontKey) -> &str {
        match font {
            FontKey::Standard(font) => font.name(),
            FontKey::Face(id) => {
                let face = self.fonts.set().record(id);
                let family = face.and_then(|face| face.families.first());
                family.map_or("a font", |family| family)
            }
        }
    }

    /// The hyphen of a style next to text in `font`
    pub(crate) fn hyphen(&self, font: FontKey, style: &TextStyle) -> HyphenGlyph {
        // The fonts of the paragraph may have left the cache since.
        let chosen = self.quiet_fonts(&style.font);
        let own = chosen
            .iter()
            .flat_map(|chosen| chosen.fonts().iter().copied());
        let by_name = self.fonts.policy().standard_fonts == StandardFonts::ByName;
        let last = by_name.then_some(FontKey::Standard(StandardFont::Helvetica));
        let found = |font, glyph, x_advance, flags| HyphenGlyph {
            font,
            units_per_em: self.fonts.set().metrics(font).units_per_em,
            glyph: ShapedGlyph {
                glyph,
                cluster: 0,
                x_advance,
                y_advance: 0,
                x_offset: 0,
                y_offset: 0,
                flags,
            },
        };
        // Both are the same sign, and many fonts have only one of them.
        let characters: &[char] = match style.hyphen {
            None | Some('\u{2010}') => &['\u{2010}', '-'],
            Some('-') => &['-', '\u{2010}'],
            Some(ref other) => std::slice::from_ref(other),
        };
        for font in [font].into_iter().chain(own).chain(last) {
            let mut glyphs = characters.iter().filter_map(|&c| match font {
                FontKey::Standard(font) => match font.own_glyph(c)? {
                    StandardGlyph::Painted { code, width, .. } => {
                        Some((GlyphId(code.into()), i32::from(width)))
                    }
                    _ => None,
                },
                FontKey::Face(id) => {
                    let face = self.fonts.set().face(id)?;
                    let glyph = face.glyph(c).filter(|&glyph| glyph != GlyphId(0))?;
                    Some((glyph, face.advance(glyph)))
                }
            });
            let mut glyph = glyphs.next();
            if let (None, Some((_, wide))) = (style.hyphen, glyph) {
                // The U+2010 of Chinese, Japanese and Korean fonts is often as wide as an
                // ideograph, with room on both sides, and their "-" goes with the letters.
                let narrow = glyphs.next().filter(|(_, width)| wide > width + width / 2);
                glyph = narrow.or(glyph);
            }
            if let Some((glyph, advance)) = glyph {
                return found(font, glyph, advance, GlyphFlags::default());
            }
        }
        let half = i32::from(self.fonts.set().metrics(font).units_per_em) / 2;
        found(font, GlyphId(0), half, GlyphFlags::MISSING)
    }
}

/// What [`TextShaper::shape`] promises about clusters, on which widths and texts
/// depend. A shaper of the caller could break it.
fn check_clusters(
    text: &str,
    part: &Range<u32>,
    backwards: bool,
    glyphs: &[ShapedGlyph],
) -> Result<(), FontError> {
    let mut clusters = glyphs.iter().map(|glyph| glyph.cluster);
    let ordered = if backwards {
        clusters.clone().rev().is_sorted()
    } else {
        clusters.clone().is_sorted()
    };
    let first = if backwards {
        glyphs.last()
    } else {
        glyphs.first()
    };
    let valid = ordered
        && first.is_none_or(|glyph| glyph.cluster == part.start)
        && clusters.all(|at| at < part.end && text.is_char_boundary(at as usize));
    if valid {
        return Ok(());
    }
    Err(FontError::Other(format!(
        "the shaper returned clusters that do not divide the bytes {part:?}"
    )))
}

/// Marks for all characters
fn without_font(text: &str, range: Range<usize>, backwards: bool, out: &mut Vec<ShapedGlyph>) {
    let start = range.start;
    let part = text.get(range).unwrap_or("");
    out.extend(part.char_indices().map(|(at, c)| ShapedGlyph {
        glyph: GlyphId(0),
        cluster: (start + at) as u32,
        x_advance: 0,
        y_advance: 0,
        x_offset: 0,
        y_offset: 0,
        flags: if has_no_width(c) {
            GlyphFlags::default()
        } else {
            GlyphFlags::MISSING
        },
    }));
    if backwards {
        out.reverse();
    }
}

impl LineCache {
    fn add(&mut self, text: &str, style: &TextStyle, line: &Arc<ShapedLine>) {
        let glyphs: usize = line.runs.iter().map(|run| run.glyphs.len()).sum();
        // The text is here twice, and each run and entry has a size of its own.
        let bytes = 2 * text.len()
            + glyphs * size_of::<ShapedGlyph>()
            + (line.runs.len() + 1) * 4 * size_of::<ShapedRun>();
        if self.bytes + bytes > MAX_LINE_BYTES {
            *self = Self::default();
        }
        if bytes > MAX_LINE_BYTES {
            return;
        }
        self.bytes += bytes;
        let lines = self.lines.entry(style.clone()).or_default();
        lines.insert(text.into(), Arc::clone(line));
    }
}
