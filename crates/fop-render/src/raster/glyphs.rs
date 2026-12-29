//! The glyphs of the texts of a page.

use super::canvas::{path, solid, Canvas};
use super::emoji::{ColorFont, Colored, PictureFonts};
use crate::engine::{Conversion, Engine};
use crate::paint::{outline_of, Drawing, FontProblems, Item, Shape, TextRun, TextSource};
use crate::paint::{readable, win_ansi_char};
use fop_context::{CollectSink, Context, Event, Severity};
use fop_fonts::{
    events, postscript_name, standard_substitute, FontKey, FontPolicy, FontRequest, FontSet,
    GlyphId, LoadedFace, Origin, PlacedGlyph, StandardFonts, TextStyle,
};
use fop_types::font_metrics::{StandardFont, StandardGlyph};
use fop_types::{FopError, Length, Result};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tiny_skia::{FillRule, Path, PathBuilder};

/// The outlines and pictures of glyphs that are kept have so many bytes at most.
const CACHE_BYTES: usize = 32 << 20;

/// What is painted in an area
#[derive(Debug, Clone)]
pub(super) enum Drawn {
    Glyph {
        /// Overlapping glyphs of one font are joined.
        font: Source,
        glyph: u32,
        look: Look,
        /// From the start of the line
        x: f64,
        /// Above the baseline
        y: f64,
        /// Points for a font unit in each direction
        scale: (f64, f64),
    },
    /// A box in place of a glyph
    Mark {
        x: f64,
        y: f64,
        advance: f64,
        size: f64,
    },
}

/// How a glyph looks, in font units with y upwards
#[derive(Debug, Clone)]
pub(super) enum Look {
    /// In the colour of the text. `None` for a space
    Outline(Option<Arc<Path>>),
    Colored(Colored),
}

/// Fonts of the layout or of the system. Their numbers are different.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Tier {
    Layout,
    System,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Source {
    Font(Tier, FontKey),
    /// Number of a font with pictures only
    Pictures(usize),
}

/// Finds the glyphs of texts and paints them. It keeps the ones that it has used, up to
/// a limit.
pub(super) struct Glyphs {
    layout: Conversion,
    /// Shows characters that the fonts of the layout lack
    system: Option<Conversion>,
    /// Shows characters that no other font has
    pictures: Option<PictureFonts>,
    looks: HashMap<(Source, u32), Look>,
    /// Bytes of `looks`
    bytes: usize,
    /// These have been reported.
    damaged: HashSet<(Source, u32)>,
    /// `None` for a font without colours
    colors: HashMap<Source, Option<Arc<ColorFont>>>,
    /// The font that stands in for a standard one
    standard: HashMap<StandardFont, Arc<LoadedFace>>,
    problems: FontProblems,
}

/// Glyphs that belong together, without their text
struct Cluster {
    glyphs: Vec<PlacedGlyph<'static>>,
    text: String,
    is_missing: bool,
    /// Number of the run
    run: usize,
    is_backwards: bool,
}

impl Cluster {
    /// Whether the letter does not depend on its neighbours and keeps its place
    fn is_wide(&self) -> bool {
        self.glyphs.iter().any(|glyph| glyph.advance >= glyph.size)
    }

    fn joins(&self, next: &Self) -> bool {
        let is_part = |cluster: &Self| cluster.is_missing && !cluster.is_wide();
        self.run == next.run && is_part(self) && is_part(next)
    }
}

impl Glyphs {
    /// `system` is given only if the layout knew no other fonts than the standard ones,
    /// and `pictures` only if fonts of the system can be used.
    pub fn new(
        layout: &Conversion,
        system: Option<&Conversion>,
        pictures: Option<PictureFonts>,
    ) -> Self {
        Self {
            layout: layout.clone(),
            system: system.cloned(),
            pictures,
            looks: HashMap::new(),
            bytes: 0,
            damaged: HashSet::new(),
            colors: HashMap::new(),
            standard: HashMap::new(),
            problems: FontProblems::default(),
        }
    }

