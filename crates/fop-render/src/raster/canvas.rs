//! The picture of a page while it is painted.

use super::{far, MAX_PIXELS};
use crate::paint::{apply, bounds, concat, inverse, Dash, Frame, Matrix, Segment, Shape};
use fop_types::{Color, FopError, Result};
use std::rc::Rc;
use tiny_skia::{
    BlendMode, FillRule, FilterQuality, Mask, Paint, Path, PathBuilder, Pattern, Pixmap, PixmapRef,
    Rect, SpreadMode, Transform,
};

/// Most pixels that the page and its groups have together. A group needs room only from
/// the first thing on that is painted in it.
const MAX_LAYER_PIXELS: u64 = 4 * MAX_PIXELS;

/// What is farther away from the page, in pixels, is cut off where that is possible.
const MARGIN: f32 = 100.0;

/// The painter refuses paths that are not wider and higher than this, in pixels.
const THINNEST: f32 = 1.0 / 4096.0;

/// Dashes that are closer than this, in pixels, are not painted one by one.
const FINEST: f64 = 1.0 / 32.0;

/// A part of the page in whole pixels; the right and bottom edges are outside.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Area {
    pub left: u32,
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
}

impl Area {
    fn union(self, other: Self) -> Self {
        Self {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }

    fn rectangle(self) -> Option<Rect> {
        let [left, top, right, bottom] =
            [self.left, self.top, self.right, self.bottom].map(|edge| edge as f32);
        Rect::from_ltrb(left, top, right, bottom)
    }

    pub fn width(self) -> u32 {
        self.right - self.left
    }

    pub fn height(self) -> u32 {
        self.bottom - self.top
    }
}

/// What can be seen, in pixels
#[derive(Debug)]
pub(super) struct Clip {
    /// Everything is in this rectangle. `None` if nothing is left.
    pub rectangle: Option<Rect>,
    /// What is left of it, together with all clips around. `None` if that is all of it.
    pub shape: Option<Rc<ShapeMask>>,
}

/// A mask of the size of the page
#[derive(Debug)]
pub(super) struct ShapeMask {
    pub mask: Mask,
    /// Everything else is 0.
    pub used: Area,
}

/// A mask that is empty outside of `edges`
#[derive(Debug)]
struct ClipMask {
    edges: Rect,
    mask: Mask,
}

/// What is painted as one group
#[derive(Debug, Default)]
pub(super) struct Layer {
    /// `None` until something is painted
    pub pixmap: Option<Pixmap>,
    /// Where something is painted
    pub used: Option<Area>,
    pub opacity: f32,
    pub blend: BlendMode,
    pub mask: Option<LayerMask>,
}

/// The mask of a group; `None` hides all of it
pub(super) type LayerMask = Option<ShapeMask>;

/// A page in pixels. Positions are in points from its top left corner.
#[derive(Debug)]
pub(super) struct Canvas {
    pub(super) page: Pixmap,
    /// From the coordinates that hold now, in points, to pixels
    pub(super) matrix: Matrix,
    /// Those around the open transformations
    matrices: Vec<Matrix>,
    pub(super) layers: Vec<Layer>,
    /// Empty pictures of groups that are finished
    pub(super) spare: Vec<Pixmap>,
    pub(super) clips: Vec<Clip>,
    /// Made for the first shape that crosses the edge of a clip, and then used again for
    /// others. It has the size of the page, so there is only one, however deep the clips
    /// are nested.
    mask: Option<ClipMask>,
    /// Most pixels of the page and the groups together
    pub(super) maximum: u64,
    /// Why the page cannot be finished
    pub(super) error: Option<FopError>,
    /// Masks for clips and groups that can be used again, all of them 0
    pub(super) spare_masks: Vec<Mask>,
    /// Number of the masks, with the spare ones
    pub(super) masks: u64,
    /// The mask for the next group
    pub(super) ready_mask: Option<LayerMask>,
    /// The page around the cell that is painted now, and the matrix of the cell
    pub(super) around: Option<(Box<Canvas>, Matrix)>,
    /// The last cell, and the way from its pixels to the page
    pub(super) cell: Option<(Pixmap, Transform)>,
}

impl Canvas {
    /// `size` is that of the page in points. The picture is transparent.
    pub fn new((width, height): (u32, u32), size: (f64, f64)) -> Result<Self> {
        let page = Pixmap::new(width, height)
            .ok_or_else(|| FopError::Generic("Failed to create the image".to_string()))?;
        Ok(Self {
            page,
            matrix: [
                f64::from(width) / size.0,
                0.0,
                0.0,
                f64::from(height) / size.1,
                0.0,
                0.0,
            ],
            matrices: Vec::new(),
            layers: Vec::new(),
            spare: Vec::new(),
            clips: Vec::new(),
            mask: None,
            maximum: MAX_LAYER_PIXELS,
            error: None,
            spare_masks: Vec::new(),
            masks: 0,
            ready_mask: None,
            around: None,
            cell: None,
        })
    }

