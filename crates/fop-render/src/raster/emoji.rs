//! Fonts whose glyphs have colours of their own: layers of outlines (`COLR`) or
//! pictures (`sbix`, `CBDT`).

use super::canvas::{solid, Canvas};
use super::pictures;
use super::{layers, system_fonts};
use crate::paint::MAX_REPORTED;
use fop_context::{CollectSink, Context, Event, Severity, StopReason};
use fop_fonts::events;
use fop_resources::{DenyAll, ImageStore, ImageStoreOptions};
use fop_types::{Color, FopError, Result};
use harfrust::{Buffer, ShapeOptions, ShaperFont};
use read_fonts::model::glyph::bitmap::{BitmapGlyph, Origin, Pixels};
use read_fonts::model::glyph::GlyphSourceOrder;
use read_fonts::model::{Blob, Font};
use read_fonts::types::GlyphId;
use std::cell::OnceCell;
use std::collections::HashSet;
use std::ops::Range;
use std::sync::{Arc, Mutex, PoisonError};
use tiny_skia::{IntSize, Pixmap, Rect, Shader, Transform};

/// Largest file of a font of the system that is looked at
const MAX_FILE: u64 = 1 << 28;

/// `Blob` asks for a type of known size
struct SharedBytes(Arc<[u8]>);

impl AsRef<[u8]> for SharedBytes {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

/// A font with coloured glyphs
pub(super) struct ColorFont {
    font: Font,
    name: String,
    /// Glyphs whose colours cannot be used, as far as they have been reported
    damaged: Mutex<HashSet<u32>>,
}

/// How a glyph is shown in its own colours
#[derive(Debug, Clone)]
pub(super) enum Colored {
    Layers,
    Picture(Arc<Picture>),
}

/// The picture of a glyph with its place in font units, y upwards from the baseline
#[derive(Debug)]
pub(super) struct Picture {
    pixmap: Pixmap,
    left: f64,
    top: f64,
    width: f64,
    height: f64,
    /// Whether only the opacity counts, and the colour is that of the text
    is_mask: bool,
}

impl Picture {
    pub fn bytes(&self) -> usize {
        self.pixmap.data().len()
    }
}

/// What is shown for characters that belong together
pub(super) struct Shown {
    /// Bytes of the text
    pub text: Range<usize>,
    /// Number and place of each glyph from the start, in font units
    pub glyphs: Vec<(u32, f64, f64)>,
    pub width: f64,
}

impl ColorFont {
    /// `None` if no glyph has colours. `name` is for messages.
    pub fn new(file: Arc<[u8]>, index: u32, name: String) -> Option<Self> {
        let font = Font::new(Blob::Shared(Arc::new(SharedBytes(file))), index)?;
        let has_pictures = !font
            .bitmap_strikes_with(GlyphSourceOrder::COLOR_BITMAPS)
            .is_empty();
        (has_pictures || !font.color_glyphs().is_empty()).then(|| Self {
            font,
            name,
            damaged: Mutex::default(),
        })
    }

    /// Reports colours that cannot be used, once for a glyph and only the first ones.
    fn report(
        &self,
        glyph: u32,
        reason: &str,
        context: &Context,
    ) -> std::result::Result<(), StopReason> {
        let name = &self.name;
        let mut damaged = self.damaged.lock().unwrap_or_else(PoisonError::into_inner);
        if damaged.len() > MAX_REPORTED || !damaged.insert(glyph) {
            return Ok(());
        }
        let (subject, message) = if damaged.len() > MAX_REPORTED {
            (
                format!("other colours of {name}"),
                format!(
                    "the colours of more than {MAX_REPORTED} glyphs of the font {name} cannot be \
                     used; the others are not reported"
                ),
            )
        } else {
            (
                format!("colours of glyph {glyph} of {name}"),
                format!(
                    "the colours of glyph {glyph} of the font {name} cannot be used, and it is \
                     printed without them: {reason}"
                ),
            )
        };
        let event = Event::new(events::GLYPH_DAMAGED, Severity::Warning, message);
        context.report(
            event
                .with_param("subject", subject)
                .with_param("reason", reason),
        )
    }

    pub fn units_per_em(&self) -> f64 {
        self.font.units_per_em().max(1).into()
    }

    fn picture(&self, glyph: u32) -> Option<BitmapGlyph<'_>> {
        let strikes = self
            .font
            .bitmap_strikes_with(GlyphSourceOrder::COLOR_BITMAPS);
        // The largest one
        strikes.select_bitmap(GlyphId::new(glyph), None)
    }

