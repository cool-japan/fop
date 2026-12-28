//! Glyphs that are painted in several colours, from the table `COLR`.

use super::canvas::Area;
use super::hsl;
use super::MAX_PIXELS;
use fop_context::Context;
use fop_types::{FopError, Result};
use read_fonts::model::glyph::color::{
    Brush, ColorGlyph, ColorStop, CompositeMode, Extend, PaintSink,
};
use read_fonts::model::glyph::outline::{DrawMemory, DrawOptions, PathElement};
use read_fonts::model::Font;
use read_fonts::types::{BoundingBox, GlyphId, Matrix, Point};
use tiny_skia::{
    BlendMode, Color, FillRule, FilterQuality, GradientStop, LinearGradient, Mask, Paint, Path,
    PathBuilder, Pattern, Pixmap, RadialGradient, Rect, Shader, SpreadMode, SweepGradient,
    Transform,
};

/// Most pixels of all layers of a glyph together
pub(super) const MAX_LAYER_PIXELS: u64 = 2 * MAX_PIXELS;

/// This number stands for the colour of the text.
const TEXT_COLOR: u16 = 0xFFFF;

/// Sweep gradients over a smaller angle, in degrees, are an edge.
const NARROWEST: f32 = 0.01;

/// Accepts everything, to find out whether a glyph can be painted
pub(super) struct Nothing;

impl PaintSink for Nothing {
    fn push_transform(&mut self, _: Matrix<f32>) {}
    fn pop_transform(&mut self) {}
    fn push_clip_glyph(&mut self, _: GlyphId) {}
    fn push_clip_box(&mut self, _: BoundingBox<f32>) {}
    fn pop_clip(&mut self) {}
    fn fill(&mut self, _: Brush<'_>) {}
    fn push_layer(&mut self, _: CompositeMode) {}
}

/// The part of the page with a glyph. `to_pixels` maps font units to the page.
///
/// # Errors
///
/// Fails if the job is stopped, or if the layers of the glyph need too much memory.
pub(super) fn painted(
    glyph: &ColorGlyph<'_>,
    font: &Font,
    (area, to_pixels): (Area, Transform),
    text_color: Color,
    (context, maximum): (&Context, u64),
) -> Result<Pixmap> {
    let size = (area.width(), area.height());
    let pixmap = Pixmap::new(size.0, size.1).ok_or_else(|| too_large(1, size))?;
    let colors = font.palettes().get(0);
    let colors = colors.map_or(&[][..], |palette| palette.colors());
    let to_area = to_pixels.post_translate(-(area.left as f32), -(area.top as f32));
    let mut painter = Layers {
        font,
        colors: colors
            .iter()
            .map(|c| Color::from_rgba8(c.red, c.green, c.blue, c.alpha))
            .collect(),
        text_color,
        context,
        error: None,
        size,
        layers: vec![(pixmap, CompositeMode::SrcOver)],
        transforms: vec![to_area],
        clips: Vec::new(),
        mask: None,
        maximum,
    };
    // A glyph with a mistake is painted as far as the font can be read; it was tried
    // before with the painter above.
    let result = glyph.paint(&mut painter);
    if let Some(error) = painter.error {
        return Err(error);
    }
    if let Err(error) = result {
        log::debug!("glyph {} is incomplete: {error}", glyph.glyph());
    }
    let result = painter.layers.into_iter().next();
    result
        .map(|(pixmap, _)| pixmap)
        .ok_or_else(|| too_large(1, size))
}

fn too_large(layers: usize, (width, height): (u32, u32)) -> FopError {
    FopError::Generic(format!(
        "a coloured glyph of {width} x {height} pixels needs too much memory for {layers} layers"
    ))
}

/// A colour and its place on the colour line
type Stop = (f32, Color);

struct Layers<'a> {
    font: &'a Font,
    colors: Vec<Color>,
    text_color: Color,
    context: &'a Context,
    /// Why the glyph cannot be finished. Nothing is painted after it.
    error: Option<FopError>,
    /// Pixels of each layer
    size: (u32, u32),
    /// The first one is the result.
    layers: Vec<(Pixmap, CompositeMode)>,
    /// To pixels; the last one is in use.
    transforms: Vec<Transform>,
    /// In pixels. `None` hides everything.
    clips: Vec<Option<Path>>,
    /// What the first clips have in common, with their number
    mask: Option<(usize, Mask)>,
    /// Most pixels of all layers together
    maximum: u64,
}

