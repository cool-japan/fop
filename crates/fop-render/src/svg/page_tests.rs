//! Whole pages, from the area tree to SVG.

use super::*;
#[cfg(feature = "raster")]
use crate::image_pixels::tests::bmp_file;
use crate::image_pixels::tests::png_file;
use fop_layout::area::{BorderStyle, TextDecoration, TraitSet};
use fop_layout::layout::OverflowBehavior;
use fop_layout::AreaType;
use fop_types::Rect;

fn rect(x: f64, y: f64, width: f64, height: f64) -> Rect {
    Rect::new(
        Length::from_pt(x),
        Length::from_pt(y),
        Length::from_pt(width),
        Length::from_pt(height),
    )
}

fn add_page(tree: &mut AreaTree, size: (f64, f64), areas: Vec<Area>) {
    let page = tree.add_area(Area::new(AreaType::Page, rect(0.0, 0.0, size.0, size.1)));
    for area in areas {
        let id = tree.add_area(area);
        tree.append_child(page, id).expect("test: append");
    }
}

/// The only page of a document with these areas.
fn page_with(areas: Vec<Area>) -> String {
    let mut tree = AreaTree::new();
    add_page(&mut tree, (300.0, 400.0), areas);
    let mut pages = SvgRenderer::new()
        .render_to_svg_pages(&tree)
        .expect("test: svg");
    assert_eq!(pages.len(), 1);
    pages.remove(0)
}

fn text(content: &str, traits: TraitSet) -> Area {
    Area::text(rect(20.0, 40.0, 200.0, 12.0), content.to_string()).with_traits(traits)
}

fn font(families: &str) -> TraitSet {
    TraitSet {
        font_family: Some(families.to_string()),
        font_size: Some(Length::from_pt(10.0)),
        ..TraitSet::default()
    }
}

/// The value of an attribute in the first element that has it.
fn attribute<'a>(svg: &'a str, name: &str) -> Option<&'a str> {
    let start = svg.find(&format!(" {name}=\""))? + name.len() + 3;
    svg[start..].split('"').next()
}

fn small_png() -> Vec<u8> {
    png_file(
        (1, 1),
        oxiarc_png::ColorType::Indexed,
        oxiarc_png::BitDepth::Eight,
        Some((&[9, 8, 7], &[])),
        &[0],
    )
}

