//! From the operations of a [`Scene`](super::Scene) to a [`Painter`]

use super::gradient::{around, keeps_shapes, scale_of, square_bounds, unit_square, Gradient};
use super::pixels::{Pixels, Request, ARE_POSSIBLE};
use super::{concat_all, Filtered, Ink, Letters, Note, Op, Stroke, Tile, SVG_AS_PIXELS};
use crate::engine::Conversion;
#[cfg(feature = "raster")]
use crate::paint::TextSource;
use crate::paint::{
    apply, bounds, intersection, inverse, Decoration, Frame, Matrix, Painter, Segment, TextRun,
};
use fop_resources::ImageId;
use fop_types::{Color, Result};
use usvg::tiny_skia_path::{Path, PathSegment};

/// Cells of a pattern that are smaller than this in points, or more than so many, are too
/// much for programs that show a file.
const SMALLEST_CELL: f64 = 0.1;
const MAX_CELLS: f64 = 100_000.0;

/// Which patterns a format can repeat itself
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TileUse {
    All,
    WithoutPictures,
}

/// What a format can do
#[derive(Debug, Clone, Copy)]
pub(crate) struct Abilities {
    /// Whether it shows SVG images at all
    pub vectors: bool,
    pub masks: bool,
    /// Whether anything may be transparent. Otherwise images become pixels on white paper.
    pub transparency: bool,
    /// Whether groups can have this mode
    pub blend: fn(usvg::BlendMode) -> bool,
    pub tiles: TileUse,
    /// Whether everything becomes pixels anyway
    pub is_raster: bool,
    /// Pixels for a point where something has to become pixels
    pub resolution: f64,
}

impl Abilities {
    /// Those of a format without SVG images
    pub const NONE: Self = Self {
        vectors: false,
        masks: false,
        transparency: true,
        blend: |mode| mode == usvg::BlendMode::Normal,
        tiles: TileUse::WithoutPictures,
        is_raster: false,
        resolution: 1.0,
    };
}

/// How a line is painted. Lengths are in the coordinates of the path.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Line {
    pub width: f64,
    pub cap: usvg::LineCap,
    pub join: usvg::LineJoin,
    pub miter_limit: f64,
    /// Lengths of dashes and gaps, an even number of them; none for a line without gaps
    pub dashes: Vec<f64>,
    pub offset: f64,
}

/// What fills a shape
#[derive(Debug, Clone, Copy)]
pub(crate) enum Brush<'a> {
    Color(Color),
    /// With the matrix to the coordinates of the shape, and a frame around that
    Gradient(&'a Gradient, Matrix, Frame),
    /// What was painted since the last [`Painter::begin_tile`]
    Tile,
}

/// What is put together before it is painted
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Group {
    pub opacity: f64,
    pub blend: usvg::BlendMode,
    /// Whether what was painted since the last [`Painter::begin_mask`] is its mask
    pub is_masked: bool,
}

/// What has become of something with filters
#[derive(Debug)]
#[cfg_attr(not(feature = "raster"), allow(dead_code))]
pub(super) enum Made {
    /// Nothing of it can be seen.
    Nothing,
    /// A picture, and the matrix from the unit square to where it is
    Picture(ImageId, Matrix),
    /// It is not possible, or too much work, which has been reported.
    Refused,
}

#[cfg(feature = "raster")]
impl Made {
    pub fn of(picture: Option<ImageId>, matrix: Matrix) -> Self {
        picture.map_or(Self::Nothing, |id| Self::Picture(id, matrix))
    }
}

pub(super) struct Replay<'r> {
    pub conversion: &'r Conversion,
    pub pixels: &'r mut Pixels,
    /// What can be seen
    pub area: Frame,
}

impl<'r> Replay<'r> {
    pub fn new(conversion: &'r Conversion, pixels: &'r mut Pixels, area: Frame) -> Self {
        Self {
            conversion,
            pixels,
            area,
        }
    }

    fn note(&mut self, note: Note) {
        self.pixels.note(note);
    }

    /// `onto` leads from the coordinates of the operations to those of the painter.
    pub fn paint(&mut self, ops: &[Op], onto: Matrix, painter: &mut impl Painter) -> Result<()> {
        for op in ops {
            self.conversion.context().checkpoint()?;
            self.op(op, onto, painter)?;
        }
        Ok(())
    }

