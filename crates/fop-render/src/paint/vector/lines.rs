//! Lines of text in several fonts or scripts
//!
//! The reader of SVG shapes a whole line in one font after the other and puts the results
//! together glyph by glyph, which fails if the fonts have different numbers of glyphs for the
//! text. It also has one script for all letters that follow each other from left to right.
//! Such lines are set here as those of the document are, at the places that SVG wants.

use super::compile::Compiler;
use super::concat_all;
use super::fonts::{request, FontUse};
use super::letters::{Glyph, Piece, Rule};
use crate::paint::{Matrix, IDENTITY};
use fop_fonts::{
    BaseDirection, FontError, FontFeature, FontKey, FontMetrics, GlyphFlags, LineBreakRule,
    LineEnd, ParagraphInput, ShapedLine, TextSpan,
};
use fop_types::Length;
use read_fonts::TableProvider as _;
use std::borrow::Cow;
use std::sync::Arc;
use usvg::tiny_skia_path::{PathBuilder, Rect};
use usvg::{AlignmentBaseline, BaselineShift, DominantBaseline, TextAnchor, TextFlow};

/// The largest font size of a line while it is shaped. Lengths have steps of a thousandth,
/// which must not be seen where the unit of the image is large.
const SIZE: f64 = 100.0;

/// The part of Unicode that a letter is in, if its forms depend on the script
fn complex_script(c: char) -> Option<u32> {
    match u32::from(c) {
        // Two blocks of Khmer, of Myanmar and of others are far from each other.
        0x1780..=0x17FF | 0x19E0..=0x19FF => Some(1),
        0x1000..=0x109F | 0xA9E0..=0xA9FF | 0xAA60..=0xAA7F => Some(2),
        0x0900..=0x097F | 0x1CD0..=0x1CFF | 0xA8E0..=0xA8FF => Some(3),
        c @ (0x0980..=0x0FFF
        | 0x1700..=0x177F
        | 0x1900..=0x1CCF
        | 0xA800..=0xABFF
        | 0x11000..=0x11FFF) => Some(c >> 7),
        _ => None,
    }
}

/// Whether letters with forms of their own follow or precede those of another script
fn has_scripts(text: &str) -> bool {
    let mut letters = text.chars().filter(|c| c.is_alphabetic());
    let first = letters.next().map(complex_script);
    first.is_some_and(|first| letters.any(|c| complex_script(c) != first))
}

/// A cluster of glyphs on the line, in units of the image
struct Cluster {
    /// Its first byte
    byte: usize,
    span: usize,
    start: f64,
    end: f64,
    /// How far this letter and those before it are moved, to the right and down
    shift: (f64, f64),
    turn: Matrix,
    glyphs: Vec<Glyph>,
}

