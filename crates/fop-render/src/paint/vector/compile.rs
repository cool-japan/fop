//! From the tree of `usvg` to the operations of a [`Scene`]

use super::fonts::Fonts;
use super::gradient::{around, to_linear, Gradient};
use super::limits::{self, MAX_DEPTH};
use super::{concat_all, matrix, number, Filtered, Ink, Line, Note, Op, Scene, Stroke, Tile};
use crate::engine::Conversion;
use crate::paint::{Matrix, IDENTITY};
use fop_context::{Context, StopReason};
use fop_fonts::{FontKey, LoadedFace};
use fop_resources::{ImageError, ImageFormat, ImageId, ImageInfo, Uri};
use fop_types::font_metrics::StandardFont;
use fop_types::{Color, Resource, Result};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use usvg::tiny_skia_path::{Path, PathBuilder, PathSegment};
use usvg::{roxmltree, ImageKind, Node};

/// More shapes in one clip than this are not compared with each other.
const MAX_CLIP_PARTS: usize = 64;

/// How the colours of a mask show how light they are
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tint {
    /// They are colours.
    None,
    /// As gray (SVG 1.1, 14.4), from the light of the colours if it is true
    Luminance(bool),
    /// Only opacity counts.
    White,
}

pub(super) struct Compiler<'a> {
    pub conversion: &'a Conversion,
    pub fonts: &'a Fonts<'a>,
    pub faces: HashMap<FontKey, Option<Arc<LoadedFace>>>,
    /// The fonts for symbols that the one in `faces` does not have
    pub symbols: HashMap<char, Option<Arc<LoadedFace>>>,
    /// Whether letters have to become shapes
    pub needs_outlines: bool,
    pub written: String,
    images: &'a Images<'a>,
    tint: Tint,
    notes: Vec<Note>,
    pub lost_font: Option<StandardFont>,
    has_blend: bool,
    stopped: Option<StopReason>,
}

/// The images in an image
struct Images<'a> {
    conversion: &'a Conversion,
    /// At the place of the image that they are in
    ctx: Context,
    base: Option<Uri>,
    max_depth: u64,
    found: Mutex<Found>,
}

#[derive(Default)]
struct Found {
    /// The images by the place of the bytes that the reader keeps for them
    ids: HashMap<usize, ImageId>,
    /// The work for all images up to now
    spent: u64,
    /// How deep the images around the present one are, one in the other
    depth: u64,
    notes: Vec<Note>,
    stopped: Option<StopReason>,
}

impl Images<'_> {
    fn found(&self) -> std::sync::MutexGuard<'_, Found> {
        self.found.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn stop(&self, reason: StopReason) {
        self.found().stopped.get_or_insert(reason);
    }

    fn note(&self, note: Note) {
        let notes = &mut self.found().notes;
        if !notes.contains(&note) {
            notes.push(note);
        }
    }

    /// Keeps an image, unless it cannot be used, which has been reported.
    fn keep(
        &self,
        image: std::result::Result<ImageId, ImageError>,
        options: &usvg::Options,
        resolvers: &usvg::Resolvers<'_>,
    ) -> Option<ImageKind> {
        let id = match image {
            Ok(id) => id,
            Err(ImageError::Stopped(reason)) => {
                self.stop(reason);
                return None;
            }
            Err(_) => return None,
        };
        let images = self.conversion.services().images;
        let info = images.info(id)?;
        if info.format == ImageFormat::Svg {
            return self.nested(id, options, resolvers);
        }
        // The reader wants to know only the size, and finds it here for all formats.
        let file = Arc::new(size_only(&info));
        self.found().ids.insert(Arc::as_ptr(&file) as usize, id);
        Some(ImageKind::PNG(file))
    }

    fn nested(
        &self,
        id: ImageId,
        options: &usvg::Options,
        resolvers: &usvg::Resolvers<'_>,
    ) -> Option<ImageKind> {
        let services = self.conversion.services();
        let source = services.images.source(id)?;
        let text = std::str::from_utf8(&source).ok()?;
        let (mut spent, depth) = {
            let found = self.found();
            // It is read again each time that an element with it is shown.
            let reading = (source.len() / limits::BYTES) as u64;
            (found.spent.saturating_add(reading), found.depth)
        };
        let problem = parse(text).and_then(|document| {
            let left = self.max_depth.saturating_sub(depth);
            let height = limits::check(&document, left, &mut spent)?;
            let mut notes = limits::problems(&document);
            notes.extend(
                limits::ignored(&document, true)
                    .into_iter()
                    .map(str::to_string),
            );
            Ok((height, notes))
        });
        self.found().spent = spent;
        let error = match problem {
            Ok((height, notes)) => {
                for what in notes {
                    self.note(Note::simplified(what));
                }
                self.found().depth = depth.saturating_add(height + 1);
                let tree = usvg::Tree::from_data_nested(&source, options, resolvers);
                self.found().depth = depth;
                match tree {
                    Ok(tree) => return Some(ImageKind::SVG(tree)),
                    Err(error) => damaged(error),
                }
            }
            Err(reason) => refused(reason),
        };
        if let Err(ImageError::Stopped(reason)) = services.images.refuse::<()>(&self.ctx, id, error)
        {
            self.stop(reason);
        }
        None
    }
}

