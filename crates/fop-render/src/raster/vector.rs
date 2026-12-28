//! What SVG images need of a [`Canvas`] in addition: any path as a clip, strokes, gradients,
//! patterns, masks and modes of mixing

use super::canvas::{clear, intersection, path, solid, Area, Canvas, Clip, Layer, ShapeMask};
use super::far;
use crate::paint::{concat, Brush, Course, Frame, Gradient, Group, Line, Matrix, Segment, Spread};
use fop_types::{Color, FopError};
use std::rc::Rc;
use tiny_skia::{
    BlendMode, FillRule, FilterQuality, GradientStop, LineCap, LineJoin, LinearGradient, Mask,
    Paint, Path, PathStroker, Pattern, Point, RadialGradient, Rect, Shader, SpreadMode, Stroke,
    StrokeDash, Transform,
};

/// Most pixels of the cell of a pattern
const MAX_CELL: f64 = 16_000_000.0;

/// Dashes that repeat themselves within less than this in pixels cannot be told apart.
/// There can be millions of them, so they become a paler line.
const FINEST_DASHES: f64 = 0.1;

/// The part of a line with fine dashes that is painted
fn coverage(line: &Line) -> f64 {
    let ends = match line.cap {
        usvg::LineCap::Butt => 0.0,
        usvg::LineCap::Round | usvg::LineCap::Square => line.width,
    };
    // The caps of a dash go into the gaps beside it, but not farther.
    let painted = line.dashes.chunks(2).map(|pair| {
        let gap = pair.get(1).copied().unwrap_or_default();
        pair[0] + gap.min(ends)
    });
    let period: f64 = line.dashes.iter().sum();
    (painted.sum::<f64>() / period).clamp(0.0, 1.0)
}

fn transform(matrix: Matrix) -> Transform {
    let [a, b, c, d, e, f] = matrix.map(|part| part as f32);
    Transform::from_row(a, b, c, d, e, f)
}

fn rule(is_even_odd: bool) -> FillRule {
    if is_even_odd {
        FillRule::EvenOdd
    } else {
        FillRule::Winding
    }
}

impl Canvas {
    /// Pixels for a point
    pub fn resolution(&self) -> f64 {
        let [a, b, c, d, ..] = self.matrix;
        (a * d - b * c).abs().sqrt()
    }

    fn to_pixels(&self) -> Transform {
        transform(self.matrix)
    }

    pub fn fill_shape(&mut self, segments: &[Segment], is_even_odd: bool, brush: Brush<'_>) {
        if self.is_idle() {
            return;
        }
        let shape = path(segments).and_then(|path| path.transform(self.to_pixels()));
        if let Some(shape) = shape {
            self.fill_with_brush(&shape, rule(is_even_odd), brush);
        }
    }

    pub fn stroke_shape(&mut self, segments: &[Segment], line: &Line, brush: Brush<'_>) {
        if self.is_idle() {
            return;
        }
        let Some(mut path) = path(segments) else {
            return;
        };
        let to_pixels = self.to_pixels();
        let resolution = PathStroker::compute_resolution_scale(&to_pixels);
        let mut opacity = 1.0;
        let dashes = line.dashes.iter().map(|part| *part as f32).collect();
        if let Some(dash) = StrokeDash::new(dashes, line.offset as f32) {
            let period = line.dashes.iter().sum::<f64>() * f64::from(resolution);
            let dashed = (period >= FINEST_DASHES)
                .then(|| path.dash(&dash, resolution))
                .flatten();
            match dashed {
                Some(dashed) => path = dashed,
                None => opacity = coverage(line),
            }
        }
        let stroke = Stroke {
            width: line.width as f32,
            miter_limit: line.miter_limit as f32,
            line_cap: match line.cap {
                usvg::LineCap::Butt => LineCap::Butt,
                usvg::LineCap::Round => LineCap::Round,
                usvg::LineCap::Square => LineCap::Square,
            },
            line_join: match line.join {
                usvg::LineJoin::Miter => LineJoin::Miter,
                usvg::LineJoin::MiterClip => LineJoin::MiterClip,
                usvg::LineJoin::Round => LineJoin::Round,
                usvg::LineJoin::Bevel => LineJoin::Bevel,
            },
            dash: None,
        };
        let shape = path.stroke(&stroke, resolution);
        if let Some(shape) = shape.and_then(|shape| shape.transform(to_pixels)) {
            if opacity < 1.0 {
                self.begin_group(opacity);
            }
            self.fill_with_brush(&shape, FillRule::Winding, brush);
            if opacity < 1.0 {
                self.end_group();
            }
        }
    }