    fn op(&mut self, op: &Op, onto: Matrix, painter: &mut impl Painter) -> Result<()> {
        match op {
            Op::Fill {
                path,
                is_even_odd,
                ink,
                matrix,
            } => {
                let matrix = concat_all([*matrix, onto]);
                if let Ink::Tile(tile) = ink {
                    let around = path_bounds(path, matrix, 0.0);
                    if !self.tile(tile, (matrix, matrix), around, op, onto, painter)? {
                        return Ok(());
                    }
                }
                let segments = segments(path, matrix);
                painter.fill(&segments, *is_even_odd, brush(ink, path, matrix, 0.0));
            }
            Op::Stroke {
                path,
                stroke,
                matrix,
            } => self.stroke(op, path, stroke, (*matrix, onto), painter)?,
            Op::Text {
                letters,
                color,
                is_small_caps,
                matrix,
            } => {
                let matrix = concat_all([*matrix, onto]);
                self.text(letters, (*color, *is_small_caps), matrix, painter);
            }
            Op::Image { id, matrix } => {
                picture(*id, concat_all([*matrix, onto]), painter);
            }
            Op::Clip {
                path,
                is_even_odd,
                matrix,
                ops,
            } => {
                let segments = segments(path, concat_all([*matrix, onto]));
                let Some(around) = segments_bounds(&segments) else {
                    return Ok(());
                };
                let Some(seen) = intersection(self.area, around) else {
                    return Ok(());
                };
                let outside = std::mem::replace(&mut self.area, seen);
                if is_rectangle(&segments) {
                    painter.begin_clip(around);
                } else {
                    painter.begin_clip_path(&segments, *is_even_odd);
                }
                let result = self.paint(ops, onto, painter);
                painter.end_clip();
                self.area = outside;
                result?;
            }
            Op::Group {
                opacity,
                blend,
                mask,
                ops,
                number,
            } => {
                let abilities = painter.abilities();
                let mut is_masked = mask.is_some();
                if is_masked && !abilities.masks {
                    if ARE_POSSIBLE {
                        let what = "a mask in an SVG image";
                        let area = ops_bounds(ops, onto);
                        return self.as_pixels(op, (*number, area, what), onto, painter);
                    }
                    is_masked = false;
                    self.note(Note::simplified(
                        "what a mask in an SVG image hides is visible, because this format has \
                         no masks",
                    ));
                }
                let mut blend = *blend;
                if !(abilities.blend)(blend) {
                    self.note(Note::simplified(format!(
                        "mix-blend-mode=\"{blend}\" in an SVG image has no effect, because this \
                         format cannot mix colours in this way",
                    )));
                    blend = usvg::BlendMode::Normal;
                }
                if let Some(mask) = mask.as_ref().filter(|_| is_masked) {
                    painter.begin_mask();
                    let result = self.paint(mask, onto, painter);
                    painter.end_mask();
                    result?;
                }
                painter.begin_group(&Group {
                    opacity: *opacity,
                    blend,
                    is_masked,
                });
                let result = self.paint(ops, onto, painter);
                painter.end_group();
                result?;
            }
            Op::Filter { filtered, matrix } => {
                self.filter(filtered, (*matrix, onto), painter)?;
            }
        }
        Ok(())
    }

    fn filter(
        &mut self,
        filtered: &Filtered,
        (matrix, onto): (Matrix, Matrix),
        painter: &mut impl Painter,
    ) -> Result<()> {
        if !ARE_POSSIBLE {
            self.note(Note::simplified(
                "filters in an SVG image need the feature \"raster\"; what they apply to is \
                 painted without them",
            ));
            return self.paint(&filtered.ops, onto, painter);
        }
        let abilities = painter.abilities();
        match self.filtered(filtered, (matrix, onto), abilities.resolution)? {
            Made::Nothing => {}
            Made::Picture(id, onto) => {
                if !abilities.is_raster {
                    self.note(as_pixels("the result of a filter in an SVG image"));
                }
                picture(id, onto, painter);
            }
            Made::Refused => self.paint(&filtered.ops, onto, painter)?,
        }
        Ok(())
    }

    /// Paints a single operation as a picture.
    fn as_pixels(
        &mut self,
        op: &Op,
        (number, area, what): (u64, Option<Frame>, &str),
        onto: Matrix,
        painter: &mut impl Painter,
    ) -> Result<()> {
        let Some(area) = area.and_then(|area| intersection(area, self.area)) else {
            return Ok(());
        };
        self.note(as_pixels(what));
        let request = Request {
            number,
            matrix: onto,
            area,
            resolution: painter.abilities().resolution,
        };
        let ops = std::slice::from_ref(op);
        if let Some(id) = self.pixels.of_ops(self.conversion, ops, &request)? {
            painter.pixels(id, area);
        }
        Ok(())
    }

