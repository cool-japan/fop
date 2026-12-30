//! Lists, tables and nested blocks in the streaming engine.
//!
//! The streaming engine's own emitter handles blocks that consist of a run of
//! text. Everything built from block-level parts is laid out by the main
//! [`LayoutEngine`](crate::layout::LayoutEngine) into a scratch tree, broken
//! there by the same [`PageBreaker`], and copied piece by piece into the
//! independent page trees. Both engines therefore produce the same geometry.

use super::*;
use crate::layout::area_split::is_glued;
use std::rc::Rc;

/// A laid-out piece of a flow child, detached from any page.
pub(super) struct Fragment {
    tree: AreaTree,
    root: AreaId,
    /// Distance from the flow cursor to the end of the piece.
    height: Length,
}

impl Fragment {
    /// Copy the piece into `target` below `parent`, `(x, y)` being the flow
    /// cursor.
    fn place(&self, target: &mut AreaTree, parent: AreaId, x: Length, y: Length) -> Result<AreaId> {
        let id = copy_subtree(&self.tree, self.root, target, Some(parent))?;
        if let Some(node) = target.get_mut(id) {
            node.area.geometry.x += x;
            node.area.geometry.y += y;
        }
        Ok(id)
    }
}

/// Deep-copy the area `id` of `source` into `target`.
fn copy_subtree(
    source: &AreaTree,
    id: AreaId,
    target: &mut AreaTree,
    parent: Option<AreaId>,
) -> Result<AreaId> {
    let node = source
        .get(id)
        .ok_or_else(|| fop_types::FopError::Generic(format!("Area {} not found", id)))?;
    let copy = target.add_area(node.area.clone());
    if let Some(parent) = parent {
        target
            .append_child(parent, copy)
            .map_err(fop_types::FopError::Generic)?;
    }
    for child in source.children(id) {
        copy_subtree(source, child, target, Some(copy))?;
    }
    Ok(copy)
}

/// A flow child laid out in a scratch tree, consumed from the top piece by
/// piece.
struct Unplaced {
    tree: AreaTree,
    root: AreaId,
    space_after: Length,
}

/// What to do after offering an [`Unplaced`] child a given amount of space.
enum Offer {
    /// The piece fits (or cannot be placed any better); the rest follows, if any.
    Take(Fragment, Option<Unplaced>),
    /// Nothing fits here; try again at the top of the next page or column.
    Defer(Unplaced),
}

impl Unplaced {
    /// Cut off what fits into `available`. `at_top` is `true` when the space is
    /// a whole empty page or column, so deferring cannot help.
    fn offer(mut self, breaker: &PageBreaker, available: Length, at_top: bool) -> Result<Offer> {
        let extent = |tree: &AreaTree, id: AreaId| {
            tree.get(id).map_or((Length::ZERO, Length::ZERO), |n| {
                (n.area.geometry.y, n.area.height())
            })
        };
        let (y, height) = extent(&self.tree, self.root);
        let mut rest = None;
        if y + height > available {
            let space = (available - y).max(Length::ZERO);
            rest = breaker.split_area(&mut self.tree, self.root, space, at_top)?;
        }
        let (y, height) = extent(&self.tree, self.root);
        if rest.is_none() && y + height > available && !at_top {
            // Leading space is dropped at the top of the next page.
            if let Some(node) = self.tree.get_mut(self.root) {
                node.area.geometry.y = Length::ZERO;
            }
            return Ok(Offer::Defer(self));
        }

        let mut tree = AreaTree::new();
        let root = copy_subtree(&self.tree, self.root, &mut tree, None)?;
        let mut piece = Fragment {
            tree,
            root,
            height: y + height,
        };
        let rest = match rest {
            Some(continuation) => {
                if let Some(node) = self.tree.get_mut(continuation) {
                    node.area.geometry.y = Length::ZERO;
                }
                self.root = continuation;
                Some(self)
            }
            None => {
                piece.height += self.space_after;
                None
            }
        };
        Ok(Offer::Take(piece, rest))
    }

    fn keeps_with(&self, previous: Option<&crate::area::AreaNode>) -> bool {
        is_glued(previous, self.tree.get(self.root))
    }
}

/// Where a block on the current page came from, so it can be emitted again when
/// it migrates to another page.
#[derive(Clone)]
pub(super) enum PlacedSource {
    Node(NodeId),
    Fragment(Rc<Fragment>),
}

/// Fixed inputs of a flow's pagination.
pub(super) struct FlowContext<'t> {
    pub(super) page_traits: &'t TraitSet,
    pub(super) body_traits: &'t TraitSet,
    pub(super) breaker: &'t PageBreaker,
    /// Number of the page-sequence's first page.
    pub(super) first_page_number: usize,
}