    /// Paints a text with its decoration.
    ///
    /// # Errors
    ///
    /// Fails if there is no font for a standard one, or if the job is stopped.
    pub fn paint(&mut self, run: &TextRun<'_>, canvas: &mut Canvas) -> Result<()> {
        self.layout.context().checkpoint()?;
        let drawn = self.drawn(run)?;
        let mut outlines = PathBuilder::new();
        let mut last = None;
        let end = |outlines: &mut PathBuilder, canvas: &mut Canvas| {
            if let Some(path) = std::mem::take(outlines).finish() {
                canvas.fill(&path, &solid(run.color), FillRule::Winding);
            }
        };
        for drawn in &drawn {
            match drawn {
                Drawn::Glyph {
                    font,
                    glyph,
                    look,
                    x,
                    y,
                    scale,
                } => {
                    let origin = (run.x + x, run.baseline - y);
                    // The outlines of two fonts can have opposite directions, and would
                    // make a hole where they overlap.
                    if last.replace(*font) != Some(*font) {
                        end(&mut outlines, canvas);
                    }
                    match look {
                        Look::Outline(outline) => {
                            let to_pixels = canvas.placed(origin, (scale.0, -scale.1));
                            let outline = outline.as_ref().map(|outline| Path::clone(outline));
                            if let Some(path) = outline.and_then(|path| path.transform(to_pixels)) {
                                outlines.push_path(&path);
                            }
                        }
                        Look::Colored(colored) => {
                            end(&mut outlines, canvas);
                            let font = self.color_font(*font);
                            let context = self.layout.context();
                            if let Some(font) = font {
                                let (glyph, place) = ((*glyph, colored), (origin, *scale));
                                font.paint(glyph, place, run.color, context, canvas)?;
                            }
                        }
                    }
                }
                Drawn::Mark {
                    x,
                    y,
                    advance,
                    size,
                } => {
                    end(&mut outlines, canvas);
                    canvas.shape(&run.mark((*x, *y), *advance, *size));
                }
            }
        }
        end(&mut outlines, canvas);
        for (frame, color) in run.decoration_frames() {
            canvas.shape(&Shape::Rectangle { frame, color });
        }
        Ok(())
    }

    /// The font, if it has coloured glyphs
    fn color_font(&mut self, source: Source) -> Option<Arc<ColorFont>> {
        let (tier, id) = match source {
            Source::Pictures(number) => return self.pictures.as_ref()?.get(number).cloned(),
            Source::Font(_, FontKey::Standard(_)) => return None,
            Source::Font(tier, FontKey::Face(id)) => (tier, id),
        };
        if let Some(font) = self.colors.get(&source) {
            return font.clone();
        }
        let conversion = match tier {
            Tier::Layout => &self.layout,
            Tier::System => self.system.as_ref()?,
        };
        let face = conversion.services().fonts.fonts().set().face(id);
        let font = face.and_then(|face| {
            ColorFont::new(
                Arc::clone(face.data()),
                face.index(),
                postscript_name(&face),
            )
        });
        let font = font.map(Arc::new);
        self.colors.insert(source, font.clone());
        font
    }

