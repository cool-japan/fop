//! The FO tree

use super::extensions::Extensions;
use super::id_registry::IdRegistry;
use super::node::{FoNode, FoNodeData};
use crate::style::{ComputedStyle, Context, PageSize, StyleResolver};
use crate::{FopError, Result};
use fop_types::{Diagnostics, Length, Location};
use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

/// The position of a node in its [`FoTree`]
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId(u32);

impl NodeId {
    /// The position as a number, counted from zero
    #[inline]
    #[must_use]
    pub const fn index(self) -> usize {
        self.0 as usize
    }

    /// The node at a position
    ///
    /// Positions beyond four billion, which no tree reaches, name no node.
    #[inline]
    #[must_use]
    pub const fn from_index(index: usize) -> Self {
        if index < u32::MAX as usize {
            Self(index as u32)
        } else {
            Self(u32::MAX)
        }
    }
}

impl fmt::Display for NodeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Node({})", self.0)
    }
}

/// An XSL-FO document: formatting objects with their computed styles
///
/// The tree owns everything in it. It can be sent to other threads, and shared
/// between them.
///
/// Nodes are in document order; the root is the first.
#[derive(Debug, Default)]
pub struct FoTree {
    nodes: Vec<FoNode>,
    id_registry: IdRegistry,
    /// What the content of a marker inherits from, for each node that retrieves
    /// one, and what a first line inherits, for each `fo:initial-property-set`
    retrieval: HashMap<NodeId, Context>,
    /// The attribute `xml:base` of the few nodes that have one
    base_uris: HashMap<NodeId, Box<str>>,
    /// The language of `fo:root`, for example `en` or `de-CH`: its `xml:lang`, or what
    /// `language`, `script` and `country` say
    pub document_lang: Option<String>,
    /// The elements `x:xmpmeta` and `rdf:RDF` in `fo:declarations`, each as XML
    pub xmp_packets: Vec<String>,
    /// The elements of Apache FOP's extensions that say something about the whole document
    pub extensions: Extensions,
    /// The first colour that is given in CMYK, as `cmyk()` or `rgb-icc()` with `#CMYK`, and
    /// its place. Styles have it as RGB.
    pub first_cmyk: Option<(String, Location)>,
    /// Problems in the document that did not keep the tree from being built
    pub diagnostics: Diagnostics,
}

impl FoTree {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Set the size of pages whose `page-width` or `page-height` is `auto`, which is
    /// the initial value. The formatter chooses it (7.27.13, 7.27.15).
    pub fn set_default_page_size(&mut self, width: Option<Length>, height: Option<Length>) {
        for node in &mut self.nodes {
            if !matches!(node.data, FoNodeData::SimplePageMaster { .. }) {
                continue;
            }
            let page = &mut Arc::make_mut(&mut node.style).page;
            let size = |given: PageSize, default: Option<Length>| match (given, default) {
                (PageSize::Auto, Some(length)) => PageSize::Length(length),
                _ => given,
            };
            let (width, height) = (size(page.width, width), size(page.height, height));
            if (width, height) != (page.width, page.height) {
                let page = Arc::make_mut(page);
                (page.width, page.height) = (width, height);
            }
        }
    }

    /// The elements with an `id`
    #[must_use]
    pub fn id_registry(&self) -> &IdRegistry {
        &self.id_registry
    }

    pub(crate) fn id_registry_mut(&mut self) -> &mut IdRegistry {
        &mut self.id_registry
    }

    /// The node with an id
    #[inline]
    #[must_use]
    pub fn get(&self, id: NodeId) -> Option<&FoNode> {
        self.nodes.get(id.index())
    }

    pub(crate) fn get_mut(&mut self, id: NodeId) -> Option<&mut FoNode> {
        self.nodes.get_mut(id.index())
    }

    /// Whether a node is an `fo:marker` or in one, so that it is shown somewhere else
    #[must_use]
    pub fn is_in_marker(&self, id: NodeId) -> bool {
        self.get(id).is_some_and(|node| node.in_marker)
    }

    /// The number of nodes
    #[inline]
    #[must_use]
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Whether there are no nodes. A tree that was built has at least a root.
    #[inline]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// All nodes in document order
    pub fn iter(&self) -> impl ExactSizeIterator<Item = (NodeId, &FoNode)> + DoubleEndedIterator {
        self.nodes
            .iter()
            .enumerate()
            .map(|(index, node)| (NodeId::from_index(index), node))
    }

    /// The node of `fo:root`
    #[must_use]
    pub fn root(&self) -> Option<(NodeId, &FoNode)> {
        self.nodes.first().map(|node| (NodeId(0), node))
    }

