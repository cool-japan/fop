//! Parts of SVG images as pixels: filters, and what a format cannot show as shapes

use super::replay::{Made, Replay};
use super::{concat_all, Filtered, Note, Op};
use crate::engine::Conversion;
use crate::paint::{bounds, intersection, inverse, Frame, Matrix};
use crate::raster::Sketchbook;
use fop_resources::{ImageError, ImageId};
use fop_types::{FopError, Resource, Result};
use std::collections::{HashMap, HashSet};
use std::time::Duration;
use tiny_skia::Pixmap;
use usvg::filtra_types::{Filter, Primitive, Rect};
use usvg::Group;

/// Most pixels of one picture that is made here
const MAX_PIXELS: f64 = 4_000_000.0;

/// Most work for one image: pixels times what each part of a filter needs for one, which is
/// counted in nanoseconds. A computer of 2024 needs less than two seconds for this.
const MAX_WORK: f64 = 2e9;

/// The work of a part of a filter for one pixel, and of each octave of `feTurbulence`. The
/// fastest ones need less, but each of them can keep a picture in memory. Another picture is
/// as much work as such a part.
const PART: f64 = 30.0;

/// The work for each input of `feMerge`, of which there can be any number
const INPUT: f64 = 2.0;

/// The smallest part of its pixels that a picture is left with if the filters are too much
/// work: a quarter of its resolution
const LEAST_PIXELS: f64 = 1.0 / 16.0;

const LEFT_OUT: &str =
    "too many parts of an SVG image have to become pixels; the last ones are left out";

const WITHOUT_FILTERS: &str =
    "the filters of an SVG image are too much work; what they apply to is painted without them";

/// An operation, how it is scaled and turned, the resolution, and the area
type Key = (u64, [i64; 9]);

pub(super) const ARE_POSSIBLE: bool = true;

#[derive(Debug, Default)]
pub(super) struct Pixels {
    sketches: Sketchbook,
    known: HashMap<Key, Option<ImageId>>,
    /// What was too much work. It is not tried again when the image is painted once more, on
    /// the next page for example: it would look different there.
    refused: HashSet<Key>,
    /// To tell the user about the image that is painted
    pub notes: Vec<Note>,
    /// What the filters and pictures of that image have cost
    work: f64,
}

/// What is wanted
#[derive(Debug)]
pub(super) struct Request {
    pub number: u64,
    pub matrix: Matrix,
    pub area: Frame,
    /// For a point
    pub resolution: f64,
}

fn key(number: u64, [a, b, c, d, ..]: Matrix, resolution: f64, area: Frame) -> Key {
    // Errors of rounding make no other picture.
    let round = |value: f64| (value * 1e4).round() as i64;
    let Frame {
        x,
        y,
        width,
        height,
    } = area;
    (
        number,
        [a, b, c, d, resolution, x, y, width, height].map(round),
    )
}

/// The size of a picture for this area, not larger than allowed
fn size(conversion: &Conversion, (width, height): (f64, f64)) -> Option<(u32, u32)> {
    let limit = conversion.context().limits().maximum(Resource::ImagePixels);
    let maximum = limit.map_or(MAX_PIXELS, |limit| MAX_PIXELS.min(limit as f64));
    let all = width * height;
    if !all.is_finite() || all <= 0.0 || maximum < 1.0 {
        return None;
    }
    let less = (maximum / all).sqrt().min(1.0);
    let side = |length: f64| (length * less).ceil().clamp(1.0, maximum);
    let (mut width, mut height) = (side(width), side(height));
    // The other side of one that is only a pixel thick, or rounded up
    if width * height > maximum {
        if width > height {
            width = (maximum / height).floor();
        } else {
            height = (maximum / width).floor();
        }
    }
    Some((width.max(1.0) as u32, height.max(1.0) as u32))
}

impl Pixels {
    /// Has to be called for each image of a document that is painted.
    pub fn begin(&mut self) {
        self.notes.clear();
        self.work = 0.0;
    }

    /// Operations as a picture that fills the area. `None` if nothing of them can be seen.
    pub fn of_ops(
        &mut self,
        conversion: &Conversion,
        ops: &[Op],
        request: &Request,
    ) -> Result<Option<ImageId>> {
        let Request {
            number,
            matrix,
            area,
            resolution,
        } = *request;
        let from_origin = Frame::new(
            area.x - matrix[4],
            area.y - matrix[5],
            area.width,
            area.height,
        );
        let key = key(number, matrix, resolution, from_origin);
        if let Some(known) = self.known.get(&key) {
            return Ok(*known);
        }
        if self.refused.contains(&key) {
            self.note(Note::simplified(LEFT_OUT));
            return Ok(None);
        }
        let mut image = None;
        let wanted = (area.width * resolution, area.height * resolution);
        if let Some(size) = size(conversion, wanted) {
            self.work += PART * f64::from(size.0) * f64::from(size.1);
            if self.work > MAX_WORK {
                self.note(Note::simplified(LEFT_OUT));
                self.refused.insert(key);
                return Ok(None);
            }
            let onto = to_pixels(area, size);
            let picture = self.draw(conversion, size, ops, concat_all([matrix, onto]))?;
            image = store(conversion, picture)?;
        }
        self.known.insert(key, image);
        Ok(image)
    }