    /// What a text consists of
    pub(super) fn drawn(&mut self, text: &TextRun<'_>) -> Result<Vec<Drawn>> {
        let mut clusters = Vec::new();
        let (mut run, mut is_backwards, mut has_object) = (0, false, false);
        text.items(|item| match item {
            Item::Run { backwards, .. } => (run, is_backwards) = (run + 1, backwards),
            Item::Hint(_, hint) => {
                // A joiner in an emoji decides what the glyphs of another font are.
                let last = clusters.last_mut();
                if let Some(last) =
                    last.filter(|last: &&mut Cluster| last.is_missing && last.run == run)
                {
                    let at = if is_backwards { 0 } else { last.text.len() };
                    last.text.insert_str(at, hint);
                }
            }
            Item::Object { .. } => has_object = true,
            Item::Cluster(glyphs, text) => {
                let without_text = |glyph: &PlacedGlyph<'_>| PlacedGlyph {
                    cluster_text: "",
                    ..*glyph
                };
                clusters.push(Cluster {
                    glyphs: glyphs.iter().map(without_text).collect(),
                    text: readable(text).into_owned(),
                    is_missing: glyphs.iter().any(|glyph| glyph.missing),
                    run,
                    is_backwards,
                });
            }
        });
        let layout = self.layout.clone();
        if has_object {
            FontProblems::report_object(layout.context())?;
        }
        let mut filled = self.fill_in(&clusters, text.source)?;
        self.fill_in_pictures(&clusters, &mut filled)?;
        let mut out = Vec::new();
        let mut is_missing = false;
        for (number, cluster) in clusters.iter().enumerate() {
            if let Some(drawn) = filled.remove(&number) {
                out.extend(drawn);
                continue;
            }
            is_missing |= cluster.is_missing;
            for glyph in &cluster.glyphs {
                out.push(self.glyph(Tier::Layout, &layout, glyph, &cluster.text)?);
            }
        }
        if is_missing {
            let services = self.system.as_ref().unwrap_or(&layout).services();
            FontProblems::report_missing(services, text)?;
        }
        Ok(out)
    }

    /// Draws characters that the layout had no font for with those of the system, as far
    /// as there are any. What stands in for some clusters is under the number of the
    /// first one, and nothing under those of the others.
    fn fill_in(
        &mut self,
        clusters: &[Cluster],
        source: TextSource<'_>,
    ) -> Result<HashMap<usize, Vec<Drawn>>> {
        let mut filled = HashMap::new();
        let Some(system) = self.system.clone() else {
            return Ok(filled);
        };
        let mut start = 0;
        for group in clusters.chunk_by(Cluster::joins) {
            if group.iter().any(|cluster| cluster.is_missing) {
                if let Some(drawn) = self.fill_in_group(&system, group, source)? {
                    filled.extend((start..start + group.len()).map(|number| (number, Vec::new())));
                    filled.insert(start, drawn);
                }
            }
            start += group.len();
        }
        Ok(filled)
    }

    /// `None` if there is no font for these characters.
    fn fill_in_group(
        &mut self,
        system: &Conversion,
        group: &[Cluster],
        source: TextSource<'_>,
    ) -> Result<Option<Vec<Drawn>>> {
        let mut text: Vec<&str> = group.iter().map(|cluster| &*cluster.text).collect();
        if group.iter().any(|cluster| cluster.is_backwards) {
            text.reverse();
        }
        let services = system.services();
        let style = source.text_style(services);
        // Quietly, because the whole text is reported if anything is missing
        let line = services
            .fonts
            .shape_line(&Context::default(), &text.concat(), &style)?;
        if line.positions().any(|glyph| glyph.missing) {
            return Ok(None);
        }
        let glyphs = || group.iter().flat_map(|cluster| &cluster.glyphs);
        let left = glyphs().map(|glyph| glyph.x).min().unwrap_or_default();
        let right = glyphs().map(|glyph| glyph.x + glyph.advance).max();
        let room = (right.unwrap_or_default() - left).to_pt();
        // The layout did not know the widths. The text keeps to its room.
        let width = line.width().to_pt();
        let squeeze = if width > room { room / width } else { 1.0 };
        let mut out = Vec::new();
        let start = left.to_pt() + (room - width * squeeze) / 2.0;
        for glyph in line.positions() {
            let mut drawn = self.glyph(Tier::System, system, &glyph, glyph.cluster_text)?;
            match &mut drawn {
                Drawn::Glyph { x, scale, .. } => {
                    *x = start + *x * squeeze;
                    scale.0 *= squeeze;
                }
                Drawn::Mark { x, advance, .. } => {
                    *x = start + *x * squeeze;
                    *advance *= squeeze;
                }
            }
            out.push(drawn);
        }
        Ok(Some(out))
    }

    /// Draws characters that no font for texts has with a font of the system that has
    /// pictures only.
    fn fill_in_pictures(
        &mut self,
        clusters: &[Cluster],
        filled: &mut HashMap<usize, Vec<Drawn>>,
    ) -> Result<()> {
        if self.pictures.is_none() {
            return Ok(());
        }
        let mut number = 0;
        while number < clusters.len() {
            let is_open = |(offset, next): &(usize, &Cluster)| {
                next.is_missing
                    && next.run == clusters[number].run
                    && !filled.contains_key(&(number + offset))
            };
            // Several characters can be one picture, such as a flag.
            let row = clusters[number..].iter().enumerate();
            let count = row.take_while(is_open).count();
            if count > 0 {
                self.fill_in_row(&clusters[number..number + count], number, filled)?;
            }
            number += count.max(1);
        }
        Ok(())
    }

    fn fill_in_row(
        &mut self,
        row: &[Cluster],
        first: usize,
        filled: &mut HashMap<usize, Vec<Drawn>>,
    ) -> Result<()> {
        let mut order: Vec<usize> = (0..row.len()).collect();
        if row.iter().any(|cluster| cluster.is_backwards) {
            order.reverse();
        }
        let mut text = String::new();
        // Where each cluster begins in the text
        let mut starts = Vec::with_capacity(order.len());
        for &number in &order {
            starts.push(text.len());
            text.push_str(&row[number].text);
        }
        let shaped = self.pictures.as_ref().and_then(|fonts| fonts.shape(&text));
        let Some((font_number, pictures)) = shaped else {
            return Ok(());
        };
        let source = Source::Pictures(font_number);
        let Some(font) = self.color_font(source) else {
            return Ok(());
        };
        for picture in pictures {
            // The clusters that it stands for. A row can be long, so they are not all
            // looked at for each picture.
            let first_inside = starts.partition_point(|&start| start < picture.text.start);
            let after = starts.partition_point(|&start| start < picture.text.end);
            let numbers = order.get(first_inside..after).unwrap_or_default();
            let glyphs = || numbers.iter().flat_map(|&number| &row[number].glyphs);
            let left = glyphs().map(|glyph| glyph.x).min();
            let right = glyphs().map(|glyph| glyph.x + glyph.advance).max();
            let (Some(left), Some(right), Some(own)) = (left, right, glyphs().next()) else {
                continue;
            };
            let (left, room) = (left.to_pt(), (right - left).to_pt());
            if room <= 0.0 {
                continue;
            }
            // The layout did not know the size. A picture keeps its proportions.
            let scale = (own.size.to_pt() / font.units_per_em()).min(room / picture.width);
            let start = left + (room - picture.width * scale) / 2.0;
            let mut drawn = Vec::new();
            for &(glyph, x, y) in &picture.glyphs {
                let Some(look) = self.colored(source, glyph)? else {
                    break;
                };
                drawn.push(Drawn::Glyph {
                    font: source,
                    glyph,
                    look,
                    x: start + x * scale,
                    y: own.y.to_pt() + y * scale,
                    scale: (scale, scale),
                });
            }
            if drawn.len() < picture.glyphs.len() {
                // A damaged one
                continue;
            }
            filled.extend(numbers.iter().map(|number| (first + number, Vec::new())));
            if let Some(number) = numbers.iter().min() {
                filled.insert(first + number, drawn);
            }
        }
        Ok(())
    }

    fn glyph(
        &mut self,
        tier: Tier,
        conversion: &Conversion,
        glyph: &PlacedGlyph<'_>,
        text: &str,
    ) -> Result<Drawn> {
        let (x, y, size) = (glyph.x.to_pt(), glyph.y.to_pt(), glyph.size.to_pt());
        let look = if glyph.missing {
            None
        } else {
            self.look(tier, conversion, (glyph.font, glyph.glyph), text)?
        };
        let Some(look) = look else {
            return Ok(Drawn::Mark {
                x,
                y,
                advance: glyph.advance.to_pt(),
                size,
            });
        };
        let set = conversion.services().fonts.fonts().set();
        let scale = size / f64::from(set.metrics(glyph.font).units_per_em.max(1));
        Ok(Drawn::Glyph {
            font: Source::Font(tier, glyph.font),
            glyph: glyph.glyph.0.into(),
            look,
            x,
            y,
            scale: (scale, scale),
        })
    }

    /// `None` if a mark has to stand in for the glyph
    fn look(
        &mut self,
        tier: Tier,
        conversion: &Conversion,
        (font, glyph): (FontKey, GlyphId),
        text: &str,
    ) -> Result<Option<Look>> {
        let source = Source::Font(tier, font);
        let key = (source, u32::from(glyph.0));
        if self.damaged.contains(&key) {
            return Ok(None);
        }
        if let Some(look) = self.looks.get(&key) {
            return Ok(Some(look.clone()));
        }
        if let Some(look) = self.colored(source, key.1)? {
            return Ok(Some(look));
        }
        let Some(drawing) = self.drawing(conversion, (font, glyph), text)? else {
            self.damaged.insert(key);
            return Ok(None);
        };
        let outline = path(&drawing.segments);
        // A command and at most three points of 8 bytes each
        let bytes = 25 * drawing.segments.len();
        let look = Look::Outline(outline.map(Arc::new));
        Ok(Some(self.keep(key, look, bytes)))
    }

    /// The glyph in its own colours, if it has such
    fn colored(&mut self, source: Source, glyph: u32) -> Result<Option<Look>> {
        let key = (source, glyph);
        if let Some(look @ Look::Colored(_)) = self.looks.get(&key) {
            return Ok(Some(look.clone()));
        }
        let Some(font) = self.color_font(source) else {
            return Ok(None);
        };
        let context = self.layout.context();
        let Some(colored) = font.colored(glyph, context)? else {
            return Ok(None);
        };
        let bytes = match &colored {
            Colored::Layers => 0,
            Colored::Picture(picture) => picture.bytes(),
        };
        Ok(Some(self.keep(key, Look::Colored(colored), bytes)))
    }

    fn keep(&mut self, key: (Source, u32), look: Look, bytes: usize) -> Look {
        // With the entry of the map
        let bytes = bytes + 128;
        if self.bytes + bytes > CACHE_BYTES {
            self.looks.clear();
            self.bytes = 0;
        }
        self.bytes += bytes;
        self.looks.insert(key, look.clone());
        look
    }

    /// The outline in units of the font. `None` if a mark has to stand in for it.
    fn drawing(
        &mut self,
        conversion: &Conversion,
        (key, glyph): (FontKey, GlyphId),
        text: &str,
    ) -> Result<Option<Drawing>> {
        let services = conversion.services();
        let (font, id) = match key {
            FontKey::Standard(font) => return self.standard_drawing(conversion, font, glyph),
            FontKey::Face(id) => (services.fonts.fonts().set().face(id), id),
        };
        let Some(face) = font else {
            // The session has reported that the file is gone.
            log::debug!("no outlines for the glyphs of {id:?}");
            return Ok(None);
        };
        match outline_of(&face, glyph, text) {
            Ok(drawing) => Ok(Some(drawing)),
            Err(reason) => {
                let name = postscript_name(&face);
                let glyph = (key, glyph);
                self.problems
                    .report_glyph(services.ctx, &name, glyph, text, &reason)?;
                Ok(None)
            }
        }
    }

    /// The outline of a character in a font that is like a standard one, as wide as in
    /// that and with 1000 units per em
    fn standard_drawing(
        &mut self,
        conversion: &Conversion,
        font: StandardFont,
        glyph: GlyphId,
    ) -> Result<Option<Drawing>> {
        let code = glyph.0.to_be_bytes()[1];
        let width = f64::from(font.widths()[usize::from(code)]);
        let Some(c) = character(font, code).filter(|c| !c.is_whitespace()) else {
            return Ok(Some(Drawing {
                segments: Vec::new(),
                advance: width,
            }));
        };
        let own = self.substitute(conversion, font)?;
        let own_glyph = own.glyph(c).filter(|&glyph| glyph != GlyphId(0));
        // Any other font is better than none, above all for symbols.
        let other = || -> Result<_> {
            let set = conversion.services().fonts.fonts().set();
            match face_for(set, c)? {
                None => {
                    let found = face_for(&super::system_fonts().set, c)?;
                    if let Some((face, _)) = &found {
                        self.report_system_font(conversion, font, face)?;
                    }
                    Ok(found)
                }
                found => Ok(found),
            }
        };
        let found = match own_glyph {
            Some(glyph) => Some((own, glyph)),
            None => other()?,
        };
        let drawing = found.and_then(|(face, glyph)| {
            let drawing = outline_of(&face, glyph, &c.to_string()).ok()?;
            Some((drawing, 1000.0 / f64::from(face.units_per_em().max(1))))
        });
        if let Some((drawing, height)) = drawing {
            let across = if drawing.advance > 0.0 {
                width / drawing.advance
            } else {
                height
            };
            let place = |(x, y): (f64, f64)| (x * across, y * height);
            let segments = drawing.segments.iter().map(|segment| segment.map(place));
            return Ok(Some(Drawing {
                segments: segments.collect(),
                advance: width,
            }));
        }
        let glyph = (FontKey::Standard(font), glyph);
        self.problems.report_glyph(
            conversion.context(),
            font.name(),
            glyph,
            &c.to_string(),
            "no font of the system has it",
        )?;
        Ok(None)
    }

    fn substitute(
        &mut self,
        conversion: &Conversion,
        font: StandardFont,
    ) -> Result<Arc<LoadedFace>> {
        if let Some(face) = self.standard.get(&font) {
            return Ok(Arc::clone(face));
        }
        let find = |set: &FontSet| standard_substitute(set, font).and_then(|id| set.face(id));
        let set = conversion.services().fonts.fonts().set();
        let own = find(set);
        let is_own = own.is_some();
        let face = own.or_else(|| find(&super::system_fonts().set));
        let face = face.ok_or_else(|| {
            FopError::Generic(format!(
                "PNG and JPEG output needs fonts, but none that can stand in for {} is installed \
                 on this system or was added",
                font.name()
            ))
        })?;
        if !is_own {
            self.report_system_font(conversion, font, &face)?;
        }
        self.standard.insert(font, Arc::clone(&face));
        Ok(face)
    }

    /// Reports that a font of the system stands in for a standard one, if the caller has
    /// chosen fonts without those of the system.
    fn report_system_font(
        &self,
        conversion: &Conversion,
        font: StandardFont,
        face: &LoadedFace,
    ) -> Result<()> {
        let mut faces = conversion.services().fonts.fonts().set().faces();
        let is_expected =
            self.system.is_some() || faces.any(|(_, face)| face.origin == Origin::System);
        if is_expected {
            return Ok(());
        }
        let (font, name) = (font.name(), postscript_name(face));
        let message = format!(
            "{font} is drawn with {name}, a font of the system, because there is no similar font \
             among those that may be used"
        );
        let event = Event::new(events::SYSTEM_FONT_USED, Severity::Warning, message)
            .with_param("subject", font)
            .with_param("substitute", name);
        conversion.context().report(event)?;
        Ok(())
    }
}

