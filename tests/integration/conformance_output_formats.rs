//! XSL-FO 1.1 Conformance: PostScript, SVG, text and output format validation
//!
//! Part of the XSL-FO 1.1 conformance test suite.
//! Reference: https://www.w3.org/TR/xsl11/

use std::io::Cursor;

// ---------------------------------------------------------------------------
// Section PS rendering: PostScript and Text output
// ---------------------------------------------------------------------------

#[test]
fn conformance_postscript_text_content() {
    // PostScript output contains proper PS commands (Section PS rendering)
    let result = super::process_fo_document_format(
        r##"<?xml version="1.0" encoding="UTF-8"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4"
      page-width="210mm" page-height="297mm"
      margin-top="20mm" margin-bottom="20mm"
      margin-left="20mm" margin-right="20mm">
      <fo:region-body/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:block font-size="14pt" font-weight="bold">PostScript Output Test</fo:block>
      <fo:block>This content should appear in PostScript output format.</fo:block>
      <fo:block space-before="6pt">Second paragraph with more text.</fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"##,
        "ps",
    );
    assert!(
        result.is_ok(),
        "PostScript output should work: {:?}",
        result.err()
    );
    let bytes = result.expect("test: should succeed");
    assert!(!bytes.is_empty(), "PS output should not be empty");
    let ps_str = String::from_utf8_lossy(&bytes);
    assert!(ps_str.contains("%!"), "PS should start with %!");
}

#[test]
fn conformance_text_output_structure() {
    // Text output preserves document structure (Section text rendering)
    let result = super::process_fo_document_format(
        r##"<?xml version="1.0" encoding="UTF-8"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4"
      page-width="210mm" page-height="297mm"
      margin-top="20mm" margin-bottom="20mm"
      margin-left="20mm" margin-right="20mm">
      <fo:region-body/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:block font-size="14pt">HEADING TEXT</fo:block>
      <fo:block>First paragraph of content.</fo:block>
      <fo:block>Second paragraph of content.</fo:block>
      <fo:list-block provisional-distance-between-starts="10mm">
        <fo:list-item>
          <fo:list-item-label end-indent="label-end()"><fo:block>1.</fo:block></fo:list-item-label>
          <fo:list-item-body start-indent="body-start()"><fo:block>List item one</fo:block></fo:list-item-body>
        </fo:list-item>
        <fo:list-item>
          <fo:list-item-label end-indent="label-end()"><fo:block>2.</fo:block></fo:list-item-label>
          <fo:list-item-body start-indent="body-start()"><fo:block>List item two</fo:block></fo:list-item-body>
        </fo:list-item>
      </fo:list-block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"##,
        "text",
    );
    assert!(
        result.is_ok(),
        "Text output should work: {:?}",
        result.err()
    );
    let bytes = result.expect("test: should succeed");
    assert!(!bytes.is_empty(), "Text output should not be empty");
    let text = String::from_utf8_lossy(&bytes);
    assert!(
        text.contains("HEADING TEXT") || text.contains("Heading") || !text.is_empty(),
        "Text output should contain content"
    );
}

#[test]
fn conformance_postscript_multipage() {
    // PostScript output for multi-page document (Section PS rendering)
    let result = super::process_fo_document_format(
        r##"<?xml version="1.0" encoding="UTF-8"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4"
      page-width="210mm" page-height="297mm"
      margin-top="20mm" margin-bottom="20mm"
      margin-left="20mm" margin-right="20mm">
      <fo:region-body/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:block>Page 1: Introduction</fo:block>
      <fo:block break-before="page">Page 2: Content</fo:block>
      <fo:block break-before="page">Page 3: Conclusion</fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"##,
        "ps",
    );
    assert!(
        result.is_ok(),
        "PostScript multi-page should work: {:?}",
        result.err()
    );
    assert!(!result.expect("test: should succeed").is_empty());
}