impl Layers<'_> {
    fn transform(&self) -> Transform {
        self.transforms.last().copied().unwrap_or_default()
    }

    /// Whether to go on. The number of operations of a glyph is limited by the font
    /// library, but each of them can fill the page.
    fn goes_on(&mut self) -> bool {
        if self.error.is_none() {
            self.error = self.context.checkpoint().err().map(FopError::from);
        }
        self.error.is_none()
    }

    fn color(&self, index: u16, alpha: f32) -> Color {
        let color = if index == TEXT_COLOR {
            Some(self.text_color)
        } else {
            self.colors.get(usize::from(index)).copied()
        };
        let mut color = color.unwrap_or(Color::TRANSPARENT);
        color.apply_opacity(alpha.clamp(0.0, 1.0));
        color
    }

    fn stops(&self, stops: &[ColorStop]) -> Vec<Stop> {
        let stops = stops.iter();
        stops
            .map(|stop| (stop.offset, self.color(stop.palette_index, stop.alpha)))
            .collect()
    }

    /// `None` if the brush paints nothing
    fn shader(&self, brush: &Brush<'_>) -> Option<Shader<'static>> {
        let transform = self.transform();
        match *brush {
            Brush::Solid {
                palette_index,
                alpha,
            } => Some(Shader::SolidColor(self.color(palette_index, alpha))),
            Brush::LinearGradient {
                p0,
                p1,
                color_stops,
                extend,
            } => {
                let stops = gradient(&self.stops(color_stops));
                LinearGradient::new(point(p0), point(p1), stops, spread(extend), transform)
            }
            Brush::RadialGradient {
                c0,
                r0,
                c1,
                r1,
                color_stops,
                extend,
            } => {
                let stops = self.stops(color_stops);
                let circles = [(c0, r0), (c1, r1)];
                radial(circles, &stops, spread(extend), transform)
            }
            Brush::SweepGradient {
                c0,
                start_angle,
                end_angle,
                color_stops,
                extend,
            } => {
                let stops = self.stops(color_stops);
                sweep(
                    c0,
                    (start_angle, end_angle),
                    &stops,
                    spread(extend),
                    transform,
                )
            }
        }
    }

    /// Makes the mask of the first `count` clips. There is none if they hide nothing of
    /// `bounds`.
    fn make_mask(&mut self, count: usize, bounds: Rect) -> bool {
        let clips = self.clips.get(..count).unwrap_or_default();
        if clips
            .iter()
            .all(|clip| is_box_around(clip.as_ref(), bounds))
        {
            return false;
        }
        // Only one mask is kept, as each can have the size of the page.
        let mut ready = self.mask.take().filter(|(number, _)| *number <= count);
        for (number, clip) in clips.iter().enumerate() {
            let (rule, identity) = (FillRule::Winding, Transform::identity());
            match (&mut ready, clip) {
                (Some((done, _)), _) if *done > number => continue,
                (Some((_, mask)), Some(path)) => mask.intersect_path(path, rule, true, identity),
                (Some((_, mask)), None) => mask.clear(),
                (None, clip) => {
                    let mut mask = Mask::new(self.size.0, self.size.1);
                    if mask.is_none() {
                        self.error = Some(too_large(self.layers.len() + 1, self.size));
                    }
                    if let (Some(mask), Some(path)) = (&mut mask, clip) {
                        mask.fill_path(path, rule, true, identity);
                    }
                    ready = mask.map(|mask| (0, mask));
                }
            }
            if let Some((done, _)) = &mut ready {
                *done = number + 1;
            }
        }
        self.mask = ready;
        true
    }

    fn whole(&self) -> Option<Rect> {
        Rect::from_xywh(0.0, 0.0, self.size.0 as f32, self.size.1 as f32)
    }
}

