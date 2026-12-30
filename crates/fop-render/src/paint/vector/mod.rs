//! SVG images as shapes
//!
//! `usvg` reads an image and resolves its styles and references; [`compile`] makes a
//! [`Scene`] of what it finds, which is the same for all formats and stays for each use of
//! the image; and [`replay`] gives that to a [`Painter`]. What a format cannot show as
//! shapes becomes pixels there, only where it is.

mod compile;
mod fonts;
mod gradient;
mod letters;
mod limits;
mod lines;
#[cfg_attr(feature = "raster", path = "pixels.rs")]
#[cfg_attr(not(feature = "raster"), path = "no_pixels.rs")]
mod pixels;
mod replay;
#[cfg(test)]
mod tests;

pub(crate) use gradient::{Course, Gradient, Spread};
pub(crate) use replay::{Abilities, Brush, Group, Line, TileUse};

use super::{concat, font_missing, Frame, Matrix, Painter, Tiles, IDENTITY};
use crate::engine::Conversion;
use fonts::Letters;
use fop_context::{Event, EventId, Severity};
use fop_resources::{ImageError, ImageFormat, ImageId};
use fop_types::font_metrics::StandardFont;
use fop_types::{Color, Location, Result};
use pixels::{Pixels, Request};
use replay::Replay;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use usvg::tiny_skia_path::Path;

/// A part of an SVG image that is shown in another way than it should be, or not at all
pub(crate) const SVG_SIMPLIFIED: EventId = EventId::new("render.svg-simplified");

/// A part of an SVG image that is made of pixels
pub(crate) const SVG_AS_PIXELS: EventId = EventId::new("render.svg-as-pixels");

/// The text of an SVG image that is not in a text file
pub(crate) const SVG_TEXT_LEFT_OUT: EventId = EventId::new("render.svg-text-left-out");

/// Something to tell the user once for each image
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Note {
    id: EventId,
    message: String,
}

impl Note {
    fn simplified(message: impl Into<String>) -> Self {
        let message = message.into();
        Self {
            id: SVG_SIMPLIFIED,
            message,
        }
    }
}

/// The colours of a shape. The coordinates of a gradient or a tile are those of the shape.
#[derive(Debug, Clone)]
enum Ink {
    Color(Color),
    Gradient(Arc<Gradient>),
    Tile(Arc<Tile>),
}

/// Something that is repeated in both directions
#[derive(Debug)]
struct Tile {
    ops: Vec<Op>,
    /// Width and height; the corner is at (0, 0)
    size: (f64, f64),
    matrix: Matrix,
    /// As for a filter. Each tile is for one shape only.
    number: u64,
}

#[derive(Debug, Clone)]
struct Stroke {
    ink: Ink,
    line: Line,
}

#[derive(Debug, Clone)]
struct Filtered {
    filters: Vec<Arc<usvg::filter::Filter>>,
    ops: Vec<Op>,
    /// The pictures of `feImage`, in the order of the filters and their parts
    images: Vec<Vec<Op>>,
    /// Tells it apart from all others; copies have the same.
    number: u64,
}

/// What is painted, in the order from the back to the front. Each matrix leads to the
/// coordinates of the scene, or of the tile that the operation is in.
#[derive(Debug, Clone)]
enum Op {
    Fill {
        path: Arc<Path>,
        is_even_odd: bool,
        ink: Ink,
        matrix: Matrix,
    },
    Stroke {
        path: Arc<Path>,
        stroke: Stroke,
        matrix: Matrix,
    },
    Text {
        letters: Box<Letters>,
        color: Color,
        is_small_caps: bool,
        /// From the start of the line, with y downwards from the baseline
        matrix: Matrix,
    },
    /// A picture that fills the unit square
    Image { id: ImageId, matrix: Matrix },
    Clip {
        path: Arc<Path>,
        is_even_odd: bool,
        matrix: Matrix,
        ops: Vec<Op>,
    },
    Group {
        opacity: f64,
        blend: usvg::BlendMode,
        /// Shows as much of the group as it is light
        mask: Option<Vec<Op>>,
        ops: Vec<Op>,
        /// As for a filter
        number: u64,
    },
    Filter {
        filtered: Box<Filtered>,
        matrix: Matrix,
    },
}