/// The beginning of a PNG file, which has the size of the image as it is shown
fn size_only(info: &ImageInfo) -> Vec<u8> {
    let (width, height) = if info.orientation.swaps_axes() {
        (info.height, info.width)
    } else {
        (info.width, info.height)
    };
    let mut file = b"\x89PNG\r\n\x1a\n\0\0\0\x0DIHDR".to_vec();
    file.extend(width.to_be_bytes());
    file.extend(height.to_be_bytes());
    file.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
    file
}

fn damaged(reason: impl ToString) -> ImageError {
    ImageError::Damaged {
        format: ImageFormat::Svg,
        reason: reason.to_string(),
    }
}

fn refused(reason: String) -> ImageError {
    ImageError::UnsupportedFeature {
        format: ImageFormat::Svg,
        reason,
    }
}

fn parse(text: &str) -> std::result::Result<roxmltree::Document<'_>, String> {
    limits::check_tags(text)?;
    let options = roxmltree::ParsingOptions {
        // Only entities of the document itself, whose number is limited
        allow_dtd: true,
        nodes_limit: 4 * limits::MAX_ELEMENTS as u32,
        ..roxmltree::ParsingOptions::default()
    };
    roxmltree::Document::parse_with_options(text, options).map_err(|error| error.to_string())
}