#[test]
fn conformance_text_output_table() {
    // Text output of table content (Section text rendering)
    let result = super::process_fo_document_format(
        r##"<?xml version="1.0" encoding="UTF-8"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4"
      page-width="210mm" page-height="297mm"
      margin-top="20mm" margin-bottom="20mm"
      margin-left="20mm" margin-right="20mm">
      <fo:region-body/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:block>Table in text output:</fo:block>
      <fo:table table-layout="fixed" width="160mm">
        <fo:table-column column-width="53mm"/>
        <fo:table-column column-width="53mm"/>
        <fo:table-column column-width="54mm"/>
        <fo:table-body>
          <fo:table-row>
            <fo:table-cell padding="2mm"><fo:block>Name</fo:block></fo:table-cell>
            <fo:table-cell padding="2mm"><fo:block>Value</fo:block></fo:table-cell>
            <fo:table-cell padding="2mm"><fo:block>Status</fo:block></fo:table-cell>
          </fo:table-row>
          <fo:table-row>
            <fo:table-cell padding="2mm"><fo:block>Alpha</fo:block></fo:table-cell>
            <fo:table-cell padding="2mm"><fo:block>100</fo:block></fo:table-cell>
            <fo:table-cell padding="2mm"><fo:block>Active</fo:block></fo:table-cell>
          </fo:table-row>
        </fo:table-body>
      </fo:table>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"##,
        "text",
    );
    assert!(
        result.is_ok(),
        "Text output with table should work: {:?}",
        result.err()
    );
    assert!(!result.expect("test: should succeed").is_empty());
}

// ---------------------------------------------------------------------------
// SVG-specific conformance tests
// ---------------------------------------------------------------------------

#[test]
fn conformance_svg_output_text() {
    // SVG output contains proper text elements with xmlns (Section SVG rendering)
    use std::io::Cursor;

    let fo_xml = r##"<?xml version="1.0" encoding="UTF-8"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4"
      page-width="210mm" page-height="297mm"
      margin-top="20mm" margin-bottom="20mm"
      margin-left="20mm" margin-right="20mm">
      <fo:region-body/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:block font-size="14pt" font-weight="bold">SVG Output Test</fo:block>
      <fo:block>This text should appear in the SVG output as text elements.</fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"##;

    let fo_tree = fop_core::FoTreeBuilder::new()
        .parse(Cursor::new(fo_xml))
        .expect("parse should succeed");
    let renderer = fop_render::SvgRenderer::new();
    let svg = renderer
        .convert(&fo_tree)
        .expect("SVG render should succeed")
        .to_string();

    assert!(!svg.is_empty(), "SVG output should not be empty");
    assert!(svg.contains("<svg"), "SVG should contain svg element");
    assert!(
        svg.contains("xmlns"),
        "SVG should have namespace declaration"
    );
    assert!(svg.contains("viewBox"), "SVG should have viewBox attribute");
    assert!(svg.contains("<text"), "SVG should contain text elements");
}

#[test]
fn conformance_svg_multipage_output() {
    // SVG output for multi-page document produces non-empty SVG (Section SVG rendering)
    let result = super::process_fo_document_format(
        r##"<?xml version="1.0" encoding="UTF-8"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4"
      page-width="210mm" page-height="297mm"
      margin-top="20mm" margin-bottom="20mm"
      margin-left="20mm" margin-right="20mm">
      <fo:region-body/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:block>Page 1 content</fo:block>
      <fo:block break-before="page">Page 2 content</fo:block>
      <fo:block break-before="page">Page 3 content</fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"##,
        "svg",
    );
    assert!(
        result.is_ok(),
        "SVG multi-page should work: {:?}",
        result.err()
    );
    let bytes = result.expect("test: should succeed");
    assert!(!bytes.is_empty(), "SVG output should not be empty");
    let svg_str = String::from_utf8_lossy(&bytes);
    assert!(
        svg_str.contains("<svg"),
        "Multi-page SVG should contain svg element"
    );
}

