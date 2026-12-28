//! Layout of `fo:list-block`.
//!
//! A list becomes a stack of item areas; each item holds a label area and a body
//! area side by side:
//!
//! ```text
//! list (Stacked) ─ item (SideBySide) ─┬─ label (Stacked) ─ blocks…
//!                                     └─ body  (Stacked) ─ blocks…
//! ```
//!
//! The [`ChildFlow`] tags let the paginator break a list between items and, when
//! a single item is too tall, inside its label and body.

use crate::area::{Area, AreaId, AreaTree, AreaType, ChildFlow};
use crate::layout::properties::{keep_constraint, space, traits};
use crate::layout::view::{FoView, Frame};
use crate::layout::PageNumberResolver;
use fop_core::style::ComputedStyle;
use fop_core::{FoNodeData, NodeId};
use fop_types::{Length, Rect, Result};

use super::block_layout::append;
use super::markers::PageMarkerView;
use super::LayoutEngine;

/// Whether `data` is a flow object that [`LayoutEngine::layout_block`] lays out
/// as a block-level area of its own.
fn is_block_level(data: &FoNodeData) -> bool {
    matches!(
        data,
        FoNodeData::Block | FoNodeData::BlockContainer | FoNodeData::ListBlock | FoNodeData::Table
    )
}

/// Whether a flow child is made of block-level parts (a list, a table, or a
/// block containing such objects) rather than of a single run of lines.
pub(in crate::layout) fn has_nested_blocks(fo_tree: FoView<'_>, node_id: NodeId) -> bool {
    match fo_tree.data(node_id) {
        Some(FoNodeData::ListBlock | FoNodeData::Table) => true,
        Some(FoNodeData::Block | FoNodeData::BlockContainer) => fo_tree
            .children(node_id)
            .into_iter()
            .filter_map(|id| fo_tree.data(id))
            .any(is_block_level),
        _ => false,
    }
}

impl LayoutEngine<'_> {
    /// Lay out a `fo:list-block` with its top edge (before `space-before`) at
    /// `y_offset` and return the list area.
    ///
    /// The area's height includes `space-after`, so whatever follows is stacked
    /// below it.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn layout_list_block(
        &self,
        fo_tree: FoView<'_>,
        node_id: NodeId,
        area_tree: &mut AreaTree,
        parent_area: AreaId,
        y_offset: Length,
        frame: Frame,
        resolver: &mut PageNumberResolver,
        markers: Option<&PageMarkerView>,
    ) -> Result<AreaId> {
        let style = fo_tree.style(node_id);
        let list_frame = frame.indented(style);
        let y = y_offset + space(&style.margin.space_before, frame.width());
        let area = styled_area(list_rect(frame, list_frame, y), style, ChildFlow::Stacked);
        let list_id = append(area_tree, parent_area, area)?;

        let mut item_y = Length::ZERO;
        for child_id in fo_tree.children(node_id) {
            if let Some(FoNodeData::ListItem) = fo_tree.data(child_id) {
                item_y = self.layout_list_item(
                    fo_tree, child_id, area_tree, list_id, item_y, list_frame, resolver, markers,
                )?;
            }
        }

        if let Some(list) = area_tree.get_mut(list_id) {
            let space_after = space(&style.margin.space_after, frame.width());
            list.area.geometry.height = item_y + space_after;
        }
        register_id(fo_tree, node_id, list_id, resolver);
        Ok(list_id)
    }

    /// Lay out one `fo:list-item` at `y_offset` inside the list area and return
    /// the offset at which the next item starts.
    #[allow(clippy::too_many_arguments)]
    fn layout_list_item(
        &self,
        fo_tree: FoView<'_>,
        item_id: NodeId,
        area_tree: &mut AreaTree,
        list_id: AreaId,
        y_offset: Length,
        list_frame: Frame,
        resolver: &mut PageNumberResolver,
        markers: Option<&PageMarkerView>,
    ) -> Result<Length> {
        let style = fo_tree.style(item_id);
        let item_frame = list_frame.indented(style);
        let item_y = y_offset + space(&style.margin.space_before, list_frame.width());
        let rect = list_rect(list_frame, item_frame, item_y);
        let area = styled_area(rect, style, ChildFlow::SideBySide);
        let item_area_id = append(area_tree, list_id, area)?;
        register_id(fo_tree, item_id, item_area_id, resolver);

        let mut item_height = Length::ZERO;
        for part_id in fo_tree.children(item_id) {
            let Some(FoNodeData::ListItemLabel | FoNodeData::ListItemBody) = fo_tree.data(part_id)
            else {
                continue;
            };
            // `label-end()` and `body-start()` are in the computed indents, like
            // any other value of them.
            let part_frame = item_frame.indented(fo_tree.style(part_id));
            let rect = list_rect(item_frame, part_frame, Length::ZERO);
            let area = Area::new(AreaType::Block, rect).with_child_flow(ChildFlow::Stacked);
            let part_area_id = append(area_tree, item_area_id, area)?;
            register_id(fo_tree, part_id, part_area_id, resolver);

            let mut height = Length::ZERO;
            self.stack_blocks(
                fo_tree,
                part_id,
                area_tree,
                part_area_id,
                &mut height,
                part_frame,
                resolver,
                markers,
            )?;
            if let Some(node) = area_tree.get_mut(part_area_id) {
                node.area.geometry.height = height;
            }
            item_height = item_height.max(height);
        }

        if let Some(node) = area_tree.get_mut(item_area_id) {
            node.area.geometry.height = item_height;
        }
        let space_after = space(&style.margin.space_after, list_frame.width());
        Ok(item_y + item_height + space_after)
    }
}

/// The area of a list part in that of its parent, without its height
fn list_rect(parent: Frame, frame: Frame, y: Length) -> Rect {
    Rect::new(parent.offset_of(frame), y, frame.width(), Length::ZERO)
}

/// An area with the traits and keep constraints of an object
fn styled_area(rect: Rect, style: &ComputedStyle, child_flow: ChildFlow) -> Area {
    let area = Area::new(AreaType::Block, rect)
        .with_child_flow(child_flow)
        .with_traits(traits(style));
    let keep = keep_constraint(style);
    if keep.has_constraint() {
        area.with_keep_constraint(keep)
    } else {
        area
    }
}

fn register_id(
    fo_tree: FoView<'_>,
    node_id: NodeId,
    area_id: AreaId,
    resolver: &mut PageNumberResolver,
) {
    if let Some(id) = fo_tree.get(node_id).and_then(|node| node.id.clone()) {
        resolver.register_element(id, area_id);
    }
}
