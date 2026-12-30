//! The texts of an image

use super::compile::Compiler;
use super::fonts::{clusters, direction, Letters, Placed};
use super::{concat_all, matrix, Note, Op};
use crate::paint::{face_with, inverse, outline_of, Drawing, Matrix, Segment};
use fop_fonts::{standard_substitute, FontKey, GlyphId, LoadedFace};
use fop_types::font_metrics::StandardFont;
use fop_types::Color;
use std::sync::Arc;
use usvg::layout::{PositionedGlyph, Span};
use usvg::tiny_skia_path::{Path, PathBuilder};

/// The place of a glyph: from font units, with y upwards, to the text
struct Place {
    font: FontKey,
    /// The number of its font for the reader
    key: usvg::FontKey,
    units_per_em: f64,
    to_text: Matrix,
}

impl Compiler<'_> {
    fn place(&self, glyph: &PositionedGlyph) -> Option<Place> {
        let to_text = matrix(glyph.outline_transform());
        let (font, _) = self.fonts.find(glyph.font)?;
        let size = f64::from(glyph.font_size());
        let set = self.conversion.services().fonts.fonts().set();
        let units_per_em = f64::from(set.metrics(font).units_per_em.max(1));
        let is_seen = size > 0.0 && inverse(to_text).is_some();
        is_seen.then_some(Place {
            font,
            key: glyph.font,
            units_per_em,
            to_text,
        })
    }

    /// The glyphs of a text and its lines. `to_scene` leads from the text to the scene.
    pub(super) fn text(&mut self, text: &usvg::Text, to_scene: Matrix) -> Vec<Op> {
        let spans = || text.chunks().iter().flat_map(|chunk| chunk.spans());
        let is_small_caps = spans().next().is_some() && spans().all(|span| span.small_caps());
        let mut ops = Vec::new();
        for span in text.layouted().iter().filter(|span| span.visible) {
            for line in [&span.overline, &span.underline].into_iter().flatten() {
                self.path(line, to_scene, &mut ops);
            }
            let written = span.positioned_glyphs.iter();
            self.written
                .extend(written.map(|glyph| glyph.text.as_str()));
            self.written.push(' ');
            let fill = span.fill.as_ref().map(|fill| {
                let opacity = f64::from(fill.opacity().get());
                (fill.paint(), opacity)
            });
            let is_solid = matches!(fill, Some((usvg::Paint::Color(_), _)));
            let solid = fill.map(|(paint, opacity)| self.one_color(paint, opacity));
            // The lines around the letters of a standard font are those of another font. The
            // letters have to be the same, or both would be seen beside each other.
            let is_standard = |glyph: &PositionedGlyph| {
                let font = self.fonts.find(glyph.font);
                matches!(font, Some((FontKey::Standard(_), _)))
            };
            let is_mixed = span.stroke.is_some() && span.positioned_glyphs.iter().any(is_standard);
            let is_plain = is_solid && !self.needs_outlines && !is_mixed;
            let filled = |compiler: &mut Self, ops: &mut Vec<Op>| match solid {
                Some(color) if is_plain => {
                    compiler.glyphs(span, (color, is_small_caps), to_scene, ops);
                }
                _ => {
                    if let Some(fill) = &span.fill {
                        if let Some(path) =
                            compiler.outlines(span, (solid, is_small_caps), to_scene, ops)
                        {
                            compiler.fill(&path, fill, to_scene, ops);
                        }
                    }
                }
            };
            let stroked = |compiler: &mut Self, ops: &mut Vec<Op>| {
                if let Some(stroke) = &span.stroke {
                    let color = compiler.one_color(stroke.paint(), stroke.opacity().get().into());
                    // If there are no outlines, the letters are not written twice.
                    let color = span.fill.is_none().then_some(color);
                    if let Some(path) =
                        compiler.outlines(span, (color, is_small_caps), to_scene, ops)
                    {
                        compiler.stroke(&path, stroke, to_scene, ops);
                    }
                }
            };
            if span.paint_order == usvg::PaintOrder::FillAndStroke {
                filled(self, &mut ops);
                stroked(self, &mut ops);
            } else {
                stroked(self, &mut ops);
                filled(self, &mut ops);
            }
            if let Some(line) = &span.line_through {
                self.path(line, to_scene, &mut ops);
            }
        }
        ops
    }

    /// A paint as a single colour: that in the middle of a gradient, and black for a pattern
    fn one_color(&self, paint: &usvg::Paint, opacity: f64) -> Color {
        let stops = match paint {
            usvg::Paint::Color(of) => return self.color(*of, opacity),
            usvg::Paint::LinearGradient(gradient) => gradient.stops(),
            usvg::Paint::RadialGradient(gradient) => gradient.stops(),
            usvg::Paint::Pattern(_) => &[],
        };
        let middle = stops.get(stops.len() / 2);
        let color = middle.map_or(usvg::Color::black(), |stop| stop.color());
        self.color(color, opacity)
    }

    /// The glyphs as text in the fonts of the job
    fn glyphs(
        &mut self,
        span: &Span,
        (color, is_small_caps): (Color, bool),
        to_scene: Matrix,
        ops: &mut Vec<Op>,
    ) {
        let mut rest = span.positioned_glyphs.as_slice();
        while let [first, ..] = rest {
            let Some(place) = self.place(first) else {
                rest = &rest[1..];
                continue;
            };
            // From the first glyph with y downwards and in units of the image
            let unit = f64::from(first.font_size()) / place.units_per_em;
            let line = concat_all([[1.0 / unit, 0.0, 0.0, -1.0 / unit, 0.0, 0.0], place.to_text]);
            let Some(to_line) = inverse(line) else {
                rest = &rest[1..];
                continue;
            };
            let mut placed: Vec<Placed<'_>> = Vec::new();
            let mut is_backwards = None;
            let mut count = 0;
            for glyph in rest {
                let Some(next) = self.place(glyph) else {
                    break;
                };
                let own = direction(&glyph.text);
                let [a, b, c, d, x, y] = concat_all([next.to_text, to_line]);
                let is_alike = |value: f64, wanted: f64| (value - wanted).abs() < 1e-3 * unit;
                let belongs = next.font == place.font
                    && glyph.font_size() == first.font_size()
                    && is_alike(a, unit)
                    && is_alike(d, -unit)
                    && is_alike(b, 0.0)
                    && is_alike(c, 0.0)
                    && placed
                        .last()
                        .is_none_or(|last| x > last.x - unit * place.units_per_em / 2.0)
                    && y.abs() < unit * place.units_per_em
                    && (own.is_none() || is_backwards.is_none() || own == is_backwards);
                if !belongs {
                    break;
                }
                is_backwards = is_backwards.or(own);
                placed.push(Placed {
                    glyph: u16::try_from(glyph.id.0).map_or(GlyphId(0), GlyphId),
                    x,
                    y: (-y / unit).round() as i32,
                    advance: self.advance(place.font, glyph.id.0),
                    text: &glyph.text,
                });
                count += 1;
            }
            rest = &rest[count.max(1)..];
            let (text, glyphs, is_backwards) = clusters(&placed);
            let Some((_, used)) = self.fonts.find(place.key) else {
                continue;
            };
            let letters = Letters {
                font: place.font,
                used,
                units_per_em: place.units_per_em as u16,
                text,
                glyphs,
                places: placed.iter().map(|glyph| glyph.x).collect(),
                size: first.font_size().into(),
                is_backwards,
            };
            ops.push(Op::Text {
                letters: Box::new(letters),
                color,
                is_small_caps,
                matrix: concat_all([line, to_scene]),
            });
        }
    }

    fn advance(&mut self, font: FontKey, glyph: u32) -> i32 {
        let number = u16::try_from(glyph).unwrap_or(0);
        match font {
            FontKey::Standard(font) => font.widths()[usize::from(number.to_be_bytes()[1])].into(),
            FontKey::Face(_) => self
                .face(font)
                .map_or(0, |face| face.advance(GlyphId(number))),
        }
    }

    fn face(&mut self, font: FontKey) -> Option<Arc<LoadedFace>> {
        if let Some(known) = self.faces.get(&font) {
            return known.clone();
        }
        let set = self.conversion.services().fonts.fonts().set();
        let id = match font {
            FontKey::Face(id) => Some(id),
            FontKey::Standard(font) => standard_substitute(set, font),
        };
        let face = id.and_then(|id| set.face(id));
        #[cfg(feature = "raster")]
        let face = face.or_else(|| match font {
            FontKey::Standard(font) if self.conversion.draws_with_system_fonts() => {
                crate::raster::system_substitute(font)
            }
            _ => None,
        });
        self.faces.insert(font, face.clone());
        face
    }

    /// The font for the outline of a glyph. Another one is better than none for a symbol.
    fn face_of(&mut self, font: FontKey, glyph: &PositionedGlyph) -> Option<Arc<LoadedFace>> {
        let face = self.face(font);
        let c = glyph.text.chars().next();
        let (FontKey::Standard(font), Some(c)) = (font, c) else {
            return face;
        };
        let has_it = |face: &Arc<LoadedFace>| face.glyph(c).is_some_and(|it| it != GlyphId(0));
        if !font.is_symbolic() || face.as_ref().is_some_and(has_it) {
            return face;
        }
        let set = self.conversion.services().fonts.fonts().set();
        let other = self.symbols.entry(c).or_insert_with(|| {
            let found = face_with(set, c).ok().flatten();
            found.map(|(face, _)| face)
        });
        other.clone().or(face)
    }

    /// The outlines of the letters. If a standard font has none, the letters are written in
    /// `plain` instead.
    fn outlines(
        &mut self,
        span: &Span,
        (plain, is_small_caps): (Option<Color>, bool),
        to_scene: Matrix,
        ops: &mut Vec<Op>,
    ) -> Option<Path> {
        let mut builder = PathBuilder::new();
        for glyph in &span.positioned_glyphs {
            let Some(place) = self.place(glyph) else {
                continue;
            };
            let Some(face) = self.face_of(place.font, glyph) else {
                let FontKey::Standard(font) = place.font else {
                    continue;
                };
                self.note(Note::simplified(format!(
                    "text in an SVG image needs the outlines of the font {}, and no font of the \
                     job can stand in for it; the text is plain, or left out where only its shape \
                     matters",
                    font.name()
                )));
                if self.needs_outlines {
                    self.lost_font.get_or_insert(font);
                } else if let Some(color) = plain {
                    self.glyphs(span, (color, is_small_caps), to_scene, ops);
                }
                return None;
            };
            let (drawing, across) = match place.font {
                FontKey::Standard(font) => substitute(&face, font, glyph),
                FontKey::Face(_) => {
                    let id = u16::try_from(glyph.id.0).map_or(GlyphId(0), GlyphId);
                    (outline_of(&face, id, &glyph.text).ok(), 1.0)
                }
            };
            let Some(drawing) = drawing else {
                self.note(Note::simplified(
                    "a letter in an SVG image has a damaged outline and is left out",
                ));
                continue;
            };
            let unit = match place.font {
                FontKey::Standard(_) => place.units_per_em / f64::from(face.units_per_em().max(1)),
                FontKey::Face(_) => 1.0,
            };
            let scale = [unit * across, 0.0, 0.0, unit, 0.0, 0.0];
            add(&mut builder, &drawing, concat_all([scale, place.to_text]));
        }
        builder.finish()
    }
}