    /// The children of a node
    pub fn children(&self, parent: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        let first = self.get(parent).and_then(|node| node.first_child);
        std::iter::successors(first, |child| self.get(*child)?.next_sibling)
    }

    /// The number of ancestors of a node
    #[must_use]
    pub fn depth(&self, node: NodeId) -> usize {
        let parent = |id: NodeId| self.get(id)?.parent;
        std::iter::successors(parent(node), |id| parent(*id)).count()
    }

    /// Adds a node as the last child of `parent`, or as the root.
    pub(crate) fn append(&mut self, parent: Option<NodeId>, mut node: FoNode) -> Result<NodeId> {
        let id = NodeId::from_index(self.nodes.len());
        if id.0 == u32::MAX {
            return Err(FopError::Generic("the document is too large".to_string()));
        }
        node.parent = parent;
        node.in_marker = matches!(node.data, FoNodeData::Marker { .. })
            || parent.is_some_and(|parent| self.is_in_marker(parent));
        self.nodes.push(node);
        let previous = parent
            .and_then(|parent| self.get_mut(parent))
            .and_then(|parent| {
                parent.first_child.get_or_insert(id);
                parent.last_child.replace(id)
            });
        if let Some(previous) = previous.and_then(|previous| self.get_mut(previous)) {
            previous.next_sibling = Some(id);
        }
        Ok(id)
    }

    pub(crate) fn set_base_uri(&mut self, node: NodeId, uri: Box<str>) {
        self.base_uris.insert(node, uri);
    }

    /// The `xml:base` in scope at a node, as it is written
    ///
    /// This is the attribute of the node itself or of its nearest ancestor with
    /// one. It may be relative to the ones further out and to the URI of the
    /// document; [`Self::base_uris`] has all that are needed to resolve it.
    #[must_use]
    pub fn base_uri(&self, node: NodeId) -> Option<&str> {
        self.bases_outwards(node).next()
    }

    /// Every `xml:base` in scope at a node, from the outermost to the innermost
    ///
    /// Each is relative to the one before, and the first to the URI of the
    /// document. `fop_resources::Uri::base_in_scope` joins them. The content of a
    /// marker keeps the base of the place where it is written.
    #[must_use]
    pub fn base_uris(&self, node: NodeId) -> Vec<&str> {
        let mut uris: Vec<&str> = self.bases_outwards(node).collect();
        uris.reverse();
        uris
    }

    fn bases_outwards(&self, node: NodeId) -> impl Iterator<Item = &str> {
        // Most documents have none, and need no walk.
        let start = Some(node).filter(|_| !self.base_uris.is_empty());
        std::iter::successors(start, |id| self.get(*id)?.parent)
            .filter_map(|id| self.base_uris.get(&id).map(|uri| &**uri))
    }

    pub(crate) fn set_retrieval(&mut self, retriever: NodeId, context: Context) {
        self.retrieval.insert(retriever, context);
    }

    /// The styles that the content of a marker has where it is retrieved
    ///
    /// The descendants of an `fo:marker` do not inherit from the ancestors of
    /// the marker, but from the `fo:retrieve-marker` or
    /// `fo:retrieve-table-marker` (XSL-FO 1.1 sections 6.13.5 to 6.13.7). So
    /// their styles in the tree are of no use, and this computes the right ones
    /// for the node `retriever`. The result has all descendants of `marker`, and
    /// is empty if `retriever` does not retrieve markers.
    #[must_use]
    pub fn retrieved_styles(
        &self,
        marker: NodeId,
        retriever: NodeId,
    ) -> HashMap<NodeId, Arc<ComputedStyle>> {
        let Some(context) = self.retrieval.get(&retriever) else {
            return HashMap::new();
        };
        let first = self.get(marker).and_then(|marker| marker.first_child);
        self.styles_from(first, context, None)
    }

    /// The styles that the content of an `fo:block` has in its first line because of
    /// its `fo:initial-property-set`
    ///
    /// They are those of objects in an `fo:inline` with the properties of `set`, as a child
    /// of the block (XSL-FO 1.1 section 6.6.4). `retriever` is the `fo:retrieve-marker` or
    /// `fo:retrieve-table-marker` if the block is in an `fo:marker`. The result is empty
    /// if `set` is no `fo:initial-property-set`.
    #[must_use]
    pub fn first_line_styles(&self, set: NodeId, retriever: Option<NodeId>) -> FirstLineStyles {
        let mut styles = FirstLineStyles::default();
        let Some(node) = self.get(set) else {
            return styles;
        };
        let context = match retriever.and_then(|id| self.retrieval.get(&id)) {
            Some(context) => self.context_within(set, context),
            None => self.retrieval.get(&set).cloned(),
        };
        if let Some(context) = context.filter(|_| node.data == FoNodeData::InitialPropertySet) {
            let contexts = Some(&mut styles.contexts);
            styles.styles = self.styles_from(node.next_sibling, &context, contexts);
            styles.styles.insert(set, Arc::clone(context.style()));
        }
        styles
    }

