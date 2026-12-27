//! Layout of `fo:list-block` and of block-level content nested in blocks.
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
use crate::layout::{
    extract_end_indent, extract_keep_constraint, extract_space_after, extract_space_before,
    extract_start_indent, extract_traits, ListLayout, PageNumberResolver,
};
use fop_core::legacy::{FoArena, FoNodeData, NodeId, PropertyId, PropertyList};
use fop_types::{Length, Rect, Result};

use super::LayoutEngine;

/// Whether `data` is a flow object that [`LayoutEngine::layout_block`] lays out
/// as a block-level area of its own.
fn is_block_level(data: &FoNodeData) -> bool {
    matches!(
        data,
        FoNodeData::Block { .. }
            | FoNodeData::BlockContainer { .. }
            | FoNodeData::ListBlock { .. }
            | FoNodeData::Table { .. }
    )
}

/// Whether a flow child is made of block-level parts (a list, a table, or a
/// block containing such objects) rather than of a single run of lines.
pub(in crate::layout) fn has_nested_blocks(fo_tree: &FoArena, node_id: NodeId) -> bool {
    match fo_tree.get(node_id).map(|node| &node.data) {
        Some(FoNodeData::ListBlock { .. } | FoNodeData::Table { .. }) => true,
        Some(FoNodeData::Block { .. } | FoNodeData::BlockContainer { .. }) => fo_tree
            .children(node_id)
            .into_iter()
            .filter_map(|id| fo_tree.get(id))
            .any(|child| is_block_level(&child.data)),
        _ => false,
    }
}

/// The indent `property` that applies to `node_id`, measured from the reference
/// area: the length given on the node or its nearest ancestor that has one.
///
/// The label and body of a list item start afresh, because the list geometry
/// positions them.
fn effective_indent(fo_tree: &FoArena, node_id: NodeId, property: PropertyId) -> Length {
    let mut current = Some(node_id);
    while let Some(node) = current.and_then(|id| fo_tree.get(id)) {
        if let Some(indent) = own_indent(node.data.properties(), property) {
            return indent;
        }
        if matches!(
            node.data,
            FoNodeData::ListItemLabel { .. }
                | FoNodeData::ListItemBody { .. }
                | FoNodeData::TableCell { .. }
                | FoNodeData::Flow { .. }
                | FoNodeData::StaticContent { .. }
        ) {
            break;
        }
        current = node.parent;
    }
    Length::ZERO
}

/// The indent given on an element itself; `body-start()` and other functions do
/// not count as a length.
fn own_indent(properties: Option<&PropertyList>, property: PropertyId) -> Option<Length> {
    let properties = properties.filter(|p| p.is_explicit(property))?;
    properties.get(property).ok()?.as_length()
}

