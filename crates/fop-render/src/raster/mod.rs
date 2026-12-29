//! Raster image rendering backend (PNG, JPEG)
//!
//! The areas of a page are painted with `tiny-skia`, one page after the other. Texts are
//! the glyphs that layout has placed: their outlines, or their colours in a font that has
//! such.

use crate::engine::{Conversion, Engine};
use crate::paint::{paint_children, Lines};
use fop_context::{CollectSink, Context};
use fop_core::FoTree;
use fop_fonts::{events, FontPolicy, FontSet, FontSetBuilder, Origin, StandardFonts};
use fop_layout::AreaTree;
use fop_types::{FopError, Result};
use log::debug;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use tiny_skia::Color;

mod canvas;
mod emoji;
mod encode;
mod far;
mod glyphs;
mod hsl;
mod layers;
mod page;
mod pictures;
mod sketch;
mod vector;

use canvas::Canvas;
use emoji::PictureFonts;
use glyphs::Glyphs;
use page::PagePainter;
use pictures::Pictures;

pub(crate) use sketch::{picture_file, Sketchbook};

pub use page::RasterPageSink;

/// Largest image that is produced: 600 MB while it is drawn. An A0 poster at
/// 300 dpi has 139 million pixels.
const MAX_PIXELS: u64 = 150_000_000;

/// Largest width and height that a JPEG file can have.
const MAX_JPEG_SIDE: u32 = 65_535;

/// Raster output format
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RasterFormat {
    /// PNG format with lossless compression
    Png,

    /// JPEG format with configurable quality (1-100)
    Jpeg { quality: u8 },
}

/// Raster renderer that converts area trees to PNG or JPEG images
///
/// The pages are white unless [`Self::with_transparent_background`] is used.
/// The resolution is recorded in the images, so that they have the size of the
/// page when they are printed.
///
/// The standard 14 fonts are drawn with fonts that have the same widths, such as
/// Liberation, or with similar ones. They are looked for in the fonts of the conversion
/// and then among those of the system.
#[derive(Clone)]
pub struct RasterRenderer {
    /// Resolution in dots per inch
    dpi: u32,
    transparent: bool,
    /// The one of the layout
    conversion: Option<Conversion>,
}

impl RasterRenderer {
    /// Create a new raster renderer with specified DPI
    ///
    /// # Arguments
    /// * `dpi` - Target resolution in dots per inch (typical values: 72, 96, 150, 300)
    ///
    /// # Examples
    /// ```
    /// use fop_render::RasterRenderer;
    ///
    /// let renderer = RasterRenderer::new(300); // 300 DPI for print quality
    /// ```
    pub fn new(dpi: u32) -> Self {
        Self {
            dpi,
            transparent: false,
            conversion: None,
        }
    }

    /// Draw the document of this conversion, which must also be the one of the layout.
    /// Without it, the document must be laid out with the standard fonts, as
    /// [`Self::convert`] does; fonts of the system then show the characters that these lack.
    pub fn with_conversion(mut self, conversion: &Conversion) -> Self {
        self.conversion = Some(conversion.clone());
        self
    }

    /// Leave out the white paper. JPEG has no transparency and ignores this.
    pub fn with_transparent_background(mut self) -> Self {
        self.transparent = true;
        self
    }

    /// Lays out a document and draws all of it, one image for each page.
    ///
    /// # Errors
    ///
    /// Those of [`Conversion::lay_out`], and if a page would become too large for the format
    /// or for memory, or if there is text in a standard font and neither the conversion nor
    /// the system has a font to draw it with
    pub fn convert(&self, fo_tree: &FoTree, format: RasterFormat) -> Result<Vec<Vec<u8>>> {
        let conversion = self.conversion.clone();
        let conversion = conversion.unwrap_or_else(Conversion::standard);
        let mut files = Vec::new();
        let each = |_, file| {
            files.push(file);
            Ok(())
        };
        let mut sink = RasterPageSink::new(fo_tree, &conversion, self.clone(), format, each);
        conversion.lay_out(fo_tree, &mut sink)?;
        sink.finish()?;
        Ok(files)
    }

