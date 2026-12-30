//! Walk over the FO tree: children, wrappers and text as the generators need them

use super::block::Anchor;
use super::frame::FrameId;
use super::style::TextStyles;
use fop_core::{ComputedStyle, FirstLineStyles, FoNode, FoNodeData, FoTree, NodeId};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

/// What the flow and the static content of a page sequence share: it gives out the numbers of
/// [frames](super::frame::Frame), each of them once, and knows the styles of texts
#[derive(Debug, Default)]
pub struct FrameIds {
    next: u32,
    measured_tables: u32,
    /// The styles of the texts so far
    pub styles: TextStyles,
}

impl FrameIds {
    /// Numbers for frames that are made while others are painted, far away from those of
    /// any flow
    #[must_use]
    pub fn apart() -> Self {
        Self {
            next: u32::MAX / 2,
            ..Self::default()
        }
    }

    /// A number that no other frame has
    pub fn assign(&mut self) -> FrameId {
        let id = FrameId(self.next);
        self.next = self.next.saturating_add(1);
        id
    }

    /// Notes that a table begins whose cells are measured before its columns have a width.
    pub fn note_measured_table(&mut self) {
        self.measured_tables = self.measured_tables.saturating_add(1);
    }

    /// How many such tables have begun. What is laid out between two calls has some of them in
    /// it, in whatever other object, if this grows.
    #[must_use]
    pub fn measured_tables(&self) -> u32 {
        self.measured_tables
    }
}

/// A step of a [`Walk`]
#[derive(Clone, Copy, Debug)]
pub enum Visit<'t> {
    /// A node begins. Its children follow, and then [`Visit::Leave`].
    Enter(NodeId, &'t FoNode),
    /// All of a node has been visited.
    Leave(NodeId, &'t FoNode),
}

/// The content of a marker in the place of the object that retrieves it
#[derive(Debug)]
struct Retrieved {
    retriever: NodeId,
    styles: HashMap<NodeId, Arc<ComputedStyle>>,
}

/// The marker that some content comes from, with the styles that it has where it is retrieved
#[derive(Clone, Debug)]
pub struct Origin(Arc<Retrieved>);

/// The descendants of a node in document order, without recursion
///
/// Every node has its own steps, also an `fo:wrapper`, because its id counts. Of
/// an `fo:multi-switch` only the case that is shown at first is visited.
///
/// A generator looks at the next step with [`Walk::peek`] and takes it only if it
/// can do something with it; so a paragraph ends in front of the next block, and
/// another generator goes on there with the same walk.
#[derive(Debug)]
pub struct Walk<'t> {
    tree: &'t FoTree,
    /// The nodes that have begun
    open: Vec<NodeId>,
    next: Option<Visit<'t>>,
    retrieved: Option<Arc<Retrieved>>,
    /// The styles in the first line of a block
    first_line: Option<Rc<FirstLineStyles>>,
}

impl<'t> Walk<'t> {
    /// A walk over the content of a node, without the node itself
    #[must_use]
    pub fn inside(tree: &'t FoTree, parent: NodeId) -> Self {
        let first = tree.get(parent).and_then(|node| first_child(tree, node));
        Self {
            tree,
            open: Vec::new(),
            next: enter(tree, first),
            retrieved: None,
            first_line: None,
        }
    }

    /// A walk without any step
    #[must_use]
    pub fn nothing(tree: &'t FoTree) -> Self {
        Self {
            tree,
            open: Vec::new(),
            next: None,
            retrieved: None,
            first_line: None,
        }
    }

    /// A walk over the content of a node that this walk is at or has still to come to. The
    /// styles are those that this walk gives.
    #[must_use]
    pub fn within(&self, node: NodeId) -> Self {
        Self {
            retrieved: self.retrieved.clone(),
            ..Self::inside(self.tree, node)
        }
    }

    /// A walk over the content of a node whose styles are those of an [`origin`](Self::origin).
    #[must_use]
    pub fn within_origin(&self, node: NodeId, origin: Option<&Origin>) -> Self {
        match origin {
            Some(origin) => Self {
                retrieved: Some(Arc::clone(&origin.0)),
                ..Self::inside(self.tree, node)
            },
            None => self.within(node),
        }
    }

    /// The marker that the place is in, if it is retrieved there
    #[must_use]
    pub fn origin(&self) -> Option<Origin> {
        self.retrieved.clone().map(Origin)
    }

    /// Whether the place is in a marker that an `fo:retrieve-table-marker` retrieves
    #[must_use]
    pub fn is_in_table_marker(&self) -> bool {
        let retriever = self.retrieved.as_ref().map(|r| r.retriever);
        retriever.is_some_and(|id| {
            matches!(
                data(self.tree, id),
                Some(FoNodeData::RetrieveTableMarker { .. })
            )
        })
    }

