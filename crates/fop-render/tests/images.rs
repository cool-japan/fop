//! Images held in memory, from XSL-FO to the areas and the PDF.

use fop_core::FoTreeBuilder;
use fop_layout::{AreaTree, AreaType, LayoutEngine};
use fop_render::PdfRenderer;
use std::io::Cursor;

/// A PNG of 4 x 2 pixels: red, green, blue, white above, and the reverse below.
const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAQAAAACCAIAAADwyuo0AAAAF0lEQVR4nAXBAQEAAACAEP9PF0KoUpHEm34L9TPkxoUAAAAASUVORK5CYII=";

fn areas(body: &str) -> AreaTree {
    let fo = format!(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
<fo:layout-master-set><fo:simple-page-master master-name="p" page-width="200mm" page-height="200mm">
<fo:region-body/></fo:simple-page-master></fo:layout-master-set>
<fo:page-sequence master-reference="p"><fo:flow flow-name="xsl-region-body">{body}</fo:flow></fo:page-sequence></fo:root>"#
    );
    let arena = FoTreeBuilder::new()
        .parse(Cursor::new(fo))
        .expect("test: parse");
    LayoutEngine::new().layout(&arena).expect("test: layout")
}

/// x, y, width and height of every image in points, relative to its parent.
fn images(areas: &AreaTree) -> Vec<[f64; 4]> {
    areas
        .iter()
        .filter(|(_, n)| {
            matches!(n.area.area_type, AreaType::Viewport) && n.area.image_data().is_some()
        })
        .map(|(_, n)| {
            let g = &n.area.geometry;
            [g.x, g.y, g.width, g.height].map(|l| l.to_pt())
        })
        .collect()
}

fn close(found: &[[f64; 4]], expected: [f64; 4]) {
    assert_eq!(found.len(), 1);
    for (a, b) in found[0].iter().zip(expected) {
        assert!((a - b).abs() < 0.01, "{found:?} {expected:?}");
    }
}

#[test]
fn an_image_from_a_data_uri_is_in_the_pdf() {
    let areas = areas(&format!(
        r#"<fo:block><fo:external-graphic src="url('data:image/png;base64,{PNG}')" content-width="100pt"/></fo:block>"#
    ));
    // Twice as wide as high, like the picture.
    close(&images(&areas), [0.0, 0.0, 100.0, 50.0]);
    let pdf = PdfRenderer::new()
        .render(&areas)
        .expect("test: render")
        .to_bytes()
        .expect("test: bytes");
    let text = String::from_utf8_lossy(&pdf);
    assert!(text.contains("/Subtype /Image"));
    assert!(text.contains("/Width 4") && text.contains("/Height 2"));
}

#[test]
fn an_image_keeps_its_proportions_in_a_frame() {
    let areas = areas(&format!(
        r#"<fo:block text-align="center"><fo:external-graphic src="data:image/png;base64,{PNG}" width="80pt" height="80pt" content-width="scale-to-fit" content-height="scale-to-fit"/></fo:block>"#
    ));
    let page = 200.0 / 25.4 * 72.0;
    close(&images(&areas), [(page - 80.0) / 2.0, 0.0, 80.0, 40.0]);
}

/// The text after the image starts below it, and the row of a table is as high as its image.
#[test]
fn an_image_takes_its_height() {
    let areas = areas(&format!(
        r#"<fo:table table-layout="fixed" width="200pt"><fo:table-column column-width="200pt"/><fo:table-body><fo:table-row><fo:table-cell>
<fo:block><fo:external-graphic src="data:image/png;base64,{PNG}" content-height="30pt"/></fo:block><fo:block font-size="10pt" line-height="10pt">below</fo:block>
</fo:table-cell></fo:table-row></fo:table-body></fo:table>"#
    ));
    close(&images(&areas), [0.0, 0.0, 60.0, 30.0]);
    let below = areas
        .iter()
        .find(|(_, n)| n.area.text_content() == Some("below"))
        .and_then(|(_, n)| n.parent)
        .and_then(|id| areas.get(id))
        .expect("test: text");
    assert!((below.area.geometry.y.to_pt() - 30.0).abs() < 0.01);
}

#[test]
fn a_broken_image_leaves_the_document_whole() {
    let areas = areas(
        r#"<fo:block><fo:external-graphic src="data:image/png;base64,%%" content-width="10pt" content-height="10pt"/></fo:block>"#,
    );
    assert!(images(&areas).is_empty());
    assert!(PdfRenderer::new().render(&areas).is_ok());
}
