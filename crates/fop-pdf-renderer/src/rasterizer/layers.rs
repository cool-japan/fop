//! What is painted into besides the page: transparency groups, soft masks and the cells of
//! patterns. Each has pixels and clip masks of its own.

use super::{limit_to_page, to_skia, Canvas};
use crate::content::{Effects, MaskKind, Shader};
use crate::error::{PdfRenderError, Result};
use crate::graphics::{ClipState, Color, Matrix};
use crate::paint::{MaskValues, Memory, Reservation, SoftMask, Tile, TilePixels};
use std::sync::Arc;
use tiny_skia::{FillRule, GradientStop, Mask, Pixmap, SpreadMode, Transform};

/// Clip masks kept for reuse. Content often alternates between a few regions.
const MAX_CACHED_MASKS: usize = 4;

/// Clip outlines that are looked at for the size of a layer. More would only make it
/// smaller.
const MAX_BOUNDING_OUTLINES: usize = 32;

/// Work for one pixel that comes from a picture, the cell of a pattern or a gradient
pub(super) const PICTURE_COST: f64 = 4.0;

/// Work for giving a colour of a gradient to tiny-skia, in pixels. Looking at it for one
/// pixel is about as many times cheaper than painting that pixel.
const STOP_COST: f64 = 16.0;

/// Work for one pixel of a layer: to clear it, and to paint or read it
const LAYER_COST: f64 = 2.0;

/// What to paint with, and the work for each pixel
pub(super) struct Brush<'p> {
    pub paint: tiny_skia::Paint<'p>,
    pub pixel_cost: f64,
}

/// Pixels with their place on the page
pub(super) struct Target {
    pub pixmap: Pixmap,
    /// Leads from screen space to the pixels
    pub to_pixels: Transform,
    pub masks: Masks,
    /// Place of the first pixel among those of the page
    origin: (i32, i32),
    /// For the cell of a pattern, its size in its own coordinates
    cell: Option<(f32, f32)>,
    reservation: Reservation,
}

impl Target {
    fn new(
        (width, height): (u32, u32),
        to_pixels: Transform,
        origin: (i32, i32),
        memory: &Memory,
    ) -> Result<Self> {
        let pixels = u64::from(width) * u64::from(height);
        let reservation = memory.reserve(pixels).ok_or_else(|| {
            PdfRenderError::LimitExceeded(
                "the groups, masks and patterns of a page have too many pixels".to_string(),
            )
        })?;
        let pixmap = Pixmap::new(width, height).ok_or_else(|| {
            PdfRenderError::LimitExceeded(format!("an area of {width} x {height} pixels"))
        })?;
        Ok(Self {
            pixmap,
            to_pixels,
            masks: Masks::default(),
            origin,
            cell: None,
            reservation,
        })
    }

    pub(super) fn page(width: u32, height: u32, scale: f32, memory: &Memory) -> Result<Self> {
        let to_pixels = Transform::from_scale(scale, scale);
        Self::new((width, height), to_pixels, (0, 0), memory)
    }

    fn pixel_count(&self) -> f64 {
        f64::from(self.pixmap.width()) * f64::from(self.pixmap.height())
    }
}

/// Clip masks for the pixels of a [`Target`]
#[derive(Default)]
pub(super) struct Masks {
    /// Most recently used, newest last. `None` for a region that covers everything
    regions: Vec<(ClipState, Option<Mask>)>,
    /// The last region together with a soft mask
    soft: Option<(ClipState, Arc<SoftMask>, Mask)>,
}

impl Masks {
    /// The mask for a region and soft mask. [`Canvas::prepare_mask`] has to come first.
    pub(super) fn active(&self, clip: &ClipState, effects: &Effects) -> Option<&Mask> {
        if let Some(soft) = &effects.mask {
            let (region, known, mask) = self.soft.as_ref()?;
            return (region.same_region(clip) && Arc::ptr_eq(known, soft)).then_some(mask);
        }
        self.region(clip)
    }

    fn position(&self, clip: &ClipState) -> Option<usize> {
        let mut regions = self.regions.iter();
        regions.position(|(region, _)| region.same_region(clip))
    }

    fn region(&self, clip: &ClipState) -> Option<&Mask> {
        self.regions.get(self.position(clip)?)?.1.as_ref()
    }
}