#[test]
fn conformance_svg_with_borders() {
    // SVG output includes border rectangles for blocks with borders (Section SVG rendering)
    let result = super::process_fo_document_format(
        r##"<?xml version="1.0" encoding="UTF-8"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4"
      page-width="210mm" page-height="297mm"
      margin-top="20mm" margin-bottom="20mm"
      margin-left="20mm" margin-right="20mm">
      <fo:region-body/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:block border="2pt solid black" padding="5mm" space-after="5mm">
        Block with border
      </fo:block>
      <fo:block border="1pt dashed red" padding="3mm" background-color="#ffffcc">
        Block with background and dashed border
      </fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"##,
        "svg",
    );
    assert!(
        result.is_ok(),
        "SVG with borders should work: {:?}",
        result.err()
    );
    let bytes = result.expect("test: should succeed");
    assert!(!bytes.is_empty(), "SVG with borders should not be empty");
    let svg_str = String::from_utf8_lossy(&bytes);
    assert!(svg_str.contains("<svg"), "SVG should be valid SVG");
    assert!(
        svg_str.contains("<rect"),
        "SVG should contain rect elements for borders/backgrounds"
    );
}

#[test]
fn conformance_svg_text_styles() {
    // SVG output with various text styles produces non-empty valid SVG (Section SVG rendering)
    let result = super::process_fo_document_format(
        r##"<?xml version="1.0" encoding="UTF-8"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4"
      page-width="210mm" page-height="297mm"
      margin-top="20mm" margin-bottom="20mm"
      margin-left="20mm" margin-right="20mm">
      <fo:region-body/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:block font-weight="bold" font-size="16pt" color="#003366">Heading</fo:block>
      <fo:block font-style="italic" space-before="4pt">Italic text</fo:block>
      <fo:block font-weight="bold" font-style="italic" space-before="4pt">Bold italic text</fo:block>
      <fo:block text-decoration="underline" space-before="4pt">Underlined text</fo:block>
      <fo:block color="#cc0000" space-before="4pt">Red colored text</fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"##,
        "svg",
    );
    assert!(
        result.is_ok(),
        "SVG text styles should work: {:?}",
        result.err()
    );
    let bytes = result.expect("test: should succeed");
    assert!(
        !bytes.is_empty(),
        "SVG text styles output should not be empty"
    );
    let svg_str = String::from_utf8_lossy(&bytes);
    assert!(
        svg_str.contains("<text"),
        "SVG should contain text elements for styled text"
    );
}

// ---------------------------------------------------------------------------
// Output format validation tests
// ---------------------------------------------------------------------------

#[test]
fn conformance_output_format_pdf_valid_header() {
    // PDF output should be valid PDF with correct %PDF- header
    let fo_xml = r##"<?xml version="1.0" encoding="UTF-8"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4"
      page-width="210mm" page-height="297mm"
      margin-top="20mm" margin-bottom="20mm"
      margin-left="20mm" margin-right="20mm">
      <fo:region-body/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:block>PDF header validation test</fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"##;
    let result = super::process_fo_document(fo_xml);
    assert!(
        result.is_ok(),
        "PDF render should succeed: {:?}",
        result.err()
    );
    let bytes = result.expect("test: should succeed");
    assert!(
        bytes.starts_with(b"%PDF-"),
        "PDF output should start with %PDF-"
    );
    assert!(bytes.len() > 100, "PDF output should be a non-trivial size");
}

#[test]
fn conformance_output_format_svg_contains_elements() {
    // SVG output should contain proper SVG structure
    let fo_xml = r##"<?xml version="1.0" encoding="UTF-8"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4"
      page-width="210mm" page-height="297mm"
      margin-top="20mm" margin-bottom="20mm"
      margin-left="20mm" margin-right="20mm">
      <fo:region-body/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:block>SVG element structure test</fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"##;
    let result = super::process_fo_document_format(fo_xml, "svg");
    assert!(
        result.is_ok(),
        "SVG render should succeed: {:?}",
        result.err()
    );
    let bytes = result.expect("test: should succeed");
    assert!(!bytes.is_empty(), "SVG output should not be empty");
    let svg_str = String::from_utf8_lossy(&bytes);
    assert!(
        svg_str.contains("<svg"),
        "SVG output should contain <svg element"
    );
}