/// Reads an image of the store. The inner error is one of the image and has not been
/// reported.
pub(super) fn scene(
    conversion: &Conversion,
    id: ImageId,
) -> Result<std::result::Result<Scene, ImageError>> {
    let services = conversion.services();
    let (Some(source), Some(info)) = (services.images.source(id), services.images.info(id)) else {
        return Ok(Err(ImageError::UnknownId));
    };
    let text = match std::str::from_utf8(&source) {
        Ok(text) => text,
        Err(error) => return Ok(Err(damaged(error))),
    };
    let document = match parse(text) {
        Ok(document) => document,
        Err(reason) => return Ok(Err(damaged(reason))),
    };
    let maximum = services.ctx.limits().maximum(Resource::Depth);
    let max_depth = maximum.unwrap_or(MAX_DEPTH).min(MAX_DEPTH);
    let mut spent = 0;
    let depth = match limits::check(&document, max_depth, &mut spent) {
        Ok(height) => height + 1,
        Err(reason) => return Ok(Err(refused(reason))),
    };
    let place = services.images.place(id);
    let images = Images {
        conversion,
        ctx: place.map_or_else(|| services.ctx.clone(), |place| services.ctx.at(place)),
        base: services.images.base(id),
        max_depth,
        found: Mutex::new(Found {
            spent,
            depth,
            ..Found::default()
        }),
    };
    for what in limits::ignored(&document, false) {
        images.note(Note::simplified(what));
    }
    for what in limits::problems(&document) {
        images.note(Note::simplified(what));
    }
    let fonts = Fonts::new(conversion);
    let tree = read(&document, &images, &fonts);
    drop(document);
    if let Some(reason) = images.found().stopped.take() {
        return Err(reason.into());
    }
    if let Some(error) = fonts.error() {
        return Err(error);
    }
    let tree = match tree {
        Ok(tree) => tree,
        Err(error) => return Ok(Err(damaged(error))),
    };
    let mut compiler = Compiler {
        conversion,
        fonts: &fonts,
        faces: HashMap::new(),
        symbols: HashMap::new(),
        needs_outlines: false,
        written: String::new(),
        images: &images,
        tint: Tint::None,
        notes: std::mem::take(&mut images.found().notes),
        lost_font: None,
        has_blend: false,
        stopped: None,
    };
    let mut ops = Vec::new();
    compiler.group(tree.root(), IDENTITY, &mut ops);
    if let Some(reason) = compiler.stopped {
        return Err(reason.into());
    }
    // Without a viewBox the reader makes the image as large as what is in it.
    let size = match &info.vector {
        Some(vector) if !vector.has_view_box => (vector.width, vector.height),
        _ => {
            let size = tree.size();
            (size.width().into(), size.height().into())
        }
    };
    // Without a box there is nothing, or something that the reader cannot measure.
    let is_inside = tree.root().abs_layer_bounding_box().is_some_and(|drawn| {
        let (right, bottom) = (f64::from(drawn.right()), f64::from(drawn.bottom()));
        let is_in = right <= size.0 * 1.000_01 && bottom <= size.1 * 1.000_01;
        drawn.left() >= -1e-3 && drawn.top() >= -1e-3 && is_in
    });
    Ok(Ok(Scene {
        ops,
        size,
        // The boxes of texts are not those of their glyphs.
        needs_clip: !is_inside || !compiler.written.is_empty(),
        has_blend: compiler.has_blend,
        text: compiler.written,
        number: number(),
        notes: compiler.notes,
        lost_font: compiler.lost_font,
    }))
}

fn read(
    document: &roxmltree::Document<'_>,
    images: &Images<'_>,
    fonts: &Fonts<'_>,
) -> std::result::Result<usvg::Tree, usvg::Error> {
    let services = images.conversion.services();
    let options = usvg::Options {
        font_family: "sans-serif".to_string(),
        max_depth: u32::try_from(images.max_depth).unwrap_or(u32::MAX),
        // The letters are painted at one size for all, so they have to be measured so.
        style_sheet: Some("svg{font-optical-sizing:none}".to_string()),
        ..usvg::Options::default()
    };
    let resolvers = usvg::Resolvers {
        image_href: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, data, options, resolvers| {
                let image = services
                    .images
                    .insert_at(&images.ctx, data[..].into(), None);
                images.keep(image, options, resolvers)
            }),
            resolve_string: Box::new(|href, options, resolvers| {
                let base = images.base.as_ref();
                let image = services.images.load(&images.ctx, base, href);
                images.keep(image, options, resolvers)
            }),
        },
        font: fonts,
    };
    usvg::Tree::from_xmltree(document, &options, &resolvers)
}

/// The luminance of a colour (SVG 1.1, 14.4)
fn luminance(color: Color, is_linear: bool) -> u8 {
    let light = |value: u8| {
        let value = f64::from(value);
        if is_linear {
            to_linear(value)
        } else {
            value
        }
    };
    let sum = 0.2125 * light(color.r) + 0.7154 * light(color.g) + 0.0721 * light(color.b);
    sum.round().clamp(0.0, 255.0) as u8
}

