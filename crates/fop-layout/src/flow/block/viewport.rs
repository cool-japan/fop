//! Containers that are one box: of fixed height, rotated or clipped

use super::source::FlowSource;
use super::BlockItem;
use crate::flow::element::List;
use crate::flow::LayoutContext;
use fop_core::{FoNode, NodeId, Result};

/// Lays out an `fo:block-container`.
///
/// The [`Visit::Enter`](crate::flow::tree::Visit::Enter) of the object has been taken. The
/// walk of the source has to be behind the object afterwards.
///
/// So far it is reported and left out.
pub(super) fn block_container<'t>(
    source: &mut FlowSource<'t>,
    id: NodeId,
    node: &'t FoNode,
    _out: &mut List<BlockItem>,
    cx: &mut LayoutContext<'_>,
) -> Result<()> {
    source.leave_out(id, node, "containers are not laid out yet", cx)
}
