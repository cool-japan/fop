//! Documents for the tests of the generators

use fop_core::{FoTree, FoTreeBuilder, NodeId};

const MASTER: &str = r#"<fo:simple-page-master master-name="m"><fo:region-body/><fo:region-before extent="0pt"/></fo:simple-page-master>"#;

/// A document with these page sequences, for the master `m`
pub(in crate::flow) fn document(sequences: &str) -> FoTree {
    let document = format!(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"><fo:layout-master-set>{MASTER}</fo:layout-master-set>{sequences}</fo:root>"#
    );
    FoTreeBuilder::new()
        .parse_str(&document)
        .expect("test: a valid document")
}

/// A document with one page sequence
pub(in crate::flow) fn sequence(content: &str) -> FoTree {
    document(&format!(
        r#"<fo:page-sequence master-reference="m">{content}</fo:page-sequence>"#
    ))
}

/// A document with this content in its flow
pub(in crate::flow) fn flow(content: &str) -> FoTree {
    sequence(&body(content))
}

/// An `fo:flow` for the region-body
pub(in crate::flow) fn body(content: &str) -> String {
    format!(r#"<fo:flow flow-name="xsl-region-body">{content}</fo:flow>"#)
}

/// The formatting object with an `id`
pub(in crate::flow) fn node(tree: &FoTree, id: &str) -> NodeId {
    tree.id_registry()
        .lookup_id(id)
        .expect("test: an object with this id")
}