    pub fn fill_with(&mut self, color: tiny_skia::Color) {
        self.page.fill(color);
    }

    /// The finished picture, or the first error
    pub fn finish(self) -> Result<Pixmap> {
        match self.error {
            Some(error) => Err(error),
            None => Ok(self.page),
        }
    }

    /// Keeps the first error. Nothing is painted after it.
    pub fn fail(&mut self, error: FopError) {
        self.error.get_or_insert(error);
    }

    pub fn has_failed(&self) -> bool {
        self.error.is_some()
    }

    /// Whether painting has no effect any more, or none here
    pub fn is_idle(&self) -> bool {
        self.error.is_some()
            || self.layers.iter().any(|layer| layer.opacity <= 0.0)
            || matches!(self.clips.last(), Some(clip) if clip.rectangle.is_none())
    }

    /// Up to the end the matrix leads from the coordinates of everything to those of now.
    pub fn begin_transform(&mut self, matrix: Matrix) {
        self.matrices.push(self.matrix);
        self.matrix = concat(matrix, self.matrix);
    }

    pub fn end_transform(&mut self) {
        if let Some(matrix) = self.matrices.pop() {
            self.matrix = matrix;
        }
    }

    /// A transformation to pixels, which begins with this one to points: the scale, then
    /// the place
    pub fn placed(&self, (x, y): (f64, f64), (across, down): (f64, f64)) -> Transform {
        let inner = [across, 0.0, 0.0, down, x, y];
        let [a, b, c, d, e, f] = concat(inner, self.matrix).map(|part| part as f32);
        Transform::from_row(a, b, c, d, e, f)
    }

    pub(super) fn pixels(&self, frame: Frame) -> Option<Rect> {
        let (width, height) = (frame.width.max(0.0), frame.height.max(0.0));
        let around = bounds(self.matrix, Frame::new(frame.x, frame.y, width, height));
        Rect::from_ltrb(
            around.x as f32,
            around.y as f32,
            (around.x + around.width) as f32,
            (around.y + around.height) as f32,
        )
    }

    /// Where something can be seen
    pub(super) fn visible(&self) -> Option<Rect> {
        match self.clips.last() {
            Some(clip) => clip.rectangle,
            None => Rect::from_xywh(
                0.0,
                0.0,
                self.page.width() as f32,
                self.page.height() as f32,
            ),
        }
    }

    /// The pixels that a shape with these bounds can change. `None` if it is outside.
    pub fn touched(&self, bounds: Rect) -> Option<Area> {
        let seen = intersection(bounds, self.visible()?)?;
        // With the pixels that the edges touch only. Negative values become 0.
        let low = |edge: f32| (edge.floor() - 1.0) as u32;
        let high = |edge: f32, limit| ((edge.ceil() + 1.0) as u32).min(limit);
        let area = Area {
            left: low(seen.left()),
            top: low(seen.top()),
            right: high(seen.right(), self.page.width()),
            bottom: high(seen.bottom(), self.page.height()),
        };
        (area.left < area.right && area.top < area.bottom).then_some(area)
    }