    /// The same walk once more, from the place where it is
    #[must_use]
    pub fn again(&self) -> Self {
        Self {
            tree: self.tree,
            open: self.open.clone(),
            next: self.next,
            retrieved: self.retrieved.clone(),
            first_line: self.first_line.clone(),
        }
    }

    /// The same walk once more, with the styles of a first line for which `set` is the
    /// `fo:initial-property-set`
    #[must_use]
    pub fn in_first_line(&self, set: NodeId) -> Self {
        let retriever = self.retrieved.as_ref().map(|r| r.retriever);
        Self {
            first_line: Some(Rc::new(self.tree.first_line_styles(set, retriever))),
            ..self.again()
        }
    }

    /// The style that surrounds the first line, if this walk has its styles
    #[must_use]
    pub fn first_line_style(&self, set: NodeId) -> Option<&Arc<ComputedStyle>> {
        self.first_line.as_ref()?.get(set)
    }

    /// The document
    #[must_use]
    pub fn tree(&self) -> &'t FoTree {
        self.tree
    }

    /// The next step
    #[must_use]
    pub fn peek(&self) -> Option<Visit<'t>> {
        self.next
    }

    /// Leaves out the rest of the node that has begun last.
    pub fn skip_content(&mut self) {
        self.next = self.leave();
    }

    /// Visits the content of an `fo:marker` in the place of that of the
    /// `fo:retrieve-marker` or `fo:retrieve-table-marker` that has just begun.
    ///
    /// The styles are those that the content inherits there (6.13.5). Objects in
    /// a marker cannot retrieve another one, so this does nothing there.
    pub fn retrieve(&mut self, marker: NodeId) {
        let Some(&retriever) = self.open.last().filter(|_| self.retrieved.is_none()) else {
            return;
        };
        let first = self.tree.children(marker).next();
        if first.is_some() {
            self.retrieved = Some(Arc::new(Retrieved {
                retriever,
                styles: match &self.first_line {
                    Some(line) => line.retrieved_styles(self.tree, marker, retriever),
                    None => self.tree.retrieved_styles(marker, retriever),
                },
            }));
            self.next = enter(self.tree, first);
        }
    }

    /// The style of a node where the walk is
    #[must_use]
    pub fn style(&self, id: NodeId, node: &'t FoNode) -> &Arc<ComputedStyle> {
        let retrieved = self.retrieved.as_ref();
        self.first_line
            .as_ref()
            .and_then(|line| line.get(id))
            .or_else(|| retrieved.and_then(|retrieved| retrieved.styles.get(&id)))
            .unwrap_or(&node.style)
    }

    /// The `fo:page-sequence` around the place where the walk is, which for the
    /// content of a marker is not the one around the node
    #[must_use]
    pub fn page_sequence(&self, node: NodeId) -> Option<NodeId> {
        let retrieved = self.retrieved.as_ref();
        page_sequence(self.tree, retrieved.map_or(node, |r| r.retriever))
    }

    /// The end of the innermost node that has begun
    fn leave(&self) -> Option<Visit<'t>> {
        let id = *self.open.last()?;
        Some(Visit::Leave(id, self.tree.get(id)?))
    }
}

impl<'t> Iterator for Walk<'t> {
    type Item = Visit<'t>;

    fn next(&mut self) -> Option<Visit<'t>> {
        let step = self.next?;
        self.next = match step {
            Visit::Enter(id, node) => {
                self.open.push(id);
                enter(self.tree, first_child(self.tree, node)).or_else(|| self.leave())
            }
            Visit::Leave(id, node) => {
                self.open.pop();
                self.retrieved.take_if(|r| r.retriever == id);
                let switch = |id: &NodeId| data(self.tree, *id) == Some(&FoNodeData::MultiSwitch);
                // The other cases of a switch are hidden.
                let sibling = node.next_sibling();
                let sibling = sibling.filter(|_| !self.open.last().is_some_and(switch));
                enter(self.tree, sibling).or_else(|| self.leave())
            }
        };
        Some(step)
    }
}

fn enter(tree: &FoTree, id: Option<NodeId>) -> Option<Visit<'_>> {
    let id = id?;
    Some(Visit::Enter(id, tree.get(id)?))
}

fn data(tree: &FoTree, id: NodeId) -> Option<&FoNodeData> {
    tree.get(id).map(|node| &node.data)
}