impl PaintSink for Layers<'_> {
    fn push_transform(&mut self, m: Matrix<f32>) {
        let own = Transform::from_row(m.xx, m.yx, m.xy, m.yy, m.dx, m.dy);
        self.transforms.push(self.transform().pre_concat(own));
    }

    fn pop_transform(&mut self) {
        self.transforms.pop();
    }

    fn push_clip_glyph(&mut self, glyph: GlyphId) {
        let path = outline(self.font, glyph).and_then(|path| path.transform(self.transform()));
        self.clips.push(path);
    }

    fn push_clip_box(&mut self, b: BoundingBox<f32>) {
        let edges = Rect::from_ltrb(b.x_min, b.y_min, b.x_max, b.y_max);
        let path = edges.map(PathBuilder::from_rect);
        let path = path.and_then(|path| path.transform(self.transform()));
        self.clips.push(path);
    }

    fn pop_clip(&mut self) {
        self.clips.pop();
        let left = self.clips.len();
        self.mask = self.mask.take().filter(|(number, _)| *number <= left);
    }

    fn fill(&mut self, brush: Brush<'_>) {
        if !self.goes_on() {
            return;
        }
        let Some(shader) = self.shader(&brush) else {
            return;
        };
        let path = match self.clips.last() {
            Some(clip) => clip.clone(),
            None => self.whole().map(PathBuilder::from_rect),
        };
        let Some(path) = path else {
            return;
        };
        let bounds = path.bounds();
        // The painter warns about paths without any area.
        if bounds.width() < 0.001 || bounds.height() < 0.001 {
            return;
        }
        let paint = Paint {
            shader,
            ..Paint::default()
        };
        let is_masked = self.make_mask(self.clips.len().saturating_sub(1), bounds);
        let mask = self
            .mask
            .as_ref()
            .filter(|_| is_masked)
            .map(|(_, mask)| mask);
        if let (Some((pixmap, _)), None) = (self.layers.last_mut(), &self.error) {
            let identity = Transform::identity();
            pixmap.fill_path(&path, &paint, FillRule::Winding, identity, mask);
        }
    }

    fn push_layer(&mut self, mode: CompositeMode) {
        // After an error the calls of `pop_layer` do not matter any more.
        if !self.goes_on() {
            return;
        }
        let ((width, height), count) = (self.size, self.layers.len() + 1);
        let pixels = u64::from(width) * u64::from(height) * count as u64;
        let layer = (pixels <= self.maximum).then(|| Pixmap::new(width, height));
        match layer.flatten() {
            Some(layer) => self.layers.push((layer, mode)),
            None => self.error = Some(too_large(count, self.size)),
        }
    }

    fn pop_layer(&mut self) {
        if self.layers.len() < 2 || !self.goes_on() {
            return;
        }
        let (Some((layer, mode)), Some(whole)) = (self.layers.pop(), self.whole()) else {
            return;
        };
        let is_masked = self.make_mask(self.clips.len(), whole);
        let mask = self
            .mask
            .as_ref()
            .filter(|_| is_masked)
            .map(|(_, mask)| mask);
        let (Some((pixmap, _)), None) = (self.layers.last_mut(), &self.error) else {
            return;
        };
        let blend_mode = match blend(mode) {
            Blend::Simple(mode) => mode,
            Blend::Hsl(mode) => return hsl::compose(&layer, mode, mask, pixmap),
        };
        let identity = Transform::identity();
        let paint = Paint {
            shader: Pattern::new(
                layer.as_ref(),
                SpreadMode::Pad,
                FilterQuality::Nearest,
                1.0,
                identity,
            ),
            blend_mode,
            anti_alias: false,
            ..Paint::default()
        };
        pixmap.fill_rect(whole, &paint, identity, mask);
    }
}

