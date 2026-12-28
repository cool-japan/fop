//! The outlines of all texts of a document.

use crate::engine::{Conversion, Engine};
use crate::paint::{items, readable, win_ansi_char};
use crate::paint::{outline_of, Drawing, FontProblems, Item, Lines, TextRun};
use crate::svg::{fill, path_data, shape_element};
use fop_context::{CollectSink, Context};
use fop_fonts::{
    postscript_name, standard_substitute, FontKey, FontPolicy, FontSet, GlyphId, LoadedFace,
    PlacedGlyph, ShapedLine, StandardFonts,
};
use fop_layout::area::{Area, TraitSet};
use fop_layout::{text_style, AreaId, AreaTree};
use fop_types::font_metrics::{StandardFont, StandardGlyph};
use fop_types::{FopError, Result};
use std::collections::HashMap;
use std::sync::Arc;

/// What is painted in an area
#[derive(Debug)]
enum Drawn {
    Glyph {
        /// Overlapping glyphs of one font are joined.
        font: (Origin, FontKey),
        drawing: Arc<Drawing>,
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

/// The glyphs of every text as paths
#[derive(Debug, Default)]
pub(crate) struct Drawings {
    areas: HashMap<AreaId, Vec<Drawn>>,
}

impl Drawings {
    /// `system` shows characters that the fonts of the layout lack. It is given only if
    /// the layout knew no other fonts than the standard ones.
    ///
    /// # Errors
    ///
    /// Fails if there is no font for a standard one, or if the job is stopped.
    pub fn collect(lines: &Lines, tree: &AreaTree, system: Option<&Conversion>) -> Result<Self> {
        let mut collector = Collector {
            lines,
            system,
            glyphs: HashMap::new(),
            standard: HashMap::new(),
            problems: FontProblems::default(),
        };
        let mut areas = HashMap::new();
        for (id, area, line) in lines.iter(tree) {
            lines.conversion().context().checkpoint()?;
            areas.insert(id, collector.area(area, line)?);
        }
        Ok(Self { areas })
    }

    /// The SVG elements for a text
    pub fn elements(&self, run: &TextRun<'_>) -> Vec<String> {
        let mut elements = Vec::new();
        let mut path = String::new();
        let mut last = None;
        let end = |path: &mut String, elements: &mut Vec<String>| {
            if !path.is_empty() {
                elements.push(format!(r#"<path d="{path}"{} />"#, fill(&run.color)));
                path.clear();
            }
        };
        for drawn in self.areas.get(&run.id).into_iter().flatten() {
            match drawn {
                Drawn::Glyph {
                    font,
                    drawing,
                    x,
                    y,
                    scale,
                } => {
                    // The outlines of two fonts can have opposite directions, and would
                    // make a hole where they overlap.
                    if last.replace(*font) != Some(*font) {
                        end(&mut path, &mut elements);
                    }
                    let (left, baseline) = (run.x + x, run.baseline - y);
                    let place = |(x, y): (f64, f64)| (left + x * scale.0, baseline - y * scale.1);
                    let placed = drawing.segments.iter().map(|segment| segment.map(place));
                    path.push_str(&path_data(&placed.collect::<Vec<_>>()));
                }
                Drawn::Mark {
                    x,
                    y,
                    advance,
                    size,
                } => {
                    end(&mut path, &mut elements);
                    elements.push(shape_element(&run.mark((*x, *y), *advance, *size)));
                }
            }
        }
        end(&mut path, &mut elements);
        elements
    }
}

/// Fonts of the layout or of the system. Their numbers are different.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Origin {
    Layout,
    System,
}

struct Collector<'a> {
    lines: &'a Lines,
    system: Option<&'a Conversion>,
    /// `None` for a damaged glyph
    glyphs: HashMap<(Origin, FontKey, GlyphId), Option<Arc<Drawing>>>,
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

impl Collector<'_> {
    fn area(&mut self, area: &Area, line: &ShapedLine) -> Result<Vec<Drawn>> {
        let mut clusters = Vec::new();
        let (mut run, mut is_backwards, mut has_object) = (0, false, false);
        items(line, area, |item| match item {
            Item::Run { backwards, .. } => (run, is_backwards) = (run + 1, backwards),
            Item::Hint(..) => {}
            Item::Object { .. } => has_object = true,
            Item::Cluster(glyphs, text) => {
                let without_text = |glyph: &PlacedGlyph<'_>| PlacedGlyph {
                    cluster_text: "",
                    ..*glyph
                };
                clusters.push(Cluster {
                    glyphs: glyphs.iter().map(without_text).collect(),
                    text: readable(text),
                    is_missing: glyphs.iter().any(|glyph| glyph.missing),
                    run,
                    is_backwards,
                });
            }
        });
        let layout = self.lines.conversion();
        if has_object {
            FontProblems::report_object(layout.context())?;
        }
        let mut out = Vec::new();
        let mut is_missing = false;
        for group in clusters.chunk_by(Cluster::joins) {
            if group.iter().any(|cluster| cluster.is_missing)
                && self.fill_in(group, area, &mut out)?
            {
                continue;
            }
            for cluster in group {
                is_missing |= cluster.is_missing;
                for glyph in &cluster.glyphs {
                    out.push(self.glyph(Origin::Layout, layout, glyph, &cluster.text)?);
                }
            }
        }
        let services = self.system.unwrap_or(layout).services();
        self.problems.check_text(services, area, is_missing)?;
        Ok(out)
    }

    /// Draws characters that the layout had no font for with one of the system. Returns
    /// false if there is none.
    fn fill_in(&mut self, group: &[Cluster], area: &Area, out: &mut Vec<Drawn>) -> Result<bool> {
        let Some(system) = self.system else {
            return Ok(false);
        };
        let mut text: Vec<&str> = group.iter().map(|cluster| &*cluster.text).collect();
        if group.iter().any(|cluster| cluster.is_backwards) {
            text.reverse();
        }
        let services = system.services();
        let style = text_style(&area.traits, services);
        // Quietly, because the whole text is reported if anything is missing
        let line = services
            .fonts
            .shape_line(&Context::default(), &text.concat(), &style)?;
        if line.positions().any(|glyph| glyph.missing) {
            return Ok(false);
        }
        let glyphs = || group.iter().flat_map(|cluster| &cluster.glyphs);
        let left = glyphs().map(|glyph| glyph.x).min().unwrap_or_default();
        let right = glyphs().map(|glyph| glyph.x + glyph.advance).max();
        let room = (right.unwrap_or_default() - left).to_pt();
        // The layout did not know the widths. The text keeps to its room.
        let width = line.width().to_pt();
        let squeeze = if width > room { room / width } else { 1.0 };
        let start = left.to_pt() + (room - width * squeeze) / 2.0;
        for glyph in line.positions() {
            let mut drawn = self.glyph(Origin::System, system, &glyph, glyph.cluster_text)?;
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
        Ok(true)
    }

    fn glyph(
        &mut self,
        origin: Origin,
        conversion: &Conversion,
        glyph: &PlacedGlyph<'_>,
        text: &str,
    ) -> Result<Drawn> {
        let (x, y, size) = (glyph.x.to_pt(), glyph.y.to_pt(), glyph.size.to_pt());
        let key = (origin, glyph.font, glyph.glyph);
        if !glyph.missing && !self.glyphs.contains_key(&key) {
            let drawing = self.drawing(conversion, (glyph.font, glyph.glyph), text)?;
            self.glyphs.insert(key, drawing.map(Arc::new));
        }
        let drawing = self.glyphs.get(&key).and_then(Option::as_ref);
        let Some(drawing) = drawing.filter(|_| !glyph.missing) else {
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
            font: (origin, glyph.font),
            drawing: Arc::clone(drawing),
            x,
            y,
            scale: (scale, scale),
        })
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
        let other = || {
            let set = conversion.services().fonts.fonts().set();
            match face_for(set, c)? {
                None => face_for(&super::system_fonts(), c),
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
        let face = find(set).or_else(|| find(&super::system_fonts()));
        let face = face.ok_or_else(|| {
            FopError::Generic(format!(
                "PNG and JPEG output needs fonts, but none that can stand in for {} is installed \
                 on this system",
                font.name()
            ))
        })?;
        self.standard.insert(font, Arc::clone(&face));
        Ok(face)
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
    let style = text_style(&TraitSet::default(), services);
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
    (' '..='\u{FFFF}').find(is_it)
}
