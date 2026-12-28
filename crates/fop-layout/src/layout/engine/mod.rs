//! Main layout engine
//!
//! Coordinates the layout process from FO tree to area tree.

mod block_layout;
mod inline_layout;
mod line_break_layout;
mod list_layout;
mod markers;
mod page_layout;
mod page_master;
mod pagination;
mod table_layout;
mod table_measure;
pub(super) mod types;

use crate::area::{Area, AreaContent, AreaTree, TextLine, TraitSet};
use crate::layout::properties::{painted_line, EngineServices};
use crate::layout::view::FoView;
use crate::layout::PageNumberResolver;
use crate::Services;
use fop_core::{FoNodeData, FoTree, NodeId};
use fop_types::{Length, Rect, Result};

use markers::DocumentMarkerState;

pub(super) use list_layout::has_nested_blocks;
pub use types::{ClearSide, FloatSide, MultiColumnLayout};

/// Layout engine - transforms FO tree to area tree
///
/// [`LayoutEngine::new`] measures with the standard 14 fonts.
/// [`LayoutEngine::with_services`] measures with the fonts of a job, and stops when
/// the job does.
pub struct LayoutEngine<'a> {
    /// Default page width (A4)
    pub(super) page_width: Length,

    /// Default page height (A4)
    pub(super) page_height: Length,

    /// Fonts for measuring text, and limits
    services: EngineServices<'a>,

    /// Enable streaming mode for large documents
    /// When true, prefer using layout_streaming() for memory-efficient processing
    pub(super) streaming_mode: bool,
}

impl<'a> LayoutEngine<'a> {
    /// Create a new layout engine with the standard fonts
    ///
    /// Fonts and characters that they do not have are not reported here. That is
    /// left to the renderer, which may have other fonts.
    pub fn new() -> Self {
        Self::from_services(EngineServices::standard())
    }

    /// Create a layout engine that works with the services of a job
    pub fn with_services(services: Services<'a>) -> Self {
        Self::from_services(EngineServices::Given(services))
    }

    fn from_services(services: EngineServices<'a>) -> Self {
        Self {
            page_width: Length::from_mm(210.0),  // A4 width
            page_height: Length::from_mm(297.0), // A4 height
            services,
            streaming_mode: false,
        }
    }