    fn stroke(
        &mut self,
        op: &Op,
        path: &Path,
        stroke: &Stroke,
        (matrix, onto): (Matrix, Matrix),
        painter: &mut impl Painter,
    ) -> Result<()> {
        let matrix = concat_all([matrix, onto]);
        let scale = scale_of(matrix);
        if inverse(matrix).is_none() || scale.is_nan() || scale <= 0.0 {
            return Ok(());
        }
        let line = Line {
            width: stroke.line.width * scale,
            dashes: stroke.line.dashes.iter().map(|part| part * scale).collect(),
            offset: stroke.line.offset * scale,
            ..stroke.line.clone()
        };
        // A pen that is no circle after the matrix needs the matrix in the file.
        let (bake, turn) = if keeps_shapes(matrix) {
            (matrix, None)
        } else {
            let larger = [scale, 0.0, 0.0, scale, 0.0, 0.0];
            let smaller = [1.0 / scale, 0.0, 0.0, 1.0 / scale, 0.0, 0.0];
            (larger, Some(concat_all([smaller, matrix])))
        };
        if let Ink::Tile(tile) = &stroke.ink {
            let around = path_bounds(path, matrix, reach(&stroke.line));
            if !self.tile(tile, (matrix, bake), around, op, onto, painter)? {
                return Ok(());
            }
        }
        if let Some(turn) = turn {
            painter.begin_transform(turn);
        }
        painter.stroke(
            &segments(path, bake),
            &line,
            brush(&stroke.ink, path, bake, reach(&stroke.line)),
        );
        if turn.is_some() {
            painter.end_transform();
        }
        Ok(())
    }

    /// Makes a pattern ready for the next shape. If the format cannot repeat it, the shape
    /// becomes pixels, and `false` is returned.
    ///
    /// `matrix` leads from the coordinates of the shape to those of the painter now, and
    /// `local` to those that the painter has for the shape.
    fn tile(
        &mut self,
        tile: &Tile,
        (matrix, local): (Matrix, Matrix),
        around: Option<Frame>,
        op: &Op,
        onto: Matrix,
        painter: &mut impl Painter,
    ) -> Result<bool> {
        let Some(area) = around.and_then(|around| intersection(around, self.area)) else {
            return Ok(false);
        };
        let to_page = concat_all([tile.matrix, matrix]);
        let [a, b, c, d, ..] = to_page;
        let scale = (a.hypot(b), c.hypot(d));
        let size = (tile.size.0 * scale.0, tile.size.1 * scale.1);
        let Some(from_page) = inverse(to_page) else {
            return Ok(false);
        };
        let seen = bounds(from_page, area);
        let cells = (seen.width / tile.size.0 + 1.0) * (seen.height / tile.size.1 + 1.0);
        let abilities = painter.abilities();
        let is_possible = abilities.is_raster
            || (size.0.min(size.1) >= SMALLEST_CELL
                && cells <= MAX_CELLS
                && (abilities.tiles == TileUse::All || is_plain(&tile.ops)));
        if !is_possible {
            if !ARE_POSSIBLE {
                self.note(Note::simplified(
                    "a pattern in an SVG image is not possible in this format and left out",
                ));
                return Ok(false);
            }
            let what = "a pattern in an SVG image";
            self.as_pixels(op, (tile.number, Some(area), what), onto, painter)?;
            return Ok(false);
        }
        // At the size of the page, because numbers in the files have few decimals
        let larger = [scale.0, 0.0, 0.0, scale.1, 0.0, 0.0];
        let smaller = [1.0 / scale.0, 0.0, 0.0, 1.0 / scale.1, 0.0, 0.0];
        painter.begin_tile(size, concat_all([smaller, tile.matrix, local]));
        let cell = Frame::new(0.0, 0.0, size.0, size.1);
        let outside = std::mem::replace(&mut self.area, cell);
        let result = self.paint(&tile.ops, larger, painter);
        self.area = outside;
        painter.end_tile();
        result.map(|()| true)
    }