    /// Render an area tree to raster images (one per page)
    ///
    /// # Arguments
    /// * `area_tree` - The area tree to render
    /// * `format` - The output format (PNG or JPEG)
    ///
    /// # Returns
    /// A vector of byte vectors, one for each page. Each inner vector contains
    /// the encoded image data (PNG or JPEG).
    ///
    /// # Errors
    /// Returns an error if a page would become too large for the format or for
    /// memory, if there is text in a standard font and neither the conversion nor the
    /// system has a font to draw it with, or if the job is stopped.
    pub fn render_to_raster(
        &self,
        area_tree: &AreaTree,
        format: RasterFormat,
    ) -> Result<Vec<Vec<u8>>> {
        let mut files = Vec::new();
        self.render_pages(area_tree, format, |_, file| {
            files.push(file);
            Ok(())
        })?;
        Ok(files)
    }

    /// Render the pages one after the other and pass on each image with the number of
    /// its page, which begins with 0. Only one page is in memory at a time.
    ///
    /// # Errors
    ///
    /// The errors of [`Self::render_to_raster`], and those of `each`. The images before
    /// the error have been passed on; a page that is too large is found before all.
    pub fn render_pages(
        &self,
        area_tree: &AreaTree,
        format: RasterFormat,
        mut each: impl FnMut(usize, Vec<u8>) -> Result<()>,
    ) -> Result<()> {
        // All sizes first: an error on the last page should not take long.
        for (index, (_, area)) in crate::paint::pages(area_tree).enumerate() {
            let size = (area.width().to_pt(), area.height().to_pt());
            self.pixel_size(size, format)
                .map_err(|e| page_error(index, &e))?;
        }
        let standard = Conversion::standard();
        let conversion = self.conversion.as_ref().unwrap_or(&standard);
        let lines = Lines::collect(conversion, area_tree)?;
        let context = conversion.context();
        let mut glyphs = self.glyphs(conversion);
        let mut pictures = Pictures::new(context.clone());
        for (index, (id, area)) in crate::paint::pages(area_tree).enumerate() {
            context.checkpoint()?;
            let size = (area.width().to_pt(), area.height().to_pt());
            let mut canvas = self.canvas(index, size, format)?;
            let mut painter = PagePainter {
                tree: Some(area_tree),
                glyphs: &mut glyphs,
                pictures: &mut pictures,
                canvas: &mut canvas,
            };
            paint_children(area_tree, id, (0.0, 0.0), &lines, &mut painter);
            each(index, self.encoded(index, canvas, format)?)?;
        }
        Ok(())
    }