    /// What text is measured with
    pub(super) fn services(&self) -> Services<'_> {
        self.services.get()
    }

    /// Enable streaming mode for large documents
    ///
    /// When streaming mode is enabled, the engine is optimized for processing
    /// large documents (1000+ pages) with bounded memory usage.
    pub fn with_streaming_mode(mut self, enabled: bool) -> Self {
        self.streaming_mode = enabled;
        self
    }

    /// Check if streaming mode is enabled
    pub fn is_streaming_mode(&self) -> bool {
        self.streaming_mode
    }

    /// Perform layout on an FO tree, producing an area tree
    pub fn layout(&self, fo_tree: &FoTree) -> Result<AreaTree> {
        let fo_tree = FoView::new(fo_tree);
        let mut area_tree = AreaTree::new();
        let mut resolver = PageNumberResolver::new();
        let mut doc_markers = DocumentMarkerState::new();

        // First pass: Layout everything and track IDs
        if let Some((root_id, _)) = fo_tree.root() {
            self.layout_page_sequences(
                fo_tree,
                root_id,
                &mut area_tree,
                &mut resolver,
                &mut doc_markers,
            )?;
        }

        // Second pass: Resolve page number citations
        self.resolve_citations(&mut area_tree, &resolver)?;
        self.shape_areas(&mut area_tree)?;
        area_tree.id_areas = resolver.into_id_areas();

        Ok(area_tree)
    }

    /// An area with a line of text that has just been measured
    pub(super) fn text_area(&self, rect: Rect, text: &str, traits: TraitSet) -> Result<Area> {
        let line = painted_line(text, &traits, rect.width, self.services())?;
        Ok(Area::line(rect, TextLine::whole(line)).with_traits(traits))
    }

    /// Replaces the texts of a finished tree by the lines that were measured, so
    /// that a renderer need not choose fonts and positions. The lines of blocks have
    /// theirs since [`Self::text_area`], while the session still remembered them.
    pub(super) fn shape_areas(&self, area_tree: &mut AreaTree) -> Result<()> {
        let ids: Vec<_> = area_tree.iter().map(|(id, _)| id).collect();
        for id in ids {
            let Some(node) = area_tree.get_mut(id) else {
                continue;
            };
            let area = &mut node.area;
            if let Some(AreaContent::Text(text)) = &area.content {
                let line = painted_line(text, &area.traits, area.width(), self.services())?;
                area.content = Some(AreaContent::Line(TextLine::whole(line)));
            }
        }
        Ok(())
    }

    /// Resolve page number citations in the area tree
    fn resolve_citations(
        &self,
        area_tree: &mut AreaTree,
        resolver: &PageNumberResolver,
    ) -> Result<()> {
        for (area_id, ref_id) in resolver.get_citations() {
            if let Some(page_number) = resolver.get_page_number(ref_id) {
                // Update the area content with the resolved page number
                if let Some(area_node) = area_tree.get_mut(*area_id) {
                    area_node.area.content = Some(AreaContent::Text(page_number.to_string()));
                }
            } else {
                // If the reference cannot be resolved, use "??" as a placeholder
                if let Some(area_node) = area_tree.get_mut(*area_id) {
                    area_node.area.content = Some(AreaContent::Text("??".to_string()));
                }
            }
        }
        Ok(())
    }

    /// Lay out the page sequences in an `fo:root` or `fo:page-sequence-wrapper`
    fn layout_page_sequences(
        &self,
        fo_tree: FoView<'_>,
        node_id: NodeId,
        area_tree: &mut AreaTree,
        resolver: &mut PageNumberResolver,
        doc_markers: &mut DocumentMarkerState,
    ) -> Result<()> {
        for child_id in fo_tree.children(node_id) {
            match fo_tree.data(child_id) {
                Some(FoNodeData::PageSequence { .. }) => {
                    self.layout_page_sequence(fo_tree, child_id, area_tree, resolver, doc_markers)?;
                }
                Some(FoNodeData::PageSequenceWrapper) => {
                    self.layout_page_sequences(fo_tree, child_id, area_tree, resolver, doc_markers)?
                }
                _ => {}
            }
        }
        Ok(())
    }
}

