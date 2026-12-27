//! What the engines see of the FO tree, and where indents are measured from

use fop_core::style::ComputedStyle;
use fop_core::{FoNode, FoNodeData, FoTree, NodeId};
use fop_types::Length;
use std::collections::HashMap;
use std::sync::Arc;

/// The styles of the content of a marker, see [`FoTree::retrieved_styles`]
pub(crate) type RetrievedStyles = HashMap<NodeId, Arc<ComputedStyle>>;

/// The FO tree, or the content of a marker as it is where it is retrieved
#[derive(Clone, Copy)]
pub(crate) struct FoView<'t> {
    tree: &'t FoTree,
    retrieved: Option<&'t RetrievedStyles>,
}

impl<'t> FoView<'t> {
    pub(crate) fn new(tree: &'t FoTree) -> Self {
        let retrieved = None;
        Self { tree, retrieved }
    }

    /// The same tree for the content of a marker
    pub(crate) fn with_retrieved<'s>(self, styles: &'s RetrievedStyles) -> FoView<'s>
    where
        't: 's,
    {
        FoView {
            tree: self.tree,
            retrieved: Some(styles),
        }
    }

    /// The styles that the content of `marker` has at `retriever`
    pub(crate) fn retrieved_styles(self, marker: NodeId, retriever: NodeId) -> RetrievedStyles {
        self.tree.retrieved_styles(marker, retriever)
    }

    pub(crate) fn root(self) -> Option<(NodeId, &'t FoNode)> {
        self.tree.root()
    }

    pub(crate) fn get(self, id: NodeId) -> Option<&'t FoNode> {
        self.tree.get(id)
    }

    pub(crate) fn data(self, id: NodeId) -> Option<&'t FoNodeData> {
        self.get(id).map(|node| &node.data)
    }

    /// The computed style of a node. Text has that of its parent.
    pub(crate) fn style(self, id: NodeId) -> &'t ComputedStyle {
        self.retrieved
            .and_then(|styles| styles.get(&id))
            .or_else(|| self.get(id).map(|node| &node.style))
            .unwrap_or(ComputedStyle::initial())
    }

    /// The children of a node
    ///
    /// An `fo:wrapper` has no areas of its own: it only holds properties that its
    /// children inherit (XSL-FO 1.1 section 6.13.4), so these take its place.
    pub(crate) fn children(self, id: NodeId) -> Vec<NodeId> {
        let mut children = Vec::new();
        self.collect_children(id, &mut children);
        children
    }

    fn collect_children(self, id: NodeId, children: &mut Vec<NodeId>) {
        for child in self.tree.children(id) {
            match self.data(child) {
                Some(FoNodeData::Wrapper) => self.collect_children(child, children),
                _ => children.push(child),
            }
        }
    }
}

/// The part of a reference area that an area fills in the inline direction
///
/// Computed indents are measured from the nearest reference area: a region, a
/// block container or a table cell (XSL-FO 1.1 section 7.11.7). Areas are placed
/// relative to their parent, which has the indents of its object already.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Frame {
    /// The width of the reference area
    reference: Length,
    /// The distance from its left edge
    left: Length,
    /// The distance from its right edge
    right: Length,
}

impl Frame {
    /// All of a reference area
    pub(crate) fn reference_area(width: Length) -> Self {
        Self {
            reference: width,
            left: Length::ZERO,
            right: Length::ZERO,
        }
    }

    pub(crate) fn width(self) -> Length {
        self.reference - self.left - self.right
    }

    /// The area of an object that has the indents of `style`
    pub(crate) fn indented(self, style: &ComputedStyle) -> Self {
        let start = style.stacking.start_indent.resolve(self.reference);
        let end = style.stacking.end_indent.resolve(self.reference);
        let (left, right) = if super::properties::is_left_to_right(style) {
            (start, end)
        } else {
            (end, start)
        };
        Self {
            reference: self.reference,
            left,
            right,
        }
    }

    /// The position of the left edge of `inner` from that of this area
    pub(crate) fn offset_of(self, inner: Self) -> Length {
        inner.left - self.left
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::test_support::{flow, node};

    /// XSL-FO 1.1 section 6.13.4
    #[test]
    fn the_children_of_wrappers_take_their_place() {
        let tree = flow(
            r#"<fo:block id="f">a<fo:wrapper color="red">b<fo:wrapper><fo:inline id="i">c</fo:inline></fo:wrapper></fo:wrapper>d</fo:block>"#,
        );
        let view = FoView::new(&tree);
        let children: Vec<_> = view
            .children(node(&tree, "f"))
            .into_iter()
            .map(|id| match view.data(id) {
                Some(FoNodeData::Text(text)) => text.as_str(),
                Some(data) => data.element_name(),
                None => "",
            })
            .collect();
        assert_eq!(children, ["a", "b", "inline", "d"]);
        let color = view.style(node(&tree, "i")).text.color;
        assert_eq!(color, fop_types::Color::RED);
    }

    /// Computed indents are the distances from the reference area, whatever the
    /// parent is.
    #[test]
    fn indents_are_measured_from_the_reference_area() {
        let tree = flow(
            r#"<fo:block id="a" start-indent="10%" end-indent="20pt"><fo:block id="b" margin-left="5pt"/><fo:block id="c" start-indent="0pt"/></fo:block><fo:block-container writing-mode="rl-tb"><fo:block id="r" start-indent="7pt"/></fo:block-container>"#,
        );
        let view = FoView::new(&tree);
        let region = Frame::reference_area(Length::from_pt(400.0));
        let style = |id| view.style(node(&tree, id));
        let outer = region.indented(style("a"));
        assert_eq!(region.offset_of(outer), Length::from_pt(40.0));
        assert_eq!(outer.width(), Length::from_pt(340.0));
        let inner = outer.indented(style("b"));
        assert_eq!(outer.offset_of(inner), Length::from_pt(5.0));
        assert_eq!(inner.width(), Length::from_pt(335.0));
        let outdented = outer.indented(style("c"));
        assert_eq!(outer.offset_of(outdented), Length::from_pt(-40.0));
        assert_eq!(outdented.width(), Length::from_pt(380.0));
        // Lines start on the right.
        let right_to_left = region.indented(style("r"));
        assert_eq!(region.offset_of(right_to_left), Length::ZERO);
        assert_eq!(right_to_left.width(), Length::from_pt(393.0));
    }
}