/// The outline of a glyph in font units
fn outline(font: &Font, glyph: GlyphId) -> Option<Path> {
    let glyph = font.outline_glyphs().get(glyph)?;
    let mut elements: Vec<PathElement> = Vec::new();
    let drawn = glyph.draw(&DrawOptions::new(), DrawMemory::Scratch, &mut elements);
    drawn.ok()?;
    let mut path = PathBuilder::new();
    for element in elements {
        match element {
            PathElement::MoveTo { x, y } => path.move_to(x, y),
            PathElement::LineTo { x, y } => path.line_to(x, y),
            PathElement::QuadTo { cx0, cy0, x, y } => path.quad_to(cx0, cy0, x, y),
            PathElement::CurveTo {
                cx0,
                cy0,
                cx1,
                cy1,
                x,
                y,
            } => path.cubic_to(cx0, cy0, cx1, cy1, x, y),
            PathElement::Close => path.close(),
        }
    }
    path.finish()
}

fn point(p: Point<f32>) -> tiny_skia::Point {
    tiny_skia::Point::from_xy(p.x, p.y)
}

fn spread(extend: Extend) -> SpreadMode {
    match extend {
        Extend::Repeat => SpreadMode::Repeat,
        Extend::Reflect => SpreadMode::Reflect,
        // The specification wants this for unknown values, too.
        _ => SpreadMode::Pad,
    }
}

fn gradient(stops: &[Stop]) -> Vec<GradientStop> {
    let stops = stops.iter();
    stops
        .map(|&(place, color)| GradientStop::new(place, color))
        .collect()
}

fn is_box_around(path: Option<&Path>, bounds: Rect) -> bool {
    let Some(path) = path else {
        return false;
    };
    let (edges, points) = (path.bounds(), path.points());
    // A rectangle along the axes has its points on two edges each, and one with an area
    // has a point in each corner.
    let is_corner = |p: &tiny_skia::Point| {
        (p.x == edges.left() || p.x == edges.right())
            && (p.y == edges.top() || p.y == edges.bottom())
    };
    points.len() == 4
        && points.iter().all(is_corner)
        && points[0] != points[2]
        && points[1] != points[3]
        && edges.left() <= bounds.left()
        && edges.top() <= bounds.top()
        && edges.right() >= bounds.right()
        && edges.bottom() >= bounds.bottom()
}

/// A gradient around a point, with angles in degrees clockwise as the font shows it. The
/// first one is not above the second one.
fn sweep(
    center: Point<f32>,
    (start, end): (f32, f32),
    stops: &[Stop],
    mode: SpreadMode,
    transform: Transform,
) -> Option<Shader<'static>> {
    // The angles of the painter are clockwise for y downwards.
    let transform = transform.pre_scale(1.0, -1.0);
    let center = tiny_skia::Point::from_xy(center.x, -center.y);
    if end - start < NARROWEST && mode == SpreadMode::Pad {
        // All colours are at one angle: the first one is before it, and the last one behind.
        let (first, last) = (stops.first()?.1, stops.last()?.1);
        let place = start / 360.0;
        if place <= 0.0 || place >= 1.0 {
            let color = if place <= 0.0 { last } else { first };
            return Some(Shader::SolidColor(color));
        }
        let stops = [(0.0, first), (place, first), (place, last), (1.0, last)];
        return SweepGradient::new(center, 0.0, 360.0, gradient(&stops), mode, transform);
    }
    // The painter (tiny-skia 0.12) takes a gradient that begins at 0 for a full circle.
    let start = if start == 0.0 { -0.001 } else { start };
    SweepGradient::new(center, start, end, gradient(stops), mode, transform)
}