    fn text(
        &self,
        letters: &Letters,
        (color, is_small_caps): (Color, bool),
        matrix: Matrix,
        painter: &mut impl Painter,
    ) {
        let [a, b, c, d, x, y] = matrix;
        let scale = scale_of(matrix);
        let is_small = |part: f64| part.abs() <= 1e-6 * scale;
        let is_upright = is_small(b) && is_small(c) && a > 0.0 && is_small(a - d);
        if inverse(matrix).is_none() {
            return;
        }
        let line = letters.line(self.conversion, scale);
        let set = self.conversion.services().fonts.fonts().set();
        let size = letters.size * scale;
        #[cfg(feature = "raster")]
        let style = fop_fonts::TextStyle {
            size: fop_types::Length::from_pt(size),
            ..letters.used.style.clone()
        };
        let place = if is_upright { (x, y) } else { (0.0, 0.0) };
        let run = TextRun {
            #[cfg(feature = "raster")]
            source: TextSource::Shaped(&style),
            families: letters.used.families.as_str().into(),
            weight: letters.used.style.font.weight,
            is_slanted: letters.used.is_slanted,
            decoration: Decoration::default(),
            line: &line,
            origin: None,
            x: place.0,
            baseline: place.1,
            size,
            color,
            is_small_caps,
            metrics: set.metrics(letters.font),
        };
        if line.runs.iter().all(|run| run.size.to_pt() <= 0.0) {
            return;
        }
        if is_upright {
            painter.text(&run);
        } else {
            let [a, b, c, d] = [a, b, c, d].map(|part| part / scale);
            painter.begin_transform([a, b, c, d, x, y]);
            painter.text(&run);
            painter.end_transform();
        }
    }
}

fn as_pixels(what: &str) -> Note {
    Note {
        id: SVG_AS_PIXELS,
        message: format!("{what} is made of pixels"),
    }
}

/// `matrix` is that of the path, and `room` how far the shape goes beyond it.
fn brush<'a>(ink: &'a Ink, path: &Path, matrix: Matrix, room: f64) -> Brush<'a> {
    match ink {
        Ink::Color(color) => Brush::Color(*color),
        Ink::Gradient(gradient) => {
            let around = path_bounds(path, matrix, room);
            let around = around.unwrap_or(Frame::new(0.0, 0.0, 0.0, 0.0));
            Brush::Gradient(gradient, concat_all([gradient.matrix, matrix]), around)
        }
        Ink::Tile(_) => Brush::Tile,
    }
}

/// Paints a picture that fills the unit square.
fn picture(id: ImageId, matrix: Matrix, painter: &mut impl Painter) {
    if inverse(matrix).is_none() {
        return;
    }
    match unit_square(matrix) {
        (frame, None) => painter.pixels(id, frame),
        (frame, Some(turn)) => {
            painter.begin_transform(turn);
            painter.pixels(id, frame);
            painter.end_transform();
        }
    }
}

/// Whether everything can be in a pattern of PostScript
fn is_plain(ops: &[Op]) -> bool {
    ops.iter().all(|op| match op {
        Op::Fill { ink, .. }
        | Op::Stroke {
            stroke: Stroke { ink, .. },
            ..
        } => !matches!(ink, Ink::Tile(_)),
        Op::Text { .. } => true,
        Op::Image { .. } | Op::Filter { .. } => false,
        Op::Clip { ops, .. } => is_plain(ops),
        Op::Group { mask, ops, .. } => mask.is_none() && is_plain(ops),
    })
}

/// How far a line can be from its path
fn reach(line: &Line) -> f64 {
    let corner = match line.join {
        usvg::LineJoin::Miter | usvg::LineJoin::MiterClip => line.miter_limit.max(1.5),
        usvg::LineJoin::Round | usvg::LineJoin::Bevel => 1.5,
    };
    line.width / 2.0 * corner
}

fn points(path: &Path) -> impl Iterator<Item = (f64, f64)> + '_ {
    path.points().iter().map(|p| (p.x.into(), p.y.into()))
}

fn path_bounds(path: &Path, matrix: Matrix, room: f64) -> Option<Frame> {
    around(points(path), room).map(|frame| bounds(matrix, frame))
}

fn union(a: Option<Frame>, b: Option<Frame>) -> Option<Frame> {
    let (Some(a), Some(b)) = (a, b) else {
        return a.or(b);
    };
    let corners = |f: Frame| [(f.x, f.y), (f.x + f.width, f.y + f.height)];
    around(corners(a).into_iter().chain(corners(b)), 0.0)
}

/// A frame around everything that the operations paint
fn ops_bounds(ops: &[Op], onto: Matrix) -> Option<Frame> {
    ops.iter()
        .map(|op| match op {
            Op::Fill { path, matrix, .. } => path_bounds(path, concat_all([*matrix, onto]), 0.0),
            Op::Stroke {
                path,
                stroke,
                matrix,
            } => path_bounds(path, concat_all([*matrix, onto]), reach(&stroke.line)),
            Op::Text {
                letters, matrix, ..
            } => {
                let places = letters.places.iter().map(|x| (*x, 0.0));
                let frame = around(places, 3.0 * letters.size)?;
                Some(bounds(concat_all([*matrix, onto]), frame))
            }
            Op::Image { matrix, .. } => Some(square_bounds(concat_all([*matrix, onto]))),
            Op::Clip {
                path, matrix, ops, ..
            } => {
                let inside = ops_bounds(ops, onto)?;
                let edges = path_bounds(path, concat_all([*matrix, onto]), 0.0)?;
                intersection(inside, edges)
            }
            Op::Group { ops, .. } => ops_bounds(ops, onto),
            Op::Filter { filtered, matrix } => {
                let regions = filtered.filters.iter().map(|filter| {
                    let of = filter.region;
                    let [x, y, width, height] = [of.x, of.y, of.width, of.height].map(f64::from);
                    Some(Frame::new(x, y, width, height))
                });
                let region = regions.fold(None, union)?;
                Some(bounds(concat_all([*matrix, onto]), region))
            }
        })
        .fold(None, union)
}