/// An image that is ready to paint
#[derive(Debug)]
pub(crate) struct Scene {
    ops: Vec<Op>,
    /// In units of the image
    size: (f64, f64),
    /// Whether something can be outside of the edges
    needs_clip: bool,
    has_blend: bool,
    /// Everything that is written in it
    text: String,
    notes: Vec<Note>,
    /// The font of a text whose shape is missing in an image without a trace, because no
    /// font can stand in for it
    lost_font: Option<StandardFont>,
    /// For a tile that consists of the image
    number: u64,
}

/// Whether something behind the operations can be seen through them, or whether they are put
/// together before they are painted
fn is_translucent(ops: &[Op], conversion: &Conversion) -> bool {
    let of_ink = |ink: &Ink| match ink {
        Ink::Color(color) => color.a < 255,
        Ink::Gradient(gradient) => !gradient.is_opaque(),
        Ink::Tile(tile) => is_translucent(&tile.ops, conversion),
    };
    ops.iter().any(|op| match op {
        Op::Fill { ink, .. } => of_ink(ink),
        Op::Stroke { stroke, .. } => of_ink(&stroke.ink),
        Op::Text { color, .. } => color.a < 255,
        Op::Image { id, .. } => {
            let info = conversion.services().images.info(*id);
            info.is_some_and(|info| info.alpha)
        }
        Op::Clip { ops, .. } => is_translucent(ops, conversion),
        Op::Group { .. } | Op::Filter { .. } => true,
    })
}

impl Scene {
    /// Whether it has to become pixels as a whole for a format without transparency
    fn is_flattened(&self, conversion: &Conversion, painter: &impl Painter) -> bool {
        !painter.abilities().transparency
            && pixels::ARE_POSSIBLE
            && (self.has_blend || is_translucent(&self.ops, conversion))
    }

    /// All lines in it, at the size of the image
    fn lines(&self, conversion: &Conversion) -> Vec<fop_fonts::ShapedLine> {
        fn collect(ops: &[Op], conversion: &Conversion, lines: &mut Vec<fop_fonts::ShapedLine>) {
            for op in ops {
                match op {
                    Op::Text { letters, .. } => lines.push(letters.line(conversion, 1.0)),
                    Op::Clip { ops, .. } => collect(ops, conversion, lines),
                    Op::Group { ops, mask, .. } => {
                        collect(ops, conversion, lines);
                        collect(mask.as_deref().unwrap_or_default(), conversion, lines);
                    }
                    // It becomes pixels if that is possible.
                    Op::Filter { .. } if pixels::ARE_POSSIBLE => {}
                    Op::Filter { filtered, .. } => collect(&filtered.ops, conversion, lines),
                    Op::Fill { ink, .. }
                    | Op::Stroke {
                        stroke: Stroke { ink, .. },
                        ..
                    } => {
                        if let Ink::Tile(tile) = ink {
                            collect(&tile.ops, conversion, lines);
                        }
                    }
                    Op::Image { .. } => {}
                }
            }
        }
        let mut lines = Vec::new();
        collect(&self.ops, conversion, &mut lines);
        lines
    }
}

fn matrix(of: usvg::Transform) -> Matrix {
    [of.sx, of.ky, of.kx, of.sy, of.tx, of.ty].map(f64::from)
}

/// A number that no other operation has
fn number() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// All of them, the first one first
fn concat_all<const N: usize>(all: [Matrix; N]) -> Matrix {
    all.into_iter().fold(IDENTITY, concat)
}

/// The SVG images of a document
#[derive(Debug, Default)]
pub(crate) struct Vectors {
    /// `None` for one that cannot be shown, which has been reported
    scenes: HashMap<ImageId, Option<Arc<Scene>>>,
    reported: HashSet<(ImageId, Note)>,
    pixels: Pixels,
}

