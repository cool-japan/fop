//! Documents for tests, and what is in their area trees

use crate::area::{Area, AreaId, AreaTree, AreaType};
use fop_core::{FoTree, FoTreeBuilder, NodeId};

/// A page of 400pt by 600pt that is all region-body
const PAGE: &str = r#"<fo:simple-page-master master-name="m" page-width="400pt" page-height="600pt"><fo:region-body/></fo:simple-page-master>"#;

/// Parse a document with the given page masters and page sequences.
pub(crate) fn document(masters: &str, sequences: &str) -> FoTree {
    let document = format!(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"><fo:layout-master-set>{masters}</fo:layout-master-set>{sequences}</fo:root>"#
    );
    FoTreeBuilder::new()
        .parse_str(&document)
        .expect("test: a valid document")
}

/// A page sequence that refers to the master `m`, by default a page of 400pt by
/// 600pt that is all region-body.
pub(crate) fn sequence(masters: &str, content: &str) -> FoTree {
    let masters = if masters.is_empty() { PAGE } else { masters };
    let sequence =
        format!(r#"<fo:page-sequence master-reference="m">{content}</fo:page-sequence>"#);
    document(masters, &sequence)
}

/// The content of a flow on pages of 400pt by 600pt
pub(crate) fn flow(content: &str) -> FoTree {
    sequence("", &body(content))
}

/// An `fo:flow` for the region-body
pub(crate) fn body(content: &str) -> String {
    format!(r#"<fo:flow flow-name="xsl-region-body">{content}</fo:flow>"#)
}

/// The formatting object with an `id`
pub(crate) fn node(tree: &FoTree, id: &str) -> NodeId {
    tree.id_registry()
        .lookup_id(id)
        .expect("test: an object with this id")
}

/// All areas of a type, in the order of the tree
pub(crate) fn areas(tree: &AreaTree, area_type: AreaType) -> Vec<&Area> {
    tree.iter()
        .map(|(_, node)| &node.area)
        .filter(|area| area.area_type == area_type)
        .collect()
}

/// The children of an area that have a type
pub(crate) fn children(tree: &AreaTree, parent: AreaId, area_type: AreaType) -> Vec<AreaId> {
    let mut children = tree.children(parent);
    children.retain(|id| {
        tree.get(*id)
            .is_some_and(|node| node.area.area_type == area_type)
    });
    children
}

/// The text of an area and of those in it, one word after the other
pub(crate) fn text(tree: &AreaTree, id: AreaId) -> String {
    fn collect<'t>(tree: &'t AreaTree, id: AreaId, words: &mut Vec<&'t str>) {
        let own = tree.get(id).and_then(|node| node.area.text_content());
        words.extend(own.into_iter().flat_map(str::split_whitespace));
        for child in tree.children(id) {
            collect(tree, child, words);
        }
    }
    let mut words = Vec::new();
    collect(tree, id, &mut words);
    words.join(" ")
}