    pub fn begin_clip(&mut self, frame: Frame) {
        let [a, b, c, d, ..] = self.matrix;
        if (a != 0.0 || d != 0.0) && (b != 0.0 || c != 0.0) {
            // Turned by another angle than 90 degrees
            self.clip_turned(frame);
            return;
        }
        let rectangle = self.pixels(frame).and_then(|frame| {
            let seen = intersection(frame, self.visible()?)?;
            (seen.width() > 0.0 && seen.height() > 0.0).then_some(seen)
        });
        let around = self.clips.last();
        let shape = around.and_then(|around| Some((around.shape.clone()?, around.rectangle)));
        let shape = match (shape, rectangle) {
            (Some((_, around)), Some(own)) if around != rectangle => {
                self.clip_shape(&PathBuilder::from_rect(own), FillRule::Winding);
                return;
            }
            (Some((shape, _)), Some(_)) => Some(shape),
            _ => None,
        };
        self.clips.push(Clip { rectangle, shape });
    }

    pub fn end_clip(&mut self) {
        let shape = self.clips.pop().and_then(|clip| clip.shape);
        if let Some(shape) = shape.and_then(|shape| Rc::try_unwrap(shape).ok()) {
            self.put_away(shape);
        }
    }

    pub fn begin_group(&mut self, opacity: f64) {
        self.layers.push(Layer {
            opacity: opacity as f32,
            ..Layer::default()
        });
    }

    pub fn end_group(&mut self) {
        let Some(layer) = self.layers.pop() else {
            return;
        };
        let (Some(mut pixmap), Some(used)) = (layer.pixmap, layer.used) else {
            return;
        };
        let is_hidden = matches!(layer.mask, Some(None));
        let mask = layer.mask.flatten();
        let place = used.rectangle().filter(|_| !is_hidden);
        // What is clipped is not in the group.
        if let Some((place, target)) = place.and_then(|place| Some((place, self.target(used)?))) {
            let paint = Paint {
                shader: Pattern::new(
                    pixmap.as_ref(),
                    SpreadMode::Pad,
                    FilterQuality::Nearest,
                    layer.opacity,
                    Transform::identity(),
                ),
                anti_alias: false,
                blend_mode: layer.blend,
                ..Paint::default()
            };
            let mask = mask.as_ref().map(|shape| &shape.mask);
            target.fill_rect(place, &paint, Transform::identity(), mask);
        }
        if let Some(mask) = mask {
            self.put_away(mask);
        }
        let width = pixmap.width();
        clear(pixmap.data_mut(), width, 4, used);
        self.spare.push(pixmap);
    }

    /// What is painted on now, after the note that `area` of it is used
    fn target(&mut self, area: Area) -> Option<&mut Pixmap> {
        let (width, height) = (self.page.width(), self.page.height());
        let open = self.layers.iter().filter(|layer| layer.pixmap.is_some());
        let pictures = 2 + open.count() as u64;
        let Some(layer) = self.layers.last_mut() else {
            return Some(&mut self.page);
        };
        layer.used = Some(layer.used.map_or(area, |used| used.union(area)));
        if layer.pixmap.is_none() {
            layer.pixmap = self.spare.pop();
        }
        if layer.pixmap.is_none() {
            if pictures * u64::from(width) * u64::from(height) <= self.maximum {
                layer.pixmap = Pixmap::new(width, height);
            }
            if layer.pixmap.is_none() {
                self.error.get_or_insert_with(|| {
                    FopError::Generic(format!(
                        "{pictures} transparent areas inside of each other need too much memory \
                         for an image of {width} x {height} pixels"
                    ))
                });
            }
        }
        layer.pixmap.as_mut()
    }