fn first_child(tree: &FoTree, node: &FoNode) -> Option<NodeId> {
    let first = node.first_child();
    if node.data != FoNodeData::MultiSwitch {
        return first;
    }
    // 6.9.4: a case is shown if its `starting-state` is `show`, and one at a time.
    let mut cases = std::iter::successors(first, |id| tree.get(*id)?.next_sibling());
    cases.find(|id| {
        matches!(data(tree, *id), Some(FoNodeData::MultiCase { starting_state }) if starting_state == "show")
    })
}

/// The `fo:page-sequence` that a node is in
#[must_use]
pub fn page_sequence(tree: &FoTree, node: NodeId) -> Option<NodeId> {
    let mut around = std::iter::successors(Some(node), |id| tree.get(*id)?.parent());
    around.find(|id| matches!(data(tree, *id), Some(FoNodeData::PageSequence { .. })))
}

/// Whether an object generates block-areas, so that it ends the line before it. The
/// parts of a list count too, wherever they are.
#[must_use]
pub fn is_block_level(data: &FoNodeData) -> bool {
    matches!(
        data,
        FoNodeData::Block
            | FoNodeData::BlockContainer
            | FoNodeData::Table
            | FoNodeData::TableAndCaption
            | FoNodeData::ListBlock
            | FoNodeData::ListItem
            | FoNodeData::ListItemLabel
            | FoNodeData::ListItemBody
    )
}

/// The `fo:initial-property-set` of a block, which comes before everything but markers
/// (6.5.2)
#[must_use]
pub fn initial_property_set(tree: &FoTree, block: NodeId) -> Option<NodeId> {
    if data(tree, block) != Some(&FoNodeData::Block) {
        return None;
    }
    let mut children = tree
        .children(block)
        .filter(|child| match data(tree, *child) {
            Some(FoNodeData::Marker { .. }) => false,
            Some(FoNodeData::Text(text)) => !text.trim_ascii().is_empty(),
            _ => true,
        });
    let first = children.next();
    first.filter(|first| data(tree, *first) == Some(&FoNodeData::InitialPropertySet))
}

/// What is bound to the areas of an object: its id and its markers
///
/// `Id` and `Marker` count where its first area is, `IdEnd` and `MarkerEnd` where
/// the last one is.
#[must_use]
pub fn anchors(tree: &FoTree, id: NodeId) -> Vec<Anchor> {
    let Some(node) = tree.get(id) else {
        return Vec::new();
    };
    let mut anchors = Vec::new();
    if node.id.is_some() {
        anchors.extend([Anchor::Id(id), Anchor::IdEnd(id)]);
    }
    // Markers are the first children (6.13.5). White space may be between them.
    let is_marker = |id: &NodeId| matches!(data(tree, *id), Some(FoNodeData::Marker { .. }));
    let is_space = |id: &NodeId| match data(tree, *id) {
        Some(FoNodeData::Text(text)) => text.trim_ascii().is_empty(),
        _ => false,
    };
    let first = tree
        .children(id)
        .take_while(|c| is_marker(c) || is_space(c));
    for marker in first.filter(is_marker) {
        anchors.extend([Anchor::Marker(marker), Anchor::MarkerEnd(marker)]);
    }
    anchors
}

/// The ids of all objects inside of another one that is not laid out as a whole, so that
/// references to them have somewhere to lead to. Those in an `fo:marker` count only where
/// it is retrieved.
#[must_use]
pub fn anchors_within(tree: &FoTree, id: NodeId) -> Vec<Anchor> {
    let mut anchors = Vec::new();
    let mut walk = Walk::inside(tree, id);
    while let Some(step) = walk.next() {
        let Visit::Enter(id, node) = step else {
            continue;
        };
        if matches!(node.data, FoNodeData::Marker { .. }) {
            walk.skip_content();
        } else if node.id.is_some() {
            anchors.extend([Anchor::Id(id), Anchor::IdEnd(id)]);
        }
    }
    anchors
}

/// What is bound to an object that is not laid out, and the ids of all objects inside of it
#[must_use]
pub fn anchors_of_all(tree: &FoTree, id: NodeId) -> Vec<Anchor> {
    [anchors(tree, id), anchors_within(tree, id)].concat()
}

