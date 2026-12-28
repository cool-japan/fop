//! Page, float and static-content layout methods.
//!
//! Handles page region geometry, floats in a flow, and static-content
//! (header/footer/sidebars) with the markers it retrieves.

use crate::area::{Area, AreaId, AreaTree, AreaType, TraitSet};
use crate::layout::properties::{fixed, traits};
use crate::layout::view::{FoView, Frame};
use crate::layout::PageNumberResolver;
use fop_core::style::{AutoLength, ComputedStyle, ContentSize, PageSize};
use fop_core::{FoNodeData, NodeId};
use fop_types::{Length, Rect, Result};

use super::block_layout::append;
use super::markers::PageMarkerView;
use super::types::{FloatInfo, FloatManager, FloatSide, PageRegionGeometry};
use super::LayoutEngine;

/// A margin of a page master or region. Percentages refer to `width` (XSL-FO 1.1
/// section 7.11.1). `auto` counts as the initial value, zero.
fn margin(margin: AutoLength, width: Length) -> Length {
    margin
        .given()
        .map_or(Length::ZERO, |margin| margin.resolve(width))
}

/// The width that an object specifies, unless it depends on the layout
fn specified_width(style: &ComputedStyle) -> Option<Length> {
    let dimensions = &style.dimensions;
    let width = if style.language.writing_mode.is_horizontal() {
        dimensions.inline_progression
    } else {
        dimensions.block_progression
    };
    fixed(width.optimum)
}