    /// How to show a glyph. `None` if it has no colours of its own, or if they are
    /// damaged.
    ///
    /// # Errors
    ///
    /// Fails if the job is stopped.
    pub fn colored(&self, glyph: u32, context: &Context) -> Result<Option<Colored>> {
        if let Some(layers) = self.font.color_glyphs().get(GlyphId::new(glyph)) {
            // An incomplete glyph would be worse than one in black.
            match layers.paint(&mut layers::Nothing) {
                Ok(()) => return Ok(Some(Colored::Layers)),
                Err(error) => self.report(glyph, &error.to_string(), context)?,
            }
        }
        let Some(picture) = self.picture(glyph) else {
            return Ok(None);
        };
        let (pixmap, is_mask) = match picture.pixels() {
            Pixels::Png(file) => match decoded(file, context)? {
                Ok(pixmap) => (Some(pixmap), false),
                Err(reason) => {
                    self.report(glyph, &reason, context)?;
                    return Ok(None);
                }
            },
            Pixels::Bgra(pixels) => {
                let samples = pixels.data().chunks_exact(4);
                // A colour above its opacity would not be a colour.
                let samples =
                    samples.flat_map(|p| [p[2].min(p[3]), p[1].min(p[3]), p[0].min(p[3]), p[3]]);
                let size = IntSize::from_wh(pixels.width(), pixels.height());
                (
                    size.and_then(|size| Pixmap::from_vec(samples.collect(), size)),
                    false,
                )
            }
            Pixels::Mask(mask) => {
                let samples = mask.pixels().flat_map(|opacity| [opacity; 4]);
                let size = IntSize::from_wh(mask.width(), mask.height());
                (
                    size.and_then(|size| Pixmap::from_vec(samples.collect(), size)),
                    true,
                )
            }
        };
        let Some(pixmap) = pixmap else {
            self.report(glyph, "its picture is empty", context)?;
            return Ok(None);
        };
        let units = self.units_per_em();
        let across = units / f64::from(picture.ppem_x());
        let down = units / f64::from(picture.ppem_y());
        let height = f64::from(pixmap.height()) * down;
        let y = f64::from(picture.y_bearing()) + f64::from(picture.inner_y_bearing()) * down;
        let left = f64::from(picture.x_bearing()) + f64::from(picture.inner_x_bearing()) * across;
        Ok(Some(Colored::Picture(Arc::new(Picture {
            left,
            top: match picture.origin() {
                Origin::TopLeft => y,
                Origin::BottomLeft => y + height,
            },
            width: f64::from(pixmap.width()) * across,
            height,
            pixmap,
            is_mask,
        }))))
    }

    /// Paints a glyph with its origin at this place of the page. `scale` is points for
    /// a font unit.
    pub fn paint(
        &self,
        (glyph, colored): (u32, &Colored),
        (origin, scale): ((f64, f64), (f64, f64)),
        color: Color,
        context: &Context,
        canvas: &mut Canvas,
    ) -> Result<()> {
        if canvas.is_idle() {
            return Ok(());
        }
        match colored {
            Colored::Layers => {
                let to_pixels = canvas.placed(origin, (scale.0, -scale.1));
                self.paint_layers(glyph, to_pixels, color, context, canvas)
            }
            Colored::Picture(picture) => {
                let (left, top) = (picture.left * scale.0, picture.top * scale.1);
                let place = (origin.0 + left, origin.1 - top);
                let size = (picture.width * scale.0, picture.height * scale.1);
                let onto = canvas.placed(place, size);
                let pixmap = if picture.is_mask {
                    tinted(&picture.pixmap, color)
                } else {
                    picture.pixmap.clone()
                };
                pictures::paint(pixmap, onto, canvas)
            }
        }
    }

    fn paint_layers(
        &self,
        glyph: u32,
        to_pixels: Transform,
        color: Color,
        context: &Context,
        canvas: &mut Canvas,
    ) -> Result<()> {
        let Some(glyph) = self.font.color_glyphs().get(GlyphId::new(glyph)) else {
            return Ok(());
        };
        let Ok(extents) = glyph.extents() else {
            return Ok(());
        };
        let (left, top) = (extents.x_bearing, extents.y_bearing);
        let bounds = Rect::from_ltrb(left, top - extents.height, left + extents.width, top);
        let bounds = bounds.and_then(|bounds| bounds.transform(to_pixels));
        let Some(area) = bounds.and_then(|bounds| canvas.touched(bounds)) else {
            return Ok(());
        };
        let Shader::SolidColor(color) = solid(color).shader else {
            return Ok(());
        };
        let limits = (context, layers::MAX_LAYER_PIXELS);
        let painted = layers::painted(&glyph, &self.font, (area, to_pixels), color, limits)?;
        canvas.stamp(painted.as_ref(), (area.left, area.top));
        Ok(())
    }

