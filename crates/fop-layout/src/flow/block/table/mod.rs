//! `fo:table`

use super::source::FlowSource;
use super::BlockItem;
use crate::flow::element::List;
use crate::flow::LayoutContext;
use fop_core::{FoNode, NodeId, Result};

/// Lays out an `fo:table` or `fo:table-and-caption`.
///
/// The [`Visit::Enter`](crate::flow::tree::Visit::Enter) of the object has been taken. The
/// walk of the source has to be behind the object afterwards.
///
/// So far it is reported and left out.
pub(super) fn table<'t>(
    source: &mut FlowSource<'t>,
    id: NodeId,
    node: &'t FoNode,
    _out: &mut List<BlockItem>,
    cx: &mut LayoutContext<'_>,
) -> Result<()> {
    source.leave_out(id, node, "tables are not laid out yet", cx)
}