impl LayoutEngine<'_> {
    /// Compute the rectangles of the regions of the `fo:simple-page-master` with
    /// the name `master_reference`.
    ///
    /// Falls back to A4 with 1-inch margins if there is none.
    pub(super) fn extract_page_region_geometry(
        &self,
        fo_tree: FoView<'_>,
        master_reference: &str,
    ) -> PageRegionGeometry {
        let children = |id| fo_tree.children(id).into_iter();
        let root = fo_tree.root().map(|(id, _)| id);
        let master = root
            .into_iter()
            .flat_map(children)
            .filter(|id| matches!(fo_tree.data(*id), Some(FoNodeData::LayoutMasterSet)))
            .flat_map(children)
            .find(|id| {
                matches!(
                    fo_tree.data(*id),
                    Some(FoNodeData::SimplePageMaster { master_name })
                        if master_name == master_reference
                )
            });
        match master {
            Some(master) => self.page_region_geometry(fo_tree, master),
            None => {
                log::warn!(
                    "there is no fo:simple-page-master \"{master_reference}\"; an A4 page is used"
                );
                self.default_geometry()
            }
        }
    }

    fn default_geometry(&self) -> PageRegionGeometry {
        let inch = Length::from_pt(72.0);
        let nothing = Rect::new(Length::ZERO, Length::ZERO, Length::ZERO, Length::ZERO);
        PageRegionGeometry {
            page_width: self.page_width,
            page_height: self.page_height,
            before_rect: nothing,
            after_rect: nothing,
            start_rect: nothing,
            end_rect: nothing,
            body_rect: Rect::new(
                inch,
                inch,
                self.page_width - inch * 2,
                self.page_height - inch * 2,
            ),
            column_count: 1,
            column_gap: Length::ZERO,
        }
    }

    fn page_region_geometry(&self, fo_tree: FoView<'_>, master_id: NodeId) -> PageRegionGeometry {
        let zero = Length::ZERO;
        let style = fo_tree.style(master_id);
        let size = |size, default| match size {
            PageSize::Length(length) => length,
            PageSize::Auto | PageSize::Indefinite => default,
        };
        let page_width = size(style.page.width, self.page_width);
        let page_height = size(style.page.height, self.page_height);

        // The page without its margins
        let x = margin(style.margin.left, page_width);
        let y = margin(style.margin.top, page_width);
        let width = page_width - x - margin(style.margin.right, page_width);
        let height = page_height - y - margin(style.margin.bottom, page_width);

        let (mut before, mut after, mut start, mut end) = (zero, zero, zero, zero);
        let mut body = ComputedStyle::initial().as_ref();
        for region_id in fo_tree.children(master_id) {
            let region = fo_tree.style(region_id);
            // Percentages refer to the page with its margins (XSL-FO 1.1 section
            // 7.27.4).
            let extent = |size| region.page.extent.resolve(size);
            match fo_tree.data(region_id) {
                Some(FoNodeData::RegionBefore { .. }) => before = extent(page_height),
                Some(FoNodeData::RegionAfter { .. }) => after = extent(page_height),
                Some(FoNodeData::RegionStart { .. }) => start = extent(page_width),
                Some(FoNodeData::RegionEnd { .. }) => end = extent(page_width),
                Some(FoNodeData::RegionBody { .. }) => body = region,
                _ => {}
            }
        }

        let side_y = y + before;
        let side_height = height - before - after;
        let body_x = x + start + margin(body.margin.left, width);
        let body_y = side_y + margin(body.margin.top, width);
        let body_width = width
            - start
            - end
            - margin(body.margin.left, width)
            - margin(body.margin.right, width);
        let body_height =
            side_height - margin(body.margin.top, width) - margin(body.margin.bottom, width);
        PageRegionGeometry {
            page_width,
            page_height,
            before_rect: Rect::new(x, y, width, before),
            after_rect: Rect::new(x, y + height - after, width, after),
            start_rect: Rect::new(x, side_y, start, side_height),
            end_rect: Rect::new(x + width - end, side_y, end, side_height),
            body_rect: Rect::new(body_x, body_y, body_width, body_height),
            column_count: i32::try_from(body.page.column_count).unwrap_or(i32::MAX),
            column_gap: body.page.column_gap.resolve(body_width),
        }
    }

    /// Lay out an `fo:float` in a flow, and register it with the FloatManager so
    /// that the blocks after it avoid it.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn layout_float_in_flow(
        &self,
        fo_tree: FoView<'_>,
        node_id: NodeId,
        area_tree: &mut AreaTree,
        parent_area: AreaId,
        current_y: Length,
        container_width: Length,
        is_odd_page: bool,
        float_manager: &mut FloatManager,
        resolver: &mut PageNumberResolver,
    ) -> Result<Option<AreaId>> {
        let style = fo_tree.style(node_id);
        // Odd pages are on the right, so that their inside is on the left.
        let side = match (FloatSide::from(style.position.float), is_odd_page) {
            (FloatSide::None, _) => return Ok(None),
            (FloatSide::Inside, true) | (FloatSide::Outside, false) => FloatSide::Left,
            (FloatSide::Inside, false) | (FloatSide::Outside, true) => FloatSide::Right,
            (other, _) => other,
        };
        let width = self.measure_float_width(fo_tree, node_id, container_width);
        let x = match side {
            FloatSide::Right | FloatSide::End => {
                container_width - float_manager.get_right_offset(current_y) - width
            }
            _ => float_manager.get_left_offset(current_y),
        };

        let rect = Rect::new(x, current_y, width, Length::ZERO);
        let area = Area::new(AreaType::FloatArea, rect).with_traits(traits(style));
        let float_id = append(area_tree, parent_area, area)?;
        let frame = Frame::reference_area(width);
        let mut height = Length::ZERO;
        self.stack_blocks(
            fo_tree,
            node_id,
            area_tree,
            float_id,
            &mut height,
            frame,
            resolver,
            None,
        )?;
        if height == Length::ZERO {
            height = EMPTY_FLOAT_HEIGHT;
        }
        if let Some(float) = area_tree.get_mut(float_id) {
            float.area.geometry.height = height;
        }

        let float = FloatInfo {
            area_id: float_id,
            side,
            top: current_y,
            bottom: current_y + height,
            width,
        };
        float_manager.add_float(float, is_odd_page);
        Ok(Some(float_id))
    }

    /// The width of a float: that of the first child with a specified one, or
    /// else a third of the container.
    pub(super) fn measure_float_width(
        &self,
        fo_tree: FoView<'_>,
        float_node_id: NodeId,
        container_width: Length,
    ) -> Length {
        let width = |child_id| {
            let style = fo_tree.style(child_id);
            let content_width = match (fo_tree.data(child_id), style.graphic.content_width) {
                (Some(FoNodeData::ExternalGraphic { .. }), ContentSize::Length(width)) => {
                    width.as_length()
                }
                _ => None,
            };
            [
                specified_width(style),
                fixed(style.dimensions.inline_progression.optimum),
                content_width,
            ]
            .into_iter()
            .flatten()
            .find(|width| *width > Length::ZERO)
        };
        fo_tree
            .children(float_node_id)
            .into_iter()
            .find_map(width)
            .unwrap_or(container_width / 3)
    }

    /// Lay out the `fo:static-content` of a region: header, footer or one of the
    /// sidebars.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn layout_static_content_in_rect(
        &self,
        fo_tree: FoView<'_>,
        node_id: NodeId,
        area_tree: &mut AreaTree,
        page_area_id: AreaId,
        static_rect: Rect,
        area_type: AreaType,
        resolver: &mut PageNumberResolver,
        markers: &PageMarkerView,
    ) -> Result<AreaId> {
        let style = fo_tree.style(node_id);
        let region_traits = TraitSet {
            color: Some(style.text.color),
            background_color: Some(style.background.color),
            ..TraitSet::default()
        };
        let area = Area::new(area_type, static_rect).with_traits(region_traits);
        let area_id = append(area_tree, page_area_id, area)?;
        let mut y = Length::ZERO;
        self.stack_blocks(
            fo_tree,
            node_id,
            area_tree,
            area_id,
            &mut y,
            Frame::reference_area(static_rect.width),
            resolver,
            Some(markers),
        )?;
        Ok(area_id)
    }
}