impl Compiler<'_> {
    /// Whether the reader can have set a text wrongly: a letter is not in the font that was
    /// asked for, or there are several scripts.
    pub(super) fn is_mixed(&self, text: &usvg::Text, pieces: &[Piece<'_>]) -> bool {
        let has_fonts = |piece: &Piece<'_>| {
            let first = piece.glyphs.first();
            let font = first.and_then(|glyph| self.first_font(&glyph.used));
            let mut glyphs = piece.glyphs.iter();
            glyphs.any(|glyph| glyph.number == 0 || Some(glyph.font) != font)
        };
        let mut lines = text.chunks().iter();
        pieces.iter().any(has_fonts) || lines.any(|line| has_scripts(line.text()))
    }

    fn first_font(&self, used: &FontUse) -> Option<FontKey> {
        let services = self.conversion.services();
        let line = services.fonts.shape_line(services.ctx, " ", &used.style);
        line.ok()?.runs.first().map(|run| run.primary)
    }

    /// The pieces of a text in lines from left to right. `None` if it has another shape, or
    /// if the fonts for it are missing.
    pub(super) fn lines<'t>(&self, text: &'t usvg::Text) -> Option<Vec<Piece<'t>>> {
        let is_plain = |chunk: &usvg::TextChunk| {
            let mut spans = chunk.spans().iter();
            matches!(chunk.text_flow(), TextFlow::Linear)
                && spans.all(|span| span.text_length().is_none())
        };
        if text.writing_mode() != usvg::WritingMode::LeftToRight
            || !text.chunks().iter().all(is_plain)
        {
            return None;
        }
        let mut pieces = Vec::new();
        let (mut offset, mut last) = (0, (0.0, 0.0));
        for chunk in text.chunks() {
            let start = (
                chunk.x().map_or(last.0, f64::from),
                chunk.y().map_or(last.1, f64::from),
            );
            if let Some(end) = self.chunk(text, chunk, (offset, start), &mut pieces)? {
                last = end;
            }
            offset += chunk.text().chars().count();
        }
        Some(pieces)
    }

    /// Sets a line and returns where it ends, if it has letters.
    fn chunk<'t>(
        &self,
        text: &'t usvg::Text,
        chunk: &'t usvg::TextChunk,
        (offset, start): (usize, (f64, f64)),
        pieces: &mut Vec<Piece<'t>>,
    ) -> Option<Option<(f64, f64)>> {
        let spans = chunk.spans();
        let sizes = spans.iter().map(|span| f64::from(span.font_size().get()));
        let scale = SIZE / sizes.fold(0.0, f64::max);
        let uses: Vec<Arc<FontUse>> = (spans.iter())
            .map(|span| Arc::new(request(span.font())))
            .collect();
        let line = self.shaped(chunk, &uses, scale)?;
        let mut clusters = self.clusters(&line, &uses, scale);
        let logical_first = clusters.iter().map(|cluster| cluster.byte).min();
        let Some(logical_first) = logical_first else {
            return Some(None);
        };

        // The first and the last character of a line count in the order of reading.
        let shifts = shifts(text, offset, chunk.text());
        let (mut left, mut right) = (f64::INFINITY, f64::NEG_INFINITY);
        let (mut first, mut last) = ((0.0, 0.0), (logical_first, (0.0, 0.0)));
        for cluster in &mut clusters {
            let character = chunk.text()[..cluster.byte].chars().count();
            cluster.shift = shifts.get(character).copied().unwrap_or_default();
            let angle = text.rotate().get(offset + character).copied();
            let angle = f64::from(angle.unwrap_or(0.0)).to_radians();
            let (sin, cos) = angle.sin_cos();
            cluster.turn = [cos, sin, -sin, cos, 0.0, 0.0];
            left = left.min(cluster.start + cluster.shift.0);
            right = right.max(cluster.end + cluster.shift.0);
            if cluster.byte == logical_first {
                first = cluster.shift;
            }
            if cluster.byte >= last.0 {
                last = (cluster.byte, cluster.shift);
            }
        }
        let anchor = match chunk.anchor() {
            TextAnchor::Start => 0.0,
            TextAnchor::Middle => (left - right) / 2.0,
            TextAnchor::End => left - right,
        };
        let x = start.0 + first.0 - left + anchor;

        for (number, span) in spans.iter().enumerate() {
            if !span.is_visible() {
                continue;
            }
            let metrics = self.primary(&uses[number], span.font_size().get().into());
            let y = start.1 - metrics.raise(span);
            let mut own: Vec<&mut Cluster> = Vec::new();
            let mut piece = Piece {
                glyphs: Vec::new(),
                fill: span.fill(),
                stroke: span.stroke(),
                order: span.paint_order(),
                below: Vec::new(),
                above: Vec::new(),
            };
            // Parts of the line along which a rule goes without an interruption
            let mut parts: Vec<(f64, Matrix)> = Vec::new();
            let mut before: Option<(usize, (f64, f64))> = None;
            for (place, cluster) in clusters.iter_mut().enumerate() {
                if cluster.span != number {
                    continue;
                }
                let (dx, dy) = cluster.shift;
                let to_text = [1.0, 0.0, 0.0, 1.0, x + cluster.start + dx, y + dy];
                let to_text = concat_all([cluster.turn, to_text]);
                let width = cluster.end - cluster.start;
                let is_next = before.is_some_and(|(at, shift)| {
                    at + 1 == place && shift == cluster.shift && cluster.turn == IDENTITY
                });
                match parts.last_mut().filter(|_| is_next) {
                    Some(part) => part.0 += width,
                    None => parts.push((width, to_text)),
                }
                before = Some((place, cluster.shift));
                for glyph in &mut cluster.glyphs {
                    glyph.to_text = concat_all([glyph.to_text, to_text]);
                }
                own.push(cluster);
            }
            for cluster in own {
                piece.glyphs.append(&mut cluster.glyphs);
            }
            let decoration = span.decoration();
            let rule = |style: Option<&'t usvg::TextDecorationStyle>, centre: f64| {
                let style = style?;
                Some(Rule {
                    data: Cow::Owned(rule(&parts, centre, metrics.thickness)?),
                    fill: style.fill(),
                    stroke: style.stroke(),
                    order: style.paint_order(),
                })
            };
            piece
                .below
                .extend(rule(decoration.overline(), metrics.ascent));
            piece
                .below
                .extend(rule(decoration.underline(), metrics.underline));
            piece
                .above
                .extend(rule(decoration.line_through(), metrics.middle));
            pieces.push(piece);
        }
        let width = clusters.last().map_or(0.0, |cluster| cluster.end);
        let (_, shift) = last;
        // What is before the first letter moves with the anchor.
        Some(Some((x + width + shift.0, start.1 + shift.1)))
    }

    /// The glyphs of a line, `scale` times as large
    fn shaped(
        &self,
        chunk: &usvg::TextChunk,
        uses: &[Arc<FontUse>],
        scale: f64,
    ) -> Option<ShapedLine> {
        let services = self.conversion.services();
        let text = chunk.text();
        let mut spans = Vec::with_capacity(uses.len());
        for (span, used) in chunk.spans().iter().zip(uses) {
            let mut style = used.style.clone();
            style.size = Length::from_pt(f64::from(span.font_size().get()) * scale);
            style.letter_spacing = Length::from_pt(f64::from(span.letter_spacing()) * scale);
            style.word_spacing = Length::from_pt(f64::from(span.word_spacing()) * scale);
            let feature = |tag: &[u8; 4], value| FontFeature { tag: *tag, value };
            if span.small_caps() {
                style.features.push(feature(b"smcp", 1));
            }
            if !span.apply_kerning() {
                style.features.push(feature(b"kern", 0));
            }
            let range = u32::try_from(span.start()).ok()?..u32::try_from(span.end()).ok()?;
            let style = Arc::new(style);
            spans.push(TextSpan { range, style });
        }
        let input = ParagraphInput {
            text,
            spans: &spans,
            base_direction: BaseDirection::LeftToRight,
            line_break: LineBreakRule::Strict,
            word_breaks: &[],
        };
        let session = services.fonts;
        let line = session
            .shape_paragraph(services.ctx, &input)
            .and_then(|shaped| {
                shaped.line(
                    session,
                    0..u32::try_from(text.len()).unwrap_or(u32::MAX),
                    LineEnd::Plain,
                )
            });
        match line {
            Ok(line) => Some(line),
            Err(FontError::Stopped(reason)) => {
                self.fonts.stop(reason);
                None
            }
            // It has been reported.
            Err(_) => None,
        }
    }

    fn clusters(&self, line: &ShapedLine, uses: &[Arc<FontUse>], scale: f64) -> Vec<Cluster> {
        let mut clusters: Vec<Cluster> = Vec::new();
        let mut start = 0.0;
        for (number, run) in line.runs.iter().enumerate() {
            let part = line.part(number..number + 1);
            let end = start + line.run_width(number).to_pt() / scale;
            let is_backwards = run.level % 2 == 1;
            let units_per_em = f64::from(run.units_per_em.max(1));
            let size = run.size.to_pt() / scale;
            let unit = size / units_per_em;
            let first = clusters.len();
            for (placed, glyph) in part.positions().zip(run.glyphs.iter()) {
                let pen = start + placed.x.to_pt() / scale - f64::from(glyph.x_offset) * unit;
                let byte = glyph.cluster as usize;
                let is_new = clusters[first..]
                    .last()
                    .is_none_or(|last| last.byte != byte);
                if is_new {
                    if let Some(last) = clusters[first..].last_mut() {
                        last.end = pen;
                    }
                    clusters.push(Cluster {
                        byte,
                        span: run.span as usize,
                        start: pen,
                        end,
                        shift: (0.0, 0.0),
                        turn: IDENTITY,
                        glyphs: Vec::new(),
                    });
                }
                let (Some(cluster), Some(used)) =
                    (clusters.last_mut(), uses.get(run.span as usize))
                else {
                    continue;
                };
                // The last glyph in the direction of the text has the characters.
                let mut text = String::new();
                if is_new || !is_backwards {
                    text.push_str(placed.cluster_text);
                }
                if let Some(before) = cluster.glyphs.last_mut().filter(|_| !is_backwards) {
                    before.text.clear();
                }
                let is_missing = glyph.flags.contains(GlyphFlags::MISSING);
                let x = pen - cluster.start + f64::from(glyph.x_offset) * unit;
                let y = placed.y.to_pt() / scale;
                cluster.glyphs.push(Glyph {
                    font: placed.font,
                    used: Arc::clone(used),
                    units_per_em,
                    number: if is_missing { 0 } else { placed.glyph.0 },
                    size,
                    text,
                    to_text: [unit, 0.0, 0.0, -unit, x, -y],
                });
            }
            start = end;
        }
        clusters
    }

    /// The measures of the font that a span asks for, at its size
    fn primary(&self, used: &FontUse, size: f64) -> Measures {
        let font = self.first_font(used);
        let set = self.conversion.services().fonts.fonts().set();
        let metrics = font.map_or_else(FontMetrics::default, |font| set.metrics(font));
        let units_per_em = f64::from(metrics.units_per_em.max(1));
        let at_size = |units: f64| units * size / units_per_em;
        let offsets = || {
            let Some(FontKey::Face(id)) = font else {
                return None;
            };
            let face = set.face(id)?;
            let file = read_fonts::FontRef::from_index(face.data(), face.index()).ok()?;
            let table = file.os2().ok()?;
            Some((table.y_subscript_y_offset(), table.y_superscript_y_offset()))
        };
        // Without a table: one fifth and one third (CSS Inline Layout 3, 4.2.2)
        let (sub, sup) = offsets().map_or((size / 5.0, size / 3.0), |(sub, sup)| {
            (at_size(sub.into()), at_size(sup.into()))
        });
        let centre = |line: fop_fonts::Decoration| {
            at_size(f64::from(line.position) - f64::from(line.thickness) / 2.0)
        };
        Measures {
            ascent: at_size(metrics.ascent.into()),
            descent: at_size(metrics.descent.into()),
            x_height: at_size(metrics.x_height.into()),
            underline: centre(metrics.underline),
            middle: centre(metrics.strikeout),
            thickness: at_size(metrics.underline.thickness.into()),
            sub,
            sup,
        }
    }
}