/// The glyph of another font for one of a standard font, and how much wider it has to be
fn substitute(
    face: &Arc<LoadedFace>,
    font: StandardFont,
    glyph: &PositionedGlyph,
) -> (Option<Drawing>, f64) {
    let Some(c) = glyph.text.chars().next() else {
        return (Some(Drawing::default()), 1.0);
    };
    let drawing = match face.glyph(c) {
        Some(own) => outline_of(face, own, &glyph.text).ok(),
        None => None,
    };
    let wanted = f64::from(font.widths()[glyph.id.0 as usize % 256]) / 1000.0;
    let own = drawing.as_ref().map_or(0.0, |drawing| drawing.advance);
    let own = own / f64::from(face.units_per_em().max(1));
    let across = if own > 0.0 && wanted > 0.0 {
        wanted / own
    } else {
        1.0
    };
    (drawing, across)
}

fn add(builder: &mut PathBuilder, drawing: &Drawing, to_text: Matrix) {
    let at = |point| {
        let (x, y) = crate::paint::apply(to_text, point);
        (x as f32, y as f32)
    };
    for segment in &drawing.segments {
        match *segment {
            Segment::Move(p) => {
                let (x, y) = at(p);
                builder.move_to(x, y);
            }
            Segment::Line(p) => {
                let (x, y) = at(p);
                builder.line_to(x, y);
            }
            Segment::Curve(a, b, p) => {
                let ((x1, y1), (x2, y2), (x, y)) = (at(a), at(b), at(p));
                builder.cubic_to(x1, y1, x2, y2, x, y);
            }
            Segment::Close => builder.close(),
        }
    }
}