    fn fill_with_brush(&mut self, shape: &Path, rule: FillRule, brush: Brush<'_>) {
        match brush {
            Brush::Color(color) => self.fill(shape, &solid(color), rule),
            Brush::Gradient(gradient, matrix, _) => {
                let shader = shader(gradient, concat(matrix, self.matrix));
                let paint = match shader {
                    Some(shader) => Paint {
                        shader,
                        ..Paint::default()
                    },
                    None => {
                        let last = gradient.stops.last();
                        solid(last.map_or(Color::TRANSPARENT, |(_, color)| *color))
                    }
                };
                self.fill(shape, &paint, rule);
            }
            Brush::Tile => {
                // It is moved out while the canvas is borrowed.
                let Some((cell, place)) = self.cell.take() else {
                    return;
                };
                let paint = Paint {
                    shader: Pattern::new(
                        cell.as_ref(),
                        SpreadMode::Repeat,
                        FilterQuality::Bilinear,
                        1.0,
                        place,
                    ),
                    ..Paint::default()
                };
                self.fill(shape, &paint, rule);
                self.cell = Some((cell, place));
            }
        }
    }

    /// Clips to a rectangle that is turned.
    pub(super) fn clip_turned(&mut self, frame: Frame) {
        let (right, bottom) = (frame.x + frame.width, frame.y + frame.height);
        let corners = [
            Segment::Move((frame.x, frame.y)),
            Segment::Line((right, frame.y)),
            Segment::Line((right, bottom)),
            Segment::Line((frame.x, bottom)),
            Segment::Close,
        ];
        self.begin_clip_path(&corners, false);
    }

    pub fn begin_clip_path(&mut self, segments: &[Segment], is_even_odd: bool) {
        let shape = path(segments).and_then(|path| path.transform(self.to_pixels()));
        match shape.filter(|_| !self.is_idle()) {
            Some(shape) => self.clip_shape(&shape, rule(is_even_odd)),
            None => self.clips.push(Clip {
                rectangle: None,
                shape: None,
            }),
        }
    }

    /// Clips to a path in pixels.
    pub(super) fn clip_shape(&mut self, path: &Path, rule: FillRule) {
        let clip = self.shape_clip(path, rule);
        self.clips.push(clip.unwrap_or(Clip {
            rectangle: None,
            shape: None,
        }));
    }

    /// `None` if nothing is left, or without memory, when the page fails.
    fn shape_clip(&mut self, path: &Path, rule: FillRule) -> Option<Clip> {
        let seen = intersection(path.bounds(), self.visible()?)?;
        if seen.width() <= 0.0 || seen.height() <= 0.0 {
            return None;
        }
        let path = &*far::cut(path, (self.page.width(), self.page.height()))?;
        let mut mask = self.new_mask()?;
        let changed = self.on_page(path.bounds());
        mask.fill_path(path, rule, true, Transform::identity());
        let around = self.clips.last().and_then(|clip| clip.shape.clone());
        if let Some(around) = around {
            multiply(&mut mask, &around.mask, changed);
        } else if let Some(edges) = self.crossed_edges(path.bounds()) {
            let mut inside = self.new_mask()?;
            let edges_path = tiny_skia::PathBuilder::from_rect(edges);
            inside.fill_path(&edges_path, FillRule::Winding, true, Transform::identity());
            multiply(&mut mask, &inside, changed);
            let used = self.on_page(edges);
            self.put_away(ShapeMask { mask: inside, used });
        }
        let shape = ShapeMask {
            mask,
            used: changed,
        };
        Some(Clip {
            rectangle: Some(seen),
            shape: Some(Rc::new(shape)),
        })
    }