/// Whether an image consists of shapes
pub(crate) fn is_vector(conversion: &Conversion, id: ImageId) -> bool {
    let info = conversion.services().images.info(id);
    info.is_some_and(|info| info.format == ImageFormat::Svg)
}

/// For a format without images
fn lost_text(scene: &Scene) -> Option<Note> {
    let text = scene.text.trim();
    let shown: String = text.chars().take(80).collect();
    let more = if shown.len() < text.len() { "..." } else { "" };
    (!text.is_empty()).then(|| Note {
        id: SVG_TEXT_LEFT_OUT,
        message: format!("the text {shown:?}{more} in an SVG image is left out"),
    })
}

/// An image and where the document has it
pub(crate) type Placed = (ImageId, Option<Location>);

impl Vectors {
    fn scene(&mut self, conversion: &Conversion, id: ImageId) -> Result<Option<Arc<Scene>>> {
        if let Some(known) = self.scenes.get(&id) {
            return Ok(known.clone());
        }
        let scene = match compile::scene(conversion, id)? {
            Ok(scene) => Some(Arc::new(scene)),
            Err(error) => {
                let services = conversion.services();
                match services.images.refuse::<()>(services.ctx, id, error) {
                    Err(ImageError::Stopped(reason)) => return Err(reason.into()),
                    _ => None,
                }
            }
        };
        self.scenes.insert(id, scene.clone());
        Ok(scene)
    }

    fn report(
        &mut self,
        conversion: &Conversion,
        (id, location): &Placed,
        notes: impl IntoIterator<Item = Note>,
    ) -> Result<()> {
        for note in notes {
            if self.reported.insert((*id, note.clone())) {
                let mut event = Event::new(note.id, Severity::Warning, note.message);
                if let Some(location) = location {
                    event = event.at(*location);
                }
                conversion.context().report(event)?;
            }
        }
        Ok(())
    }

    /// Reports what is different in an image.
    ///
    /// # Errors
    ///
    /// Fails if the job is stopped, or if the shape of a text is missing in pixels.
    fn report_scene(
        &mut self,
        conversion: &Conversion,
        image: &Placed,
        scene: &Scene,
        painter: &impl Painter,
    ) -> Result<()> {
        if let Some(font) = scene.lost_font.filter(|_| painter.abilities().is_raster) {
            return Err(font_missing(font));
        }
        self.report(conversion, image, scene.notes.clone())
    }

    /// Paints an image into a frame. If it cannot be shown, that is reported.
    ///
    /// # Errors
    ///
    /// Fails if the job is stopped, or if a standard font has to become pixels and there is
    /// no font for it.
    pub fn paint(
        &mut self,
        conversion: &Conversion,
        image: &Placed,
        frame: Frame,
        painter: &mut impl Painter,
    ) -> Result<()> {
        let Some(scene) = self.scene(conversion, image.0)? else {
            return Ok(());
        };
        if frame.width <= 0.0 || frame.height <= 0.0 {
            return Ok(());
        }
        if !painter.abilities().vectors {
            self.report(conversion, image, lost_text(&scene))?;
            painter.image(image.0, frame);
            return Ok(());
        }
        self.report_scene(conversion, image, &scene, painter)?;
        if scene.is_flattened(conversion, painter) {
            if let Some(pixels) = self.flattened(conversion, image, &scene, frame, painter)? {
                painter.image(pixels, frame);
            }
            return Ok(());
        }
        painter.fonts(conversion, image.0, &scene.lines(conversion));
        let is_written = painter.begin_picture(image.0, frame);
        if !is_written {
            return Ok(());
        }
        let scale = (frame.width / scene.size.0, frame.height / scene.size.1);
        let matrix = [scale.0, 0.0, 0.0, scale.1, frame.x, frame.y];
        if scene.needs_clip {
            painter.begin_clip(frame);
        }
        // An image is put together before it is on the page (Compositing and Blending 1, 2.2).
        let group = Group {
            opacity: 1.0,
            blend: usvg::BlendMode::Normal,
            is_masked: false,
        };
        if scene.has_blend {
            painter.begin_group(&group);
        }
        self.pixels.begin();
        let mut replay = Replay::new(conversion, &mut self.pixels, frame);
        let result = replay.paint(&scene.ops, matrix, painter);
        let notes = std::mem::take(&mut self.pixels.notes);
        if scene.has_blend {
            painter.end_group();
        }
        if scene.needs_clip {
            painter.end_clip();
        }
        painter.end_picture();
        result?;
        self.report(conversion, image, notes)
    }