#[test]
fn pages_are_stacked_in_one_document() {
    let mut tree = AreaTree::new();
    for size in [(100.0, 200.0), (150.0, 100.0), (100.0, 50.0)] {
        let mut clipped = Area::new(AreaType::Block, rect(0.0, 0.0, 10.0, 10.0));
        clipped.traits.overflow = Some(OverflowBehavior::Hidden);
        add_page(&mut tree, size, vec![clipped]);
    }
    let svg = SvgRenderer::new().render_to_svg(&tree).expect("test: svg");
    let elements: Vec<&str> = svg.lines().filter(|l| l.starts_with("<svg")).collect();
    // 200 + 100 + 50 and two gaps of 10
    assert!(
        elements[0].ends_with(r#"width="150pt" height="370pt" viewBox="0 0 150 370">"#),
        "{}",
        elements[0]
    );
    assert_eq!(
        elements[1..],
        [
            r#"<svg id="page-1" x="0" y="0" width="100" height="200" viewBox="0 0 100 200">"#,
            r#"<svg id="page-2" x="0" y="210" width="150" height="100" viewBox="0 0 150 100">"#,
            r#"<svg id="page-3" x="0" y="320" width="100" height="50" viewBox="0 0 100 50">"#,
        ]
    );
    // All identifiers are different
    let mut ids: Vec<&str> = svg
        .split(" id=\"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .collect();
    let count = ids.len();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!((ids.len(), count), (6, 6), "{ids:?}");

    let pages = SvgRenderer::new()
        .render_to_svg_pages(&tree)
        .expect("test: svg");
    let sizes: Vec<_> = pages.iter().map(|p| attribute(p, "viewBox")).collect();
    assert_eq!(
        sizes,
        [Some("0 0 100 200"), Some("0 0 150 100"), Some("0 0 100 50")]
    );
}

#[test]
fn text_has_baseline_fonts_and_spacing() {
    let traits = TraitSet {
        letter_spacing: Some(Length::from_pt(2.0)),
        word_spacing: Some(Length::from_pt(3.0)),
        font_weight: Some(700),
        text_decoration: Some(TextDecoration {
            underline: true,
            overline: false,
            line_through: false,
        }),
        ..font("Georgia, 'Times New Roman', serif")
    };
    let svg = page_with(vec![text("a  <b>", traits)]);
    assert_eq!(attribute(&svg, "font-weight"), Some("700"));
    assert_eq!(attribute(&svg, "xml:space"), Some("preserve"));
    assert_eq!(
        attribute(&svg, "font-family"),
        Some(
            "Georgia, &apos;Times New Roman&apos;, Times, &apos;Liberation Serif&apos;, \
             &apos;Nimbus Roman&apos;, serif"
        )
    );
    assert!(svg.contains(">a  &lt;b&gt;</text>"));
    // Times 10pt in a line of 12pt: 40 + (12 + 6.83 - 2.17) / 2
    let element = svg.lines().find(|l| l.contains("<text")).expect("test");
    assert_eq!(attribute(element, "y"), Some("48.33"));
    // The spacing is in the places. Times-Bold: a 500, space 250, less 570, b 556. Next to
    // a letter is 1pt (XSL-FO 1.1, 7.17.2), and next to a space 1.5pt (7.17.8):
    // 5 + 1 + 1.5, 2.5 + 3, 2.5 + 1.5 + 1, 5.7 + 2, 5.56 + 2
    assert_eq!(attribute(element, "x"), Some("20 27.5 33 38 45.7 53.26"));
    // The line reaches to the end of the last letter: 53.26 + 5.7 - 20
    let line = svg.lines().find(|l| l.contains("<rect")).expect("test");
    assert_eq!(attribute(line, "x"), Some("20"));
    assert_eq!(attribute(line, "width"), Some("38.96"));
}

#[test]
fn only_harmless_external_links_become_links() {
    let link = |to: &str| {
        let traits = TraitSet {
            link_destination: Some(to.to_string()),
            ..font("Helvetica")
        };
        page_with(vec![text("x", traits)])
    };
    let svg = link("https://example.com/?a=1&b=2");
    assert_eq!(
        attribute(&svg, "xlink:href"),
        Some("https://example.com/?a=1&amp;b=2")
    );
    assert!(svg.find("<a ") < svg.find("<text") && svg.find("<text") < svg.find("</a>"));
    for other in ["chapter-1", "JavaScript:alert(1)", "data:text/html,x"] {
        assert!(!link(other).contains("<a "), "{other}");
    }
}

#[test]
fn opacity_covers_the_whole_area() {
    let mut tree = AreaTree::new();
    let page = tree.add_area(Area::new(AreaType::Page, rect(0.0, 0.0, 100.0, 100.0)));
    let mut block = Area::new(AreaType::Block, rect(10.0, 10.0, 50.0, 50.0));
    block.traits.opacity = Some(0.5);
    block.traits.background_color = Some(Color::RED);
    let block = tree.add_area(block);
    tree.append_child(page, block).expect("test: append");
    let child = tree.add_area(text("inside", font("Helvetica")));
    tree.append_child(block, child).expect("test: append");

    let svg = SvgRenderer::new().render_to_svg(&tree).expect("test: svg");
    let (start, rest) = svg.split_once(r#"<g opacity="0.5">"#).expect("test: group");
    let (group, _) = rest.split_once("</g>").expect("test: end of the group");
    assert!(!start.contains("<rect"));
    assert!(group.contains("<rect") && group.contains(">inside</text>"));
    assert!(!group.contains("opacity"), "applied twice");
}

#[test]
fn borders_have_their_style() {
    let block = |style| {
        let mut block = Area::new(AreaType::Block, rect(10.0, 20.0, 100.0, 50.0));
        block.traits.border_width = Some([
            Length::from_pt(2.0),
            Length::ZERO,
            Length::ZERO,
            Length::ZERO,
        ]);
        block.traits.border_color = Some([Color::BLUE; 4]);
        block.traits.border_style = Some([style; 4]);
        page_with(vec![block])
    };
    assert!(block(BorderStyle::Solid)
        .contains(r##"<rect x="10" y="20" width="100" height="2" fill="#0000ff" />"##));
    let dashed = block(BorderStyle::Dashed);
    assert!(dashed.contains(r#"<line x1="10" y1="21" x2="110" y2="21" stroke-width="2""#));
    assert!(attribute(&dashed, "stroke-dasharray").is_some_and(|d| d.starts_with("6 ")));
    let dotted = block(BorderStyle::Dotted);
    assert_eq!(attribute(&dotted, "stroke-linecap"), Some("round"));
    assert_eq!(block(BorderStyle::Double).matches("<rect").count(), 2);
    assert_eq!(block(BorderStyle::Hidden).matches("<rect").count(), 0);
}

#[test]
fn a_background_can_have_different_corners() {
    let mut block = Area::new(AreaType::Block, rect(0.0, 0.0, 100.0, 50.0));
    block.traits.background_color = Some(Color::rgba(255, 0, 0, 51));
    block.traits.border_radius = Some([10.0, 0.0, 0.0, 0.0].map(Length::from_pt));
    let svg = page_with(vec![block]);
    let path = attribute(&svg, "d").expect("test: path");
    assert!(
        path.starts_with("M0 10C0 4.477 4.477 0 10 0L100 0L100 50L0 50Z"),
        "{path}"
    );
    assert_eq!(attribute(&svg, "fill-opacity"), Some("0.2"));
}

#[test]
fn an_image_is_stored_once_and_stretched_to_its_area() {
    let image = |y| Area::viewport_with_image(rect(10.0, y, 60.0, 30.0), small_png());
    let broken = Area::viewport_with_image(rect(0.0, 0.0, 9.0, 9.0), b"GIF89a".to_vec());
    let mut tree = AreaTree::new();
    add_page(
        &mut tree,
        (100.0, 100.0),
        vec![broken, image(0.0), image(40.0)],
    );
    add_page(&mut tree, (100.0, 100.0), vec![image(5.0)]);
    let svg = SvgRenderer::new().render_to_svg(&tree).expect("test: svg");
    assert_eq!(svg.matches("data:image/png;base64,").count(), 1);
    assert_eq!(attribute(&svg, "preserveAspectRatio"), Some("none"));
    let uses: Vec<&str> = svg
        .lines()
        .filter_map(|l| l.trim().strip_prefix("<use "))
        .collect();
    assert_eq!(uses.len(), 3);
    assert_eq!(
        uses[1],
        r##"xlink:href="#image-1" transform="translate(10 40) scale(60 30)" />"##
    );
    // Every file of its own needs the image.
    for page in SvgRenderer::new()
        .render_to_svg_pages(&tree)
        .expect("test: svg")
    {
        assert_eq!(page.matches("data:image/png;base64,").count(), 1);
    }
}

#[test]
fn base_64() {
    assert_eq!(base64_encode(b""), "");
    assert_eq!(base64_encode(b"f"), "Zg==");
    assert_eq!(base64_encode(b"fo"), "Zm8=");
    assert_eq!(base64_encode(b"foo"), "Zm9v");
    assert_eq!(base64_encode(b"foob\xff"), "Zm9vYv8=");
}

#[test]
fn characters_that_xml_forbids_are_left_out() {
    assert_eq!(escape_xml("a\u{1}\u{FFFF}<'\t"), "a&lt;&apos;\t");
}

#[cfg(feature = "raster")]
#[test]
fn readers_of_svg_get_only_files_that_they_know() {
    use crate::image_pixels::tests::jpeg::{cmyk_file, jpeg_file, two_blocks, with_orientation};
    use oxiarc_jpeg::InputColor;

    let gray = jpeg_file(&two_blocks(&[0], &[255]), InputColor::Luma, |_| {});
    let page = |file: &[u8]| {
        let area = Area::viewport_with_image(rect(10.0, 20.0, 60.0, 30.0), file.to_vec());
        page_with(vec![area])
    };
    let is_png = |svg: &str| svg.contains(r#"xlink:href="data:image/png;base64,iVBORw0KGgo"#);
    assert!(is_png(&page(&bmp_file(1, &[&[[1, 2, 3]]]))));
    assert!(is_png(&page(&cmyk_file([9; 4], [0; 4], true))));

    let original = format!(
        r#"xlink:href="data:image/jpeg;base64,{}""#,
        base64_encode(&gray)
    );
    let upright = page(&gray);
    assert!(upright.contains(&original));
    assert!(upright.contains(r#"transform="translate(10 20) scale(60 30)""#));
    // The matrix turns it, so the file must not say it again.
    let turned = page(&with_orientation(&gray, 6));
    assert!(turned.contains(&original));
    assert!(
        turned.contains(r#"scale(60 30) matrix(0 1 -1 0 1 0)""#),
        "{turned}"
    );
}