impl Compiler<'_> {
    pub(super) fn note(&mut self, note: Note) {
        if !self.notes.contains(&note) {
            self.notes.push(note);
        }
    }

    fn tinted(&self, color: Color) -> Color {
        match self.tint {
            Tint::None => color,
            Tint::Luminance(is_linear) => {
                let light = luminance(color, is_linear);
                Color {
                    r: light,
                    g: light,
                    b: light,
                    ..color
                }
            }
            Tint::White => Color {
                r: 255,
                g: 255,
                b: 255,
                ..color
            },
        }
    }

    pub(super) fn color(&self, of: usvg::Color, opacity: f64) -> Color {
        self.tinted(Color {
            r: of.red,
            g: of.green,
            b: of.blue,
            a: (opacity * 255.0).round().clamp(0.0, 255.0) as u8,
        })
    }

    fn children(&mut self, group: &usvg::Group, to_scene: Matrix, ops: &mut Vec<Op>) {
        for node in group.children() {
            if self.stopped.is_none() {
                self.stopped = self.conversion.context().checkpoint().err();
            }
            if self.stopped.is_some() {
                return;
            }
            match node {
                Node::Group(group) => self.group(group, to_scene, ops),
                Node::Path(path) => self.path(path, to_scene, ops),
                Node::Image(image) => self.image(image, to_scene, ops),
                Node::Text(text) => {
                    let text = self.text(text, to_scene);
                    ops.extend(text);
                }
            }
        }
    }

    fn group(&mut self, group: &usvg::Group, to_scene: Matrix, ops: &mut Vec<Op>) {
        let to_scene = concat_all([matrix(group.transform()), to_scene]);
        let mut inside = Vec::new();
        self.children(group, to_scene, &mut inside);
        if !group.filters().is_empty() {
            inside = vec![self.filter(group, to_scene, inside)];
        }
        if inside.is_empty() {
            return;
        }
        if let Some(clip) = group.clip_path() {
            inside = self.clip(clip, to_scene, inside);
        }
        let mask = group.mask().map(|mask| self.mask(mask, to_scene));
        let opacity = f64::from(group.opacity().get());
        let blend = group.blend_mode();
        if opacity <= 0.0 {
            return;
        }
        // Only the colours below matter to the modes, so without them it makes no
        // difference whether a group is put together first.
        let is_simple = mask.is_none() && blend == usvg::BlendMode::Normal;
        if is_simple && (opacity >= 1.0 || fade(&mut inside, opacity)) && !group.isolate() {
            ops.append(&mut inside);
            return;
        }
        self.has_blend |= blend != usvg::BlendMode::Normal;
        ops.push(Op::Group {
            opacity,
            blend,
            mask,
            ops: inside,
            number: number(),
        });
    }

    pub(super) fn path(&mut self, path: &usvg::Path, to_scene: Matrix, ops: &mut Vec<Op>) {
        if path.is_visible() {
            let look = (path.fill(), path.stroke(), path.paint_order());
            self.shape(path.data(), look, to_scene, ops);
        }
    }

    /// An outline with its colours, in the order in which they are painted
    pub(super) fn shape(
        &mut self,
        data: &Path,
        (fill, stroke, order): (Option<&usvg::Fill>, Option<&usvg::Stroke>, usvg::PaintOrder),
        to_scene: Matrix,
        ops: &mut Vec<Op>,
    ) {
        let fill = |compiler: &mut Self, ops: &mut Vec<Op>| {
            if let Some(fill) = fill {
                let is_even_odd = fill.rule() == usvg::FillRule::EvenOdd;
                compiler.fill(data, (fill, is_even_odd), to_scene, ops);
            }
        };
        let stroke = |compiler: &mut Self, ops: &mut Vec<Op>| {
            if let Some(stroke) = stroke {
                compiler.stroke(data, stroke, to_scene, ops);
            }
        };
        if order == usvg::PaintOrder::FillAndStroke {
            fill(self, ops);
            stroke(self, ops);
        } else {
            stroke(self, ops);
            fill(self, ops);
        }
    }

    pub(super) fn fill(
        &mut self,
        path: &Path,
        (fill, is_even_odd): (&usvg::Fill, bool),
        to_scene: Matrix,
        ops: &mut Vec<Op>,
    ) {
        let bounds = path.bounds();
        if bounds.width() <= 0.0 || bounds.height() <= 0.0 {
            return;
        }
        self.inked(fill.paint(), fill.opacity().get(), ops, |ink| Op::Fill {
            path: Arc::new(path.clone()),
            is_even_odd,
            ink,
            matrix: to_scene,
        });
    }

    pub(super) fn stroke(
        &mut self,
        path: &Path,
        stroke: &usvg::Stroke,
        to_scene: Matrix,
        ops: &mut Vec<Op>,
    ) {
        let dashes = stroke.dasharray().unwrap_or_default();
        let line = Line {
            width: stroke.width().get().into(),
            cap: stroke.linecap(),
            join: stroke.linejoin(),
            miter_limit: stroke.miterlimit().get().into(),
            dashes: dashes.iter().copied().map(f64::from).collect(),
            offset: stroke.dashoffset().into(),
        };
        self.inked(stroke.paint(), stroke.opacity().get(), ops, |ink| {
            Op::Stroke {
                path: Arc::new(path.clone()),
                stroke: Stroke { ink, line },
                matrix: to_scene,
            }
        });
    }

    fn inked(
        &mut self,
        paint: &usvg::Paint,
        opacity: f32,
        ops: &mut Vec<Op>,
        op: impl FnOnce(Ink) -> Op,
    ) {
        let opacity = f64::from(opacity);
        if opacity <= 0.0 {
            return;
        }
        let stops = match paint {
            usvg::Paint::Color(of) => {
                let color = self.color(*of, opacity);
                if !color.is_transparent() {
                    ops.push(op(Ink::Color(color)));
                }
                return;
            }
            usvg::Paint::LinearGradient(gradient) => gradient.stops(),
            usvg::Paint::RadialGradient(gradient) => gradient.stops(),
            usvg::Paint::Pattern(pattern) => {
                let rect = pattern.rect();
                let mut inside = Vec::new();
                self.group(pattern.root(), IDENTITY, &mut inside);
                if inside.is_empty() {
                    return;
                }
                let corner = [1.0, 0.0, 0.0, 1.0, rect.x().into(), rect.y().into()];
                let tile = Tile {
                    ops: inside,
                    size: (rect.width().into(), rect.height().into()),
                    matrix: concat_all([corner, matrix(pattern.transform())]),
                    number: number(),
                };
                let filled = op(Ink::Tile(Arc::new(tile)));
                ops.push(if opacity < 1.0 {
                    Op::Group {
                        opacity,
                        blend: usvg::BlendMode::Normal,
                        mask: None,
                        ops: vec![filled],
                        number: number(),
                    }
                } else {
                    filled
                });
                return;
            }
        };
        match Gradient::new(paint, opacity) {
            Some(gradient) => {
                let gradient = gradient.map(|color| self.tinted(color));
                ops.push(op(Ink::Gradient(Arc::new(gradient))));
            }
            // SVG 1.1, 13.2.2 and 13.2.3: the last colour
            None => {
                if let Some(last) = stops.last() {
                    let alpha = opacity * f64::from(last.opacity().get());
                    ops.push(op(Ink::Color(self.color(last.color(), alpha))));
                }
            }
        }
    }

    fn image(&mut self, image: &usvg::Image, to_scene: Matrix, ops: &mut Vec<Op>) {
        if !image.is_visible() {
            return;
        }
        let size = image.size();
        let file = match image.kind() {
            ImageKind::SVG(tree) => {
                let mut inside = Vec::new();
                self.group(tree.root(), to_scene, &mut inside);
                let edges = usvg::Rect::from_xywh(0.0, 0.0, size.width(), size.height());
                if let Some(edges) = edges.filter(|_| !inside.is_empty()) {
                    ops.push(Op::Clip {
                        path: Arc::new(PathBuilder::from_rect(edges)),
                        is_even_odd: false,
                        matrix: to_scene,
                        ops: inside,
                    });
                }
                return;
            }
            ImageKind::PNG(file)
            | ImageKind::JPEG(file)
            | ImageKind::GIF(file)
            | ImageKind::WEBP(file) => file,
        };
        // Others are pictures of letters, which are painted with their font.
        let known = self
            .images
            .found()
            .ids
            .get(&(Arc::as_ptr(file) as usize))
            .copied();
        let Some(id) = known else {
            return;
        };
        if self.tint == Tint::White {
            self.note(Note::simplified(
                "in a mask that shows by opacity, pictures in an SVG image count by their colours",
            ));
        }
        let scale = [
            size.width().into(),
            0.0,
            0.0,
            size.height().into(),
            0.0,
            0.0,
        ];
        ops.push(Op::Image {
            id,
            matrix: concat_all([scale, to_scene]),
        });
    }

    fn filter(&mut self, group: &usvg::Group, to_scene: Matrix, inside: Vec<Op>) -> Op {
        let mut images = Vec::new();
        for filter in group.filters() {
            for node in filter.nodes() {
                if let usvg::filtra_types::Primitive::Image(root) = &node.primitive {
                    let mut ops = Vec::new();
                    self.group(root, IDENTITY, &mut ops);
                    images.push(ops);
                }
            }
        }
        Op::Filter {
            filtered: Box::new(Filtered {
                filters: group.filters().to_vec(),
                ops: inside,
                images,
                number: number(),
            }),
            matrix: to_scene,
        }
    }

    fn with_tint<T>(&mut self, tint: Tint, work: impl FnOnce(&mut Self) -> T) -> T {
        let before = std::mem::replace(&mut self.tint, tint);
        let result = work(self);
        self.tint = before;
        result
    }

    /// What a mask consists of. It hides everything where nothing is painted.
    fn mask(&mut self, mask: &usvg::Mask, to_scene: Matrix) -> Vec<Op> {
        let tint = match mask.kind() {
            usvg::MaskType::Luminance => {
                Tint::Luminance(mask.color_interpolation() == usvg::ColorInterpolation::LinearRGB)
            }
            usvg::MaskType::Alpha => Tint::White,
        };
        let content = self.with_tint(tint, |compiler| {
            // What is written in a mask is no text to read.
            let written = compiler.written.len();
            let mut content = Vec::new();
            compiler.group(mask.root(), to_scene, &mut content);
            compiler.written.truncate(written);
            content
        });
        if content.is_empty() {
            return content;
        }
        let edges = PathBuilder::from_rect(mask.rect().to_rect());
        let content = vec![Op::Clip {
            path: Arc::new(edges),
            is_even_odd: false,
            matrix: to_scene,
            ops: content,
        }];
        match mask.mask() {
            None => content,
            Some(outer) => {
                let outer = self.mask(outer, to_scene);
                vec![Op::Group {
                    opacity: 1.0,
                    blend: usvg::BlendMode::Normal,
                    mask: Some(outer),
                    ops: content,
                    number: number(),
                }]
            }
        }
    }

    fn clip(&mut self, clip: &usvg::ClipPath, to_scene: Matrix, inside: Vec<Op>) -> Vec<Op> {
        let inside = match clip.clip_path() {
            Some(outer) => self.clip(outer, to_scene, inside),
            None => inside,
        };
        if inside.is_empty() {
            return inside;
        }
        let to_scene = concat_all([matrix(clip.transform()), to_scene]);
        // Everything in it counts alike, so it is a mask of white shapes.
        let was_outlines = std::mem::replace(&mut self.needs_outlines, true);
        let content = self.with_tint(Tint::White, |compiler| {
            let written = compiler.written.len();
            let mut content = Vec::new();
            compiler.group(clip.root(), to_scene, &mut content);
            compiler.written.truncate(written);
            content
        });
        self.needs_outlines = was_outlines;
        if content.is_empty() {
            return Vec::new();
        }
        match one_path(&content) {
            Some((path, is_even_odd, matrix)) => vec![Op::Clip {
                path,
                is_even_odd,
                matrix,
                ops: inside,
            }],
            None => vec![Op::Group {
                opacity: 1.0,
                blend: usvg::BlendMode::Normal,
                mask: Some(content),
                ops: inside,
                number: number(),
            }],
        }
    }
}