const EMPTY_FLOAT_HEIGHT: Length = Length::from_millipoints(50_000);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::area::AreaType;
    use crate::layout::test_support::{areas, body, children, document, sequence, text};
    use fop_core::FoTree;

    const MASTER: &str = r#"<fo:simple-page-master master-name="m" page-width="400pt" page-height="600pt"><fo:region-body/><fo:region-before extent="50pt"/></fo:simple-page-master>"#;

    /// The text in the header of a page whose body has a marker of the class
    /// `chap`
    fn header(static_content: &str) -> (AreaTree, String) {
        let header = format!(
            r#"<fo:static-content flow-name="xsl-region-before">{static_content}</fo:static-content>"#
        );
        let flow = body(
            r#"<fo:block><fo:marker marker-class-name="chap"><fo:block>Chapter Title</fo:block></fo:marker>body text</fo:block>"#,
        );
        let tree = sequence(MASTER, &(header + &flow));
        let tree = LayoutEngine::new().layout(&tree).expect("test: layout");
        let (page, _) = tree.root().expect("test: a page");
        let headers = children(&tree, page, AreaType::Header);
        assert_eq!(headers.len(), 1);
        let text = text(&tree, headers[0]);
        (tree, text)
    }

    #[test]
    fn retrieve_marker_direct_child_of_static_content_resolves() {
        let (_, text) = header(r#"<fo:retrieve-marker retrieve-class-name="chap"/>"#);
        assert_eq!(text, "Chapter Title");
    }

    #[test]
    fn retrieve_marker_nested_in_block_within_static_content_resolves() {
        let (_, text) =
            header(r#"<fo:block><fo:retrieve-marker retrieve-class-name="chap"/></fo:block>"#);
        assert_eq!(text, "Chapter Title");
    }

    /// The header is there, but nothing is in it.
    #[test]
    fn retrieve_marker_nested_with_no_matching_marker_contributes_nothing() {
        let (tree, text) = header(
            r#"<fo:block><fo:retrieve-marker retrieve-class-name="nonexistent-class"/></fo:block>"#,
        );
        assert_eq!(text, "");
        let texts = areas(&tree, AreaType::Text);
        let texts: Vec<_> = texts
            .iter()
            .filter_map(|area| area.text_content())
            .collect();
        assert_eq!(texts, ["body text"]);
    }

    fn geometry(tree: &FoTree) -> PageRegionGeometry {
        LayoutEngine::new().extract_page_region_geometry(FoView::new(tree), "m")
    }

    /// The position and the size of a region in points
    fn points(rect: Rect) -> [f64; 4] {
        [rect.x, rect.y, rect.width, rect.height].map(Length::to_pt)
    }

    #[test]
    fn test_page_region_geometry_from_simple_page_master() {
        let master = r#"<fo:simple-page-master master-name="m" page-width="595pt" page-height="842pt" margin="50pt 60pt"><fo:region-body/><fo:region-before extent="30pt"/><fo:region-after extent="20pt"/><fo:region-start extent="50pt"/><fo:region-end extent="40pt"/></fo:simple-page-master>"#;
        let geometry = geometry(&document(master, ""));
        assert_eq!(geometry.page_width, Length::from_pt(595.0));
        assert_eq!(geometry.page_height, Length::from_pt(842.0));
        // Content area: x=60, y=50, w=595-120=475, h=842-100=742
        assert_eq!(points(geometry.before_rect), [60.0, 50.0, 475.0, 30.0]);
        // y = 50 + 742 - 20
        assert_eq!(points(geometry.after_rect), [60.0, 772.0, 475.0, 20.0]);
        // y = 50 + 30, h = 742 - 30 - 20
        assert_eq!(points(geometry.start_rect), [60.0, 80.0, 50.0, 692.0]);
        // x = 60 + 475 - 40
        assert_eq!(points(geometry.end_rect), [495.0, 80.0, 40.0, 692.0]);
        // x = 60 + 50, w = 475 - 50 - 40
        assert_eq!(points(geometry.body_rect), [110.0, 80.0, 385.0, 692.0]);
    }

    /// Margins in percent refer to the width of the page, and extents to its size
    /// in the direction of the extent (XSL-FO 1.1 sections 7.11 and 7.27.4).
    #[test]
    fn page_geometry_in_percent_and_font_sizes() {
        let master = r#"<fo:simple-page-master master-name="m" page-width="200pt" page-height="500pt" margin-left="10%" margin-top="1em" font-size="8pt"><fo:region-body column-count="2" column-gap="5pt"/><fo:region-before extent="10%"/><fo:region-start extent="10%"/></fo:simple-page-master>"#;
        let geometry = geometry(&document(master, ""));
        assert_eq!(points(geometry.before_rect), [20.0, 8.0, 180.0, 50.0]);
        assert_eq!(points(geometry.start_rect), [20.0, 58.0, 20.0, 442.0]);
        assert_eq!(points(geometry.body_rect), [40.0, 58.0, 160.0, 442.0]);
        assert_eq!(geometry.column_count, 2);
        assert_eq!(geometry.column_gap, Length::from_pt(5.0));
    }

    /// Both have to be zero for this region (XSL-FO 1.1 section 6.4.14). They
    /// used to move the body out of the page, together with its text.
    #[test]
    fn borders_and_padding_of_the_body_have_no_effect() {
        for (margin, expected) in [
            ("", [0.0, 0.0, 200.0, 500.0]),
            ("margin='30pt 20pt'", [20.0, 30.0, 160.0, 440.0]),
            ("margin-left='20pt'", [20.0, 0.0, 180.0, 500.0]),
        ] {
            let master = format!(
                r#"<fo:simple-page-master master-name="m" page-width="200pt" page-height="500pt"><fo:region-body padding="10pt" border="5pt solid red" {margin}/></fo:simple-page-master>"#
            );
            let geometry = geometry(&document(&master, ""));
            assert_eq!(points(geometry.body_rect), expected, "{margin}");
        }
    }
}
