//! Painting the areas of a page into a [`Canvas`].

use super::canvas::Canvas;
use super::glyphs::Glyphs;
use super::pictures::Pictures;
use crate::paint::{paint_children, Frame, Lines, Painter, Shape, TextRun};
use fop_layout::{AreaId, AreaTree};

/// What the pages of a document have in common
pub(super) struct Pages<'a> {
    pub tree: &'a AreaTree,
    pub lines: &'a Lines,
    pub glyphs: Glyphs<'a>,
    pub pictures: Pictures<'a>,
}

impl Pages<'_> {
    /// Errors are left in the canvas.
    pub fn paint(&mut self, page: AreaId, canvas: &mut Canvas) {
        let (tree, lines) = (self.tree, self.lines);
        let mut painter = PagePainter {
            pages: self,
            canvas,
        };
        paint_children(tree, page, (0.0, 0.0), lines, &mut painter);
    }
}

struct PagePainter<'p, 'a> {
    pages: &'p mut Pages<'a>,
    canvas: &'p mut Canvas,
}

impl Painter for PagePainter<'_, '_> {
    fn begin_clip(&mut self, frame: Frame) {
        self.canvas.begin_clip(frame);
    }

    fn end_clip(&mut self) {
        self.canvas.end_clip();
    }

    fn begin_opacity(&mut self, opacity: f64) {
        self.canvas.begin_group(opacity);
    }

    fn end_opacity(&mut self) {
        self.canvas.end_group();
    }

    fn begin_link(&mut self, _destination: &str) {}

    fn end_link(&mut self) {}

    fn shape(&mut self, shape: &Shape) {
        self.canvas.shape(shape);
    }

    fn text(&mut self, run: &TextRun<'_>) {
        if self.canvas.has_failed() {
            return;
        }
        if let Err(error) = self.pages.glyphs.paint(run, self.canvas) {
            self.canvas.fail(error);
        }
    }

    fn image(&mut self, area: AreaId, frame: Frame) {
        if self.canvas.has_failed() {
            return;
        }
        let node = self.pages.tree.get(area);
        let Some(file) = node.and_then(|node| node.area.image_data()) else {
            return;
        };
        if let Err(error) = self.pages.pictures.paint(file, frame, self.canvas) {
            self.canvas.fail(error);
        }
    }
}
