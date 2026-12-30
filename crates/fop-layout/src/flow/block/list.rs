//! `fo:list-block`: a block of list items, each of which is a row with the label and the
//! body side by side
//!
//! Neither part generates an area (6.8.4, 6.8.5). Both are in the same reference-area as
//! the list, and stand side by side only because of the indents that `label-end()` and
//! `body-start()` give to the blocks in them.

use super::side_by_side::Cell;
use super::source::{CellSpace, FlowSource, RowLayout};
use super::{BlockItem, Measure};
use crate::flow::element::List;
use crate::flow::frame::FrameKind;
use crate::flow::tree::{anchors, Visit};
use crate::flow::{LayoutContext, Mpt};
use fop_core::style::RelativeAlign;
use fop_core::{FoNode, FoNodeData, NodeId, Result};
use std::sync::Arc;

/// The label and the body of a list item
#[derive(Debug)]
struct Parts {
    /// `relative-align` of the item
    align: RelativeAlign,
}

impl RowLayout for Parts {
    fn space(&self, _: usize, measure: Measure, containing: Mpt) -> CellSpace {
        CellSpace {
            start: 0,
            measure,
            containing,
            shift: 0,
            edge: None,
        }
    }

    fn arrange(&self, cells: &mut [Cell]) {
        let align = self.align;
        let baseline = |cell: &Cell| match align {
            RelativeAlign::Before => None,
            RelativeAlign::Baseline => cell.list.first_baseline(),
        };
        // A part without any line begins at the top.
        let baselines: Vec<_> = cells.iter().map(baseline).collect();
        let lowest = baselines.iter().flatten().max().copied().unwrap_or(0);
        for (cell, baseline) in cells.iter_mut().zip(baselines) {
            cell.at.b = baseline.map_or(0, |baseline| lowest - baseline);
        }
    }
}

/// Lays out an `fo:list-item`.
///
/// The [`Visit::Enter`] of the object has been taken. Its [`Visit::Leave`] is left to the
/// source, which ends the block then.
pub(super) fn list_item<'t>(
    source: &mut FlowSource<'t>,
    id: NodeId,
    node: &'t FoNode,
    len: Mpt,
    out: &mut List<BlockItem>,
    cx: &mut LayoutContext<'_>,
) -> Result<()> {
    let align = source.walk.style(id, node).stacking.relative_align;
    source.enter(id, node, FrameKind::List, cx);
    let layout = Arc::new(Parts { align });
    let next = |source: &mut FlowSource<'t>, cx: &mut LayoutContext<'_>| next_part(source, id, cx);
    source.row(layout, FrameKind::ListPart, next, len, out, cx)
}

/// Takes the next label or body of the list item `item` from the walk.
fn next_part<'t>(
    source: &mut FlowSource<'t>,
    item: NodeId,
    cx: &mut LayoutContext<'_>,
) -> Result<Option<(NodeId, &'t FoNode)>> {
    while let Some(step) = source.walk.peek() {
        cx.services.ctx.checkpoint()?;
        let (id, node) = match step {
            Visit::Leave(id, _) if id == item => break,
            Visit::Leave(..) => {
                source.walk.next();
                continue;
            }
            Visit::Enter(id, node) => (id, node),
        };
        source.walk.next();
        match &node.data {
            FoNodeData::ListItemLabel | FoNodeData::ListItemBody => return Ok(Some((id, node))),
            // They have no areas, but the parts can be in them.
            FoNodeData::Wrapper
            | FoNodeData::MultiSwitch
            | FoNodeData::MultiCase { .. }
            | FoNodeData::MultiProperties => {
                let anchors = anchors(source.walk.tree(), id);
                if !anchors.is_empty() {
                    source.leave_ids(anchors);
                }
            }
            // Those of the item are bound to its frame.
            FoNodeData::Marker { .. } | FoNodeData::MultiPropertySet => source.skip(),
            FoNodeData::Text(text) if text.trim_ascii().is_empty() => source.skip(),
            _ => source.leave_out(id, node, "it is not allowed in an fo:list-item", cx)?,
        }
    }
    Ok(None)
}
