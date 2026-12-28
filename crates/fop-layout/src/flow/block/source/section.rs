//! Blocks with `span="all"` in a flow with several columns
//!
//! The flow is a row of sections, each of which stands in reference-areas of its own (6.4.14).
//! `span` counts for the outermost blocks of the flow only (7.21.4), and only fo:block and
//! fo:block-container have it: a list or table spans all columns inside of one of them.

use super::{Block, FlowSource, Inside, Open, Step};
use crate::flow::block::BlockItem;
use crate::flow::element::List;
use crate::flow::style::SPAN_IGNORED;
use crate::flow::LayoutContext;
use fop_context::{Event, Severity};
use fop_core::style::{AbsolutePosition, Span};
use fop_core::{FoNode, FoNodeData, NodeId, Result};
use std::sync::Arc;

impl<'t> FlowSource<'t> {
    /// Goes on in another section if the object that is about to begin has another `span` than
    /// what is before it.
    #[inline(never)]
    pub(super) fn enter_section(
        &mut self,
        id: NodeId,
        node: &'t FoNode,
        out: &mut List<BlockItem>,
        cx: &LayoutContext<'_>,
    ) -> Result<()> {
        let has_span = matches!(
            node.data,
            FoNodeData::Block
                | FoNodeData::BlockContainer
                | FoNodeData::ListBlock
                | FoNodeData::Table
                | FoNodeData::TableAndCaption
        );
        let style = self.walk.style(id, node);
        // One with an absolute position is in no section of its own.
        if !has_span || style.position.absolute != AbsolutePosition::Auto {
            return Ok(());
        }
        let spans = style.breaks.span == Span::All;
        // Only the source of the flow itself has the footnotes.
        let is_outermost = self.open.len() == 1 && self.away.is_some();
        if !is_outermost {
            if spans {
                let name = node.data.element_name();
                let message = format!(
                    "span=\"all\" of fo:{name} has no effect, because it is not a child of \
                     fo:flow"
                );
                let event = Event::new(SPAN_IGNORED, Severity::Warning, message);
                let event = event.with_param("element", name).at(node.location);
                cx.services.ctx.report(event)?;
            }
            return Ok(());
        }
        let root = self.open.first().map(|open| &open.block);
        if let Some(root) = root.filter(|root| root.spans != spans) {
            let next = Block {
                id: root.id,
                node: root.node,
                kind: root.kind,
                style: Arc::clone(&root.style),
                inline: None,
                around: None,
                container: None,
                is_flipped: false,
                is_place: false,
                table: None,
                spans,
                inside: Inside::default(),
            };
            self.change_section(Arc::new(next), out);
        }
        Ok(())
    }

    /// Goes on in the section whose outermost block is `root`.
    pub(super) fn change_section(&mut self, root: Arc<Block>, out: &mut List<BlockItem>) {
        if self.floats.as_ref().is_some_and(|floats| floats.reach_on()) {
            // The section is as high as its floats.
            self.fill(out);
        }
        self.floats = None;
        let (start, before) = (out.len(), self.before());
        self.end_section(out);
        let tree = self.walk.tree();
        let place = self.place.as_ref();
        let made = root.make(tree, None, self.measure, place, [None, None], [0; 2]);
        self.open = vec![Open::new(Arc::clone(&root), made)];
        self.is_fresh = true;
        let before = Some(before).filter(|_| out.len() > start);
        self.log(Step::Section(root), start..out.len(), before);
    }

    /// Gives a box to a section that has only blocks without content. It divides what is around
    /// it, and what is before it has columns of equal height.
    pub(super) fn end_section(&mut self, out: &mut List<BlockItem>) {
        let root = self.open.first().map(|open| &open.block);
        let is_empty = root.is_some_and(|root| !root.has_box());
        let last = self.empty.len().checked_sub(1);
        if self.surroundings.has_columns && is_empty && !out.is_empty() {
            if let Some(last) = last {
                self.split_at(out, last);
            }
        }
    }
}