    /// Paints a path that is in pixels.
    pub fn fill(&mut self, path: &Path, paint: &Paint<'_>, rule: FillRule) {
        if self.is_idle() {
            return;
        }
        let bounds = path.bounds();
        if bounds.width() <= THINNEST || bounds.height() <= THINNEST {
            return;
        }
        let Some(area) = self.touched(bounds) else {
            return;
        };
        let Some(path) = far::cut(path, (self.page.width(), self.page.height())) else {
            return;
        };
        let path = &*path;
        let clip = self.clips.last();
        if let Some(shape) = clip.and_then(|clip| clip.shape.clone()) {
            if let Some(target) = self.target(area) {
                target.fill_path(path, paint, rule, Transform::identity(), Some(&shape.mask));
            }
            return;
        }
        // The mask is moved out while the target is borrowed.
        let mask = match self.crossed_edges(bounds) {
            None => None,
            Some(edges) => match self.take_mask(edges) {
                None => return,
                mask => mask,
            },
        };
        if let Some(target) = self.target(area) {
            let mask = mask.as_ref().map(|clip| &clip.mask);
            target.fill_path(path, paint, rule, Transform::identity(), mask);
        }
        if mask.is_some() {
            self.mask = mask;
        }
    }

    /// The clip, if a shape crosses its edge
    pub(super) fn crossed_edges(&self, bounds: Rect) -> Option<Rect> {
        let edges = self.clips.last()?.rectangle?;
        let (width, height) = (self.page.width() as f32, self.page.height() as f32);
        // An edge of the page needs no mask.
        let is_inside = (bounds.left() >= edges.left() || edges.left() <= 0.0)
            && (bounds.top() >= edges.top() || edges.top() <= 0.0)
            && (bounds.right() <= edges.right() || edges.right() >= width)
            && (bounds.bottom() <= edges.bottom() || edges.bottom() >= height);
        (!is_inside).then_some(edges)
    }

    /// The mask of a clip. Without memory for it the page fails.
    fn take_mask(&mut self, edges: Rect) -> Option<ClipMask> {
        let (width, height) = (self.page.width(), self.page.height());
        let mut mask = match self.mask.take() {
            Some(ready) if ready.edges == edges => return Some(ready),
            Some(ClipMask { edges, mut mask }) => {
                // Only the pixels that the last clip has touched
                let area = Area {
                    left: (edges.left().floor() as u32).min(width),
                    top: (edges.top().floor() as u32).min(height),
                    right: (edges.right().ceil() as u32).min(width),
                    bottom: (edges.bottom().ceil() as u32).min(height),
                };
                clear(mask.data_mut(), width, 1, area);
                mask
            }
            None => {
                let mask = Mask::new(width, height);
                if mask.is_none() {
                    self.fail(FopError::Generic(format!(
                        "not enough memory to cut off areas in an image of {width} x {height} \
                         pixels"
                    )));
                }
                mask?
            }
        };
        let path = PathBuilder::from_rect(edges);
        mask.fill_path(&path, FillRule::Winding, true, Transform::identity());
        Some(ClipMask { edges, mask })
    }

    pub fn shape(&mut self, shape: &Shape) {
        if self.is_idle() {
            return;
        }
        match shape {
            Shape::Rectangle { frame, color } => {
                self.rectangle(*frame, *color);
            }
            Shape::Path { segments, color } => {
                if let Some(path) = path(segments) {
                    let to_pixels = self.placed((0.0, 0.0), (1.0, 1.0));
                    if let Some(path) = path.transform(to_pixels) {
                        self.fill(&path, &solid(*color), FillRule::EvenOdd);
                    }
                }
            }
            Shape::Line {
                from,
                to,
                width,
                color,
                dash,
            } => self.line((*from, *to), *width, *color, *dash),
        }
    }

    fn rectangle(&mut self, frame: Frame, color: Color) {
        // Two rectangles have a rectangle in common, so this needs no mask, however far
        // it reaches.
        let seen = self.pixels(frame).and_then(|frame| {
            let mut seen = self.visible()?;
            if self.clips.is_empty() {
                // The edge of the paper is no edge of the shape.
                seen = seen.outset(MARGIN, MARGIN)?;
            }
            intersection(frame, seen)
        });
        if let Some(seen) = seen.filter(|seen| seen.width() > 0.0 && seen.height() > 0.0) {
            let path = PathBuilder::from_rect(seen);
            self.fill(&path, &solid(color), FillRule::Winding);
        }
    }