    /// Takes the pages of the layout engine as they are finished and passes on each image
    /// with the number of its page, which begins with 0.
    ///
    /// `fo_tree` and the conversion have to be those of the layout. A page with content that
    /// depends on later pages, such as their number, waits for it, and so do those after it.
    /// At the end, [`RasterPageSink::finish`] has to be called.
    pub fn stream<'a, F: FnMut(usize, Vec<u8>) -> Result<()>>(
        &self,
        fo_tree: &'a FoTree,
        format: RasterFormat,
        each: F,
    ) -> RasterPageSink<'a, F> {
        let conversion = self.conversion.clone();
        let conversion = conversion.unwrap_or_else(Conversion::standard);
        RasterPageSink::new(fo_tree, &conversion, self.clone(), format, each)
    }

    /// Finds the glyphs for the texts of a document.
    fn glyphs(&self, conversion: &Conversion) -> Glyphs {
        let system = self
            .conversion
            .is_none()
            .then(|| Engine::new(Arc::clone(&system_fonts().set)));
        let system = system.map(|engine| engine.conversion(Context::default(), POLICY));
        let set = conversion.services().fonts.fonts().set();
        let uses_system =
            system.is_some() || set.faces().any(|(_, face)| face.origin == Origin::System);
        let pictures = uses_system.then(PictureFonts::default);
        Glyphs::new(conversion, system.as_ref(), pictures)
    }

    /// The paper for a page of this size in points
    fn canvas(&self, index: usize, size: (f64, f64), format: RasterFormat) -> Result<Canvas> {
        debug!("Rasterizing page {} at {} dpi", index + 1, self.dpi);
        let canvas = self.pixel_size(size, format);
        let canvas = canvas.and_then(|pixels| Canvas::new(pixels, size));
        let mut canvas = canvas.map_err(|e| page_error(index, &e))?;
        if !self.is_transparent(format) {
            canvas.fill_with(Color::WHITE);
        }
        Ok(canvas)
    }

    fn is_transparent(&self, format: RasterFormat) -> bool {
        self.transparent && format == RasterFormat::Png
    }

    fn encoded(&self, index: usize, canvas: Canvas, format: RasterFormat) -> Result<Vec<u8>> {
        let pixmap = canvas.finish()?;
        let file = match format {
            RasterFormat::Png => encode::png(pixmap, self.dpi, self.is_transparent(format)),
            RasterFormat::Jpeg { quality } => encode::jpeg(pixmap, self.dpi, quality),
        };
        file.map_err(|e| page_error(index, &e))
    }

    /// The size of an image for a page of this size in points.
    fn pixel_size(&self, page: (f64, f64), format: RasterFormat) -> Result<(u32, u32)> {
        // Tiny excesses are errors of rounding.
        let pixels = |points: f64| {
            (points * f64::from(self.dpi) / 72.0 - 0.001)
                .ceil()
                .max(0.0)
        };
        let (width, height) = (pixels(page.0), pixels(page.1));
        let error = |reason: String| {
            Err(FopError::Generic(format!(
                "{width} x {height} pixels at {} dpi {reason}",
                self.dpi
            )))
        };
        if width < 1.0 || height < 1.0 {
            return error("make no image".to_string());
        }
        if width * height > MAX_PIXELS as f64 {
            return error(format!("are too many (maximum {MAX_PIXELS})"));
        }
        // Below the maximum, so it fits.
        let size = (width as u32, height as u32);
        if matches!(format, RasterFormat::Jpeg { .. }) && size.0.max(size.1) > MAX_JPEG_SIDE {
            return error(format!(
                "are too large for JPEG (maximum {MAX_JPEG_SIDE} on each side)"
            ));
        }
        Ok(size)
    }
}

impl Default for RasterRenderer {
    /// Create a renderer with default 96 DPI (Windows standard)
    fn default() -> Self {
        Self::new(96)
    }
}

fn page_error(index: usize, error: &FopError) -> FopError {
    FopError::Generic(format!("Page {}: {error}", index + 1))
}

/// Pixels are no copy of a font, so its licence does not matter.
const POLICY: FontPolicy = FontPolicy {
    need_embedding: false,
    standard_fonts: StandardFonts::ByName,
};

struct SystemFonts {
    set: Arc<FontSet>,
    /// Files that are of no use for a layout. Some have pictures instead of outlines.
    unusable: Vec<PathBuf>,
}

/// The fonts of the system, which are looked for only once.
fn system_fonts() -> &'static SystemFonts {
    static FONTS: OnceLock<SystemFonts> = OnceLock::new();
    FONTS.get_or_init(|| {
        // Problems of fonts that nobody has asked for are not reported.
        let sink = Arc::new(CollectSink::default());
        let context = Context::builder().sink(Arc::clone(&sink) as _).build();
        let context = context.unwrap_or_default();
        let set = FontSetBuilder::new().system_fonts(true).build(&context);
        let problems = sink.take().into_iter();
        let unusable = problems
            .filter(|event| event.id == events::UNREADABLE)
            .filter_map(|event| event.param("path").map(PathBuf::from));
        SystemFonts {
            set: set.unwrap_or_else(|_| FontSet::standard_only()),
            unusable: unusable.collect(),
        }
    })
}

#[cfg(test)]
mod canvas_tests;
#[cfg(test)]
mod color_tests;
#[cfg(test)]
mod tests;