    /// All pixels of the page that these bounds touch
    fn on_page(&self, bounds: Rect) -> Area {
        let (width, height) = (self.page.width(), self.page.height());
        // Negative values become 0.
        let low = |edge: f32, limit: u32| ((edge.floor() - 1.0) as u32).min(limit);
        let high = |edge: f32, limit: u32| ((edge.ceil() + 1.0) as u32).min(limit);
        Area {
            left: low(bounds.left(), width),
            top: low(bounds.top(), height),
            right: high(bounds.right(), width),
            bottom: high(bounds.bottom(), height),
        }
    }

    /// A mask in which everything is 0. Without memory for it the page fails.
    fn new_mask(&mut self) -> Option<Mask> {
        if let Some(mask) = self.spare_masks.pop() {
            return Some(mask);
        }
        let (width, height) = (self.page.width(), self.page.height());
        let pictures = 1 + self.layers.iter().filter(|l| l.pixmap.is_some()).count() as u64;
        // A pixel of a mask has one byte, that of a picture four.
        let needed = 4 * pictures + self.masks + 1;
        let pixels = u64::from(width) * u64::from(height);
        let mask = (needed.saturating_mul(pixels) <= self.maximum.saturating_mul(4))
            .then(|| Mask::new(width, height))
            .flatten();
        if mask.is_none() {
            self.fail(FopError::Generic(format!(
                "{} clips and masks inside of each other need too much memory for an image of \
                 {width} x {height} pixels",
                self.masks + 1
            )));
        }
        self.masks += u64::from(mask.is_some());
        mask
    }

    /// Keeps a mask for the next clip.
    pub(super) fn put_away(&mut self, mut shape: ShapeMask) {
        let width = shape.mask.width();
        clear(shape.mask.data_mut(), width, 1, shape.used);
        self.spare_masks.push(shape.mask);
    }

    pub fn begin_mixed_group(&mut self, group: &Group) {
        let mask = group.is_masked.then(|| self.ready_mask.take().flatten());
        self.layers.push(Layer {
            opacity: group.opacity as f32,
            blend: blend_mode(group.blend),
            mask,
            ..Layer::default()
        });
    }

    pub fn begin_mask(&mut self) {
        self.begin_group(1.0);
    }

    pub fn end_mask(&mut self) {
        let layer = self.layers.pop();
        let picture = layer.and_then(|layer| Some((layer.pixmap?, layer.used?)));
        self.ready_mask = Some(picture.and_then(|(mut pixmap, used)| {
            let mask = self.new_mask();
            let width = pixmap.width() as usize;
            let shape = mask.map(|mut mask| {
                let light = pixmap.data().chunks_exact(width * 4);
                let rows = mask.data_mut().chunks_exact_mut(width).zip(light);
                let columns = used.left as usize..used.right as usize;
                for (row, light) in rows.take(used.bottom as usize).skip(used.top as usize) {
                    for column in columns.clone() {
                        // The colours are gray and have been multiplied by their opacity.
                        row[column] = light[column * 4];
                    }
                }
                ShapeMask { mask, used }
            });
            clear(pixmap.data_mut(), width as u32, 4, used);
            self.spare.push(pixmap);
            shape
        }));
    }

    /// Up to the end everything is painted into a cell of a pattern.
    pub fn begin_cell(&mut self, (width, height): (f64, f64), matrix: Matrix) {
        let [a, b, c, d, ..] = concat(matrix, self.matrix);
        let (columns, rows) = (width * a.hypot(b), height * c.hypot(d));
        let less = (MAX_CELL / (columns.max(1.0) * rows.max(1.0)))
            .sqrt()
            .min(1.0);
        let side = |length: f64| (length * less - 0.001).ceil().clamp(1.0, MAX_CELL) as u32;
        let size = (side(columns), side(rows));
        let cell = Canvas::new(size, (width, height));
        let cell = cell.or_else(|error| {
            self.fail(error);
            Canvas::new((1, 1), (width, height))
        });
        let Ok(cell) = cell else {
            return;
        };
        let page = std::mem::replace(self, cell);
        self.around = Some((Box::new(page), matrix));
    }