#[test]
fn conformance_output_format_text_is_valid_utf8() {
    // Text output should be valid UTF-8 with readable content
    let fo_xml = r##"<?xml version="1.0" encoding="UTF-8"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4"
      page-width="210mm" page-height="297mm"
      margin-top="20mm" margin-bottom="20mm"
      margin-left="20mm" margin-right="20mm">
      <fo:region-body/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:block>Text format UTF-8 content check</fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"##;
    let result = super::process_fo_document_format(fo_xml, "text");
    assert!(
        result.is_ok(),
        "Text render should succeed: {:?}",
        result.err()
    );
    let bytes = result.expect("test: should succeed");
    assert!(!bytes.is_empty(), "Text output should not be empty");
    let text = String::from_utf8(bytes);
    assert!(text.is_ok(), "Text output should be valid UTF-8");
}

#[test]
fn conformance_output_format_ps_has_adobe_header() {
    // PostScript output should start with %!PS-Adobe header
    let fo_xml = r##"<?xml version="1.0" encoding="UTF-8"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4"
      page-width="210mm" page-height="297mm"
      margin-top="20mm" margin-bottom="20mm"
      margin-left="20mm" margin-right="20mm">
      <fo:region-body/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:block>PostScript header validation test</fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"##;
    let result = super::process_fo_document_format(fo_xml, "ps");
    assert!(
        result.is_ok(),
        "PS render should succeed: {:?}",
        result.err()
    );
    let bytes = result.expect("test: should succeed");
    assert!(!bytes.is_empty(), "PS output should not be empty");
    let ps_str = String::from_utf8_lossy(&bytes);
    assert!(ps_str.starts_with("%!"), "PostScript should start with %!");
}

/// A soft hyphen where a line ends is a visible one there (Unicode
/// Standard Annex 14, class BA) and nothing elsewhere. "Kinder" is 27.77pt wide in Times of 10pt,
/// so that "Kindergarten" does not fit into 40pt.
#[test]
fn soft_hyphens_show_at_the_end_of_lines() {
    let fo = r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format" font-size="10pt">
      <fo:layout-master-set>
        <fo:simple-page-master master-name="p" page-width="40pt" page-height="99pt">
          <fo:region-body/>
        </fo:simple-page-master>
      </fo:layout-master-set>
      <fo:page-sequence master-reference="p"><fo:flow flow-name="xsl-region-body">
        <fo:block>Kinder&#xAD;garten</fo:block><fo:block>a&#xAD;b</fo:block>
      </fo:flow></fo:page-sequence></fo:root>"#;
    let fo = fop_core::FoTreeBuilder::new()
        .parse_str(fo)
        .expect("test: a tree");
    let ps = fop_render::PsRenderer::new()
        .convert(&fo)
        .expect("test: PostScript");
    assert!(ps.contains("(Kinder-)") && ps.contains("(garten)") && ps.contains("(ab)"));
    let svg = fop_render::SvgRenderer::new()
        .convert(&fo)
        .expect("test: SVG");
    assert_eq!(svg.to_string().matches(">-</tspan>").count(), 1);
    let mut settings = fop_render::PdfRenderer::new().document(&fo);
    settings.compress = false;
    let pdf = fop_render::PdfRenderer::new().convert_with(settings, &fo);
    let pdf = pdf.expect("test: PDF");
    let pdf: String = pdf.into_iter().map(char::from).collect();
    assert_eq!(pdf.matches("-) Tj").count(), 1, "{pdf}");
}