/// Whether a path is an upright rectangle that contains all pixels
fn covers(path: &tiny_skia::Path, (width, height): (u32, u32)) -> bool {
    let bounds = path.bounds();
    let is_corner = |point: &tiny_skia::Point| {
        (point.x == bounds.left() || point.x == bounds.right())
            && (point.y == bounds.top() || point.y == bounds.bottom())
    };
    let points = path.points();
    // Four different corners, one after the other
    let goes_around = points.len() >= 4
        && points[0] != points[2]
        && points[1] != points[3]
        && points[0] != points[1]
        && points[1] != points[2];
    bounds.left() <= 0.0
        && bounds.top() <= 0.0
        && bounds.right() >= width as f32
        && bounds.bottom() >= height as f32
        && points.len() <= 5
        && goes_around
        && points.get(4).is_none_or(|last| *last == points[0])
        && points.iter().all(is_corner)
}

impl Canvas<'_> {
    // -----------------------------------------------------------------------
    // Clipping
    // -----------------------------------------------------------------------

    /// Ensure that the masks of the target have the one for this region and soft mask.
    pub(super) fn prepare_mask(&mut self, clip: &ClipState, effects: &Effects) -> Result<()> {
        if !clip.is_unclipped() {
            self.prepare_region(clip)?;
        }
        let Some(soft) = &effects.mask else {
            return Ok(());
        };
        if self.target.masks.active(clip, effects).is_some() {
            return Ok(());
        }
        let (width, height) = self.page_size();
        self.spend(self.target.pixel_count() * 2.0)?;
        let mask = match self.target.masks.region(clip) {
            Some(mask) => Some(mask.clone()),
            None => Mask::new(width, height).map(|mut mask| {
                mask.data_mut().fill(255);
                mask
            }),
        };
        let mut mask = mask.ok_or_else(no_mask)?;
        if let Some(values) = soft.values.get() {
            values.multiply(&mut mask, self.target.origin);
        }
        self.target.masks.soft = Some((clip.clone(), Arc::clone(soft), mask));
        Ok(())
    }

    /// The mask matches the pixmap's dimensions. It is made from the mask of
    /// the nearest enclosing region that is still cached, by intersecting the
    /// outlines added since then.
    fn prepare_region(&mut self, clip: &ClipState) -> Result<()> {
        let masks = &mut self.target.masks;
        if let Some(index) = masks.position(clip) {
            let entry = masks.regions.remove(index);
            masks.regions.push(entry);
            return Ok(());
        }

        let mut missing = Vec::new();
        let mut mask = None;
        let mut state = clip;
        while let Some((outline, enclosing)) = state.newest() {
            missing.push(outline);
            if let Some(index) = masks.position(enclosing) {
                mask = masks.regions[index].1.clone();
                break;
            }
            state = enclosing;
        }

        let to_pixels = self.target.to_pixels;
        let (width, height) = self.page_size();
        for outline in missing.into_iter().rev() {
            let fill_rule = if outline.even_odd {
                FillRule::EvenOdd
            } else {
                FillRule::Winding
            };
            let path = outline.path.clone().transform(to_pixels);
            if path
                .as_ref()
                .is_some_and(|path| covers(path, (width, height)))
            {
                self.spend(0.0)?;
                continue;
            }
            self.spend(f64::from(width) * f64::from(height))?;
            let path = path.and_then(|path| limit_to_page(path, (width, height)));
            let Some(path) = path else {
                // Nothing of the region is on the page.
                mask = Some(Mask::new(width, height).ok_or_else(no_mask)?);
                continue;
            };
            self.spend_path(&path, 0.0, 1.0)?;
            let identity = Transform::identity();
            match &mut mask {
                Some(mask) => mask.intersect_path(&path, fill_rule, true, identity),
                None => {
                    // A new mask blocks everything; filling opens the region.
                    let mut first = Mask::new(width, height).ok_or_else(no_mask)?;
                    first.fill_path(&path, fill_rule, true, identity);
                    mask = Some(first);
                }
            }
        }
        let regions = &mut self.target.masks.regions;
        if regions.len() >= MAX_CACHED_MASKS {
            regions.remove(0);
        }
        regions.push((clip.clone(), mask));
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Paint
    // -----------------------------------------------------------------------

    /// What to paint with. `None` if nothing would be visible.
    pub(super) fn brush<'p>(
        &mut self,
        color: Color,
        shader: Option<&'p Shader>,
        effects: &Effects,
    ) -> Result<Option<Brush<'p>>> {
        let pixel_cost = match shader {
            None => 1.0,
            Some(Shader::Tiles { .. }) => PICTURE_COST,
            Some(Shader::Gradient(gradient)) => {
                // tiny-skia looks at all stops for each pixel.
                let stops = gradient.stops.len() as f64;
                self.spend(stops * STOP_COST)?;
                PICTURE_COST + stops / STOP_COST
            }
        };
        let paint = self.paint(color, shader, effects);
        Ok(paint.map(|paint| Brush { paint, pixel_cost }))
    }

    fn paint<'p>(
        &self,
        color: Color,
        shader: Option<&'p Shader>,
        effects: &Effects,
    ) -> Option<tiny_skia::Paint<'p>> {
        let mut paint = tiny_skia::Paint {
            anti_alias: true,
            blend_mode: effects.blend,
            ..Default::default()
        };
        match shader {
            None => paint.set_color(color.to_tiny_skia_color()),
            Some(Shader::Gradient(gradient)) => {
                let stops = gradient.stops.iter().map(|(offset, stop)| {
                    GradientStop::new(*offset, stop.times_alpha(color.a).to_tiny_skia_color())
                });
                let stops: Vec<GradientStop> = stops.collect();
                let [from, to] = [gradient.from, gradient.to];
                let [first, last] = [from, to].map(|[x, y, _]| tiny_skia::Point::from_xy(x, y));
                let matrix = to_skia(&gradient.matrix).post_concat(self.target.to_pixels);
                let pad = SpreadMode::Pad;
                paint.shader = if gradient.is_radial {
                    tiny_skia::RadialGradient::new(first, from[2], last, to[2], stops, pad, matrix)
                } else if first == last {
                    // 8.7.4.5.3: nothing is painted.
                    None
                } else {
                    tiny_skia::LinearGradient::new(first, last, stops, pad, matrix)
                }?;
            }
            Some(Shader::Tiles { tile, matrix }) => {
                let TilePixels { pixmap, size, .. } = tile.pixels.get()?;
                let across = size.0 / pixmap.width() as f32;
                let down = size.1 / pixmap.height() as f32;
                let matrix = to_skia(matrix)
                    .pre_scale(across, down)
                    .post_concat(self.target.to_pixels);
                paint.shader = tiny_skia::Pattern::new(
                    pixmap.as_ref(),
                    SpreadMode::Repeat,
                    tiny_skia::FilterQuality::Bilinear,
                    color.a.clamp(0.0, 1.0),
                    matrix,
                );
            }
        }
        Some(paint)
    }

    // -----------------------------------------------------------------------
    // Layers
    // -----------------------------------------------------------------------

    fn enter(&mut self, target: Target) -> Result<()> {
        self.spend(target.pixel_count() * LAYER_COST)?;
        self.outer.push(std::mem::replace(&mut self.target, target));
        Ok(())
    }

    /// The finished layer. The interpreter ends only what it began.
    fn leave(&mut self) -> Result<Target> {
        let outer = self
            .outer
            .pop()
            .ok_or_else(|| PdfRenderError::Parse("a group ends that did not begin".to_string()))?;
        Ok(std::mem::replace(&mut self.target, outer))
    }

    /// Begin a layer for what is visible of `bounds` in screen space.
    pub(super) fn begin_group(&mut self, bounds: [f32; 4], clip: &ClipState) -> Result<()> {
        let (width, height) = self.page_size();
        let mut edges = [0.0, 0.0, width as f32, height as f32];
        let mut cut = |bounds: tiny_skia::Rect| {
            // The edges stay upright: a layer is only scaled and moved.
            // Coordinates that are too large are beyond the edges as well.
            let Some(bounds) = bounds.transform(self.target.to_pixels) else {
                return;
            };
            edges[0] = bounds.left().floor().clamp(edges[0], edges[2]);
            edges[1] = bounds.top().floor().clamp(edges[1], edges[3]);
            edges[2] = bounds.right().ceil().clamp(edges[0], edges[2]);
            edges[3] = bounds.bottom().ceil().clamp(edges[1], edges[3]);
        };
        let [left, top, right, bottom] = bounds;
        if let Some(bounds) = tiny_skia::Rect::from_ltrb(left, top, right, bottom) {
            cut(bounds);
        }
        let mut state = clip;
        for _ in 0..MAX_BOUNDING_OUTLINES {
            let Some((outline, enclosing)) = state.newest() else {
                break;
            };
            cut(outline.path.bounds());
            state = enclosing;
        }
        let [left, top, right, bottom] = edges;
        // A layer has at least one pixel, even if nothing of it is visible.
        let size = (
            (right - left).max(1.0) as u32,
            (bottom - top).max(1.0) as u32,
        );
        let (x, y) = self.target.origin;
        let origin = (x + left as i32, y + top as i32);
        let to_pixels = self.target.to_pixels.post_translate(-left, -top);
        let layer = Target::new(size, to_pixels, origin, &self.memory)?;
        self.enter(layer)
    }

    /// Paint the finished layer onto what is below it.
    pub(super) fn end_group(
        &mut self,
        opacity: f32,
        effects: &Effects,
        clip: &ClipState,
    ) -> Result<()> {
        let layer = self.leave()?;
        self.spend(layer.pixel_count() * LAYER_COST)?;
        self.prepare_mask(clip, effects)?;
        let paint = tiny_skia::PixmapPaint {
            opacity: opacity.clamp(0.0, 1.0),
            blend_mode: effects.blend,
            quality: tiny_skia::FilterQuality::Nearest,
        };
        let Target {
            pixmap,
            masks,
            origin,
            ..
        } = &mut self.target;
        let (x, y) = (layer.origin.0 - origin.0, layer.origin.1 - origin.1);
        let mask = masks.active(clip, effects);
        let layer = layer.pixmap.as_ref();
        pixmap.draw_pixmap(x, y, layer, &paint, Transform::identity(), mask);
        Ok(())
    }

    /// Turn the finished layer into the values of a soft mask.
    pub(super) fn end_mask(&mut self, mask: &SoftMask, kind: &MaskKind) -> Result<()> {
        let layer = self.leave()?;
        self.spend(layer.pixel_count() * LAYER_COST)?;
        let brightness = |r: f32, g: f32, b: f32| {
            // ISO 32000-1, 10.3.2
            (0.3 * r + 0.59 * g + 0.11 * b).round().clamp(0.0, 255.0) as u8
        };
        let pixels = layer.pixmap.pixels().iter();
        let (values, outside) = match kind {
            MaskKind::Alpha => (pixels.map(|pixel| pixel.alpha()).collect(), 0),
            MaskKind::Luminosity(backdrop) => {
                let below = [backdrop.r, backdrop.g, backdrop.b].map(|v| v.clamp(0.0, 1.0));
                let value = |pixel: &tiny_skia::PremultipliedColorU8| {
                    let light = f32::from(255 - pixel.alpha());
                    let over = |value: u8, below: f32| f32::from(value) + below * light;
                    brightness(
                        over(pixel.red(), below[0]),
                        over(pixel.green(), below[1]),
                        over(pixel.blue(), below[2]),
                    )
                };
                let [r, g, b] = below.map(|value| value * 255.0);
                (pixels.map(value).collect(), brightness(r, g, b))
            }
        };
        let values = MaskValues {
            origin: layer.origin,
            width: layer.pixmap.width(),
            height: layer.pixmap.height(),
            values,
            outside,
            _memory: layer.reservation,
        };
        // Nobody else fills it in.
        let _ = mask.values.set(values);
        Ok(())
    }

    /// Begin the cell of a pattern, with as many pixels as it will have on the page.
    pub(super) fn begin_tile(&mut self, size: (f32, f32), matrix: &Matrix) -> Result<()> {
        let matrix = to_skia(matrix).post_concat(self.target.to_pixels);
        let (across, down) = (matrix.sx.hypot(matrix.ky), matrix.kx.hypot(matrix.sy));
        // More than there are on the page would not be seen.
        let most = (self.page_size().0.max(self.page_size().1) as f32).max(1.0) * 2.0;
        let pixels = |length: f32| Some(length.round()).filter(|p| p.is_finite());
        let width = pixels(size.0 * across).unwrap_or(1.0).clamp(1.0, most);
        let height = pixels(size.1 * down).unwrap_or(1.0).clamp(1.0, most);
        let to_pixels = Transform::from_scale(width / size.0, height / size.1);
        let mut target = Target::new(
            (width as u32, height as u32),
            to_pixels,
            (0, 0),
            &self.memory,
        )?;
        target.cell = Some(size);
        self.enter(target)
    }

    pub(super) fn end_tile(&mut self, tile: &Tile) -> Result<()> {
        let cell = self.leave()?;
        let pixels = TilePixels {
            size: cell.cell.unwrap_or((1.0, 1.0)),
            pixmap: cell.pixmap,
            _memory: cell.reservation,
        };
        let _ = tile.pixels.set(pixels);
        Ok(())
    }
}

fn no_mask() -> PdfRenderError {
    PdfRenderError::Parse("Failed to create clip mask".to_string())
}
