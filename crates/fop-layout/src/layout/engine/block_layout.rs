//! Block-level layout methods for the layout engine.
//!
//! Handles `fo:block`, `fo:block-container` and what they contain, in
//! single-column and multi-column contexts.

use crate::area::{Area, AreaId, AreaTree, AreaType, ChildFlow, TraitSet};
use crate::layout::properties::{keep_constraint, line_height, space, text_align, traits};
use crate::layout::view::{FoView, Frame, RetrievedStyles};
use crate::layout::{BlockLayoutContext, BreakValue, PageNumberResolver, TextAlign};
use fop_core::{FoNodeData, NodeId};
use fop_types::{Length, Rect, Result};

use super::inline_layout::InlineContext;
use super::markers::PageMarkerView;
use super::types::MultiColumnLayout;
use super::LayoutEngine;

/// The content of a block while it is being filled
pub(super) struct BlockContent<'m> {
    /// The area of the block
    pub(super) area: AreaId,
    /// The area that the block is in
    pub(super) parent_area: AreaId,
    pub(super) frame: Frame,
    /// The height of its lines
    pub(super) line_height: Length,
    pub(super) text_align: TextAlign,
    text_indent: Length,
    /// In static content, the markers of the page
    markers: Option<&'m PageMarkerView<'m>>,
    /// The vertical position after the content so far
    y: Length,
    is_first_line: bool,
    contains_blocks: bool,
}

impl BlockContent<'_> {
    /// The indent of the current line
    pub(super) fn line_indent(&self) -> Length {
        if self.is_first_line {
            self.text_indent
        } else {
            Length::ZERO
        }
    }

    /// The rectangle of the current line
    pub(super) fn line(&self) -> Rect {
        let indent = self.line_indent();
        let width = self.frame.width() - indent;
        Rect::new(indent, self.y, width, self.line_height)
    }

    fn end_line(&mut self) {
        self.y += self.line_height;
        self.is_first_line = false;
    }
}

