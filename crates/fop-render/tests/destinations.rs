//! Bookmarks and links, from XSL-FO to the PDF: each leads to the place it names.

use fop_core::FoTreeBuilder;
use fop_layout::LayoutEngine;
use fop_render::{ParallelRenderer, PdfRenderer};
use std::io::Cursor;

/// The PDF of a document whose elements move over page breaks, as text.
fn pdf(parallel: bool) -> String {
    let filler: String = (0..14)
        .map(|n| format!("<fo:block>filler {n}</fo:block>"))
        .collect();
    let ids = [
        "first", "cell", "item", "forced", "moved", "sequence", "none",
    ];
    let bookmarks: String = ids
        .iter()
        .map(|id| {
            format!(
                r#"<fo:bookmark internal-destination="{id}"><fo:bookmark-title>to {id}</fo:bookmark-title></fo:bookmark>"#
            )
        })
        .collect();
    let fo = format!(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
<fo:layout-master-set><fo:simple-page-master master-name="p" page-width="90mm" page-height="100mm">
<fo:region-body margin-top="20pt"/></fo:simple-page-master></fo:layout-master-set>
<fo:bookmark-tree>{bookmarks}<fo:bookmark external-destination="url('https://example.com/b')">
<fo:bookmark-title>outside</fo:bookmark-title></fo:bookmark></fo:bookmark-tree>
<fo:page-sequence master-reference="p"><fo:flow flow-name="xsl-region-body">
<fo:block id="first">First</fo:block>
<fo:block><fo:basic-link internal-destination="moved">inside</fo:basic-link></fo:block>
<fo:block><fo:basic-link external-destination="url('https://example.com/l')">out</fo:basic-link></fo:block>
<fo:table table-layout="fixed" width="70mm"><fo:table-column column-width="70mm"/><fo:table-body>
<fo:table-row><fo:table-cell><fo:block id="cell">Cell</fo:block></fo:table-cell></fo:table-row>
</fo:table-body></fo:table>
<fo:list-block><fo:list-item id="item"><fo:list-item-label><fo:block>1</fo:block></fo:list-item-label>
<fo:list-item-body><fo:block>Item</fo:block></fo:list-item-body></fo:list-item></fo:list-block>
<fo:block break-before="page" id="forced">Forced</fo:block>
{filler}{filler}<fo:block id="moved">Moved</fo:block>
</fo:flow></fo:page-sequence>
<fo:page-sequence master-reference="p" id="sequence"><fo:flow flow-name="xsl-region-body">
<fo:block>Last</fo:block></fo:flow></fo:page-sequence></fo:root>"#
    );
    let fo_tree = FoTreeBuilder::new()
        .parse(Cursor::new(fo))
        .expect("test: parse");
    let areas = LayoutEngine::new().layout(&fo_tree).expect("test: layout");
    let document = if parallel {
        ParallelRenderer::new(2).render_with_fo(&areas, &fo_tree)
    } else {
        PdfRenderer::new().render_with_fo(&areas, &fo_tree)
    };
    let bytes = document
        .expect("test: render")
        .to_bytes()
        .expect("test: bytes");
    String::from_utf8_lossy(&bytes).into_owned()
}

/// The object with this text, up to its end.
fn object<'a>(pdf: &'a str, text: &str) -> &'a str {
    pdf.split("endobj\n")
        .find(|object| object.contains(text))
        .unwrap_or_else(|| panic!("no object with {text} in {pdf}"))
}

/// Page and height of the destination in an object, as in `/Dest [7 0 R /XYZ 0 100.00 0]`.
fn destination(pdf: &str, object: &str) -> Option<(usize, f64)> {
    let kids = pdf.split("/Kids [").nth(1).expect("test: page tree");
    let pages: Vec<&str> = kids
        .split(']')
        .next()
        .expect("test: pages")
        .split(" 0 R ")
        .collect();
    let mut parts = object.split("/Dest [").nth(1)?.split(' ');
    let page = parts.next().expect("test: page object");
    let height = parts.nth(4).expect("test: height");
    Some((
        pages.iter().position(|&id| id == page).expect("test: page") + 1,
        height.parse().expect("test: number"),
    ))
}

#[test]
fn bookmarks_lead_to_the_page_of_their_element() {
    for parallel in [false, true] {
        let pdf = pdf(parallel);
        let page = |id: &str| {
            let item = object(&pdf, &format!("/Title (to {id})"));
            destination(&pdf, item).map(|(page, _)| page)
        };
        for id in ["first", "cell", "item"] {
            assert_eq!(page(id), Some(1), "{id}");
        }
        assert_eq!(page("forced"), Some(2));
        assert_eq!(page("moved"), Some(3));
        assert_eq!(page("sequence"), Some(4));
        // An element that is not in the document: no destination rather than a wrong one.
        assert_eq!(page("none"), None);

        let outside = object(&pdf, "/Title (outside)");
        assert!(
            outside.contains("/A << /S /URI /URI (https://example.com/b) >>"),
            "{outside}"
        );
    }
}

#[test]
fn links_lead_to_the_place_of_their_element() {
    let pdf = pdf(false);
    let link = object(&pdf, "/Subtype /Link");
    let (page, height) = destination(&pdf, link).expect("test: destination");
    assert_eq!(page, 3);

    // The link ends up right above the text that it names.
    let content = object(&pdf, "(Moved)");
    let baseline: f64 = content
        .lines()
        .take_while(|line| !line.contains("(Moved)"))
        .filter_map(|line| line.strip_suffix(" Td"))
        .last()
        .and_then(|position| position.split(' ').next_back())
        .and_then(|y| y.parse().ok())
        .unwrap_or_else(|| panic!("no position in {content}"));
    assert!(
        (0.0..=20.0).contains(&(height - baseline)),
        "{height} {baseline}"
    );

    let outside = object(&pdf, "/URI (https://example.com/l)");
    assert!(outside.contains("/S /URI"), "{outside}");
}
