//! The glyphs of a line, for every backend, and what is wrong with them.

#[cfg(feature = "raster")]
use super::text::{TextRun, TextSource};
use fop_context::{Context, Event, Severity};
use fop_fonts::{
    events, FaceRecord, FontKey, GlyphId, PlacedGlyph, RunKind, ShapedLine, ShapedRun, TextStyle,
};
use fop_layout::area::Area;
use fop_layout::{text_style, Services};
use fop_types::font_metrics::{is_invisible, win_ansi_code};
use fop_types::{Length, Result, StopReason};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

/// Stands for an image or the like in the text of a paragraph. In the text of a user
/// it is a character without any appearance.
const OBJECT: char = '\u{FFFC}';

/// So many damaged glyphs of a font are reported one by one, as with missing ones.
pub(crate) const MAX_REPORTED: usize = 20;

/// A part of a line that has a text of its own
pub(crate) enum Item<'a> {
    /// The beginning of a run
    Run {
        run: &'a ShapedRun,
        /// The room that most of its glyphs have after them
        room: Length,
        /// Whether it is read from right to left
        backwards: bool,
    },
    /// Glyphs that belong together. Their places count from the start of the line.
    Cluster(&'a [PlacedGlyph<'a>], &'a str),
    /// Characters without any appearance, and their place. They matter only to a format
    /// whose viewer chooses the glyphs again.
    Hint(Length, &'a str),
    /// The character for an object in the text of the user, with its place and a font
    /// that is near it
    Object {
        /// Where the text has it
        at: u32,
        x: Length,
        font: FontKey,
        size: Length,
    },
}

/// Whether the user has typed the character for objects in the text of an area. Layout has
/// taken the ones for images out of it.
pub(crate) fn has_objects(area: &Area) -> bool {
    area.text_content()
        .is_some_and(|text| text.contains(OBJECT))
}