    fn draw(
        &mut self,
        conversion: &Conversion,
        size: (u32, u32),
        ops: &[Op],
        matrix: Matrix,
    ) -> Result<Pixmap> {
        let mut tools = self.sketches.take(conversion);
        let picture = tools.draw(size, |painter| {
            let whole = Frame::new(0.0, 0.0, size.0.into(), size.1.into());
            Replay::new(conversion, self, whole).paint(ops, matrix, painter)
        });
        self.sketches.give_back(tools);
        match picture {
            Err(error @ (FopError::Stopped(_) | FopError::FontMissing { .. })) => Err(error),
            // The rest of the document does not depend on it.
            Err(error) => {
                self.note(Note::simplified(format!(
                    "a part of an SVG image cannot be made of pixels and is left out: {error}"
                )));
                let empty = Pixmap::new(size.0, size.1);
                empty.ok_or(error)
            }
            Ok(picture) => Ok(picture),
        }
    }

    /// Counts the work for a picture that is filtered, `for_each` of its pixels. If too little
    /// is left of [`MAX_WORK`] for that, the picture gets smaller, and if that would not be
    /// enough, the second result is true.
    fn afford(&mut self, size: (u32, u32), for_each: f64) -> ((u32, u32), bool) {
        let work = f64::from(size.0) * f64::from(size.1) * for_each;
        let left = (MAX_WORK - self.work).max(0.0);
        if work <= left {
            self.work += work;
            return (size, false);
        }
        // Something has to be left for those that follow.
        let share = left / 2.0 / work;
        if share < LEAST_PIXELS {
            return (size, true);
        }
        self.note(Note::simplified(
            "the filters of an SVG image are too much work; some of them are calculated with \
             fewer pixels",
        ));
        let side = |side: u32| (f64::from(side) * share.sqrt()).floor().max(1.0) as u32;
        let size = (side(size.0), side(size.1));
        self.work += f64::from(size.0) * f64::from(size.1) * for_each;
        (size, false)
    }

    pub fn note(&mut self, note: Note) {
        if !self.notes.contains(&note) {
            self.notes.push(note);
        }
    }
}

/// From an area to the pixels of a picture of it
fn to_pixels(area: Frame, (width, height): (u32, u32)) -> Matrix {
    let across = f64::from(width) / area.width;
    let down = f64::from(height) / area.height;
    [across, 0.0, 0.0, down, -area.x * across, -area.y * down]
}

fn store(conversion: &Conversion, picture: Pixmap) -> Result<Option<ImageId>> {
    if picture.data().iter().all(|sample| *sample == 0) {
        return Ok(None);
    }
    let file = crate::raster::picture_file(picture)?;
    let services = conversion.services();
    match services.images.insert(services.ctx, file.into()) {
        Ok(id) => Ok(Some(id)),
        Err(ImageError::Stopped(reason)) => Err(reason.into()),
        // It has been reported.
        Err(_) => Ok(None),
    }
}

fn frame(of: Rect) -> Frame {
    let [x, y, width, height] = [of.x, of.y, of.width, of.height].map(f64::from);
    Frame::new(x, y, width, height)
}

fn union(a: Frame, b: Frame) -> Frame {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    let right = (a.x + a.width).max(b.x + b.width);
    let bottom = (a.y + a.height).max(b.y + b.height);
    Frame::new(x, y, right - x, bottom - y)
}

/// The work of a filter for each pixel
fn work(filter: &Filter<Group>) -> f64 {
    let parts = filter.nodes().iter().map(|node| match &node.primitive {
        Primitive::Merge(_) => PART + INPUT * node.inputs.len() as f64,
        Primitive::ConvolveMatrix(matrix) => PART + matrix.kernel.len() as f64,
        // More octaves change nothing that can be seen, and are not calculated.
        Primitive::Turbulence(noise) => PART * f64::from(noise.num_octaves.clamp(1, 24)),
        _ => PART,
    });
    parts.sum()
}