/// Makes a single shape more transparent. Returns whether this is the same as to do that
/// with the group.
fn fade(ops: &mut [Op], opacity: f64) -> bool {
    let [op] = ops else {
        return false;
    };
    let (Op::Fill { ink, .. }
    | Op::Stroke {
        stroke: Stroke { ink, .. },
        ..
    }) = op
    else {
        return false;
    };
    let less = |color: Color| Color {
        a: (f64::from(color.a) * opacity).round() as u8,
        ..color
    };
    match ink {
        Ink::Color(color) => *color = less(*color),
        Ink::Gradient(gradient) => *gradient = Arc::new(gradient.map(less)),
        Ink::Tile(_) => return false,
    }
    true
}

/// The shapes of a clip as one path, if that covers the same
fn one_path(content: &[Op]) -> Option<(Arc<Path>, bool, Matrix)> {
    let shape = |op: &Op| match op {
        Op::Fill {
            path,
            is_even_odd,
            matrix,
            ..
        } => Some((Arc::clone(path), *is_even_odd, *matrix)),
        _ => None,
    };
    if let [one] = content {
        return shape(one);
    }
    if content.len() > MAX_CLIP_PARTS {
        return None;
    }
    let shapes: Vec<_> = content.iter().map(shape).collect::<Option<_>>()?;
    let mut paths = Vec::with_capacity(shapes.len());
    for (path, is_even_odd, matrix) in &shapes {
        let [a, b, c, d, e, f] = matrix.map(|part| part as f32);
        let to_scene = usvg::Transform::from_row(a, b, c, d, e, f);
        paths.push(((**path).clone().transform(to_scene)?, *is_even_odd));
    }
    let is_apart = |a: &Path, b: &Path| {
        let (a, b) = (a.bounds(), b.bounds());
        a.right() <= b.left()
            || b.right() <= a.left()
            || a.bottom() <= b.top()
            || b.bottom() <= a.top()
    };
    let pairs = || {
        paths
            .iter()
            .enumerate()
            .flat_map(|(n, a)| paths[..n].iter().map(move |b| (a, b)))
    };
    let is_even_odd = paths[0].1;
    let are_apart = pairs().all(|(a, b)| a.1 == b.1 && is_apart(&a.0, &b.0));
    // Convex shapes that turn the same way add up by the rule "nonzero".
    let turns = || paths.iter().map(|(path, _)| turn_of(path));
    let are_convex = turns().all(|turn| turn.is_some()) && {
        let first = turns().next().flatten();
        turns().all(|turn| turn == first)
    };
    if !are_apart && !are_convex {
        return None;
    }
    let mut all = PathBuilder::new();
    for (path, _) in &paths {
        all.push_path(path);
    }
    Some((Arc::new(all.finish()?), is_even_odd && are_apart, IDENTITY))
}

