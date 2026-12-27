//! `xml:base` from the document to the URI of a picture: the FO tree keeps the
//! attributes, and `fop-resources` joins them.

use fop_core::{FoNodeData, FoTree, FoTreeBuilder};
use fop_resources::{uri_specification, Uri, UriError};

const DOCUMENT: &str = r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format" xml:base="BASE">
<fo:layout-master-set><fo:simple-page-master master-name="p"><fo:region-body/></fo:simple-page-master></fo:layout-master-set>
<fo:page-sequence master-reference="p" xml:base="chapter/one.xml"><fo:flow flow-name="xsl-region-body">
<fo:block><fo:external-graphic src="1.png"/></fo:block>
<fo:block xml:base="img/"><fo:external-graphic src="url('2 a.png')"/>
<fo:block xml:base="../b/"><fo:external-graphic src="./3.png"/><fo:external-graphic src="/4.png"/></fo:block>
<fo:block xml:base="http://other.example/x/y"><fo:external-graphic src="5.png"/></fo:block>
</fo:block>
</fo:flow></fo:page-sequence></fo:root>"#;

fn parse(base: &str) -> FoTree {
    FoTreeBuilder::new()
        .parse_str(&DOCUMENT.replace("BASE", base))
        .expect("test: valid document")
}

/// The URIs of all pictures
fn pictures(tree: &FoTree, document: Option<&Uri>) -> Vec<Result<String, UriError>> {
    tree.iter()
        .filter_map(|(id, node)| {
            let FoNodeData::ExternalGraphic { src, .. } = &node.data else {
                return None;
            };
            let resolve = || {
                let src = uri_specification(src);
                let base = Uri::base_for(src, document, tree.base_uris(id))?;
                let uri = Uri::resolve(base.as_ref(), src)?;
                Ok(uri.to_string())
            };
            Some(resolve())
        })
        .collect()
}

/// Worked out with RFC 3986 section 5.2
#[test]
fn nested_bases_are_joined() {
    let document = Uri::parse("file:///books/fo/book.fo").expect("test: valid URI");
    let expected = |directory: &str, root: &str| {
        [
            format!("{directory}/chapter/1.png"),
            format!("{directory}/chapter/img/2%20a.png"),
            format!("{directory}/chapter/b/3.png"),
            format!("{root}/4.png"),
            "http://other.example/x/5.png".to_string(),
        ]
        .map(Ok)
    };
    assert_eq!(
        pictures(&parse("../src/"), Some(&document)),
        expected("file:///books/src", "file://")
    );
    // An absolute base makes that of the document irrelevant.
    for document in [None, Some(&document)] {
        assert_eq!(
            pictures(&parse("http://example.org/s/"), document),
            expected("http://example.org/s", "http://example.org")
        );
    }
}

#[test]
fn without_a_base_only_absolute_uris_are_known() {
    let relative = || Err(UriError::Relative);
    assert_eq!(
        pictures(&parse("../src/"), None),
        [
            relative(),
            relative(),
            relative(),
            relative(),
            Ok("http://other.example/x/5.png".to_string())
        ]
    );
}