fn segments_bounds(segments: &[Segment]) -> Option<Frame> {
    let points = segments.iter().flat_map(|segment| match *segment {
        Segment::Move(p) | Segment::Line(p) => vec![p],
        Segment::Curve(a, b, p) => vec![a, b, p],
        Segment::Close => Vec::new(),
    });
    around(points, 0.0)
}

/// Whether a path is a rectangle along the axes
fn is_rectangle(segments: &[Segment]) -> bool {
    let [Segment::Move(a), Segment::Line(b), Segment::Line(c), Segment::Line(d), rest @ ..] =
        segments
    else {
        return false;
    };
    let is_closed = match rest {
        [] | [Segment::Close] => true,
        [Segment::Line(end)] | [Segment::Line(end), Segment::Close] => end == a,
        _ => false,
    };
    let across = a.1 == b.1 && b.0 == c.0 && c.1 == d.1 && d.0 == a.0;
    let down = a.0 == b.0 && b.1 == c.1 && c.0 == d.0 && d.1 == a.1;
    is_closed && (across || down)
}

/// A path with curves of the third degree only
fn segments(path: &Path, matrix: Matrix) -> Vec<Segment> {
    let mut last = (0.0, 0.0);
    let mut start = last;
    let mut segments = Vec::with_capacity(path.len());
    for segment in path.segments() {
        let at = |p: usvg::tiny_skia_path::Point| apply(matrix, (p.x.into(), p.y.into()));
        let new = match segment {
            PathSegment::MoveTo(p) => {
                start = at(p);
                Segment::Move(start)
            }
            PathSegment::LineTo(p) => Segment::Line(at(p)),
            PathSegment::QuadTo(a, p) => {
                let (a, p) = (at(a), at(p));
                let part = |from: (f64, f64)| {
                    let mix = |from: f64, to: f64| from + (to - from) * 2.0 / 3.0;
                    (mix(from.0, a.0), mix(from.1, a.1))
                };
                Segment::Curve(part(last), part(p), p)
            }
            PathSegment::CubicTo(a, b, p) => Segment::Curve(at(a), at(b), at(p)),
            PathSegment::Close => Segment::Close,
        };
        last = match new {
            Segment::Move(p) | Segment::Line(p) | Segment::Curve(_, _, p) => p,
            Segment::Close => start,
        };
        segments.push(new);
    }
    segments
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paint::IDENTITY;
    use usvg::tiny_skia_path::PathBuilder;

    #[test]
    fn curves_get_the_third_degree() {
        let mut path = PathBuilder::new();
        path.move_to(0.0, 0.0);
        path.quad_to(3.0, 6.0, 6.0, 0.0);
        path.close();
        let path = path.finish().expect("test: a path");
        let expected = [
            Segment::Move((1.0, 0.0)),
            Segment::Curve((3.0, 4.0), (5.0, 4.0), (7.0, 0.0)),
            Segment::Close,
        ];
        assert_eq!(segments(&path, [1.0, 0.0, 0.0, 1.0, 1.0, 0.0]), expected);
    }

    #[test]
    fn rectangles_are_known() {
        let frame = usvg::Rect::from_xywh(1.0, 2.0, 3.0, 4.0).expect("test: a rectangle");
        let path = PathBuilder::from_rect(frame);
        assert!(is_rectangle(&segments(&path, IDENTITY)));
        // Turned by 90 degrees, and by 45
        assert!(is_rectangle(&segments(
            &path,
            [0.0, 1.0, -1.0, 0.0, 0.0, 0.0]
        )));
        assert!(!is_rectangle(&segments(
            &path,
            [1.0, 1.0, -1.0, 1.0, 0.0, 0.0]
        )));
        let around = segments_bounds(&segments(&path, IDENTITY));
        assert_eq!(around, Some(Frame::new(1.0, 2.0, 3.0, 4.0)));
    }
}