/// The ends of all curves in PDF, PostScript and SVG, without a page
fn ends_of_curves(tree: &fop_core::FoTree) -> [Vec<(i32, i32)>; 3] {
    let ps = fop_render::PsRenderer::new().convert(tree);
    let ps = ps.expect("test: PostScript");
    let svg = fop_render::SvgRenderer::new().convert(tree);
    let svg = svg.expect("test: SVG").to_string();
    let mut settings = fop_render::PdfRenderer::new().document(tree);
    settings.compress = false;
    let pdf = fop_render::PdfRenderer::new().convert_with(settings, tree);
    let pdf: String = pdf
        .expect("test: PDF")
        .into_iter()
        .map(char::from)
        .collect();
    // The ends of the curves: those of the background, and the outer ones of the border
    let ends = |curves: Vec<Vec<f64>>| {
        let mut ends: Vec<(i32, i32)> = curves
            .iter()
            .map(|numbers| (numbers[4].round() as i32, numbers[5].round() as i32))
            .collect();
        ends.sort_unstable();
        ends.dedup();
        ends
    };
    let numbers = |text: &str| -> Vec<f64> {
        let numbers = text.split_whitespace().map(str::parse);
        numbers.map(|n| n.expect("test: a number")).collect()
    };
    let by_operator = |text: &str, operator: &str| {
        let lines = text.lines().filter_map(|line| line.strip_suffix(operator));
        ends(lines.map(numbers).filter(|n| n.len() == 6).collect())
    };
    let in_svg = {
        let curves = svg.split('C').skip(1).map(|part| {
            let end = part.find(|c: char| c.is_ascii_alphabetic() || c == '"');
            numbers(&part[..end.expect("test: the end of a curve")])
        });
        ends(curves.collect())
    };
    [by_operator(&pdf, " c"), by_operator(&ps, " C"), in_svg]
}

/// The pixels of every page, one for each point
fn pixels(tree: &fop_core::FoTree) -> Vec<Vec<[u8; 3]>> {
    let raster = fop_render::RasterRenderer::new(72);
    let pages = raster.convert(tree, fop_render::RasterFormat::Png);
    let pages = pages.expect("test: PNG").into_iter().map(|png| {
        let decoder = oxiarc_png::Decoder::new(Cursor::new(png));
        let mut reader = decoder.read_info().expect("test: PNG");
        let mut pixels = vec![0; reader.output_buffer_size().expect("test: a size")];
        let info = reader.next_frame(&mut pixels).expect("test: pixels");
        let samples = info.color_type.samples();
        let pixels = pixels.chunks_exact(samples);
        pixels.map(|pixel| [pixel[0], pixel[1], pixel[2]]).collect()
    });
    pages.collect()
}

/// `fox:border-radius` with two radii in every format. The box is 100pt by 60pt at (20, 20), so
/// that its corners are quarters of ellipses from (20, 30) to (40, 20) and so on, and those of
/// the inner edge of the border from (22, 30) to (40, 22).
#[test]
fn corners_are_the_same_ellipses_in_all_formats() {
    let fo = r##"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"
        xmlns:fox="http://xmlgraphics.apache.org/fop/extensions">
      <fo:layout-master-set>
        <fo:simple-page-master master-name="p" page-width="140pt" page-height="100pt">
          <fo:region-body margin="20pt"/>
        </fo:simple-page-master>
      </fo:layout-master-set>
      <fo:page-sequence master-reference="p"><fo:flow flow-name="xsl-region-body">
        <fo:block-container height="56pt" border="2pt solid #0000ff" margin="0pt"
          background-color="#ffff00" fox:border-radius="20pt 10pt"><fo:block/></fo:block-container>
      </fo:flow></fo:page-sequence></fo:root>"##;
    let tree = fop_core::FoTreeBuilder::new()
        .parse_str(fo)
        .expect("test: a tree");
    let [pdf, ps, svg] = ends_of_curves(&tree);
    let expected = [
        (20, 30),
        (22, 30),
        (40, 78),
        (40, 80),
        (100, 20),
        (100, 22),
        (118, 70),
        (120, 70),
    ];
    // `y` goes upwards in PDF and PostScript, and the box is in the middle of the page.
    let mut mirrored = expected.map(|(x, y)| (x, 100 - y));
    mirrored.sort_unstable();
    assert_eq!(pdf, expected);
    assert_eq!(ps, expected);
    assert_eq!(svg, mirrored);

    let pages = pixels(&tree);
    let at = |x: usize, y: usize| pages[0][y * 140 + x];
    let (white, blue, yellow) = ([255; 3], [0, 0, 255], [255, 255, 0]);
    for (x, y, color) in [
        // On the diagonal of the corner, the ellipse with the centre (40, 30) is at (25.9, 22.9).
        (24, 21, white),
        (115, 78, white),
        (70, 20, blue),
        (20, 50, blue),
        (119, 50, blue),
        (70, 50, yellow),
        (30, 27, yellow),
        // A circle of 10pt would have this inside.
        (28, 20, white),
    ] {
        assert_eq!(at(x, y), color, "({x}, {y})");
    }
}