impl Default for LayoutEngine<'_> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::types::{FloatInfo, FloatManager};
    use super::*;
    use crate::area::AreaType;
    use crate::layout::test_support::{areas, body, children, flow, sequence, text};

    fn layout(tree: &FoTree) -> AreaTree {
        LayoutEngine::new().layout(tree).expect("test: layout")
    }

    /// The position and the size of an area in points
    fn rect(area: &crate::area::Area) -> [f64; 4] {
        let rect = area.geometry;
        [rect.x, rect.y, rect.width, rect.height].map(Length::to_pt)
    }

    #[test]
    fn test_engine_creation() {
        let engine = LayoutEngine::new();
        assert_eq!(engine.page_width, Length::from_mm(210.0));
        assert_eq!(engine.page_height, Length::from_mm(297.0));
    }

    #[test]
    fn test_float_manager_basic() {
        let mut fm = FloatManager::new();
        let container_width = Length::from_pt(400.0);

        // At y=0 with no floats, full width is available
        let (left_off, avail) = fm.available_width(Length::ZERO, container_width);
        assert_eq!(left_off, Length::ZERO);
        assert_eq!(avail, container_width);

        // Add a left float: 100pt wide, from y=0 to y=50
        let float_area_id = crate::area::AreaId::from_index(0);
        fm.add_float(
            FloatInfo {
                area_id: float_area_id,
                side: FloatSide::Left,
                top: Length::ZERO,
                bottom: Length::from_pt(50.0),
                width: Length::from_pt(100.0),
            },
            true, // is_odd_page
        );

        // At y=10, available width should be reduced by 100pt and left_offset=100pt
        let (left_off, avail) = fm.available_width(Length::from_pt(10.0), container_width);
        assert_eq!(left_off, Length::from_pt(100.0));
        assert_eq!(avail, Length::from_pt(300.0));

        // At y=60 (past float bottom), full width again
        let (left_off, avail) = fm.available_width(Length::from_pt(60.0), container_width);
        assert_eq!(left_off, Length::ZERO);
        assert_eq!(avail, container_width);
    }

    #[test]
    fn test_float_manager_right_float() {
        let mut fm = FloatManager::new();
        let container_width = Length::from_pt(400.0);

        // Add a right float: 120pt wide, from y=0 to y=80
        let float_area_id = crate::area::AreaId::from_index(0);
        fm.add_float(
            FloatInfo {
                area_id: float_area_id,
                side: FloatSide::Right,
                top: Length::ZERO,
                bottom: Length::from_pt(80.0),
                width: Length::from_pt(120.0),
            },
            true,
        );

        // Left offset should be 0, available width reduced by 120pt
        let (left_off, avail) = fm.available_width(Length::from_pt(20.0), container_width);
        assert_eq!(left_off, Length::ZERO);
        assert_eq!(avail, Length::from_pt(280.0));
    }

    #[test]
    fn test_float_manager_remove_expired() {
        let mut fm = FloatManager::new();
        let container_width = Length::from_pt(400.0);

        let float_area_id = crate::area::AreaId::from_index(0);
        fm.add_float(
            FloatInfo {
                area_id: float_area_id,
                side: FloatSide::Left,
                top: Length::ZERO,
                bottom: Length::from_pt(50.0),
                width: Length::from_pt(100.0),
            },
            true,
        );

        // Remove floats above y=60 (float ends at 50, so it is removed)
        fm.remove_floats_above(Length::from_pt(60.0));

        // Now full width should be available
        let (left_off, avail) = fm.available_width(Length::from_pt(60.0), container_width);
        assert_eq!(left_off, Length::ZERO);
        assert_eq!(avail, container_width);
    }

    #[test]
    fn test_float_manager_clear_position() {
        let mut fm = FloatManager::new();

        // Add a left float ending at y=80
        let float_area_id = crate::area::AreaId::from_index(0);
        fm.add_float(
            FloatInfo {
                area_id: float_area_id,
                side: FloatSide::Left,
                top: Length::ZERO,
                bottom: Length::from_pt(80.0),
                width: Length::from_pt(100.0),
            },
            true,
        );

        // Add a right float ending at y=60
        let float_area_id2 = crate::area::AreaId::from_index(1);
        fm.add_float(
            FloatInfo {
                area_id: float_area_id2,
                side: FloatSide::Right,
                top: Length::ZERO,
                bottom: Length::from_pt(60.0),
                width: Length::from_pt(80.0),
            },
            true,
        );

        let current_y = Length::from_pt(10.0);

        // clear: left → advance past left float bottom (80pt)
        assert_eq!(
            fm.get_clear_position(ClearSide::Left, current_y),
            Length::from_pt(80.0)
        );

        // clear: right → advance past right float bottom (60pt)
        assert_eq!(
            fm.get_clear_position(ClearSide::Right, current_y),
            Length::from_pt(60.0)
        );

        // clear: both → advance past max(80, 60) = 80pt
        assert_eq!(
            fm.get_clear_position(ClearSide::Both, current_y),
            Length::from_pt(80.0)
        );

        // clear: none → stay at current_y
        assert_eq!(fm.get_clear_position(ClearSide::None, current_y), current_y);
    }

    #[test]
    fn test_simple_layout() {
        let tree = layout(&flow(r#"<fo:block line-height="20pt">text</fo:block>"#));
        assert_eq!(areas(&tree, AreaType::Page).len(), 1);
        let blocks = areas(&tree, AreaType::Block);
        assert_eq!(blocks.len(), 1);
        assert_eq!(rect(blocks[0]), [0.0, 0.0, 400.0, 20.0]);
    }

    /// Lay out a page of 400pt by 600pt that has static content in the given
    /// regions, each with a size of 50pt.
    fn with_static_content(regions: &[&str]) -> AreaTree {
        let master: String = regions
            .iter()
            .map(|region| format!(r#"<fo:region-{region} extent="50pt"/>"#))
            .collect();
        let master = format!(
            r#"<fo:simple-page-master master-name="m" page-width="400pt" page-height="600pt"><fo:region-body/>{master}</fo:simple-page-master>"#
        );
        let content: String = regions
            .iter()
            .map(|region| {
                format!(
                    r#"<fo:static-content flow-name="xsl-region-{region}"><fo:block>{region}</fo:block></fo:static-content>"#
                )
            })
            .collect();
        layout(&sequence(
            &master,
            &(content + &body("<fo:block>body</fo:block>")),
        ))
    }

    /// The text and the rectangle of the only area of a type
    fn region(tree: &AreaTree, area_type: AreaType) -> (String, [f64; 4]) {
        let (page, _) = tree.root().expect("test: a page");
        let regions = children(tree, page, area_type);
        assert_eq!(regions.len(), 1, "{area_type:?}");
        let area = &tree.get(regions[0]).expect("test: the region").area;
        (text(tree, regions[0]), rect(area))
    }

    #[test]
    fn test_static_content_header() {
        let tree = with_static_content(&["before"]);
        let expected = ("before".to_string(), [0.0, 0.0, 400.0, 50.0]);
        assert_eq!(region(&tree, AreaType::Header), expected);
        assert!(areas(&tree, AreaType::Footer).is_empty());
    }

    #[test]
    fn test_static_content_footer() {
        let tree = with_static_content(&["after"]);
        let expected = ("after".to_string(), [0.0, 550.0, 400.0, 50.0]);
        assert_eq!(region(&tree, AreaType::Footer), expected);
        assert!(areas(&tree, AreaType::Header).is_empty());
    }

    #[test]
    fn test_static_content_both_header_and_footer() {
        let tree = with_static_content(&["before", "after"]);
        assert_eq!(region(&tree, AreaType::Header).0, "before");
        assert_eq!(region(&tree, AreaType::Footer).0, "after");
    }

    #[test]
    fn test_static_content_sidebar_start() {
        let tree = with_static_content(&["start"]);
        let expected = ("start".to_string(), [0.0, 0.0, 50.0, 600.0]);
        assert_eq!(region(&tree, AreaType::SidebarStart), expected);
    }

    #[test]
    fn test_static_content_sidebar_end() {
        let tree = with_static_content(&["end"]);
        let expected = ("end".to_string(), [350.0, 0.0, 50.0, 600.0]);
        assert_eq!(region(&tree, AreaType::SidebarEnd), expected);
    }

    #[test]
    fn test_all_five_regions_layout() {
        let tree = with_static_content(&["before", "after", "start", "end"]);
        for (area_type, expected) in [
            (AreaType::Header, "before"),
            (AreaType::Footer, "after"),
            (AreaType::SidebarStart, "start"),
            (AreaType::SidebarEnd, "end"),
        ] {
            assert_eq!(region(&tree, area_type).0, expected);
        }
        let expected = ("body".to_string(), [50.0, 50.0, 300.0, 500.0]);
        assert_eq!(region(&tree, AreaType::Region), expected);
    }

    #[test]
    fn test_layout_with_float_node() {
        let tree = layout(&flow(
            r#"<fo:float float="left"><fo:block>float</fo:block></fo:float><fo:block>text</fo:block>"#,
        ));
        let floats = areas(&tree, AreaType::FloatArea);
        assert_eq!(floats.len(), 1);
        assert_eq!(floats[0].geometry.x, Length::ZERO);
    }

    #[test]
    fn test_layout_with_float_and_clear() {
        let tree = layout(&flow(
            r#"<fo:float float="right"><fo:block line-height="30pt">float</fo:block></fo:float><fo:block clear="right">text</fo:block>"#,
        ));
        let floats = areas(&tree, AreaType::FloatArea);
        assert_eq!(floats.len(), 1);
        let float = floats[0].geometry;
        assert_eq!(float.x + float.width, Length::from_pt(400.0));
        let (page, _) = tree.root().expect("test: a page");
        let region = children(&tree, page, AreaType::Region)[0];
        let block = children(&tree, region, AreaType::Block)[0];
        let block = tree.get(block).expect("test: the block");
        assert_eq!(block.area.geometry.y, float.y + float.height);
    }

    #[test]
    fn test_layout_with_footnote() {
        let tree = layout(&flow(
            r#"<fo:block>Text<fo:footnote><fo:inline>1</fo:inline><fo:footnote-body><fo:block>1. The footnote text.</fo:block></fo:footnote-body></fo:footnote></fo:block>"#,
        ));
        let (page, _) = tree.root().expect("test: a page");
        let ids: Vec<_> = tree
            .iter()
            .filter(|(_, node)| node.area.area_type == AreaType::Footnote)
            .map(|(id, _)| id)
            .collect();
        assert_eq!(ids.len(), 1);
        assert_eq!(text(&tree, ids[0]), "1. The footnote text.");
        assert_eq!(text(&tree, page).matches("footnote").count(), 1);
    }

    /// The widths of the areas in the rows of the only table, and its rectangle
    fn table(table: &str) -> ([f64; 4], Vec<Vec<f64>>) {
        let tree = layout(&flow(table));
        let (page, _) = tree.root().expect("test: a page");
        let region = children(&tree, page, AreaType::Region)[0];
        let tables = children(&tree, region, AreaType::Block);
        assert_eq!(tables.len(), 1);
        let rows = children(&tree, tables[0], AreaType::Block);
        let width = |id| tree.get(id).expect("test: a cell").area.width().to_pt();
        let widths = rows
            .into_iter()
            .map(|row| {
                let cells = children(&tree, row, AreaType::Block);
                cells.into_iter().map(width).collect()
            })
            .collect();
        let area = &tree.get(tables[0]).expect("test: the table").area;
        (rect(area), widths)
    }

    fn cell(text: &str) -> String {
        format!("<fo:table-cell><fo:block>{text}</fo:block></fo:table-cell>")
    }

    /// The area of a table is as high as its rows, each of which has 30pt.
    #[test]
    fn test_table_outer_area_height_matches_row_count() {
        let rows = format!("<fo:table-row>{}</fo:table-row>", cell("c")).repeat(5);
        let (rect, rows) = table(&format!(
            "<fo:table><fo:table-body>{rows}</fo:table-body></fo:table>"
        ));
        assert_eq!(rect, [0.0, 0.0, 400.0, 150.0]);
        assert_eq!(rows.len(), 5);
    }

    /// A table with one row, whose second cell has far more text
    fn unequal_cells(layout: &str) -> Vec<f64> {
        let cells = cell("Hi") + &cell("a much longer cell value that needs more width");
        let (rect, mut rows) = table(&format!(
            r#"<fo:table table-layout="{layout}" width="100%"><fo:table-column/><fo:table-column/><fo:table-body><fo:table-row>{cells}</fo:table-row></fo:table-body></fo:table>"#
        ));
        assert_eq!(rect[2], 400.0);
        assert_eq!(rows.len(), 1);
        rows.remove(0)
    }

    /// A `table-layout="auto"` table in a flow has columns of the size of their
    /// content that fill the table together.
    #[test]
    fn test_auto_table_in_flow_renders_and_sizes_columns() {
        let widths = unequal_cells("auto");
        assert_eq!(widths.len(), 2);
        assert!(widths[0] < widths[1], "{widths:?}");
        assert!((widths[0] + widths[1] - 400.0).abs() < 0.1, "{widths:?}");
    }

    #[test]
    fn test_fixed_table_columns_remain_equal_split() {
        assert_eq!(unequal_cells("fixed"), [200.0, 200.0]);
    }

    /// Percentages refer to the width of the table, and proportional widths share
    /// what is left (XSL-FO 1.1 sections 7.28.4 and 5.10.4).
    #[test]
    fn the_widths_of_columns_are_used() {
        let cells = cell("c").repeat(4);
        let (_, rows) = table(&format!(
            r#"<fo:table table-layout="fixed" width="100%"><fo:table-column column-width="25%"/><fo:table-column column-width="proportional-column-width(1)" number-columns-repeated="2"/><fo:table-column column-width="proportional-column-width(4)"/><fo:table-body><fo:table-row>{cells}</fo:table-row></fo:table-body></fo:table>"#
        ));
        assert_eq!(rows, [[100.0, 50.0, 50.0, 200.0]]);
    }
}
