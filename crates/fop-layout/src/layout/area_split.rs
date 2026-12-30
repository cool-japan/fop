//! Splitting of nested block content across a page or column boundary.
//!
//! [`PageBreaker::split_area`] breaks a text block between its line boxes. This
//! module extends it to areas whose children are themselves block-level: lists,
//! list items (label and body side by side) and blocks that contain blocks. How
//! an area's children are arranged is recorded in [`ChildFlow`].
//!
//! A split is first planned without touching the tree, so a cut that turns out
//! to be impossible deep inside a list item leaves nothing half-moved.

use crate::area::{AreaId, AreaNode, AreaTree, AreaType, ChildFlow};
use fop_types::{Length, Result};

use super::PageBreaker;

/// Where to cut an area. Produced by [`PageBreaker::plan_split`].
enum SplitPlan {
    /// Children from index `at` on continue on the next page. With `inner`, the
    /// child at `at` is itself cut and only its tail continues.
    Stacked {
        at: usize,
        inner: Option<Box<SplitPlan>>,
    },
    /// The listed children are cut; the others stay whole.
    SideBySide { cuts: Vec<(AreaId, SplitPlan)> },
}

impl PageBreaker {
    /// Split an area with [`ChildFlow::Stacked`] or [`ChildFlow::SideBySide`]
    /// children so that its head fits into `available_height`.
    ///
    /// Same contract as [`PageBreaker::split_area`], with one addition: when only
    /// trailing space overflows, the area is shortened to fit and `None` is
    /// returned, so callers must re-read its height.
    pub(super) fn split_nested(
        &self,
        area_tree: &mut AreaTree,
        area_id: AreaId,
        available_height: Length,
        empty_page: bool,
    ) -> Result<Option<AreaId>> {
        if let Some(plan) = Self::plan_split(area_tree, area_id, available_height, empty_page) {
            return Self::apply_split(area_tree, area_id, plan).map(Some);
        }
        if content_extent(area_tree, area_id) <= available_height {
            if let Some(node) = area_tree.get_mut(area_id) {
                let height = node.area.geometry.height;
                node.area.geometry.height = height.min(available_height);
            }
        }
        Ok(None)
    }

    fn plan_split(
        tree: &AreaTree,
        area_id: AreaId,
        available: Length,
        empty_page: bool,
    ) -> Option<SplitPlan> {
        let area = &tree.get(area_id)?.area;
        if content_extent(tree, area_id) <= available
            || area
                .keep_constraint
                .as_ref()
                .is_some_and(|keep| keep.must_keep_together())
        {
            return None;
        }
        let children = tree.children(area_id);
        match area.child_flow {
            ChildFlow::Lines => {
                if !children.iter().all(|&id| is_line(tree, id)) {
                    return None;
                }
                Self::line_split(tree, area_id, &children, available, empty_page)
                    .map(|at| SplitPlan::Stacked { at, inner: None })
            }
            ChildFlow::Stacked => {
                Self::plan_stacked(tree, area_id, &children, available, empty_page)
            }
            ChildFlow::SideBySide => {
                let mut cuts = Vec::new();
                for child in children {
                    let top = tree.get(child)?.area.geometry.y;
                    if top + content_extent(tree, child) <= available {
                        continue;
                    }
                    match Self::plan_split(tree, child, available - top, empty_page) {
                        Some(plan) => cuts.push((child, plan)),
                        // Nothing better is possible on an empty page; let the
                        // child overflow while its neighbour still breaks.
                        None if empty_page => {}
                        None => return None,
                    }
                }
                (!cuts.is_empty()).then_some(SplitPlan::SideBySide { cuts })
            }
        }
    }

    /// Widow/orphan-aware split index into the line boxes `lines` of `block`.
    fn line_split(
        tree: &AreaTree,
        block: AreaId,
        lines: &[AreaId],
        available: Length,
        empty_page: bool,
    ) -> Option<usize> {
        let area = &tree.get(block)?.area;
        let bottoms: Vec<Length> = lines
            .iter()
            .filter_map(|&id| tree.get(id))
            .map(|line| line.area.geometry.y + line.area.height())
            .collect();
        if bottoms.len() < 2 {
            return None;
        }
        Self::widow_orphan_split_index(&bottoms, available, area.widows, area.orphans, empty_page)
    }

    fn plan_stacked(
        tree: &AreaTree,
        area_id: AreaId,
        children: &[AreaId],
        available: Length,
        empty_page: bool,
    ) -> Option<SplitPlan> {
        let top_of = |id: AreaId| tree.get(id).map_or(Length::ZERO, |n| n.area.geometry.y);
        let mut overflowing = children
            .iter()
            .position(|&id| top_of(id) + content_extent(tree, id) > available)?;
        let child = children[overflowing];

        if is_line(tree, child) {
            // Widows and orphans apply to the run of consecutive lines.
            let start = children[..overflowing]
                .iter()
                .rposition(|&id| !is_line(tree, id))
                .map_or(0, |i| i + 1);
            let end = children[overflowing..]
                .iter()
                .position(|&id| !is_line(tree, id))
                .map_or(children.len(), |i| overflowing + i);
            let run = &children[start..end];
            let at_top = empty_page && start == 0;
            if let Some(kept) = Self::line_split(tree, area_id, run, available, at_top) {
                return Some(SplitPlan::Stacked {
                    at: start + kept,
                    inner: None,
                });
            }
            overflowing = start;
        } else if let Some(inner) = Self::plan_split(
            tree,
            child,
            available - top_of(child),
            empty_page && overflowing == 0,
        ) {
            return Some(SplitPlan::Stacked {
                at: overflowing,
                inner: Some(Box::new(inner)),
            });
        }

        // Break before the overflowing child, or before the siblings that keep
        // constraints glue to it.
        let mut at = overflowing;
        while at > 0 && is_glued(tree.get(children[at - 1]), tree.get(children[at])) {
            at -= 1;
        }
        // A break behind a table header alone would move nothing on.
        let header = tree
            .get(area_id)
            .map_or(0, |n| n.area.repeated_children.min(children.len()));
        if at <= header && empty_page {
            // The keep cannot be honoured on any page.
            at = overflowing;
            if at <= header && header > 0 && header + 1 < children.len() {
                // The first row is taller than a page: it overflows alone.
                at = header + 1;
            }
        }
        (at > header).then_some(SplitPlan::Stacked { at, inner: None })
    }