/// How far each character is moved, with those before it
fn shifts(text: &usvg::Text, offset: usize, line: &str) -> Vec<(f64, f64)> {
    let at = |list: &[f32], place: usize| f64::from(list.get(place).copied().unwrap_or(0.0));
    let characters = line.chars().enumerate();
    let mut sum = (0.0, 0.0);
    let shifts = characters.map(|(number, _)| {
        sum.0 += at(text.dx(), offset + number);
        sum.1 += at(text.dy(), offset + number);
        sum
    });
    shifts.collect()
}

/// A line along parts of a text, whose middle is `height` above the baseline
fn rule(
    parts: &[(f64, Matrix)],
    height: f64,
    thickness: f64,
) -> Option<usvg::tiny_skia_path::Path> {
    let mut builder = PathBuilder::new();
    for &(width, [a, b, c, d, x, y]) in parts {
        let top = -height - thickness / 2.0;
        let bar = Rect::from_xywh(0.0, top as f32, width as f32, thickness as f32)
            .map(PathBuilder::from_rect);
        let place =
            usvg::Transform::from_row(a as f32, b as f32, c as f32, d as f32, x as f32, y as f32);
        if let Some(bar) = bar.and_then(|bar| bar.transform(place)) {
            builder.push_path(&bar);
        }
    }
    builder.finish()
}