/// A font that is not one of the standard ones and has this character
fn face_for(set: &Arc<FontSet>, c: char) -> Result<Option<(Arc<LoadedFace>, GlyphId)>> {
    let policy = FontPolicy {
        standard_fonts: StandardFonts::MustEmbed,
        ..super::POLICY
    };
    // Quietly: the caller knows what else to do.
    let context = Context::builder().sink(Arc::new(CollectSink::default()));
    let context = context.build().unwrap_or_default();
    let conversion = Engine::new(Arc::clone(set)).conversion(context, policy);
    let services = conversion.services();
    let style = TextStyle::new(FontRequest::new(""), Length::from_pt(12.0));
    let line = services
        .fonts
        .shape_line(services.ctx, &c.to_string(), &style)?;
    let glyph = line.positions().find(|glyph| !glyph.missing);
    Ok(glyph.and_then(|glyph| match glyph.font {
        FontKey::Face(id) => Some((set.face(id)?, glyph.glyph)),
        FontKey::Standard(_) => None,
    }))
}

/// The character that a standard font has at this code
fn character(font: StandardFont, code: u8) -> Option<char> {
    if !font.is_symbolic() {
        return win_ansi_char(code);
    }
    let is_it = |c: &char| {
        let glyph = font.own_glyph(*c);
        matches!(glyph, Some(StandardGlyph::Painted { code: own, .. }) if own == code)
    };
    // The code of the Greek mu is also that of the micro sign, and some fonts like Symbol
    // have the glyph of the code U+00B5 at that character.
    let mut others = '\u{100}'..='\u{FFFF}';
    others.find(is_it).or_else(|| (' '..='\u{FF}').find(is_it))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Symbol encoding (ISO 32000-1, D.5): 0x6D is mu, 0xB5 proportional and 0x44 Delta.
    #[test]
    fn codes_of_symbol_are_looked_for_as_the_letters_that_they_are() {
        for (code, expected) in [
            (0x6D, '\u{3BC}'),
            (0xB5, '\u{221D}'),
            (0x44, '\u{394}'),
            (0x57, '\u{3A9}'),
            (0x31, '1'),
            (0xB4, '\u{D7}'),
        ] {
            assert_eq!(character(StandardFont::Symbol, code), Some(expected));
        }
        assert_eq!(character(StandardFont::Helvetica, 0xB5), Some('\u{B5}'));
    }
}