/// Whether a path with a single convex outline turns to the left. `None` for all others.
fn turn_of(path: &Path) -> Option<bool> {
    let mut points: Vec<(f64, f64)> = Vec::new();
    let mut outlines = 0;
    for segment in path.segments() {
        let new = match segment {
            PathSegment::MoveTo(p) => {
                outlines += 1;
                vec![p]
            }
            PathSegment::LineTo(p) => vec![p],
            PathSegment::QuadTo(a, p) => vec![a, p],
            PathSegment::CubicTo(a, b, p) => vec![a, b, p],
            PathSegment::Close => Vec::new(),
        };
        points.extend(new.iter().map(|p| (f64::from(p.x), f64::from(p.y))));
    }
    points.dedup();
    if points.len() > 1 && points.first() == points.last() {
        points.pop();
    }
    if outlines != 1 || points.len() < 3 {
        return None;
    }
    let size = around(points.iter().copied(), 0.0).map_or(0.0, |of| of.width.max(of.height));
    let least = size * size * 1e-7;
    let count = points.len();
    let (mut turns, mut angle) = (Vec::with_capacity(count), 0.0);
    for number in 0..count {
        let [a, b, c] = [0, 1, 2].map(|next| points[(number + next) % count]);
        let (ux, uy) = (b.0 - a.0, b.1 - a.1);
        let (vx, vy) = (c.0 - b.0, c.1 - b.1);
        let cross = ux * vy - uy * vx;
        angle += cross.atan2(ux * vx + uy * vy);
        if cross.abs() > least {
            turns.push(cross < 0.0);
        }
    }
    let first = *turns.first()?;
    let is_once = (angle.abs() - std::f64::consts::TAU).abs() < 0.1;
    (is_once && turns.iter().all(|turn| *turn == first)).then_some(first)
}