    /// Paints the visible dashes or dots one by one. A stroke with dashes would lose
    /// the last dot by an error of rounding, and take long for a line far beyond the page.
    fn line(&mut self, (from, to): ((f64, f64), (f64, f64)), width: f64, color: Color, dash: Dash) {
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let length = dx.hypot(dy);
        let half = width / 2.0;
        let around = Frame::new(
            from.0.min(to.0) - half,
            from.1.min(to.1) - half,
            dx.abs() + width,
            dy.abs() + width,
        );
        let seen = self.pixels(around);
        let seen = seen.and_then(|around| intersection(around, self.visible()?));
        let (Some(seen), true) = (seen, length > 0.0) else {
            return;
        };
        let (period, painted) = match dash {
            Dash::Dashes { on, off } => (on + off, on),
            Dash::Dots { distance } => (distance, width.min(distance)),
        };
        let matrix = self.matrix;
        let [a, b, c, d, ..] = matrix;
        // Pixels for a point in the directions of the axes
        let scale = a.hypot(b).min(c.hypot(d));
        if period.is_nan() || period * scale < FINEST {
            // An even tone, as far as an eye can tell
            let part = if period > 0.0 { painted / period } else { 1.0 };
            let alpha = (f64::from(color.a) * part.clamp(0.0, 1.0)).round() as u8;
            self.rectangle(around, Color { a: alpha, ..color });
            return;
        }
        let (ux, uy) = (dx / length, dy / length);
        let at = |along: f64, across: f64| {
            let x = from.0 + ux * along - uy * across;
            let y = from.1 + uy * along + ux * across;
            let (x, y) = apply(matrix, (x, y));
            (x as f32, y as f32)
        };
        let Some(to_points) = inverse(matrix) else {
            return;
        };
        // How far the visible corners are along the line
        let corners = [
            (seen.left(), seen.top()),
            (seen.right(), seen.top()),
            (seen.left(), seen.bottom()),
            (seen.right(), seen.bottom()),
        ];
        let along = corners.map(|(x, y)| {
            let (x, y) = apply(to_points, (x.into(), y.into()));
            (x - from.0) * ux + (y - from.1) * uy
        });
        // A dot is also before and behind its centre.
        let around = if matches!(dash, Dash::Dots { .. }) {
            half
        } else {
            0.0
        };
        let nearest = along.into_iter().fold(f64::INFINITY, f64::min) - around;
        let farthest = along.into_iter().fold(0.0, f64::max) + around;
        let farthest = farthest.min(length);
        // Whole periods, and one more on both sides
        let first = (nearest.max(0.0) / period).floor() - 1.0;
        let first = first.max(0.0) as u64;
        // The last dot has its centre at the end.
        let last = (farthest / period + 0.001).floor() as u64;
        let mut path = PathBuilder::new();
        for number in first..=last {
            let start = number as f64 * period;
            match dash {
                Dash::Dashes { on, .. } => {
                    let end = (start + on).min(length);
                    let corners = [(start, half), (end, half), (end, -half), (start, -half)];
                    for (index, (along, across)) in corners.into_iter().enumerate() {
                        let (x, y) = at(along, across);
                        if index == 0 {
                            path.move_to(x, y);
                        } else {
                            path.line_to(x, y);
                        }
                    }
                    path.close();
                }
                Dash::Dots { .. } => {
                    let (x, y) = at(start, 0.0);
                    let (rx, ry) = ((half * a.hypot(c)) as f32, (half * b.hypot(d)) as f32);
                    let circle = Rect::from_ltrb(x - rx, y - ry, x + rx, y + ry);
                    if let Some(circle) = circle {
                        path.push_oval(circle);
                    }
                }
            }
        }
        if let Some(path) = path.finish() {
            self.fill(&path, &solid(color), FillRule::Winding);
        }
    }