/// Heights above the baseline, in units of the image
struct Measures {
    ascent: f64,
    descent: f64,
    x_height: f64,
    /// The middle of the underline
    underline: f64,
    /// The middle of a line through the text
    middle: f64,
    thickness: f64,
    /// How far down `sub` is
    sub: f64,
    /// How far up `super` is
    sup: f64,
}

impl Measures {
    /// How far a span is above the baseline of its line, by the rules of the reader
    fn raise(&self, span: &usvg::TextSpan) -> f64 {
        let shifts = span.baseline_shift().iter().map(|shift| match shift {
            BaselineShift::Baseline => 0.0,
            BaselineShift::Subscript => -self.sub,
            BaselineShift::Superscript => self.sup,
            BaselineShift::Number(up) => f64::from(*up),
        });
        let aligned = match span.alignment_baseline() {
            AlignmentBaseline::Auto | AlignmentBaseline::Baseline => {
                match span.dominant_baseline() {
                    DominantBaseline::Ideographic => AlignmentBaseline::Ideographic,
                    DominantBaseline::Hanging => AlignmentBaseline::Hanging,
                    DominantBaseline::Mathematical => AlignmentBaseline::Mathematical,
                    DominantBaseline::Central => AlignmentBaseline::Central,
                    DominantBaseline::Middle => AlignmentBaseline::Middle,
                    DominantBaseline::TextAfterEdge => AlignmentBaseline::TextAfterEdge,
                    DominantBaseline::TextBeforeEdge => AlignmentBaseline::TextBeforeEdge,
                    _ => AlignmentBaseline::Baseline,
                }
            }
            other => other,
        };
        let down = match aligned {
            AlignmentBaseline::Auto
            | AlignmentBaseline::Baseline
            | AlignmentBaseline::Alphabetic => 0.0,
            AlignmentBaseline::BeforeEdge | AlignmentBaseline::TextBeforeEdge => self.ascent,
            AlignmentBaseline::Middle => self.x_height / 2.0,
            AlignmentBaseline::Central => (self.ascent + self.descent) / 2.0,
            AlignmentBaseline::AfterEdge
            | AlignmentBaseline::TextAfterEdge
            | AlignmentBaseline::Ideographic => self.descent,
            AlignmentBaseline::Hanging => self.ascent * 0.8,
            AlignmentBaseline::Mathematical => self.ascent / 2.0,
        };
        shifts.sum::<f64>() - down
    }
}