    /// The context of a node in a marker whose content inherits from `context`
    fn context_within(&self, node: NodeId, context: &Context) -> Option<Context> {
        let ancestors = std::iter::successors(Some(node), |id| self.get(*id)?.parent);
        let in_marker = |id: &NodeId| {
            let node = self.get(*id);
            node.is_some_and(|node| !matches!(node.data, FoNodeData::Marker { .. }))
        };
        let path: Vec<NodeId> = ancestors.take_while(in_marker).collect();
        let mut resolver = StyleResolver::within(context.clone());
        for node in path.into_iter().rev().filter_map(|id| self.get(id)) {
            let attributes = node.specified.as_deref()?;
            resolver.start(node.data.element(), attributes, &mut ());
        }
        resolver.context()
    }

    /// The styles of nodes from `first` on, with their siblings after them and all in them,
    /// if they inherit from `context`. `contexts` gets what markers inherit that are
    /// retrieved there.
    fn styles_from(
        &self,
        first: Option<NodeId>,
        context: &Context,
        mut contexts: Option<&mut HashMap<NodeId, Context>>,
    ) -> HashMap<NodeId, Arc<ComputedStyle>> {
        let mut styles = HashMap::new();
        let around = first.and_then(|id| self.get(id)?.parent);
        let root_style = Arc::clone(context.style());
        let mut resolver = StyleResolver::within(context.clone());
        let mut current = first;
        // Walks the subtrees without recursion, so that their depth does not matter
        while let Some((id, node)) = current.and_then(|id| Some((id, self.get(id)?))) {
            let parent_style = || node.parent.and_then(|parent| styles.get(&parent));
            let style = match &node.specified {
                Some(attributes) => resolver.start(node.data.element(), attributes, &mut ()),
                None => Arc::clone(parent_style().unwrap_or(&root_style)),
            };
            styles.insert(id, style);
            if self.retrieval.contains_key(&id) {
                if let Some((contexts, context)) = contexts.as_mut().zip(resolver.context()) {
                    contexts.insert(id, context);
                }
            }
            if node.first_child.is_some() {
                current = node.first_child;
                continue;
            }
            if node.specified.is_some() {
                resolver.end();
            }
            current = node.next_sibling;
            let mut parent = node.parent;
            while let (None, Some(id)) = (current, parent.filter(|id| Some(*id) != around)) {
                resolver.end();
                let ancestor = self.get(id);
                current = ancestor.and_then(|node| node.next_sibling);
                parent = ancestor.and_then(|node| node.parent);
            }
        }
        styles
    }
}

/// The styles of the content of an `fo:block` in its first line, from
/// [`FoTree::first_line_styles`]
#[derive(Debug, Default)]
pub struct FirstLineStyles {
    styles: HashMap<NodeId, Arc<ComputedStyle>>,
    /// What markers inherit that are retrieved in it
    contexts: HashMap<NodeId, Context>,
}

impl FirstLineStyles {
    /// The style of a node of the block there. The `fo:initial-property-set` itself has
    /// that of the `fo:inline` around all the others.
    #[must_use]
    pub fn get(&self, node: NodeId) -> Option<&Arc<ComputedStyle>> {
        self.styles.get(&node)
    }