/// A gradient between two circles with its stops from 0 to 1. A radius can be negative;
/// what the colour line has at such radii is not painted.
fn radial(
    [(c0, r0), (c1, r1)]: [(Point<f32>, f32); 2],
    stops: &[Stop],
    mode: SpreadMode,
    transform: Transform,
) -> Option<Shader<'static>> {
    let circle = |t: f32| {
        let mix = |a: f32, b: f32| a + (b - a) * t;
        let center = tiny_skia::Point::from_xy(mix(c0.x, c1.x), mix(c0.y, c1.y));
        (center, mix(r0, r1).max(0.0))
    };
    // The painter knows no negative radii, so another part of the same cone is given.
    let (mut from, mut to) = (0.0, 1.0);
    let mut stops = stops.to_vec();
    if r0 < 0.0 || r1 < 0.0 {
        if r0 == r1 {
            return None;
        }
        // The place with the radius zero
        let zero = r0 / (r0 - r1);
        let grows = r1 > r0;
        match mode {
            // Beyond the ends are their colours only.
            SpreadMode::Pad if r0 < 0.0 && r1 < 0.0 => {
                let last = if grows { stops.last() } else { stops.first() };
                let color = last?.1;
                stops = vec![(0.0, color), (1.0, color)];
                (from, to) = if grows {
                    (zero, zero + 1.0)
                } else {
                    (zero - 1.0, zero)
                };
            }
            SpreadMode::Pad => {
                (from, to) = if grows { (zero, 1.0) } else { (0.0, zero) };
                stops = part_of(&stops, from, to)?;
            }
            // The colours come again after one or two lengths of the line.
            _ => {
                let period = if mode == SpreadMode::Repeat { 1.0 } else { 2.0 };
                let shift = if grows {
                    (zero / period).ceil() * period
                } else {
                    ((zero - 1.0) / period).floor() * period
                };
                (from, to) = (shift, shift + 1.0);
            }
        }
    }
    let ((start, r0), (end, r1)) = (circle(from), circle(to));
    RadialGradient::new(start, r0, end, r1, gradient(&stops), mode, transform)
}

/// The colour line between two places, as one from 0 to 1
fn part_of(stops: &[Stop], from: f32, to: f32) -> Option<Vec<Stop>> {
    let first = stops.first()?;
    let at = |place: f32| {
        let after = stops.iter().position(|stop| stop.0 > place);
        let Some(after) = after else {
            return stops.last().map_or(first.1, |stop| stop.1);
        };
        let (Some(a), Some(b)) = (after.checked_sub(1).map(|i| stops[i]), stops.get(after)) else {
            return first.1;
        };
        let t = (place - a.0) / (b.0 - a.0);
        let mix = |a: f32, b: f32| (a + (b - a) * t).clamp(0.0, 1.0);
        let (a, b) = (a.1, b.1);
        Color::from_rgba(
            mix(a.red(), b.red()),
            mix(a.green(), b.green()),
            mix(a.blue(), b.blue()),
            mix(a.alpha(), b.alpha()),
        )
        .unwrap_or(first.1)
    };
    let inside = stops.iter().filter(|stop| from < stop.0 && stop.0 < to);
    let inside = inside.map(|&(place, color)| ((place - from) / (to - from), color));
    let ends = ((0.0, at(from)), (1.0, at(to)));
    Some([ends.0].into_iter().chain(inside).chain([ends.1]).collect())
}

enum Blend {
    Simple(BlendMode),
    Hsl(hsl::Mode),
}