    /// Carry out `plan` and return the continuation, which is not yet attached
    /// to a parent.
    fn apply_split(tree: &mut AreaTree, area_id: AreaId, plan: SplitPlan) -> Result<AreaId> {
        let mut continuation = match tree.get(area_id) {
            Some(node) => node.area.clone(),
            None => {
                return Err(fop_types::FopError::Generic(format!(
                    "Area {} not found",
                    area_id
                )))
            }
        };
        let trailing_space =
            (continuation.height() - children_bottom(tree, area_id)).max(Length::ZERO);
        continuation.content = None;
        continuation.break_before = None;
        let continuation_id = tree.add_area(continuation);

        match plan {
            SplitPlan::Stacked { at, inner } => {
                let children = tree.children(area_id);
                let header = tree.get(area_id).map_or(0, |n| n.area.repeated_children);
                for &row in children.iter().take(header) {
                    copy_subtree(tree, row, continuation_id)?;
                }
                let header_height = children_bottom(tree, continuation_id);
                let (tail, shift) = match inner {
                    Some(inner) => {
                        let child = children[at];
                        let old_bottom = bottom(tree, child);
                        let rest = Self::apply_split(tree, child, *inner)?;
                        if let Some(node) = tree.get_mut(rest) {
                            node.area.geometry.y = header_height;
                        }
                        tree.append_child(continuation_id, rest)
                            .map_err(fop_types::FopError::Generic)?;
                        (&children[at + 1..], old_bottom - bottom(tree, rest))
                    }
                    None => {
                        let tail = &children[at..];
                        let top = tail
                            .first()
                            .and_then(|&id| tree.get(id))
                            .map_or(Length::ZERO, |n| n.area.geometry.y);
                        (tail, top - header_height)
                    }
                };
                if let Some(&first) = tail.first() {
                    tree.move_children_from(area_id, first, continuation_id)
                        .map_err(fop_types::FopError::Generic)?;
                }
                for &id in tail {
                    if let Some(node) = tree.get_mut(id) {
                        node.area.geometry.y -= shift;
                    }
                }
            }
            SplitPlan::SideBySide { cuts } => {
                for (child, inner) in cuts {
                    let rest = Self::apply_split(tree, child, inner)?;
                    if let Some(node) = tree.get_mut(rest) {
                        node.area.geometry.y = Length::ZERO;
                    }
                    tree.append_child(continuation_id, rest)
                        .map_err(fop_types::FopError::Generic)?;
                }
            }
        }

        let tail_height = children_bottom(tree, continuation_id) + trailing_space;
        if let Some(node) = tree.get_mut(continuation_id) {
            node.area.geometry.height = tail_height;
        }
        let head_height = content_extent(tree, area_id);
        if let Some(node) = tree.get_mut(area_id) {
            node.area.geometry.height = head_height;
            node.area.break_after = None;
        }
        Ok(continuation_id)
    }
}

/// Append a copy of `area` with everything below it to `parent`.
fn copy_subtree(tree: &mut AreaTree, area: AreaId, parent: AreaId) -> Result<()> {
    let Some(copy) = tree.get(area).map(|node| node.area.clone()) else {
        return Ok(());
    };
    let copy = tree.add_area(copy);
    tree.append_child(parent, copy)
        .map_err(fop_types::FopError::Generic)?;
    for child in tree.children(area) {
        copy_subtree(tree, child, copy)?;
    }
    Ok(())
}

/// Whether a keep constraint forbids a break between two adjacent siblings.
pub(super) fn is_glued(previous: Option<&AreaNode>, next: Option<&AreaNode>) -> bool {
    let keep = |node: Option<&AreaNode>| node.and_then(|n| n.area.keep_constraint);
    keep(previous).is_some_and(|k| k.must_keep_with_next())
        || keep(next).is_some_and(|k| k.must_keep_with_previous())
}

fn is_line(tree: &AreaTree, id: AreaId) -> bool {
    tree.get(id).is_some_and(|n| {
        matches!(
            n.area.area_type,
            AreaType::Line | AreaType::Text | AreaType::Inline
        )
    })
}

fn bottom(tree: &AreaTree, id: AreaId) -> Length {
    tree.get(id)
        .map_or(Length::ZERO, |n| n.area.geometry.y + n.area.geometry.height)
}

fn children_bottom(tree: &AreaTree, id: AreaId) -> Length {
    tree.children(id)
        .into_iter()
        .fold(Length::ZERO, |max, child| max.max(bottom(tree, child)))
}

/// Height an area needs for its content, disregarding trailing space.
fn content_extent(tree: &AreaTree, id: AreaId) -> Length {
    let Some(node) = tree.get(id) else {
        return Length::ZERO;
    };
    if node.area.child_flow == ChildFlow::Lines || node.first_child.is_none() {
        return node.area.height();
    }
    tree.children(id)
        .into_iter()
        .filter_map(|child| tree.get(child).map(|n| (child, n.area.geometry.y)))
        .fold(Length::ZERO, |max, (child, y)| {
            max.max(y + content_extent(tree, child))
        })
}
