//! Parts of SVG images as pixels, for other formats and for filters

use super::canvas::Canvas;
use super::glyphs::Glyphs;
use super::page::PagePainter;
use super::pictures::Pictures;
use super::{encode, RasterRenderer};
use crate::engine::Conversion;
use crate::image_pixels::DocumentImages;
use fop_types::Result;
use std::fmt;
use tiny_skia::Pixmap;

/// Keeps the fonts and pictures between two sketches of one document.
#[derive(Debug, Default)]
pub(crate) struct Sketchbook {
    ready: Vec<Tools>,
}

/// What is needed for one sketch
pub(crate) struct Tools {
    glyphs: Glyphs,
    pictures: Pictures,
}

impl fmt::Debug for Tools {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Tools").finish_non_exhaustive()
    }
}

impl Sketchbook {
    /// Tools that nobody uses. A sketch can need others while it is drawn.
    pub fn take(&mut self, conversion: &Conversion) -> Tools {
        self.ready.pop().unwrap_or_else(|| {
            let renderer = RasterRenderer::new(72).with_conversion(conversion);
            Tools {
                glyphs: renderer.glyphs(conversion),
                pictures: Pictures::new(DocumentImages::of(conversion)),
            }
        })
    }

    pub fn give_back(&mut self, tools: Tools) {
        self.ready.push(tools);
    }
}

impl Tools {
    /// Paints on transparent paper of so many pixels, each of which is a point.
    ///
    /// # Errors
    ///
    /// Those of `paint`, and those of the canvas
    pub fn draw(
        &mut self,
        size: (u32, u32),
        paint: impl FnOnce(&mut PagePainter<'_>) -> Result<()>,
    ) -> Result<Pixmap> {
        let mut canvas = Canvas::new(size, (size.0.into(), size.1.into()))?;
        paint(&mut PagePainter {
            glyphs: &mut self.glyphs,
            pictures: &mut self.pictures,
            canvas: &mut canvas,
        })?;
        canvas.finish()
    }
}

/// A PNG file
pub(crate) fn picture_file(picture: Pixmap) -> Result<Vec<u8>> {
    encode::png(picture, 72, true)
}