fn blend(mode: CompositeMode) -> Blend {
    let mode = match mode {
        CompositeMode::Clear => BlendMode::Clear,
        CompositeMode::Src => BlendMode::Source,
        CompositeMode::Dest => BlendMode::Destination,
        CompositeMode::DestOver => BlendMode::DestinationOver,
        CompositeMode::SrcIn => BlendMode::SourceIn,
        CompositeMode::DestIn => BlendMode::DestinationIn,
        CompositeMode::SrcOut => BlendMode::SourceOut,
        CompositeMode::DestOut => BlendMode::DestinationOut,
        CompositeMode::SrcAtop => BlendMode::SourceAtop,
        CompositeMode::DestAtop => BlendMode::DestinationAtop,
        CompositeMode::Xor => BlendMode::Xor,
        CompositeMode::Plus => BlendMode::Plus,
        CompositeMode::Screen => BlendMode::Screen,
        CompositeMode::Overlay => BlendMode::Overlay,
        CompositeMode::Darken => BlendMode::Darken,
        CompositeMode::Lighten => BlendMode::Lighten,
        CompositeMode::ColorDodge => BlendMode::ColorDodge,
        CompositeMode::ColorBurn => BlendMode::ColorBurn,
        CompositeMode::HardLight => BlendMode::HardLight,
        CompositeMode::SoftLight => BlendMode::SoftLight,
        CompositeMode::Difference => BlendMode::Difference,
        CompositeMode::Exclusion => BlendMode::Exclusion,
        CompositeMode::Multiply => BlendMode::Multiply,
        CompositeMode::HslHue => return Blend::Hsl(hsl::Mode::Hue),
        CompositeMode::HslSaturation => return Blend::Hsl(hsl::Mode::Saturation),
        CompositeMode::HslColor => return Blend::Hsl(hsl::Mode::Color),
        CompositeMode::HslLuminosity => return Blend::Hsl(hsl::Mode::Luminosity),
        _ => BlendMode::SourceOver,
    };
    Blend::Simple(mode)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The colour at a distance from the common centre of two circles. The line goes from
    /// black to red, so red tells the place on it.
    fn at((r0, r1): (f32, f32), mode: SpreadMode, distance: u32) -> Option<f32> {
        let center = Point::new(200.0, 0.0);
        let stops = [
            (0.0, Color::BLACK),
            (1.0, Color::from_rgba8(255, 0, 0, 255)),
        ];
        let circles = [(center, r0), (center, r1)];
        let shader = radial(circles, &stops, mode, Transform::identity())?;
        let mut pixmap = Pixmap::new(400, 1)?;
        let paint = Paint {
            shader,
            ..Paint::default()
        };
        let whole = Rect::from_xywh(0.0, 0.0, 400.0, 1.0)?;
        pixmap.fill_rect(whole, &paint, Transform::identity(), None);
        let pixel = pixmap.pixel(200 + distance, 0)?;
        (pixel.alpha() == 255).then(|| f32::from(pixel.red()) / 255.0)
    }

    /// The radius at the place t is r0 + (r1 - r0) t, and only positive ones are painted.
    #[test]
    fn negative_radii_cut_the_colour_line() {
        use SpreadMode::{Pad, Reflect, Repeat};
        for (radii, mode, distance, expected) in [
            // t = (distance + 100) / 200
            ((-100.0, 100.0), Pad, 50, 0.75),
            ((-100.0, 100.0), Pad, 150, 1.0),
            ((-100.0, 100.0), Repeat, 50, 0.75),
            ((-100.0, 100.0), Repeat, 150, 0.25),
            ((-100.0, 100.0), Reflect, 150, 0.75),
            // t = (100 - distance) / 200
            ((100.0, -100.0), Pad, 50, 0.25),
            ((100.0, -100.0), Pad, 150, 0.0),
            ((100.0, -100.0), Repeat, 150, 0.75),
            ((100.0, -100.0), Reflect, 150, 0.25),
            // t = 2 + distance / 100, and only the end of the line is left
            ((-200.0, -100.0), Pad, 50, 1.0),
            ((-200.0, -100.0), Repeat, 50, 0.5),
            // t = -1 - distance / 100
            ((-100.0, -200.0), Pad, 50, 0.0),
            ((-100.0, -200.0), Repeat, 25, 0.75),
            ((-100.0, -200.0), Reflect, 25, 0.75),
        ] {
            let found = at(radii, mode, distance).expect("test: a colour");
            let name = format!("{radii:?}, {mode:?}, {distance}");
            assert!((found - expected).abs() < 0.015, "{name}: {found}");
        }
        assert_eq!(at((-5.0, -5.0), Pad, 50), None);
    }

    #[test]
    fn parts_of_a_colour_line_have_its_colours() {
        let gray = |value| Color::from_rgba(value, value, value, 1.0).expect("test: color");
        let stops = [(0.0, gray(0.0)), (0.5, gray(1.0)), (1.0, gray(0.0))];
        let part = part_of(&stops, 0.25, 0.75).expect("test: stops");
        let part: Vec<(f32, f32)> = part.iter().map(|stop| (stop.0, stop.1.red())).collect();
        assert_eq!(part, [(0.0, 0.5), (0.5, 1.0), (1.0, 0.5)]);
        assert_eq!(part_of(&[], 0.0, 1.0), None);
    }
}