    /// An image as pixels for this frame. The painter puts them on white paper.
    fn flattened(
        &mut self,
        conversion: &Conversion,
        image: &Placed,
        scene: &Scene,
        frame: Frame,
        painter: &impl Painter,
    ) -> Result<Option<ImageId>> {
        let scale = (frame.width / scene.size.0, frame.height / scene.size.1);
        let request = Request {
            number: scene.number,
            matrix: [scale.0, 0.0, 0.0, scale.1, frame.x, frame.y],
            area: frame,
            resolution: painter.abilities().resolution,
        };
        self.pixels.begin();
        let pixels = self.pixels.of_ops(conversion, &scene.ops, &request)?;
        let mut notes = std::mem::take(&mut self.pixels.notes);
        notes.push(Note {
            id: SVG_AS_PIXELS,
            message: "an SVG image with transparent parts becomes pixels, because the output \
                      must not have transparency"
                .to_string(),
        });
        self.report(conversion, image, notes)?;
        Ok(pixels)
    }

    /// Paints the image of a background.
    ///
    /// # Errors
    ///
    /// Fails if the job is stopped.
    pub fn background(
        &mut self,
        conversion: &Conversion,
        image: &Placed,
        tiles: &Tiles,
        painter: &mut impl Painter,
    ) -> Result<()> {
        if tiles.is_inside() {
            return self.paint(conversion, image, tiles.first, painter);
        }
        if (tiles.columns, tiles.rows) == (1, 1) {
            painter.begin_clip(tiles.area);
            let result = self.paint(conversion, image, tiles.first, painter);
            painter.end_clip();
            return result;
        }
        let Some(scene) = self.scene(conversion, image.0)? else {
            return Ok(());
        };
        if !painter.abilities().vectors {
            self.report(conversion, image, lost_text(&scene))?;
            painter.background(image.0, tiles);
            return Ok(());
        }
        self.report_scene(conversion, image, &scene, painter)?;
        if scene.is_flattened(conversion, painter) {
            let pixels = self.flattened(conversion, image, &scene, tiles.first, painter)?;
            if let Some(pixels) = pixels {
                painter.background(pixels, tiles);
            }
            return Ok(());
        }
        painter.fonts(conversion, image.0, &scene.lines(conversion));
        let (first, area) = (tiles.first, tiles.area);
        let corner = (area.x as f32, area.y as f32);
        let area = usvg::Rect::from_xywh(corner.0, corner.1, area.width as f32, area.height as f32);
        let Some(area) = area else {
            return Ok(());
        };
        let scale = (first.width / scene.size.0, first.height / scene.size.1);
        let tile = Tile {
            ops: scene.ops.clone(),
            size: scene.size,
            matrix: [scale.0, 0.0, 0.0, scale.1, first.x, first.y],
            number: scene.number,
        };
        let op = Op::Fill {
            path: Arc::new(usvg::tiny_skia_path::PathBuilder::from_rect(area)),
            is_even_odd: false,
            ink: Ink::Tile(Arc::new(tile)),
            matrix: IDENTITY,
        };
        self.pixels.begin();
        Replay::new(conversion, &mut self.pixels, tiles.area).paint(&[op], IDENTITY, painter)?;
        let notes = std::mem::take(&mut self.pixels.notes);
        self.report(conversion, image, notes)
    }
}