    /// The characters of a text that the font has in colour, or parts of it that
    /// become one picture
    fn shape(&self, text: &str) -> Vec<Shown> {
        let mut buffer = Buffer::new();
        buffer.push_str(text);
        buffer.guess_segment_properties();
        let font = ShaperFont::new(&self.font);
        if harfrust::shape(&font, &mut buffer, ShapeOptions::new()).is_err() {
            return Vec::new();
        }
        let glyphs = buffer.glyph_infos().iter().zip(buffer.glyph_positions());
        let glyphs: Vec<_> = glyphs.collect();
        let mut starts: Vec<usize> = glyphs
            .iter()
            .map(|(info, _)| info.cluster as usize)
            .collect();
        starts.sort_unstable();
        starts.dedup();
        let mut shown = Vec::new();
        for cluster in glyphs.chunk_by(|(a, _), (b, _)| a.cluster == b.cluster) {
            let Some((first, _)) = cluster.first() else {
                continue;
            };
            let start = first.cluster as usize;
            let after = starts.partition_point(|&other| other <= start);
            let mut part = Shown {
                text: start..starts.get(after).copied().unwrap_or(text.len()),
                glyphs: Vec::new(),
                width: 0.0,
            };
            let mut is_complete = true;
            for (info, position) in cluster {
                let glyph = info.glyph_id;
                let x = part.width + f64::from(position.x_offset);
                part.width += f64::from(position.x_advance);
                if glyph != 0 && self.is_colored(glyph) {
                    part.glyphs.push((glyph, x, f64::from(position.y_offset)));
                } else if glyph == 0 || position.x_advance != 0 {
                    // Others without a width are controls, which nobody sees.
                    is_complete = false;
                }
            }
            if is_complete && !part.glyphs.is_empty() && part.width > 0.0 {
                shown.push(part);
            }
        }
        shown
    }

    fn is_colored(&self, glyph: u32) -> bool {
        self.picture(glyph).is_some() || self.font.color_glyphs().get(GlyphId::new(glyph)).is_some()
    }
}

/// The picture of a glyph, or why it cannot be used: it is damaged or beyond a limit of the
/// job.
fn decoded(file: &[u8], context: &Context) -> Result<std::result::Result<Pixmap, String>> {
    context.checkpoint()?;
    // The document does not have this image, so the caller says what is wrong with it.
    let quiet = Context::builder().limits(context.limits().clone());
    let quiet = quiet.sink(Arc::new(CollectSink::default())).build();
    let quiet = quiet.unwrap_or_default();
    let options = ImageStoreOptions::default().with_cache_bytes(0);
    let images = ImageStore::new(Arc::new(DenyAll), options);
    let image = images.insert(&quiet, Arc::from(file));
    let raster = image.and_then(|image| images.decode(&quiet, image));
    match raster {
        Ok(raster) => pictures::pixmap(&raster).map(Ok),
        Err(error) => Ok(Err(FopError::from(error).to_string())),
    }
}

/// A picture of one colour with the opacity of `mask`
fn tinted(mask: &Pixmap, color: Color) -> Pixmap {
    let mut picture = mask.clone();
    let alpha = u32::from(color.a);
    let [r, g, b] = [color.r, color.g, color.b].map(|value| u32::from(value) * alpha / 255);
    for pixel in picture.data_mut().chunks_exact_mut(4) {
        for (sample, value) in pixel.iter_mut().zip([r, g, b, alpha]) {
            *sample = (u32::from(*sample) * value / 255) as u8;
        }
    }
    picture
}

/// The fonts of the system that have pictures only. They cannot be used for a layout,
/// so they are not in a [`fop_fonts::FontSet`].
#[derive(Default)]
pub(super) struct PictureFonts {
    fonts: OnceCell<Vec<Arc<ColorFont>>>,
}

impl PictureFonts {
    fn fonts(&self) -> &[Arc<ColorFont>] {
        self.fonts.get_or_init(|| {
            let files = system_fonts().unusable.iter();
            let fonts = files.filter_map(|path| {
                let size = std::fs::metadata(path).ok()?.len();
                let file = (size <= MAX_FILE).then(|| std::fs::read(path).ok())??;
                let name = path.file_stem().unwrap_or_default().to_string_lossy();
                ColorFont::new(file.into(), 0, name.into_owned()).map(Arc::new)
            });
            fonts.collect()
        })
    }

    pub fn get(&self, number: usize) -> Option<&Arc<ColorFont>> {
        self.fonts().get(number)
    }

    /// The first font with any of these characters
    pub fn shape(&self, text: &str) -> Option<(usize, Vec<Shown>)> {
        let fonts = self.fonts().iter().enumerate();
        let mut found = fonts.map(|(number, font)| (number, font.shape(text)));
        found.find(|(_, shown)| !shown.is_empty())
    }

    #[cfg(test)]
    pub fn of(files: Vec<Vec<u8>>) -> Self {
        let fonts = files.into_iter();
        let fonts = fonts.filter_map(|file| {
            ColorFont::new(file.into(), 0, "Pictures".to_string()).map(Arc::new)
        });
        Self {
            fonts: OnceCell::from(fonts.collect::<Vec<_>>()),
        }
    }
}