    pub fn end_cell(&mut self) {
        let Some((around, matrix)) = self.around.take() else {
            return;
        };
        let Canvas {
            page,
            matrix: scale,
            error,
            ..
        } = std::mem::replace(self, *around);
        if let Some(error) = error {
            self.fail(error);
        }
        let to_points = [1.0 / scale[0], 0.0, 0.0, 1.0 / scale[3], 0.0, 0.0];
        let place = concat(concat(to_points, matrix), self.matrix);
        self.cell = Some((page, transform(place)));
    }
}

/// Makes a mask smaller by another one.
fn multiply(mask: &mut Mask, other: &Mask, area: Area) {
    let width = mask.width() as usize;
    let columns = area.left as usize..area.right as usize;
    let rows = mask.data_mut().chunks_exact_mut(width);
    let rows = rows.zip(other.data().chunks_exact(width));
    for (row, other) in rows.take(area.bottom as usize).skip(area.top as usize) {
        let pixels = row[columns.clone()].iter_mut().zip(&other[columns.clone()]);
        for (pixel, other) in pixels {
            *pixel = ((u16::from(*pixel) * u16::from(*other) + 127) / 255) as u8;
        }
    }
}

/// `None` if the matrix makes a line of it
fn shader(gradient: &Gradient, matrix: Matrix) -> Option<Shader<'static>> {
    let stops = gradient.stops.iter().map(|(at, color)| {
        let color = tiny_skia::Color::from_rgba8(color.r, color.g, color.b, color.a);
        GradientStop::new(*at as f32, color)
    });
    let stops = stops.collect();
    let mode = match gradient.spread {
        Spread::Pad => SpreadMode::Pad,
        Spread::Reflect => SpreadMode::Reflect,
        Spread::Repeat => SpreadMode::Repeat,
    };
    let zero = Point::from_xy(0.0, 0.0);
    match gradient.course {
        Course::Linear => {
            let end = Point::from_xy(1.0, 0.0);
            LinearGradient::new(zero, end, stops, mode, transform(matrix))
        }
        Course::Radial(x, y, r) => {
            let start = Point::from_xy(x as f32, y as f32);
            RadialGradient::new(start, r as f32, zero, 1.0, stops, mode, transform(matrix))
        }
    }
}

fn blend_mode(mode: usvg::BlendMode) -> BlendMode {
    match mode {
        usvg::BlendMode::Normal => BlendMode::SourceOver,
        usvg::BlendMode::Multiply => BlendMode::Multiply,
        usvg::BlendMode::Screen => BlendMode::Screen,
        usvg::BlendMode::Overlay => BlendMode::Overlay,
        usvg::BlendMode::Darken => BlendMode::Darken,
        usvg::BlendMode::Lighten => BlendMode::Lighten,
        usvg::BlendMode::ColorDodge => BlendMode::ColorDodge,
        usvg::BlendMode::ColorBurn => BlendMode::ColorBurn,
        usvg::BlendMode::HardLight => BlendMode::HardLight,
        usvg::BlendMode::SoftLight => BlendMode::SoftLight,
        usvg::BlendMode::Difference => BlendMode::Difference,
        usvg::BlendMode::Exclusion => BlendMode::Exclusion,
        usvg::BlendMode::Hue => BlendMode::Hue,
        usvg::BlendMode::Saturation => BlendMode::Saturation,
        usvg::BlendMode::Color => BlendMode::Color,
        usvg::BlendMode::Luminosity => BlendMode::Luminosity,
        usvg::BlendMode::PlusLighter => BlendMode::Plus,
    }
}