/// Calls `each` for the visible parts of a line from left to right. `has_objects` tells
/// whether runs for objects are characters of the text.
pub(crate) fn items(line: &ShapedLine, has_objects: bool, mut each: impl FnMut(Item<'_>)) {
    let texts = line.runs.iter().find(|run| run.kind == RunKind::Text);
    let mut start = Length::ZERO;
    for (number, run) in line.runs.iter().enumerate() {
        if run.kind == RunKind::Object {
            if has_objects {
                let font = texts.map_or(run.primary, |run| run.font);
                each(Item::Object {
                    at: run.range.start,
                    x: start,
                    font,
                    size: run.size,
                });
            }
            continue;
        }
        let part;
        let mut glyphs: Vec<PlacedGlyph<'_>> = Vec::with_capacity(run.glyphs.len());
        if line.runs.len() == 1 {
            glyphs.extend(line.positions());
        } else {
            part = line.part(number..number + 1);
            glyphs.extend(part.positions());
            for glyph in &mut glyphs {
                glyph.x += start;
            }
        }
        each(Item::Run {
            run,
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
            } else {
                each(Item::Hint(first.x, text));
            }
        }
        start += line.run_width(number);
    }
}

/// The room after most glyphs of a run: that of letter-spacing, of the dots of a
/// leader, or of justified ideographs. Spaces have another one. It is zero if no value
/// has the majority, as with kerning.
fn usual_room(glyphs: &[PlacedGlyph<'_>]) -> Length {
    let is_space = |glyph: &PlacedGlyph<'_>| glyph.cluster_text.chars().all(char::is_whitespace);
    let rooms = || {
        let pairs = glyphs.windows(2);
        let pairs = pairs.filter(|pair| !pair.iter().any(is_space));
        pairs.map(|pair| (pair[1].x - pair[0].x - pair[0].advance).to_mpt())
    };
    // If each value takes away one of another value, only one that has the majority is left.
    let (mut most, mut left) = (0, 0_usize);
    for room in rooms() {
        if left == 0 {
            most = room;
        }
        if room == most {
            left += 1;
        } else {
            left -= 1;
        }
    }
    let (mut count, mut all) = (0_usize, 0);
    for room in rooms() {
        count += usize::from(room == most);
        all += 1;
    }
    if 2 * count > all {
        Length::from_mpt(most)
    } else {
        Length::ZERO
    }
}

/// The text of a cluster as a reader should find it: what is left of line ends and
/// tabs after the treatment of white space is a space.
pub(crate) fn readable(text: &str) -> Cow<'_, str> {
    let is_break = ['\t', '\n', '\r'];
    if text.contains(is_break) {
        text.replace(is_break, " ").into()
    } else {
        text.into()
    }
}

/// The character of a code in WinAnsiEncoding
pub(crate) fn win_ansi_char(code: u8) -> Option<char> {
    match code {
        0x20..=0x7E | 0xA0..=0xFF => Some(char::from(code)),
        // From Œ to ™
        0x80..=0x9F => ('\u{152}'..='\u{2122}').find(|&c| win_ansi_code(c) == Some(code)),
        _ => None,
    }
}

/// Reports problems of the fonts, each once.
#[derive(Debug, Default)]
pub(crate) struct FontProblems {
    /// How many damaged glyphs of a font were found
    damaged: HashMap<FontKey, usize>,
    styles: HashSet<TextStyle>,
}

impl FontProblems {
    /// Reports what the fonts lack for the text of an area.
    ///
    /// A layout engine without services does not report it. If it had these services,
    /// they know that it is reported; so this has to be the same text, in which the
    /// same characters belong together.
    pub fn check_text(
        &mut self,
        services: Services<'_>,
        area: &Area,
        is_missing: bool,
    ) -> Result<()> {
        let style = text_style(&area.traits, services);
        if let Some(text) = area.text_content().filter(|_| is_missing) {
            services.fonts.shape_line(services.ctx, text, &style)?;
        }
        if !self.styles.contains(&style) {
            services.fonts.shape_line(services.ctx, " ", &style)?;
            self.styles.insert(style);
        }
        Ok(())
    }

    /// The same for a text from either source. The engine for finished pages has reported
    /// what its fonts lack, but those of the system can be others.
    #[cfg(feature = "raster")]
    pub fn check_run(
        &mut self,
        services: Services<'_>,
        run: &TextRun<'_>,
        is_missing: bool,
    ) -> Result<()> {
        match run.source {
            TextSource::Area(area) => self.check_text(services, area, is_missing)?,
            TextSource::Style(_) | TextSource::Shaped(_) if is_missing => {
                let style = run.source.text_style(services);
                let fonts = services.fonts;
                fonts.shape_line(services.ctx, &run.line.text, &style)?;
            }
            TextSource::Style(_) | TextSource::Shaped(_) => {}
        }
        Ok(())
    }

    /// Reports that a text has the character for objects.
    pub fn report_object(ctx: &Context) -> std::result::Result<(), StopReason> {
        let message = "the character U+FFFC (object replacement) of a text has no \
                       appearance; it is in the text of the document only";
        let event = Event::new(events::GLYPH_MISSING, Severity::Warning, message);
        ctx.report(event.with_param("subject", "U+FFFC"))
    }

    /// Reports a font that the document cannot contain.
    pub fn report_font(
        ctx: &Context,
        record: &FaceRecord,
        name: &str,
        reason: &str,
        is_forbidden: bool,
    ) -> std::result::Result<(), StopReason> {
        let message = format!("{reason}; its characters are printed as boxes. The font is {name}");
        let id = if is_forbidden {
            events::EMBEDDING_FORBIDDEN
        } else {
            events::UNREADABLE
        };
        let family = record.families.first().map_or(name, |family| family);
        // The name comes first, because the faces of a family are problems of their own.
        let event = Event::new(id, Severity::Warning, message)
            .with_param("subject", name)
            .with_param("family", family)
            .with_param("reason", reason);
        ctx.report(event)
    }

    /// Reports a glyph that is damaged, which stands for `text`. Only the first ones of
    /// a font are reported one by one.
    pub fn report_glyph(
        &mut self,
        ctx: &Context,
        name: &str,
        (key, glyph): (FontKey, GlyphId),
        text: &str,
        reason: &str,
    ) -> std::result::Result<(), StopReason> {
        let count = self.damaged.entry(key).or_default();
        *count += 1;
        if *count > MAX_REPORTED + 1 {
            return Ok(());
        }
        if *count == MAX_REPORTED + 1 {
            let message = format!(
                "more than {MAX_REPORTED} glyphs of the font {name} cannot be used; the others \
                 are not reported"
            );
            let event = Event::new(events::GLYPH_DAMAGED, Severity::Warning, message);
            return ctx.report(event.with_param("subject", format!("other glyphs of {name}")));
        }
        let message = format!(
            "the glyph for \"{}\" in the font {name} cannot be used, and a box is printed in its \
             place: {reason}",
            text.escape_debug()
        );
        let event = Event::new(events::GLYPH_DAMAGED, Severity::Warning, message)
            .with_param("subject", format!("glyph {} of {name}", glyph.0))
            .with_param("character", text)
            .with_param("reason", reason);
        ctx.report(event)
    }
}