#[cfg(test)]
pub(super) mod test_support;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flow::tree::test_support::{body, flow, node, sequence};

    /// The names of the nodes; `/` is the end of one
    fn names(walk: Walk<'_>) -> Vec<String> {
        walk.map(|step| match step {
            Visit::Enter(_, node) => match &node.data {
                FoNodeData::Text(text) => format!("{text:?}"),
                data => data.element_name().to_owned(),
            },
            Visit::Leave(_, node) => match &node.data {
                FoNodeData::Text(_) => String::new(),
                data => format!("/{}", data.element_name()),
            },
        })
        .filter(|name| !name.is_empty())
        .collect()
    }

    #[test]
    fn wrappers_and_empty_objects_have_steps_of_their_own() {
        let tree = flow(
            r#"<fo:block id="b">a<fo:wrapper>b<fo:inline/></fo:wrapper><fo:block>c</fo:block>d</fo:block><fo:block/>"#,
        );
        let walk = Walk::inside(&tree, node(&tree, "b"));
        let expected = [
            "\"a\"", "wrapper", "\"b\"", "inline", "/inline", "/wrapper", "block", "\"c\"",
            "/block", "\"d\"",
        ];
        assert_eq!(names(walk), expected);
    }

    #[test]
    fn content_can_be_left_out() {
        let tree = flow(
            r#"<fo:block id="b"><fo:inline>a<fo:inline>b</fo:inline>c</fo:inline>d</fo:block>"#,
        );
        let mut walk = Walk::inside(&tree, node(&tree, "b"));
        assert!(matches!(walk.next(), Some(Visit::Enter(..))));
        walk.skip_content();
        assert_eq!(names(walk), ["/inline", "\"d\""]);
    }

    /// 6.9.3 and 6.9.4
    #[test]
    fn a_switch_shows_one_case() {
        let case = |state, text| {
            format!(r#"<fo:multi-case starting-state="{state}">{text}</fo:multi-case>"#)
        };
        let switch = |cases: &[String]| {
            let cases = cases.concat();
            format!(r#"<fo:block id="b"><fo:multi-switch>{cases}</fo:multi-switch>z</fo:block>"#)
        };
        for (cases, expected) in [
            (
                vec![case("hide", "a"), case("show", "b"), case("show", "c")],
                Some("\"b\""),
            ),
            (vec![case("hide", "a")], None),
        ] {
            let tree = flow(&switch(&cases));
            let walk = Walk::inside(&tree, node(&tree, "b"));
            let texts: Vec<_> = names(walk)
                .into_iter()
                .filter(|n| n.starts_with('"'))
                .collect();
            let expected: Vec<_> = expected.into_iter().chain(["\"z\""]).collect();
            assert_eq!(texts, expected);
        }
    }

    /// 6.13.5: the content inherits from the object that retrieves it.
    #[test]
    fn the_content_of_a_marker_takes_the_place_of_the_retriever() {
        let tree = sequence(&format!(
            r#"<fo:static-content flow-name="xsl-region-before"><fo:block id="b" font-size="7pt">x<fo:retrieve-marker retrieve-class-name="m"/>y</fo:block></fo:static-content>{}"#,
            body(
                r#"<fo:block font-size="20pt"><fo:marker marker-class-name="m">one <fo:inline>two</fo:inline></fo:marker>text</fo:block>"#
            )
        ));
        let marker = tree
            .iter()
            .find(|(_, n)| matches!(n.data, FoNodeData::Marker { .. }));
        let marker = marker.map(|(id, _)| id).expect("test: a marker");
        let mut walk = Walk::inside(&tree, node(&tree, "b"));
        let mut found = Vec::new();
        while let Some(step) = walk.next() {
            let Visit::Enter(id, node) = step else {
                continue;
            };
            match &node.data {
                FoNodeData::RetrieveMarker { .. } => walk.retrieve(marker),
                FoNodeData::Text(text) => {
                    found.push((text.as_str(), walk.style(id, node).font.size.to_pt()));
                }
                _ => {}
            }
            assert_eq!(walk.page_sequence(id), page_sequence(&tree, id));
        }
        assert_eq!(found, [("x", 7.0), ("one ", 7.0), ("two", 7.0), ("y", 7.0)]);
    }

    #[test]
    fn ids_and_markers_are_anchors() {
        let tree = flow(
            r#"<fo:block id="b">
              <fo:marker marker-class-name="m">x</fo:marker> <fo:marker marker-class-name="n"/>text</fo:block><fo:block id="c"/>"#,
        );
        let (block, other) = (node(&tree, "b"), node(&tree, "c"));
        let markers = tree
            .iter()
            .filter(|(_, n)| matches!(n.data, FoNodeData::Marker { .. }));
        let markers: Vec<NodeId> = markers.map(|(id, _)| id).collect();
        assert_eq!(
            anchors(&tree, block),
            [
                Anchor::Id(block),
                Anchor::IdEnd(block),
                Anchor::Marker(markers[0]),
                Anchor::MarkerEnd(markers[0]),
                Anchor::Marker(markers[1]),
                Anchor::MarkerEnd(markers[1]),
            ]
        );
        assert_eq!(
            anchors(&tree, other),
            [Anchor::Id(other), Anchor::IdEnd(other)]
        );
    }
}
