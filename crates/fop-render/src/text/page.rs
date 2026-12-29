//! Finished pages as plain text

use super::{Run, Separated};
use crate::engine::Conversion;
use crate::paint::{
    alternative_text, bounds, intersection, CompletePage, Frame, HeldPages, LinkArea, Matrix,
    PageWalker, Painter, Shape, Surroundings, TextRun, Tiles,
};
use fop_core::{FoNodeData, FoTree, NodeId};
use fop_layout::area::{line_text, Origin, PageArea, PageNode, PageSink};
use fop_resources::ImageId;
use fop_types::Result;
use std::collections::HashMap;
use std::io::Write;

/// Writes the text of pages as they are finished; see
/// [`TextRenderer::stream`](super::TextRenderer::stream)
pub struct TextPageSink<'a, W: Write> {
    walker: PageWalker<'a>,
    held: HeldPages,
    regions: Regions<'a>,
    separated: Separated,
    output: W,
}

impl<'a, W: Write> TextPageSink<'a, W> {
    pub(super) fn new(
        fo_tree: &'a FoTree,
        conversion: &Conversion,
        separated: Separated,
        output: W,
    ) -> Self {
        Self {
            walker: PageWalker::new(fo_tree, conversion),
            held: HeldPages::default(),
            regions: Regions::of(fo_tree),
            separated,
            output,
        }
    }

    /// Ends the document and returns the output.
    ///
    /// # Errors
    ///
    /// Fails if a page never got all of its content, or if the output fails.
    pub fn finish(mut self) -> Result<W> {
        self.held.finish()?;
        self.output.flush()?;
        Ok(self.output)
    }

    fn write(&mut self, pages: Vec<CompletePage>) -> Result<()> {
        for CompletePage { page, late } in pages {
            let around = Surroundings::page(page.size);
            let mut painter = Collector {
                regions: &self.regions,
                height: page.size.1,
                flows: Vec::new(),
                region: Region::Body,
                column: 0,
                around: vec![(around, None)],
                alternative: None,
            };
            self.walker
                .paint(&page.nodes, &late, around, &mut painter)?;
            let mut flows = painter.flows;
            // Parts of one region stay in their order.
            flows.sort_by_key(|flow| flow.region);
            let flows: Vec<Vec<Run>> = flows.into_iter().map(|flow| flow.runs).collect();
            self.output
                .write_all(self.separated.page(&flows).as_bytes())?;
        }
        Ok(())
    }
}

impl<W: Write> PageSink for TextPageSink<'_, W> {
    fn page(&mut self, page: PageArea) -> Result<()> {
        let pages = self.held.page(page)?;
        self.write(pages)
    }

    fn late(&mut self, page: u32, place: u32, nodes: Vec<PageNode>) -> Result<()> {
        let pages = self.held.late(page, place, nodes)?;
        self.write(pages)
    }
}

/// The regions in the order in which a page is read
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Region {
    Before,
    Start,
    Body,
    End,
    After,
}

/// Tells in which region the content of a page is.
struct Regions<'a> {
    fo: &'a FoTree,
    by_name: HashMap<&'a str, Region>,
}

impl<'a> Regions<'a> {
    fn of(fo: &'a FoTree) -> Self {
        let named = fo.iter().filter_map(|(_, node)| match &node.data {
            FoNodeData::RegionBefore { region_name } => Some((&**region_name, Region::Before)),
            FoNodeData::RegionAfter { region_name } => Some((&**region_name, Region::After)),
            FoNodeData::RegionStart { region_name } => Some((&**region_name, Region::Start)),
            FoNodeData::RegionEnd { region_name } => Some((&**region_name, Region::End)),
            _ => None,
        });
        Self {
            fo,
            by_name: named.collect(),
        }
    }

    /// The region of an area that is in no other one. `None` if it is a retrieved marker,
    /// whose objects are those of the flow.
    fn find(&self, node: Option<NodeId>) -> Option<Region> {
        let mut at = node.and_then(|node| self.fo.get(node));
        while let Some(node) = at {
            match &node.data {
                FoNodeData::RegionBefore { region_name }
                | FoNodeData::RegionAfter { region_name }
                | FoNodeData::RegionStart { region_name }
                | FoNodeData::RegionEnd { region_name }
                | FoNodeData::StaticContent {
                    flow_name: region_name,
                } => {
                    let region = self.by_name.get(&**region_name);
                    return Some(region.copied().unwrap_or(Region::Body));
                }
                FoNodeData::Marker { .. } => return None,
                _ => at = node.parent().and_then(|parent| self.fo.get(parent)),
            }
        }
        Some(Region::Body)
    }
}

/// Texts that are read from top to bottom
struct Flow {
    region: Region,
    /// [`Collector::column`]
    column: usize,
    /// From the coordinates of the texts to the page. Turned text cannot be shown so, and
    /// is upright below the text around it.
    turn: Option<Matrix>,
    runs: Vec<Run>,
}

