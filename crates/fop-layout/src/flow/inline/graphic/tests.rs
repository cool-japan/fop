use super::*;
use crate::flow::tree::test_support::{flow, node};

const BASE: f64 = 200.0;

/// Viewport and content of a graphic of 40 x 20 points with these attributes
fn sizes(attributes: &str) -> ([f64; 2], [f64; 4]) {
    let tree = flow(&format!(
        r#"<fo:block><fo:external-graphic id="g" src="x" {attributes}/></fo:block>"#
    ));
    let style = &tree.get(node(&tree, "g")).expect("test: a node").style;
    let own = (Length::from_pt(40.0), Length::from_pt(20.0));
    let graphic = Graphic::new(style, Length::from_pt(BASE), None, own);
    let points = |length: Mpt| length as f64 / 1_000.0;
    (
        [points(graphic.width), points(graphic.inner)],
        graphic.content.map(points),
    )
}

/// 7.15.3 to 7.15.6 and 7.15.12
#[test]
fn sizes_follow_from_the_properties() {
    let whole = |width, height| ([width, height], [0.0, 0.0, width, height]);
    for (attributes, expected) in [
        ("", whole(40.0, 20.0)),
        // Proportional, or in one direction only
        (r#"content-width="20pt""#, whole(20.0, 10.0)),
        (r#"content-height="150%""#, whole(60.0, 30.0)),
        (
            r#"content-width="20pt" scaling="non-uniform""#,
            whole(20.0, 20.0),
        ),
        (
            r#"content-width="20pt" content-height="30pt" scaling="non-uniform""#,
            whole(20.0, 30.0),
        ),
        // The shape stays, and neither size is exceeded.
        (
            r#"content-width="80pt" content-height="30pt""#,
            whole(60.0, 30.0),
        ),
        // A viewport does not scale anything by itself.
        (
            r#"width="100pt" height="50pt""#,
            ([100.0, 50.0], [0.0, 0.0, 40.0, 20.0]),
        ),
        (
            r#"width="100pt" height="50pt" text-align="end" display-align="center""#,
            ([100.0, 50.0], [60.0, 15.0, 40.0, 20.0]),
        ),
        // 50% of 200
        (
            r#"width="50%" content-width="scale-to-fit""#,
            whole(100.0, 50.0),
        ),
        (
            r#"width="100pt" height="30pt" content-width="scale-to-fit" content-height="scale-to-fit""#,
            ([100.0, 30.0], [0.0, 0.0, 60.0, 30.0]),
        ),
        (
            r#"width="100pt" height="30pt" content-width="scale-to-fit" content-height="scale-to-fit" scaling="non-uniform""#,
            whole(100.0, 30.0),
        ),
        (
            r#"width="100pt" content-width="scale-down-to-fit""#,
            ([100.0, 20.0], [0.0, 0.0, 40.0, 20.0]),
        ),
        (
            r#"width="10pt" content-width="scale-down-to-fit""#,
            whole(10.0, 5.0),
        ),
        (
            r#"width="10pt" content-width="scale-up-to-fit""#,
            ([10.0, 20.0], [0.0, 0.0, 40.0, 20.0]),
        ),
        // Without a viewport there is nothing to fit into, except for a limit.
        (r#"content-width="scale-to-fit""#, whole(40.0, 20.0)),
        (
            r#"max-width="30pt" content-width="scale-down-to-fit""#,
            whole(30.0, 15.0),
        ),
        // Percentages of an unknown height are `auto`.
        (r#"height="50%""#, whole(40.0, 20.0)),
    ] {
        assert_eq!(sizes(attributes), expected, "{attributes}");
    }
}

#[test]
fn svg_images_tell_their_size() {
    let size = |xml: &str| svg_size(xml).map(|(x, y)| (x.to_pt(), y.to_pt()));
    for (xml, expected) in [
        // A pixel is 0.75pt.
        (r#"<svg width="40" height="8px"/>"#, Some((30.0, 6.0))),
        (r#"<svg width='1in' height='12pt'>"#, Some((72.0, 12.0))),
        (
            "<?xml version=\"1.0\"?><!-- <svg width='1'> --><s:svg xmlns:s=\"x\" viewBox=\"0 0 100,40\"/>",
            Some((75.0, 30.0)),
        ),
        (r#"<svg width="10pt" viewBox="0 0 5 20"/>"#, Some((10.0, 40.0))),
        (r#"<svg height="10pt" viewBox="0 0 5 20"/>"#, Some((2.5, 10.0))),
        (r#"<svg stroke-width="3" title="a > b" height="1pt" width="2pt"/>"#, Some((2.0, 1.0))),
        (r#"<svg width="100%" height="8"/>"#, None),
        (r#"<svg width="é" height="=8"/>"#, None),
        (r#"<math width="1" height="1"/>"#, None),
        ("<svg width=", None),
        ("<!-- ", None),
        ("", None),
    ] {
        assert_eq!(size(xml), expected, "{xml}");
    }
}