    /// [`FoTree::retrieved_styles`] for a `retriever` in this line
    #[must_use]
    pub fn retrieved_styles(
        &self,
        tree: &FoTree,
        marker: NodeId,
        retriever: NodeId,
    ) -> HashMap<NodeId, Arc<ComputedStyle>> {
        let Some(context) = self.contexts.get(&retriever) else {
            return tree.retrieved_styles(marker, retriever);
        };
        let first = tree.get(marker).and_then(|marker| marker.first_child);
        tree.styles_from(first, context, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::FoNodeData;
    use fop_types::Location;

    fn add(tree: &mut FoTree, parent: Option<NodeId>, text: &str) -> NodeId {
        let node = FoNode::new(
            FoNodeData::Text(text.to_string()),
            Arc::clone(ComputedStyle::initial()),
            Location::unknown(),
        );
        tree.append(parent, node).expect("test: small tree")
    }

    #[test]
    fn a_tree_can_cross_threads() {
        fn check<T: Send + Sync + 'static>() {}
        check::<FoTree>();
        check::<ComputedStyle>();
    }

    #[test]
    fn children_are_in_the_order_in_which_they_are_added() {
        let mut tree = FoTree::new();
        let root = add(&mut tree, None, "root");
        let first = add(&mut tree, Some(root), "first");
        let grandchild = add(&mut tree, Some(first), "grandchild");
        let second = add(&mut tree, Some(root), "second");
        let third = add(&mut tree, Some(root), "third");
        let children: Vec<NodeId> = tree.children(root).collect();
        assert_eq!(children, [first, second, third]);
        assert_eq!(tree.children(first).collect::<Vec<_>>(), [grandchild]);
        assert_eq!(tree.children(grandchild).count(), 0);
        assert_eq!(tree.depth(root), 0);
        assert_eq!(tree.depth(grandchild), 2);
        assert_eq!(tree.root().map(|(id, _)| id), Some(root));
    }

    /// An `fo:initial-property-set` keeps attributes as a marker does, but its block stays
    /// where it is.
    #[test]
    fn only_markers_are_shown_somewhere_else() {
        let document = r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
            <fo:page-sequence master-reference="p"><fo:flow flow-name="xsl-region-body">
              <fo:block><fo:marker marker-class-name="m"><fo:inline>there</fo:inline></fo:marker>
                <fo:initial-property-set color="red"/>
                <fo:inline font-weight="bold">here</fo:inline> and here</fo:block>
            </fo:flow></fo:page-sequence></fo:root>"#;
        let tree = crate::FoTreeBuilder::new()
            .parse_str(document)
            .expect("test: FO");
        let texts: Vec<_> = tree
            .iter()
            .filter_map(|(id, node)| match &node.data {
                FoNodeData::Text(text) if !text.trim().is_empty() => {
                    Some((text.trim(), tree.is_in_marker(id)))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            texts,
            [("there", true), ("here", false), ("and here", false)]
        );
        let is_inside = |wanted: fn(&FoNodeData) -> bool| -> Vec<bool> {
            let found = tree.iter().filter(|(_, node)| wanted(&node.data));
            found.map(|(id, _)| tree.is_in_marker(id)).collect()
        };
        let is_marker = |data: &FoNodeData| matches!(data, FoNodeData::Marker { .. });
        assert_eq!(is_inside(is_marker), [true]);
        let is_inline = |data: &FoNodeData| matches!(data, FoNodeData::Inline);
        assert_eq!(is_inside(is_inline), [true, false]);
        assert_eq!(is_inside(|data| matches!(data, FoNodeData::Block)), [false]);
    }

    #[test]
    fn the_default_size_is_for_pages_without_one() {
        let document = r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
            <fo:layout-master-set>
              <fo:simple-page-master master-name="a"><fo:region-body/></fo:simple-page-master>
              <fo:simple-page-master master-name="b" page-width="1in"><fo:region-body/>
              </fo:simple-page-master>
              <fo:simple-page-master master-name="c" page-height="indefinite"><fo:region-body/>
              </fo:simple-page-master>
            </fo:layout-master-set></fo:root>"#;
        let mut tree = crate::FoTreeBuilder::new()
            .parse_str(document)
            .expect("test: FO");
        let sizes = |tree: &FoTree| -> Vec<_> {
            tree.iter()
                .filter(|(_, node)| matches!(node.data, FoNodeData::SimplePageMaster { .. }))
                .map(|(_, node)| (node.style.page.width, node.style.page.height))
                .collect()
        };
        let before = sizes(&tree);
        tree.set_default_page_size(None, None);
        assert_eq!(sizes(&tree), before);

        let pt = |pt| PageSize::Length(Length::from_pt(pt));
        tree.set_default_page_size(Some(Length::from_pt(300.0)), Some(Length::from_pt(400.0)));
        assert_eq!(
            sizes(&tree),
            [
                (pt(300.0), pt(400.0)),
                (pt(72.0), pt(400.0)),
                (pt(300.0), PageSize::Indefinite)
            ]
        );
    }

    #[test]
    fn ids_beyond_the_range_name_no_node() {
        let tree = FoTree::new();
        assert!(tree.get(NodeId::from_index(usize::MAX)).is_none());
        assert_eq!(NodeId::from_index(7).to_string(), "Node(7)");
    }
}