/// Collects the texts of a page.
struct Collector<'p, 'a> {
    regions: &'p Regions<'a>,
    /// That of the page in millipoints
    height: i32,
    flows: Vec<Flow>,
    region: Region,
    /// How many columns have begun and ended. What is beside or between them is read for
    /// itself.
    column: usize,
    /// The open clips and transformations. The matrix is that of the last transformation, if
    /// it does not only move its content.
    around: Vec<(Surroundings, Option<Matrix>)>,
    /// What there is to read instead of the next image
    alternative: Option<&'a str>,
}

impl Collector<'_, '_> {
    fn now(&self) -> (Surroundings, Option<Matrix>) {
        let last = self.around.last();
        last.copied()
            .unwrap_or((Surroundings::page((0, self.height)), None))
    }

    /// Adds a text that fills this rectangle, unless it is cut off.
    fn add(&mut self, text: String, place: Frame, font_size: f64, origin: Option<&Origin>) {
        let (now, turn) = self.now();
        let on_page = bounds(now.matrix, place);
        let is_seen = |seen| intersection(seen, on_page).is_some();
        if text.trim().is_empty() || !now.visible.is_some_and(is_seen) {
            return;
        }
        let place = if turn.is_some() { place } else { on_page };
        let run = Run {
            text,
            x: place.x,
            width: place.width,
            height: place.height.max(font_size),
            middle: place.y + place.height / 2.0,
            font_size: font_size.max(1.0),
            origin: origin.cloned(),
        };
        let (region, column) = (self.region, self.column);
        let place = (region, column, turn);
        let known = self.flows.iter_mut();
        let mut known = known.filter(|flow| (flow.region, flow.column, flow.turn) == place);
        match known.next() {
            Some(flow) => flow.runs.push(run),
            None => self.flows.push(Flow {
                region,
                column,
                turn,
                runs: vec![run],
            }),
        }
    }
}

impl Painter for Collector<'_, '_> {
    fn begin_part(&mut self, node: &PageNode) {
        self.region = self.regions.find(node.node).unwrap_or_else(|| {
            // Markers are at the top or at the bottom, seldom at the sides.
            let [_, y, _, height] = node.rect;
            if y.saturating_add(height / 2) < self.height / 2 {
                Region::Before
            } else {
                Region::After
            }
        });
    }

    fn enter(&mut self, node: &PageNode, _inside: &[PageNode]) {
        self.alternative = alternative_text(self.regions.fo, node);
    }

    fn begin_column(&mut self) {
        self.column += 1;
    }

    fn end_column(&mut self) {
        self.column += 1;
    }

    fn begin_clip(&mut self, frame: Frame) {
        let (mut now, turn) = self.now();
        let on_page = bounds(now.matrix, frame);
        now.visible = now.visible.and_then(|seen| intersection(seen, on_page));
        self.around.push((now, turn));
    }

    fn end_clip(&mut self) {
        self.around.pop();
    }

    fn begin_transform(&mut self, matrix: Matrix) {
        let (mut now, _) = self.now();
        now.matrix = crate::paint::concat(matrix, now.matrix);
        let [a, b, c, d, ..] = now.matrix;
        let is_upright = b == 0.0 && c == 0.0 && a > 0.0 && d > 0.0;
        self.around.push((now, (!is_upright).then_some(now.matrix)));
    }

    fn end_transform(&mut self) {
        self.around.pop();
    }

    fn begin_opacity(&mut self, _opacity: f64) {}

    fn end_opacity(&mut self) {}

    fn begin_link(&mut self, _link: &LinkArea<'_>) {}

    fn end_link(&mut self) {}

    fn shape(&mut self, _shape: &Shape) {}

    fn text(&mut self, run: &TextRun<'_>) {
        let metrics = &run.metrics;
        let unit = run.size / f64::from(metrics.units_per_em.max(1));
        let above = f64::from(metrics.ascent) * unit;
        let below = -f64::from(metrics.descent) * unit;
        let width = run.line.width().to_pt();
        let place = Frame::new(run.x, run.baseline - above, width, above + below);
        self.add(line_text(run.line), place, run.size, run.origin);
    }

    fn image(&mut self, _image: ImageId, frame: Frame) {
        let text = match self.alternative {
            Some(text) => format!(
                "[{}]",
                text.split_whitespace().collect::<Vec<_>>().join(" ")
            ),
            None => "[IMAGE]".to_string(),
        };
        self.add(text, frame, 12.0, None);
    }

    /// The image of a background says nothing.
    fn background(&mut self, _image: ImageId, _tiles: &Tiles) {}

    fn tiles(&mut self, _image: ImageId, _tiles: &Tiles) {}
}

#[cfg(test)]
mod tests;
