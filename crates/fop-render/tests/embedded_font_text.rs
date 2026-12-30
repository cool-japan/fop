//! Text in an embedded font, from XSL-FO to a PDF that is read back.

use fop_core::FoTreeBuilder;
use fop_layout::LayoutEngine;
use fop_render::pdf::document::{PdfDocument, PdfPage};
use fop_render::pdf::FontConfig;
use fop_render::PdfRenderer;
use fop_types::Length;
use std::io::Cursor;

fn render(text: &str) -> Vec<u8> {
    let fo = format!(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
<fo:layout-master-set><fo:simple-page-master master-name="p" page-width="210mm" page-height="99mm">
<fo:region-body/></fo:simple-page-master></fo:layout-master-set>
<fo:page-sequence master-reference="p"><fo:flow flow-name="xsl-region-body">
<fo:block font-family="Memory" font-size="12pt">{text}</fo:block></fo:flow></fo:page-sequence></fo:root>"#
    );
    let arena = FoTreeBuilder::new()
        .parse(Cursor::new(fo))
        .expect("test: parse");
    let areas = LayoutEngine::new().layout(&arena).expect("test: layout");
    let mut fonts = FontConfig::new();
    fonts.add_font_data("Memory", dejavu::sans::regular().to_vec());
    PdfRenderer::new()
        .with_font_config(fonts)
        .render(&areas)
        .expect("test: render")
        .to_bytes()
        .expect("test: bytes")
}

#[test]
fn text_reads_back_and_only_its_glyphs_are_embedded() {
    let pdf = render("Žluťoučký kůň &amp; A &lt; B&#x416;");
    assert!(pdf.len() < 60_000, "{} bytes", pdf.len());
    let text = fop_pdf_renderer::PdfRenderer::from_bytes(&pdf)
        .expect("test: read")
        .extract_text(0)
        .expect("test: text");
    let words: Vec<&str> = text.split_whitespace().collect();
    assert_eq!(words.join(" "), "Žluťoučký kůň & A < BЖ");
}

/// A page does not know the glyphs of `add_text_with_font`; the document fills them in.
#[test]
fn text_placed_without_the_font_manager_is_the_same() {
    let text = "Žluťoučký kůň <&> 😀";
    let [x, y, size] = [72.0, 700.0, 12.0].map(Length::from_pt);
    let build = |way: &str| {
        let mut document = PdfDocument::new();
        let mut fonts = Vec::new();
        for font in [dejavu::sans::regular(), dejavu::sans::bold()] {
            fonts.push(document.embed_font(font.to_vec()).expect("test: font"));
        }
        let mut page = PdfPage::new(Length::from_mm(210.0), Length::from_mm(297.0));
        for font in [fonts[0], fonts[1], fonts[0]] {
            page.add_text("BT\n% UTF-16\n/F2 <0041>", x, y, size);
            let manager = &mut document.font_manager;
            if way == "tracked" {
                page.add_text_with_font_tracked(text, x, y, size, font, manager);
            } else {
                page.add_text_with_font(text, x, y, size, font);
            }
            if way == "recorded" {
                manager.record_text(font, text);
            }
        }
        if way == "recorded" {
            document.pages.push(page);
        } else {
            document.add_page(page);
        }
        document.to_bytes().expect("test: bytes")
    };
    let pdf = build("tracked");
    assert!(pdf == build("recorded"), "after FontManager::record_text");
    assert!(pdf == build("added"), "with add_page alone");
    let read = fop_pdf_renderer::PdfRenderer::from_bytes(&pdf)
        .expect("test: read")
        .extract_text(0)
        .expect("test: text");
    assert_eq!(read.matches(text).count(), 3, "{read}");
}

/// DejaVu Sans has 2048 units per em; PDF wants thousandths of the font size.
#[test]
fn widths_are_in_thousandths() {
    let pdf = render("M");
    let pdf = String::from_utf8_lossy(&pdf);
    // The advance of M is 1767/2048 em.
    assert!(pdf.contains("[863]"), "no width 863");
}

/// The layout measures with the widths of the font itself: DejaVu Sans is wider than Helvetica.
#[test]
fn lines_are_measured_in_the_embedded_font() {
    let mut fonts = FontConfig::new();
    fonts.add_font_data("Memory", dejavu::sans::regular().to_vec());
    let registry = fonts.registry();
    let metrics = registry.family("'memory', serif").expect("test: metrics");
    assert_eq!(metrics.char_width('M'), 863);
    assert!(registry.family("Helvetica").is_none());

    let fo = r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
<fo:layout-master-set><fo:simple-page-master master-name="p" page-width="210mm" page-height="99mm">
<fo:region-body/></fo:simple-page-master></fo:layout-master-set>
<fo:page-sequence master-reference="p"><fo:flow flow-name="xsl-region-body">
<fo:block font-family="Memory" font-size="10pt" text-align="end">MMMM</fo:block></fo:flow></fo:page-sequence></fo:root>"#;
    let arena = FoTreeBuilder::new()
        .parse(Cursor::new(fo))
        .expect("test: parse");
    let engine = LayoutEngine::new().with_font_registry(registry);
    let areas = engine.layout(&arena).expect("test: layout");
    let widths: Vec<f64> = areas
        .iter()
        .filter(|(_, node)| node.area.text_content() == Some("MMMM"))
        .map(|(_, node)| node.area.geometry.width.to_pt())
        .collect();
    assert_eq!(widths.len(), 1);
    assert!((widths[0] - 4.0 * 8.63).abs() < 0.01, "{widths:?}");
}