impl LayoutEngine<'_> {
    /// Lay out a block-level object with its top edge (before `space-before`) at
    /// `y_offset` in an area that fills `frame`.
    ///
    /// In static content, `markers` has what `fo:retrieve-marker` retrieves.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::layout) fn layout_block(
        &self,
        fo_tree: FoView<'_>,
        node_id: NodeId,
        area_tree: &mut AreaTree,
        parent_area: AreaId,
        y_offset: Length,
        frame: Frame,
        resolver: &mut PageNumberResolver,
        markers: Option<&PageMarkerView>,
    ) -> Result<Option<AreaId>> {
        match fo_tree.data(node_id) {
            Some(FoNodeData::Block | FoNodeData::BlockContainer) => {
                let style = fo_tree.style(node_id);
                let inner = frame.indented(style);
                let mut block_ctx = BlockLayoutContext::new(inner.width());
                block_ctx.current_y = y_offset;
                let mut block_rect = block_ctx.allocate_with_spacing(
                    inner.width(),
                    line_height(style),
                    space(&style.margin.space_before, frame.width()),
                    space(&style.margin.space_after, frame.width()),
                );
                block_rect.x = frame.offset_of(inner);
                self.emit_block(
                    fo_tree,
                    node_id,
                    area_tree,
                    parent_area,
                    block_rect,
                    inner,
                    resolver,
                    markers,
                )
                .map(Some)
            }
            Some(FoNodeData::Table) => self
                .layout_table_node(
                    fo_tree,
                    node_id,
                    area_tree,
                    parent_area,
                    y_offset,
                    frame,
                    resolver,
                    markers,
                )
                .map(Some),
            Some(FoNodeData::ListBlock) => self
                .layout_list_block(
                    fo_tree,
                    node_id,
                    area_tree,
                    parent_area,
                    y_offset,
                    frame,
                    resolver,
                    markers,
                )
                .map(Some),
            _ => Ok(None),
        }
    }

    /// Lay out the block-level children of `node_id` from `y` on, which is left at
    /// the bottom edge of the last one.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn stack_blocks(
        &self,
        fo_tree: FoView<'_>,
        node_id: NodeId,
        area_tree: &mut AreaTree,
        area_id: AreaId,
        y: &mut Length,
        frame: Frame,
        resolver: &mut PageNumberResolver,
        markers: Option<&PageMarkerView>,
    ) -> Result<()> {
        for child_id in fo_tree.children(node_id) {
            if let Some((marker, styles)) = retrieve(fo_tree, child_id, markers) {
                let fo_tree = fo_tree.with_retrieved(&styles);
                // A marker is in a flow, where nothing is retrieved.
                self.stack_blocks(
                    fo_tree, marker, area_tree, area_id, y, frame, resolver, None,
                )?;
                continue;
            }
            let child = self.layout_block(
                fo_tree, child_id, area_tree, area_id, *y, frame, resolver, markers,
            )?;
            if let Some(child) = child.and_then(|id| area_tree.get(id)) {
                *y = bottom(&child.area);
            }
        }
        Ok(())
    }

    /// Create the area of an `fo:block` or `fo:block-container` at `rect`, which
    /// is one line high, and fill it.
    #[allow(clippy::too_many_arguments)]
    fn emit_block(
        &self,
        fo_tree: FoView<'_>,
        node_id: NodeId,
        area_tree: &mut AreaTree,
        parent_area: AreaId,
        rect: Rect,
        frame: Frame,
        resolver: &mut PageNumberResolver,
        markers: Option<&PageMarkerView>,
    ) -> Result<AreaId> {
        let style = fo_tree.style(node_id);
        let mut area = Area::new(AreaType::Block, rect)
            .with_traits(traits(style))
            .with_widows(count(style.stacking.widows))
            .with_orphans(count(style.stacking.orphans));
        let keep = keep_constraint(style);
        if keep.has_constraint() {
            area = area.with_keep_constraint(keep);
        }
        let break_before = BreakValue::from(style.breaks.before);
        if break_before.forces_break() {
            area = area.with_break_before(break_before);
        }
        let break_after = BreakValue::from(style.breaks.after);
        if break_after.forces_break() {
            area = area.with_break_after(break_after);
        }
        let area_id = append(area_tree, parent_area, area)?;

        // The content of a container is measured from the container.
        let frame = match fo_tree.data(node_id) {
            Some(FoNodeData::BlockContainer) => Frame::reference_area(frame.width()),
            _ => frame,
        };
        let mut content = BlockContent {
            area: area_id,
            parent_area,
            frame,
            line_height: line_height(style),
            text_align: text_align(style),
            text_indent: style.text.indent.resolve(frame.width()),
            markers,
            y: Length::ZERO,
            is_first_line: true,
            contains_blocks: false,
        };
        self.fill_block(fo_tree, node_id, area_tree, &mut content, resolver)?;

        // A block without content is one line high, like before it was filled.
        let height = if content.contains_blocks {
            content.y
        } else {
            content.y.max(content.line_height)
        };
        if let Some(block) = area_tree.get_mut(area_id) {
            block.area.geometry.height = height;
            if content.contains_blocks {
                block.area.child_flow = ChildFlow::Stacked;
            }
        }
        if let Some(id) = fo_tree.get(node_id).and_then(|node| node.id.clone()) {
            resolver.register_element(id, area_id);
        }
        Ok(area_id)
    }

    /// Add the children of `node_id` to a block. The node is the block, or a
    /// marker that is retrieved in it.
    fn fill_block(
        &self,
        fo_tree: FoView<'_>,
        node_id: NodeId,
        area_tree: &mut AreaTree,
        content: &mut BlockContent<'_>,
        resolver: &mut PageNumberResolver,
    ) -> Result<()> {
        for child_id in fo_tree.children(node_id) {
            let Some(data) = fo_tree.data(child_id) else {
                continue;
            };
            let line_traits = || TraitSet {
                text_align: Some(content.text_align),
                ..traits(fo_tree.style(child_id))
            };
            match data {
                FoNodeData::Text(text) => {
                    let end = self.emit_text_lines(
                        area_tree,
                        content.area,
                        text,
                        &line_traits(),
                        content.text_align,
                        content.frame.width(),
                        content.line_indent(),
                        content.y,
                        content.line_height,
                    )?;
                    // White space emits nothing, and must not take the indent of
                    // the first line.
                    if let Some(end) = end {
                        content.is_first_line = false;
                        content.y = end;
                    }
                }
                FoNodeData::Inline | FoNodeData::BasicLink { .. } => {
                    let context = InlineContext::of_block(content);
                    if self.layout_inline(fo_tree, child_id, area_tree, content, &context)? {
                        content.end_line();
                    }
                }
                FoNodeData::Leader => {
                    self.layout_leader(fo_tree, child_id, area_tree, content)?;
                    content.end_line();
                }
                FoNodeData::PageNumberCitation { ref_id } => {
                    // The number is filled in when all pages are known.
                    let area =
                        Area::text(content.line(), "0".to_string()).with_traits(line_traits());
                    let citation = append(area_tree, content.area, area)?;
                    resolver.register_citation(citation, ref_id.clone());
                    content.end_line();
                }
                FoNodeData::PageNumber => {
                    let number = resolver.current_page().to_string();
                    let area = Area::text(content.line(), number).with_traits(line_traits());
                    append(area_tree, content.area, area)?;
                    content.end_line();
                }
                FoNodeData::Footnote => {
                    self.layout_footnote(fo_tree, child_id, area_tree, content, resolver)?;
                    content.end_line();
                }
                FoNodeData::Block
                | FoNodeData::BlockContainer
                | FoNodeData::ListBlock
                | FoNodeData::Table => {
                    let area = self.layout_block(
                        fo_tree,
                        child_id,
                        area_tree,
                        content.area,
                        content.y,
                        content.frame,
                        resolver,
                        content.markers,
                    )?;
                    if let Some(area) = area.and_then(|id| area_tree.get(id)) {
                        content.y = bottom(&area.area);
                        content.contains_blocks = true;
                        content.is_first_line = false;
                    }
                }
                FoNodeData::RetrieveMarker { .. } => {
                    if let Some((marker, styles)) = retrieve(fo_tree, child_id, content.markers) {
                        let fo_tree = fo_tree.with_retrieved(&styles);
                        // A marker is in a flow, where nothing is retrieved.
                        let markers = content.markers.take();
                        self.fill_block(fo_tree, marker, area_tree, content, resolver)?;
                        content.markers = markers;
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Place an `fo:block` or `fo:block-container` that holds a single run of
    /// lines into the **current** column of `multi_col` under
    /// `parent_area`, laying out its content and advancing the column cursor by
    /// the block's resolved height.
    ///
    /// Column selection, inter-block spacing (`space-before` / `space-after`) and
    /// column / page breaks are the responsibility of the paginator
    /// (`pagination.rs`).
    pub(super) fn emit_multicolumn_block(
        &self,
        fo_tree: FoView<'_>,
        node_id: NodeId,
        area_tree: &mut AreaTree,
        parent_area: AreaId,
        multi_col: &mut MultiColumnLayout,
        resolver: &mut PageNumberResolver,
    ) -> Result<AreaId> {
        let column = Frame::reference_area(multi_col.column_width());
        let style = fo_tree.style(node_id);
        let inner = column.indented(style);
        let line_height = line_height(style);
        let (x, y) = multi_col.allocate(line_height);
        let rect = Rect::new(x + column.offset_of(inner), y, inner.width(), line_height);
        let area_id = self.emit_block(
            fo_tree,
            node_id,
            area_tree,
            parent_area,
            rect,
            inner,
            resolver,
            None,
        )?;
        // One line is allocated already.
        if let Some(block) = area_tree.get(area_id) {
            multi_col.column_y += (block.area.height() - line_height).max(Length::ZERO);
        }
        Ok(area_id)
    }
}

/// The marker that `node_id` retrieves, if it is an `fo:retrieve-marker`
///
/// The children of the marker take the place of the object that retrieves it, and
/// inherit from there (XSL-FO 1.1 section 6.13.6). Their styles come along.
fn retrieve(
    fo_tree: FoView<'_>,
    node_id: NodeId,
    markers: Option<&PageMarkerView>,
) -> Option<(NodeId, RetrievedStyles)> {
    let Some(FoNodeData::RetrieveMarker {
        retrieve_class_name,
        retrieve_position,
        retrieve_boundary,
    }) = fo_tree.data(node_id)
    else {
        return None;
    };
    let marker = markers?.resolve(retrieve_class_name, *retrieve_position, *retrieve_boundary)?;
    Some((marker, fo_tree.retrieved_styles(marker, node_id)))
}

/// `orphans` or `widows` as the area tree has them
fn count(lines: u32) -> i32 {
    i32::try_from(lines).unwrap_or(i32::MAX)
}

/// The position of the bottom edge of an area in its parent
pub(super) fn bottom(area: &Area) -> Length {
    area.geometry.y + area.height()
}

/// Add an area as the last child of `parent`.
pub(super) fn append(area_tree: &mut AreaTree, parent: AreaId, area: Area) -> Result<AreaId> {
    let id = area_tree.add_area(area);
    area_tree
        .append_child(parent, id)
        .map_err(fop_types::FopError::Generic)?;
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::test_support::{areas, body, children, flow, node, sequence, text};

    /// The size of the area of the block with the id `b`
    fn block_height(content: &str) -> f64 {
        let tree = flow(content);
        let mut areas = AreaTree::new();
        let page = Rect::new(
            Length::ZERO,
            Length::ZERO,
            Length::from_pt(400.0),
            Length::from_pt(600.0),
        );
        let parent = areas.add_area(Area::new(AreaType::Page, page));
        let id = LayoutEngine::new()
            .layout_block(
                FoView::new(&tree),
                node(&tree, "b"),
                &mut areas,
                parent,
                Length::ZERO,
                Frame::reference_area(page.width),
                &mut PageNumberResolver::new(),
                None,
            )
            .expect("test: layout")
            .expect("test: an area");
        areas.get(id).expect("test: the area").area.height().to_pt()
    }

    #[test]
    fn test_layout_block_uses_line_height_property() {
        let block = r#"<fo:block id="b" font-size="12pt" line-height="18pt"/>"#;
        assert_eq!(block_height(block), 18.0);
    }

    #[test]
    fn test_layout_block_falls_back_to_font_size_when_line_height_absent() {
        assert_eq!(block_height(r#"<fo:block id="b" font-size="14pt"/>"#), 14.0);
    }

    /// The initial font size is `medium`, 12pt here (XSL-FO 1.1 section 7.9.4).
    #[test]
    fn test_layout_block_defaults_to_12pt_when_neither_set() {
        assert_eq!(block_height(r#"<fo:block id="b"/>"#), 12.0);
    }

    #[test]
    fn test_layout_block_unitless_line_height_multiplier() {
        let block = r#"<fo:block id="b" font-size="10pt" line-height="1.5"/>"#;
        assert_eq!(block_height(block), 15.0);
    }

    /// A number is inherited as such, while a length or percentage is inherited
    /// as the length that it is there (XSL-FO 1.1 section 7.16.4).
    #[test]
    fn inherited_line_heights() {
        for (line_height, expected) in [("1.5", 30.0), ("150%", 15.0), ("1.5em", 15.0)] {
            let content = format!(
                r#"<fo:block font-size="10pt" line-height="{line_height}"><fo:block id="b" font-size="20pt"/></fo:block>"#
            );
            assert_eq!(block_height(&content), expected, "{line_height}");
        }
    }

    /// The heights of the blocks of a flow with two columns
    fn heights_in_columns(blocks: &str) -> Vec<f64> {
        let master = r#"<fo:simple-page-master master-name="m" page-width="412pt" page-height="600pt"><fo:region-body column-count="2" column-gap="12pt"/></fo:simple-page-master>"#;
        let tree = sequence(master, &body(blocks));
        let tree = LayoutEngine::new().layout(&tree).expect("test: layout");
        let blocks = areas(&tree, AreaType::Block);
        assert!(blocks.iter().all(|area| area.width().to_pt() == 200.0));
        blocks.iter().map(|area| area.height().to_pt()).collect()
    }

    #[test]
    fn test_layout_block_multicolumn_uses_line_height_property() {
        let block = r#"<fo:block font-size="12pt" line-height="18pt"/>"#;
        assert_eq!(heights_in_columns(block), [18.0]);
    }

    #[test]
    fn test_layout_block_multicolumn_falls_back_to_font_size() {
        assert_eq!(
            heights_in_columns(r#"<fo:block font-size="16pt"/>"#),
            [16.0]
        );
    }

    /// The content of a marker may contain an `fo:retrieve-marker` for the marker
    /// itself, which must not go on for ever.
    #[test]
    fn a_marker_that_retrieves_itself_ends() {
        let master = r#"<fo:simple-page-master master-name="m" page-width="400pt" page-height="600pt"><fo:region-body/><fo:region-before extent="50pt"/></fo:simple-page-master>"#;
        let retrieve = r#"<fo:retrieve-marker retrieve-class-name="c"/>"#;
        let header = format!(
            r#"<fo:static-content flow-name="xsl-region-before"><fo:block>{retrieve}</fo:block></fo:static-content>"#
        );
        let flow = body(&format!(
            r#"<fo:block><fo:marker marker-class-name="c"><fo:block>once{retrieve}</fo:block></fo:marker>text</fo:block>"#
        ));
        let tree = sequence(master, &(header + &flow));
        let tree = LayoutEngine::new().layout(&tree).expect("test: layout");
        let (page, _) = tree.root().expect("test: a page");
        let headers = children(&tree, page, AreaType::Header);
        assert_eq!(headers.len(), 1);
        assert_eq!(text(&tree, headers[0]), "once");
    }
}