impl Replay<'_> {
    /// What the filters make of their content, and the matrix from the unit square to where
    /// it is.
    ///
    /// `to_scene` leads from the coordinates of the filters to those of the operations, and
    /// `onto` from there to the page.
    pub(super) fn filtered(
        &mut self,
        filtered: &Filtered,
        (to_scene, onto): (Matrix, Matrix),
        resolution: f64,
    ) -> Result<Made> {
        let to_page = concat_all([to_scene, onto]);
        let [a, b, c, d, ..] = to_page;
        let regions = filtered.filters.iter().map(|filter| frame(filter.region));
        let (Some(region), Some(from_page), Some(from_scene)) =
            (regions.reduce(union), inverse(to_page), inverse(to_scene))
        else {
            return Ok(Made::Nothing);
        };
        // What is far outside has no effect on what can be seen.
        let seen = bounds(from_page, self.area);
        let seen = Frame::new(
            seen.x - seen.width,
            seen.y - seen.height,
            seen.width * 3.0,
            seen.height * 3.0,
        );
        let Some(region) = intersection(region, seen) else {
            return Ok(Made::Nothing);
        };
        let square = |region: Frame| {
            let corner = [region.width, 0.0, 0.0, region.height, region.x, region.y];
            concat_all([corner, to_page])
        };
        let region = on_grid(region, to_page, resolution);
        let key = key(filtered.number, to_page, resolution, region);
        if let Some(known) = self.pixels.known.get(&key) {
            return Ok(Made::of(*known, square(region)));
        }
        if self.pixels.refused.contains(&key) {
            self.pixels.note(Note::simplified(WITHOUT_FILTERS));
            return Ok(Made::Refused);
        }
        let wanted = (
            region.width * a.hypot(b) * resolution,
            region.height * c.hypot(d) * resolution,
        );
        let Some(size) = size(self.conversion, wanted) else {
            return Ok(Made::Nothing);
        };
        let for_each: f64 = filtered.filters.iter().map(|filter| work(filter)).sum();
        let (size, is_too_much) = self.pixels.afford(size, for_each);
        if is_too_much {
            // Not even a picture without them is made: it would be work as well.
            self.pixels.note(Note::simplified(WITHOUT_FILTERS));
            self.pixels.refused.insert(key);
            return Ok(Made::Refused);
        }
        let to_pixels = to_pixels(region, size);
        let matrix = concat_all([from_scene, to_pixels]);
        let mut picture = self
            .pixels
            .draw(self.conversion, size, &filtered.ops, matrix)?;
        let [across, _, _, down, left, top] = to_pixels.map(|part| part as f32);
        let mut images = filtered.images.iter();
        let mut pool = filtra::cpu::BufferPool::new(4);
        for filter in &filtered.filters {
            // Nothing can stop it once it has begun.
            let pixels = f64::from(size.0) * f64::from(size.1);
            let time = Duration::from_nanos((work(filter) * pixels) as u64);
            self.conversion.context().checkpoint_before(time)?;
            let mut shown: HashMap<*const Group, &Vec<Op>> = HashMap::new();
            for node in filter.nodes() {
                if let (Primitive::Image(root), Some(ops)) =
                    (&node.primitive, images.clone().next())
                {
                    images.next();
                    shown.insert(std::ptr::from_ref(root), ops);
                }
            }
            let mut failed = None;
            let target = filtra::cpu::PixmapMut::from_data(picture.data_mut(), size.0, size.1);
            let transform = filtra::Transform::new(across, down, left, top);
            let (conversion, tools) = (self.conversion, &mut *self.pixels);
            filtra::apply(
                filter,
                target,
                &mut pool,
                transform,
                |root, place, rect, buffer| {
                    let Some(ops) = shown.get(&std::ptr::from_ref(root)) else {
                        return;
                    };
                    let (width, height) = (rect.width(), rect.height());
                    // A picture begins at the corner of its place, and an element where it is.
                    let corner = if is_picture(root) {
                        (f64::from(place.x), f64::from(place.y))
                    } else {
                        (0.0, 0.0)
                    };
                    let matrix = concat_all([
                        [1.0, 0.0, 0.0, 1.0, corner.0, corner.1],
                        to_pixels,
                        [1.0, 0.0, 0.0, 1.0, -f64::from(rect.x0), -f64::from(rect.y0)],
                    ]);
                    match tools.draw(conversion, (width, height), ops, matrix) {
                        Ok(drawn) if drawn.data().len() == buffer.len() => {
                            buffer.copy_from_slice(drawn.data());
                        }
                        Ok(_) => {}
                        Err(error) => {
                            failed.get_or_insert(error);
                        }
                    }
                },
            );
            if let Some(error) = failed {
                return Err(error);
            }
        }
        let image = store(self.conversion, picture)?;
        self.pixels.known.insert(key, image);
        Ok(Made::of(image, square(region)))
    }
}