    /// Paints a picture whose pixels come to the page by `place`. Only the first
    /// `size` pixels of its rows and columns are painted, which need not be a whole
    /// number.
    pub fn picture(&mut self, picture: PixmapRef<'_>, size: (f32, f32), place: Transform) {
        let edges = Rect::from_xywh(0.0, 0.0, size.0, size.1).map(PathBuilder::from_rect);
        let Some(path) = edges.and_then(|path| path.transform(place)) else {
            return;
        };
        let paint = Paint {
            shader: Pattern::new(picture, SpreadMode::Pad, FilterQuality::Bicubic, 1.0, place),
            ..Paint::default()
        };
        self.fill(&path, &paint, FillRule::Winding);
    }

    /// Fills a rectangle with a picture that repeats itself. Its pixels come to the page by
    /// `place`.
    pub fn tiles(&mut self, picture: PixmapRef<'_>, area: Frame, place: Transform) {
        let seen = self.pixels(area);
        let Some(seen) = seen.and_then(|area| intersection(area, self.visible()?)) else {
            return;
        };
        let (spread, filter) = (SpreadMode::Repeat, FilterQuality::Bilinear);
        let paint = Paint {
            shader: Pattern::new(picture, spread, filter, 1.0, place),
            ..Paint::default()
        };
        self.fill(&PathBuilder::from_rect(seen), &paint, FillRule::Winding);
    }

    /// Paints a picture that has the pixels of the page, with its corner at this one.
    pub fn stamp(&mut self, picture: PixmapRef<'_>, (left, top): (u32, u32)) {
        let place = Transform::from_translate(left as f32, top as f32);
        let edges = Rect::from_xywh(0.0, 0.0, picture.width() as f32, picture.height() as f32);
        let path = edges.and_then(|edges| PathBuilder::from_rect(edges).transform(place));
        let Some(path) = path else {
            return;
        };
        let paint = Paint {
            shader: Pattern::new(picture, SpreadMode::Pad, FilterQuality::Nearest, 1.0, place),
            anti_alias: false,
            ..Paint::default()
        };
        self.fill(&path, &paint, FillRule::Winding);
    }
}

/// `None` if they have no point in common
pub(super) fn intersection(a: Rect, b: Rect) -> Option<Rect> {
    Rect::from_ltrb(
        a.left().max(b.left()),
        a.top().max(b.top()),
        a.right().min(b.right()),
        a.bottom().min(b.bottom()),
    )
}

/// Sets a part of a picture to zero that has so many bytes for a pixel.
pub(super) fn clear(data: &mut [u8], width: u32, pixel: usize, area: Area) {
    let row = width as usize * pixel;
    let columns = area.left as usize * pixel..area.right as usize * pixel;
    let rows = data.chunks_exact_mut(row.max(1));
    for row in rows.take(area.bottom as usize).skip(area.top as usize) {
        row[columns.clone()].fill(0);
    }
}

pub(super) fn solid(color: Color) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color_rgba8(color.r, color.g, color.b, color.a);
    paint
}

/// `None` if there is nothing to fill
pub(super) fn path(segments: &[Segment]) -> Option<Path> {
    let point = |(x, y): (f64, f64)| (x as f32, y as f32);
    let mut path = PathBuilder::new();
    for segment in segments {
        match *segment {
            Segment::Move(p) => {
                let (x, y) = point(p);
                path.move_to(x, y);
            }
            Segment::Line(p) => {
                let (x, y) = point(p);
                path.line_to(x, y);
            }
            Segment::Curve(a, b, p) => {
                let ((x1, y1), (x2, y2), (x, y)) = (point(a), point(b), point(p));
                path.cubic_to(x1, y1, x2, y2, x, y);
            }
            Segment::Close => path.close(),
        }
    }
    path.finish()
}
