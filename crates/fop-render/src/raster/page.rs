//! Painting pages into a [`Canvas`]

use super::canvas::Canvas;
use super::glyphs::Glyphs;
use super::pictures::{File, Pictures};
use super::{RasterFormat, RasterRenderer};
use crate::engine::Conversion;
use crate::paint::{Abilities, Brush, Group, Line, Segment, TileUse};
use crate::paint::{
    CompletePage, Frame, HeldPages, LinkArea, Matrix, PageWalker, Painter, Picture, Shape,
    Surroundings, TextRun, Tiles,
};
use fop_core::FoTree;
use fop_layout::area::page::{PageArea, PageNode, PageSink};
use fop_layout::AreaTree;
use fop_resources::ImageId;
use fop_types::{Length, Result};

/// Paints onto a page. Errors are left in the canvas.
pub(crate) struct PagePainter<'p, 'a> {
    /// Has the images of [`Picture::Area`]
    pub(super) tree: Option<&'a AreaTree>,
    pub(super) glyphs: &'p mut Glyphs,
    pub(super) pictures: &'p mut Pictures<'a>,
    pub(super) canvas: &'p mut Canvas,
}

impl PagePainter<'_, '_> {
    fn keep(&mut self, result: Result<()>) {
        if let Err(error) = result {
            self.canvas.fail(error);
        }
    }
}

impl Painter for PagePainter<'_, '_> {
    fn begin_clip(&mut self, frame: Frame) {
        self.canvas.begin_clip(frame);
    }

    fn end_clip(&mut self) {
        self.canvas.end_clip();
    }

    fn begin_transform(&mut self, matrix: Matrix) {
        self.canvas.begin_transform(matrix);
    }

    fn end_transform(&mut self) {
        self.canvas.end_transform();
    }

    fn begin_opacity(&mut self, opacity: f64) {
        self.canvas.begin_group(opacity);
    }

    fn end_opacity(&mut self) {
        self.canvas.end_group();
    }

    fn begin_link(&mut self, _link: &LinkArea<'_>) {}

    fn end_link(&mut self) {}

    fn shape(&mut self, shape: &Shape) {
        self.canvas.shape(shape);
    }

    fn text(&mut self, run: &TextRun<'_>) {
        if !self.canvas.has_failed() {
            let result = self.glyphs.paint(run, self.canvas);
            self.keep(result);
        }
    }

    fn image(&mut self, image: Picture, frame: Frame) {
        if self.canvas.has_failed() {
            return;
        }
        let file = match image {
            Picture::Id(id) => Some(File::Id(id)),
            Picture::Area(area) => {
                let node = self.tree.and_then(|tree| tree.get(area));
                node.and_then(|node| node.area.image_data())
                    .map(File::Bytes)
            }
        };
        if let Some(file) = file {
            let result = self.pictures.paint(file, frame, self.canvas);
            self.keep(result);
        }
    }

    fn tiles(&mut self, image: ImageId, tiles: &Tiles) {
        if !self.canvas.has_failed() {
            let result = self
                .pictures
                .paint_tiles(File::Id(image), tiles, self.canvas);
            self.keep(result);
        }
    }

    fn abilities(&self) -> Abilities {
        Abilities {
            vectors: true,
            masks: true,
            blend: |_| true,
            tiles: TileUse::All,
            is_raster: true,
            resolution: self.canvas.resolution(),
        }
    }

    fn fill(&mut self, path: &[Segment], is_even_odd: bool, brush: Brush<'_>) {
        self.canvas.fill_shape(path, is_even_odd, brush);
    }

    fn stroke(&mut self, path: &[Segment], line: &Line, brush: Brush<'_>) {
        self.canvas.stroke_shape(path, line, brush);
    }

    fn begin_clip_path(&mut self, path: &[Segment], is_even_odd: bool) {
        self.canvas.begin_clip_path(path, is_even_odd);
    }

    fn begin_group(&mut self, group: &Group) {
        self.canvas.begin_mixed_group(group);
    }

    fn end_group(&mut self) {
        self.canvas.end_group();
    }

    fn begin_mask(&mut self) {
        self.canvas.begin_mask();
    }

    fn end_mask(&mut self) {
        self.canvas.end_mask();
    }

    fn begin_tile(&mut self, size: (f64, f64), matrix: Matrix) {
        self.canvas.begin_cell(size, matrix);
    }

    fn end_tile(&mut self) {
        self.canvas.end_cell();
    }
}

/// Paints pages as they are finished; see [`RasterRenderer::stream`]
pub struct RasterPageSink<'a, F> {
    walker: PageWalker<'a>,
    held: HeldPages,
    /// The resolution and the paper
    renderer: RasterRenderer,
    format: RasterFormat,
    glyphs: Glyphs,
    pictures: Pictures<'static>,
    count: usize,
    each: F,
}

impl<'a, F: FnMut(usize, Vec<u8>) -> Result<()>> RasterPageSink<'a, F> {
    pub(super) fn new(
        fo_tree: &'a FoTree,
        renderer: RasterRenderer,
        format: RasterFormat,
        each: F,
    ) -> Self {
        let conversion = renderer.conversion.clone();
        let conversion = conversion.unwrap_or_else(Conversion::standard);
        Self {
            walker: PageWalker::new(fo_tree, &conversion),
            held: HeldPages::default(),
            glyphs: renderer.glyphs(&conversion),
            pictures: Pictures::of(&conversion),
            renderer,
            format,
            count: 0,
            each,
        }
    }

    /// Ends the document.
    ///
    /// # Errors
    ///
    /// Fails if a page never got all of its content.
    pub fn finish(self) -> Result<()> {
        self.held.finish()
    }

    fn paint(&mut self, pages: Vec<CompletePage>) -> Result<()> {
        for CompletePage { page, late } in pages {
            let size = [page.size.0, page.size.1];
            let [width, height] = size.map(|side| Length::from_millipoints(side).to_pt());
            let size = (width, height);
            let mut canvas = self.renderer.canvas(self.count, size, self.format)?;
            let mut painter = PagePainter {
                tree: None,
                glyphs: &mut self.glyphs,
                pictures: &mut self.pictures,
                canvas: &mut canvas,
            };
            let around = Surroundings::page(page.size);
            self.walker
                .paint(&page.nodes, &late, around, &mut painter)?;
            let file = self.renderer.encoded(self.count, canvas, self.format)?;
            (self.each)(self.count, file)?;
            self.count += 1;
        }
        Ok(())
    }
}

impl<F: FnMut(usize, Vec<u8>) -> Result<()>> PageSink for RasterPageSink<'_, F> {
    fn page(&mut self, page: PageArea) -> Result<()> {
        let pages = self.held.page(page)?;
        self.paint(pages)
    }

    fn late(&mut self, page: u32, place: u32, nodes: Vec<PageNode>) -> Result<()> {
        let pages = self.held.late(page, place, nodes)?;
        self.paint(pages)
    }
}

#[cfg(test)]
mod tests;