impl StreamingLayoutEngine {
    /// Lay out a flow child with the main engine, detached from any page.
    fn layout_unplaced<'b>(
        &self,
        fo_tree: &FoArena<'b>,
        node_id: NodeId,
        width: Length,
        page_number: usize,
    ) -> Result<Option<Unplaced>> {
        let mut resolver = PageNumberResolver::new();
        resolver.set_current_page(page_number);
        let mut tree = AreaTree::new();
        let region = tree.add_area(Area::new(AreaType::Region, self.body_rect()));
        let root = self.block_engine.layout_block(
            fo_tree,
            node_id,
            &mut tree,
            region,
            Length::ZERO,
            width,
            &mut resolver,
        )?;
        // A list's height already includes its space-after.
        let space_after = match fo_tree.get(node_id).map(|node| &node.data) {
            Some(FoNodeData::ListBlock { .. }) | None => Length::ZERO,
            Some(data) => data.properties().map_or(Length::ZERO, extract_space_after),
        };
        Ok(root.map(|root| Unplaced {
            tree,
            root,
            space_after,
        }))
    }

    /// Place a flow child with nested blocks at the cursor of a single-column
    /// flow, continuing on new pages as needed. Returns the new cursor.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn place_nested_block<'b>(
        &self,
        fo_tree: &FoArena<'b>,
        node_id: NodeId,
        pages: &mut Vec<PageScaffold>,
        page_blocks: &mut Vec<PlacedBlock>,
        mut current_y: Length,
        body: Size,
        context: &FlowContext<'_>,
    ) -> Result<Length> {
        let page_number = context.first_page_number + pages.len() - 1;
        let mut pending = self.layout_unplaced(fo_tree, node_id, body.width, page_number)?;
        while let Some(unplaced) = pending {
            let at_top = page_blocks.is_empty();
            match unplaced.offer(context.breaker, body.height - current_y, at_top)? {
                Offer::Take(piece, rest) => {
                    let page = current_page(pages)?;
                    let area_id =
                        piece.place(&mut page.tree, page.region_id, Length::ZERO, current_y)?;
                    current_y += piece.height;
                    page_blocks.push(PlacedBlock {
                        area_id,
                        source: PlacedSource::Fragment(Rc::new(piece)),
                    });
                    if rest.is_some() {
                        self.start_new_page(pages, context.page_traits, context.body_traits)?;
                        page_blocks.clear();
                        current_y = Length::ZERO;
                    }
                    pending = rest;
                }
                Offer::Defer(unplaced) => {
                    // Take along the preceding blocks that must stay with it.
                    let tree = &current_page(pages)?.tree;
                    let mut start = page_blocks.len();
                    if unplaced.keeps_with(page_blocks.last().and_then(|b| tree.get(b.area_id))) {
                        let ids: Vec<AreaId> = page_blocks.iter().map(|b| b.area_id).collect();
                        start = keep_group_start(context.breaker, tree, &ids);
                    }
                    if start == 0 {
                        start = page_blocks.len();
                    }
                    current_y = self.move_blocks_to_new_page(
                        fo_tree,
                        page_blocks,
                        start,
                        pages,
                        body.width,
                        context,
                    )?;
                    pending = Some(unplaced);
                }
            }
        }
        Ok(current_y)
    }

    /// Multi-column counterpart of [`Self::place_nested_block`].
    pub(super) fn place_nested_in_columns<'b>(
        &self,
        fo_tree: &FoArena<'b>,
        node_id: NodeId,
        pages: &mut Vec<PageScaffold>,
        multi_col: &mut MultiColumnLayout,
        column_height: Length,
        context: &FlowContext<'_>,
    ) -> Result<()> {
        let page_number = context.first_page_number + pages.len() - 1;
        let width = multi_col.column_width();
        let mut pending = self.layout_unplaced(fo_tree, node_id, width, page_number)?;
        while let Some(unplaced) = pending {
            let at_top = multi_col.column_y == Length::ZERO;
            let available = column_height - multi_col.column_y;
            pending = match unplaced.offer(context.breaker, available, at_top)? {
                Offer::Take(piece, rest) => {
                    let (x, y) = multi_col.allocate(piece.height);
                    let page = current_page(pages)?;
                    piece.place(&mut page.tree, page.region_id, x, y)?;
                    rest
                }
                Offer::Defer(unplaced) => Some(unplaced),
            };
            if pending.is_some() {
                self.advance_multicolumn(
                    multi_col,
                    pages,
                    context.page_traits,
                    context.body_traits,
                )?;
            }
        }
        Ok(())
    }

    /// Emit a placed block again on the current page at `y`; returns the block
    /// and the height it takes up, or `None` when it produces no area.
    pub(super) fn emit_again<'b>(
        &self,
        fo_tree: &FoArena<'b>,
        source: PlacedSource,
        pages: &mut [PageScaffold],
        y: Length,
        body_width: Length,
    ) -> Result<Option<(PlacedBlock, Length)>> {
        let page = current_page(pages)?;
        let (area_id, height) = match &source {
            PlacedSource::Node(node_id) => {
                let Some(metrics) = self.measure_block(fo_tree, *node_id, body_width) else {
                    return Ok(None);
                };
                let area_id = self.emit_block(
                    fo_tree,
                    *node_id,
                    &mut page.tree,
                    page.region_id,
                    y,
                    body_width,
                )?;
                (area_id, metrics.total_height)
            }
            PlacedSource::Fragment(piece) => {
                let area_id = piece.place(&mut page.tree, page.region_id, Length::ZERO, y)?;
                (Some(area_id), piece.height)
            }
        };
        Ok(area_id.map(|area_id| (PlacedBlock { area_id, source }, height)))
    }
}

/// The page currently being filled.
fn current_page(pages: &mut [PageScaffold]) -> Result<&mut PageScaffold> {
    pages
        .last_mut()
        .ok_or_else(|| fop_types::FopError::Generic("No current page".to_string()))
}