impl LayoutEngine {
    /// Lay out a `fo:list-block` with its top edge (before `space-before`) at
    /// `y_offset` and return the list area.
    ///
    /// The area's height includes `space-after`, so whatever follows is stacked
    /// below it.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn layout_list_block(
        &self,
        fo_tree: &FoArena,
        node_id: NodeId,
        properties: &PropertyList,
        area_tree: &mut AreaTree,
        parent_area: Option<AreaId>,
        y_offset: Length,
        available_width: Length,
        resolver: &mut PageNumberResolver,
    ) -> Result<Option<AreaId>> {
        let length = |id: PropertyId, default: f64| {
            properties
                .get(id)
                .ok()
                .and_then(|v| v.as_length())
                .unwrap_or(Length::from_pt(default))
        };
        // Defaults per XSL-FO 1.1 §7.30.11 and §7.30.12.
        let distance = length(PropertyId::ProvisionalDistanceBetweenStarts, 24.0);
        let separation = length(PropertyId::ProvisionalLabelSeparation, 6.0);

        let start_indent = extract_start_indent(properties);
        let width = available_width - start_indent - extract_end_indent(properties);
        let list_layout = ListLayout::new(width)
            .with_label_width((distance - separation).max(Length::ZERO))
            .with_label_separation(separation)
            .with_body_start(distance);

        let rect = Rect::new(
            start_indent,
            y_offset + extract_space_before(properties),
            width,
            Length::ZERO,
        );
        let list_id = self.add_nested_area(
            area_tree,
            parent_area,
            rect,
            Some(properties),
            ChildFlow::Stacked,
        )?;

        let mut item_y = Length::ZERO;
        for child_id in fo_tree.children(node_id) {
            let is_item = fo_tree
                .get(child_id)
                .is_some_and(|child| matches!(child.data, FoNodeData::ListItem { .. }));
            if is_item {
                item_y = self.layout_list_item(
                    fo_tree,
                    child_id,
                    area_tree,
                    list_id,
                    item_y,
                    effective_indent(fo_tree, node_id, PropertyId::StartIndent),
                    width,
                    &list_layout,
                    resolver,
                )?;
            }
        }

        if let Some(list) = area_tree.get_mut(list_id) {
            list.area.geometry.height = item_y + extract_space_after(properties);
        }
        register_id(fo_tree, node_id, list_id, resolver);
        Ok(Some(list_id))
    }

    /// Lay out one `fo:list-item` at `y_offset` inside the list area and return
    /// the offset at which the next item starts.
    #[allow(clippy::too_many_arguments)]
    fn layout_list_item(
        &self,
        fo_tree: &FoArena,
        item_id: NodeId,
        area_tree: &mut AreaTree,
        list_id: AreaId,
        y_offset: Length,
        list_start_indent: Length,
        list_width: Length,
        list_layout: &ListLayout,
        resolver: &mut PageNumberResolver,
    ) -> Result<Length> {
        let properties = fo_tree.get(item_id).and_then(|n| n.data.properties());
        let space_before = properties.map_or(Length::ZERO, extract_space_before);
        let space_after = properties.map_or(Length::ZERO, extract_space_after);

        let item_y = y_offset + space_before;
        let item_area_id = self.add_nested_area(
            area_tree,
            Some(list_id),
            Rect::new(Length::ZERO, item_y, list_width, Length::ZERO),
            properties,
            ChildFlow::SideBySide,
        )?;
        register_id(fo_tree, item_id, item_area_id, resolver);

        let mut item_height = Length::ZERO;
        for part_id in fo_tree.children(item_id) {
            let Some(part) = fo_tree.get(part_id) else {
                continue;
            };
            let (x, width) = match &part.data {
                FoNodeData::ListItemLabel { .. } => (Length::ZERO, list_layout.label_end()),
                FoNodeData::ListItemBody { properties } => {
                    // `body-start()` is the usual start-indent. An explicit
                    // length, measured from the reference area, overrides it.
                    match own_indent(Some(properties), PropertyId::StartIndent) {
                        Some(indent) => {
                            let x = indent - list_start_indent;
                            (x, list_width - x)
                        }
                        None => (list_layout.body_start(), list_layout.body_width()),
                    }
                }
                _ => continue,
            };
            let part_area_id = self.add_nested_area(
                area_tree,
                Some(item_area_id),
                Rect::new(x, Length::ZERO, width, Length::ZERO),
                None,
                ChildFlow::Stacked,
            )?;
            register_id(fo_tree, part_id, part_area_id, resolver);

            let mut height = Length::ZERO;
            for content_id in fo_tree.children(part_id) {
                if let Some(bottom) = self.layout_nested_block(
                    fo_tree,
                    content_id,
                    area_tree,
                    part_area_id,
                    height,
                    width,
                    resolver,
                )? {
                    height = bottom;
                }
            }
            if let Some(node) = area_tree.get_mut(part_area_id) {
                node.area.geometry.height = height;
            }
            item_height = item_height.max(height);
        }

        if let Some(node) = area_tree.get_mut(item_area_id) {
            node.area.geometry.height = item_height;
        }
        Ok(item_y + item_height + space_after)
    }

    /// Lay out the block-level child `node_id` of an area that is `width` wide;
    /// returns the child's bottom edge, or `None` when it produced no area.
    ///
    /// Indents are measured from the reference area, not from the parent, so an
    /// indent given on the child shifts it by the difference to its parent's.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn layout_nested_block(
        &self,
        fo_tree: &FoArena,
        node_id: NodeId,
        area_tree: &mut AreaTree,
        parent_area: AreaId,
        y_offset: Length,
        width: Length,
        resolver: &mut PageNumberResolver,
    ) -> Result<Option<Length>> {
        // `layout_block` applies the child's indent in full, so compensate for
        // the part that the parent area already accounts for. Tables ignore
        // indents and always span the width they are given.
        let node = fo_tree.get(node_id);
        let parent = node.and_then(|n| n.parent);
        let properties = node
            .filter(|n| !matches!(n.data, FoNodeData::Table { .. }))
            .and_then(|n| n.data.properties());
        let start = match own_indent(properties, PropertyId::StartIndent).and(parent) {
            Some(parent) => effective_indent(fo_tree, parent, PropertyId::StartIndent),
            None => properties.map_or(Length::ZERO, extract_start_indent),
        };
        let end = match own_indent(properties, PropertyId::EndIndent).and(parent) {
            Some(parent) => effective_indent(fo_tree, parent, PropertyId::EndIndent),
            None => properties.map_or(Length::ZERO, extract_end_indent),
        };
        let area_id = self.layout_block(
            fo_tree,
            node_id,
            area_tree,
            parent_area,
            y_offset,
            width + start + end,
            resolver,
        )?;
        Ok(area_id.and_then(|id| area_tree.get_mut(id)).map(|node| {
            node.area.geometry.x -= start;
            node.area.geometry.y + node.area.height()
        }))
    }

    /// Append an area for a list part, carrying the traits and keep constraints
    /// of `properties` when given.
    fn add_nested_area(
        &self,
        area_tree: &mut AreaTree,
        parent: Option<AreaId>,
        rect: Rect,
        properties: Option<&PropertyList>,
        child_flow: ChildFlow,
    ) -> Result<AreaId> {
        let mut area = Area::new(AreaType::Block, rect).with_child_flow(child_flow);
        if let Some(properties) = properties {
            area = area.with_traits(extract_traits(properties));
            let keep = extract_keep_constraint(properties);
            if keep.has_constraint() {
                area = area.with_keep_constraint(keep);
            }
        }
        let id = area_tree.add_area(area);
        if let Some(parent) = parent {
            area_tree
                .append_child(parent, id)
                .map_err(fop_types::FopError::Generic)?;
        }
        Ok(id)
    }
}

fn register_id(
    fo_tree: &FoArena,
    node_id: NodeId,
    area_id: AreaId,
    resolver: &mut PageNumberResolver,
) {
    if let Some(id) = fo_tree.get(node_id).and_then(|node| node.id.clone()) {
        resolver.register_element(id, area_id);
    }
}