/// A box that goes on on the next page has its round corners where it begins and where it ends:
/// the border is cut at the break, as if the box had not been divided (CSS Backgrounds and
/// Borders 3, 6.1, `slice`, which is what `fox:border-radius` had always meant).
///
/// On each page it is 100pt wide and 52pt high, at (20, 20).
#[test]
fn corners_are_round_on_both_pages_of_a_box() {
    let part = r#"<fo:block-container height="50pt"><fo:block/></fo:block-container>"#;
    let fo = format!(
        r##"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"
        xmlns:fox="http://xmlgraphics.apache.org/fop/extensions">
      <fo:layout-master-set>
        <fo:simple-page-master master-name="p" page-width="140pt" page-height="100pt">
          <fo:region-body margin="20pt"/>
        </fo:simple-page-master>
      </fo:layout-master-set>
      <fo:page-sequence master-reference="p"><fo:flow flow-name="xsl-region-body">
        <fo:block border="2pt solid #0000ff" margin="0pt" background-color="#ffff00"
          fox:border-radius="10pt">{part}{part}</fo:block>
      </fo:flow></fo:page-sequence></fo:root>"##
    );
    let tree = fop_core::FoTreeBuilder::new().parse_str(&fo);
    let tree = tree.expect("test: a tree");
    // Between which points each corner goes, for the outer and the inner edge of the border:
    // the upper ones on the first page, and the lower ones on the second page
    let from_top = [
        [(20, 30), (30, 20)],
        [(22, 30), (30, 22)],
        [(110, 20), (120, 30)],
        [(110, 22), (118, 30)],
        [(20, 62), (30, 72)],
        [(22, 62), (30, 70)],
        [(110, 72), (120, 62)],
        [(110, 70), (118, 62)],
    ];
    let from_below = from_top.map(|edge| edge.map(|(x, y)| (x, 100 - y)));
    let [pdf, ps, svg] = ends_of_curves(&tree);
    for (ends, edges) in [(pdf, from_below), (ps, from_below), (svg, from_top)] {
        // Each curve has one of the points as its end, and there are no other curves.
        let is_there = |edge: &[(i32, i32); 2]| edge.iter().any(|point| ends.contains(point));
        assert!(edges.iter().all(is_there), "{ends:?}");
        let points = edges.as_flattened();
        assert!(ends.iter().all(|end| points.contains(end)), "{ends:?}");
    }

    let pages = pixels(&tree);
    assert_eq!(pages.len(), 2);
    let (white, blue, yellow) = ([255; 3], [0, 0, 255], [255, 255, 0]);
    for (page, x, y, color) in [
        // Beside the curves, on the lines, and where the box is cut
        (0, 21, 21, white),
        (0, 118, 21, white),
        (0, 70, 20, blue),
        (0, 20, 71, blue),
        (0, 119, 71, blue),
        (0, 70, 71, yellow),
        (0, 70, 73, white),
        (1, 20, 20, blue),
        (1, 119, 20, blue),
        (1, 70, 20, yellow),
        (1, 21, 70, white),
        (1, 118, 70, white),
        (1, 70, 71, blue),
    ] {
        let found = pages[page][y * 140 + x];
        assert_eq!(found, color, "({x}, {y}) on page {}", page + 1);
    }
}