/// Up to whole pixels of the page, if the matrix does not turn anything
fn on_grid(region: Frame, to_page: Matrix, resolution: f64) -> Frame {
    let [a, b, c, d, e, f] = to_page.map(|part| part * resolution);
    if b != 0.0 || c != 0.0 || a <= 0.0 || d <= 0.0 {
        return region;
    }
    let edges = |start: f64, length: f64, scale: f64, corner: f64| {
        let first = (start * scale + corner + 1e-6).floor();
        let last = ((start + length) * scale + corner - 1e-6).ceil();
        ((first - corner) / scale, (last - first).max(1.0) / scale)
    };
    let (x, width) = edges(region.x, region.width, a, e);
    let (y, height) = edges(region.y, region.height, d, f);
    Frame::new(x, y, width, height)
}

/// Whether `feImage` refers to a file. The reader gives such a picture a name of its own.
fn is_picture(root: &Group) -> bool {
    let is_named = |id: &str| {
        let number = id.strip_prefix("image");
        number.is_some_and(|n| !n.is_empty() && n.bytes().all(|byte| byte.is_ascii_digit()))
    };
    match root.children() {
        [usvg::Node::Group(group)] => root.id().is_empty() && is_named(group.id()),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_have_a_limit() {
        let conversion = Conversion::standard();
        let size = |width, height| size(&conversion, (width, height));
        assert_eq!(size(100.2, 50.0), Some((101, 50)));
        assert_eq!(size(4000.0, 4000.0), Some((2000, 2000)));
        let (width, height) = size(1e12, 0.5).expect("test: a size");
        assert!(u64::from(width) * u64::from(height) <= 4_000_000);
        assert_eq!(size(0.0, 5.0), None);
        assert_eq!(size(f64::NAN, 5.0), None);
    }

    /// A picture gets smaller before the filters are left out, and all pictures of an image
    /// together have a limit.
    #[test]
    fn work_has_a_limit() {
        let mut pixels = Pixels::default();
        assert_eq!(pixels.afford((2000, 1000), 100.0), ((2000, 1000), false));
        assert_eq!((pixels.work, pixels.notes.len()), (2e8, 0));
        // 7.2e9, of which half of 1.8e9 may be used: an eighth of the pixels
        let (size, is_too_much) = pixels.afford((2000, 1000), 3600.0);
        assert_eq!((size, is_too_much), ((707, 353), false));
        assert_eq!(pixels.work, 2e8 + 707.0 * 353.0 * 3600.0);
        assert_eq!(pixels.notes.len(), 1);
        // 9.0e8 are left, and half of that is less than a sixteenth of 1.6e10.
        assert!(pixels.afford((2000, 1000), 8000.0).1);
        // A picture that is a pixel thick stays one.
        let mut pixels = Pixels::default();
        assert_eq!(
            pixels.afford((1, 4_000_000), 1000.0),
            ((1, 2_000_000), false)
        );
        for _ in 0..1000 {
            pixels.afford((2000, 2000), 500.0);
        }
        assert!(pixels.work <= MAX_WORK, "{}", pixels.work);
        pixels.begin();
        assert_eq!(pixels.work, 0.0);
    }

    /// The inputs of `feMerge` are work as well: with 100,000 of them one part would take
    /// minutes.
    #[test]
    fn every_input_is_work() {
        use usvg::filtra_types::{Input, Merge, Node};
        let mut filter = Filter::new(Rect::new(0.0, 0.0, 9.0, 9.0));
        let inputs = vec![Input::SourceGraphic; 100_000];
        filter.push(Node::new(Primitive::Merge(Merge), inputs));
        assert_eq!(work(&filter), 200_030.0);
    }

    /// Moving a picture makes no other one, but turning it does.
    #[test]
    fn pictures_are_known_by_their_scale() {
        let area = Frame::new(0.0, 0.0, 5.0, 5.0);
        let of = |matrix| key(7, matrix, 2.0, area);
        let first = of([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
        assert_eq!(first, of([1.0, 1e-9, 0.0, 1.0, 50.0, 0.0]));
        assert_ne!(first, of([0.0, 1.0, -1.0, 0.0, 0.0, 0.0]));
    }

    /// At 2 pixels for a point, from 1.3 to 4.3 there are the pixels 2 to 9.
    #[test]
    fn filters_fill_whole_pixels() {
        let region = on_grid(
            Frame::new(1.0, 1.0, 3.0, 3.0),
            [1.0, 0.0, 0.0, 1.0, 0.3, 0.0],
            2.0,
        );
        let expected = [0.7, 1.0, 3.5, 3.0];
        for (found, expected) in [region.x, region.y, region.width, region.height]
            .into_iter()
            .zip(expected)
        {
            assert!((found - expected).abs() < 1e-9, "{region:?}");
        }
    }
}
