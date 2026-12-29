//! Whole pages, from the document to SVG.

use super::*;
#[cfg(feature = "raster")]
use crate::image_pixels::tests::bmp_file;
use crate::image_pixels::tests::png_file;
use crate::sheet::{at, pages, picture, placed, words};

fn converted(document: &FoTree) -> SvgDocument {
    SvgRenderer::new().convert(document).expect("test: svg")
}

/// The only page of a document with these objects
fn page_with(objects: &[String]) -> String {
    let document = converted(&placed((300.0, 400.0), &objects.concat()));
    let [page] = document.pages() else {
        panic!("test: {} pages", document.pages().len());
    };
    page.to_document()
}

/// An element has each attribute once (XML 1.0, 3.1), also if its text is one group.
#[test]
fn a_group_alone_is_well_formed() {
    let page = page_with(&[text("e\u{301}", r#"font="10pt Helvetica""#)]);
    let is_read = usvg::roxmltree::Document::parse(&page).map(drop);
    is_read.expect("test: well-formed");
    assert_eq!(attribute(&page, "style"), Some("font-kerning:auto"));
    let page = page_with(&[text("e", r#"font="10pt Helvetica""#)]);
    assert_eq!(attribute(&page, "style"), Some("font-kerning:none"));
}

fn text(content: &str, properties: &str) -> String {
    words([20.0, 40.0], properties, content)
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
    let content = r#"<fo:block font="10pt Helvetica" line-height="12pt">x</fo:block>"#;
    let clipped = at([0.0, 0.0, 10.0, 10.0], r#"overflow="hidden""#, content);
    let sizes = [(100.0, 200.0), (150.0, 100.0), (100.0, 50.0)];
    let document = converted(&pages(&sizes.map(|size| (size, clipped.as_str()))));
    let svg = document.to_string();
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

    let pages: Vec<String> = (document.pages().iter())
        .map(SvgPage::to_document)
        .collect();
    let sizes: Vec<_> = pages.iter().map(|p| attribute(p, "viewBox")).collect();
    assert_eq!(
        sizes,
        [Some("0 0 100 200"), Some("0 0 150 100"), Some("0 0 100 50")]
    );
}

#[test]
fn text_has_baseline_fonts_and_spacing() {
    // Two spaces only stay two if the document wants it (XSL-FO 1.1, 7.17.3).
    let properties = r#"font="bold 10pt Georgia, 'Times New Roman', serif" letter-spacing="2pt"
        word-spacing="3pt" text-decoration="underline" white-space-collapse="false""#;
    let svg = page_with(&[text("a  &lt;b&gt;", properties)]);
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
        let link = format!(r#"<fo:basic-link external-destination="{to}">x</fo:basic-link>"#);
        page_with(&[text(&link, "")])
    };
    let svg = link("https://example.com/?a=1&amp;b=2");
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
    let properties = r##"opacity="0.5" background-color="#ff0000""##;
    let words = r#"<fo:block font="10pt Helvetica">inside</fo:block>"#;
    let svg = page_with(&[at([10.0, 10.0, 50.0, 50.0], properties, words)]);
    let (start, rest) = svg.split_once(r#"<g opacity="0.5">"#).expect("test: group");
    let (group, _) = rest.split_once("</g>").expect("test: end of the group");
    assert!(!start.contains("<rect"));
    assert!(group.contains("<rect") && group.contains(">inside</text>"));
    assert!(!group.contains("opacity"), "applied twice");
}

#[test]
fn borders_have_their_style() {
    let block = |style: &str| {
        let border = format!(r##"border-top="2pt {style} #0000ff""##);
        page_with(&[at([10.0, 22.0, 100.0, 48.0], &border, "<fo:block/>")])
    };
    assert!(block("solid")
        .contains(r##"<rect x="10" y="20" width="100" height="2" fill="#0000ff" />"##));
    let dashed = block("dashed");
    assert!(dashed.contains(r#"<line x1="10" y1="21" x2="110" y2="21" stroke-width="2""#));
    assert!(attribute(&dashed, "stroke-dasharray").is_some_and(|d| d.starts_with("6 ")));
    let dotted = block("dotted");
    assert_eq!(attribute(&dotted, "stroke-linecap"), Some("round"));
    assert_eq!(block("double").matches("<rect").count(), 2);
    assert_eq!(block("hidden").matches("<rect").count(), 0);
}

#[test]
fn a_background_can_have_different_corners() {
    let properties = r#"background-color="rgba(255, 0, 0, 0.2)"
        x-border-before-start-radius="10pt""#;
    let svg = page_with(&[at([0.0, 0.0, 100.0, 50.0], properties, "<fo:block/>")]);
    let path = attribute(&svg, "d").expect("test: path");
    assert!(
        path.starts_with("M0 10C0 4.477 4.477 0 10 0L100 0L100 50L0 50Z"),
        "{path}"
    );
    assert_eq!(attribute(&svg, "fill-opacity"), Some("0.2"));
}

#[test]
fn an_image_is_stored_once_and_stretched_to_its_area() {
    let image = |y| picture([10.0, y, 60.0, 30.0], "", &small_png());
    let broken = picture([0.0, 0.0, 9.0, 9.0], "", b"GIF89a");
    let size = (100.0, 100.0);
    let first = [broken, image(0.0), image(40.0)].concat();
    let document = converted(&pages(&[(size, &first), (size, &image(5.0))]));
    let svg = document.to_string();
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
    for page in document.pages() {
        let page = page.to_document();
        assert_eq!(page.matches("data:image/png;base64,").count(), 1);
    }
}

/// The language of the document is that of the root (SVG 1.1, 5.10.1); a text in another one
/// has its own, by which viewers choose the forms of characters. The first child of an element
/// can be its title (5.4).
#[test]
fn languages_and_titles_are_written() {
    let source = format!(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format" xmlns:fox="http://xmlgraphics.apache.org/fop/extensions" xml:lang="en"><fo:layout-master-set><fo:simple-page-master master-name="p" page-width="200pt" page-height="100pt"><fo:region-body/></fo:simple-page-master></fo:layout-master-set><fo:page-sequence master-reference="p"><fo:flow flow-name="xsl-region-body"><fo:block font-family="Courier">one</fo:block><fo:block font-family="Courier" xml:lang="fr-CA">deux</fo:block><fo:block><fo:external-graphic src="data:image/png;base64,{}" fox:alt-text="A &amp; B"/></fo:block></fo:flow></fo:page-sequence></fo:root>"#,
        base64_encode(&crate::sheet::png(1, &[[0; 3]]))
    );
    let tree = fop_core::FoTreeBuilder::new().parse_str(&source);
    let written = SvgRenderer::new().convert(&tree.expect("test: a document"));
    let written = written.expect("test: SVG").to_string();
    let element = |text: &str| {
        let lines = written.lines().filter(|line| line.contains(text));
        lines.collect::<String>()
    };
    assert!(element("<svg").contains(r#" xml:lang="en""#));
    assert!(!element(">one<").contains("xml:lang"));
    assert!(element(">deux<").contains(r#" xml:lang="fr-CA""#));
    let (_, image) = written
        .split_once(r#"<g role="img"><title>A &amp; B</title>"#)
        .expect("test: a title");
    assert!(image.trim_start().starts_with("<use "), "{image}");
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
    let page = |file: &[u8]| page_with(&[picture([10.0, 20.0, 60.0, 30.0], "", file)]);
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
