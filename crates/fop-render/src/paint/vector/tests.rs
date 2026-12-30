//! SVG images in all formats

mod hostile;
#[cfg(feature = "raster")]
mod look;
mod written;

use crate::pdf::{PdfDocument, PdfRenderer};
use crate::ps::PsRenderer;
use crate::sheet::{page, Nodes, Sheet};
use crate::svg::SvgRenderer;
#[cfg(feature = "raster")]
use crate::{RasterFormat, RasterRenderer};
use fop_layout::area::PageSink;

/// The `svg` element with this content
fn svg(attributes: &str, content: &str) -> Vec<u8> {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" {attributes}>{content}</svg>"#
    )
    .into_bytes()
}

/// The sheets have the standard fonts only. Where they are drawn, in all pixels and in those of
/// filters, those of the system are asked for (a decision of the owner for 0.2.0).
fn drawn(sheet: &Sheet) -> crate::Conversion {
    let conversion = sheet.conversion.clone();
    #[cfg(feature = "raster")]
    let conversion = conversion.drawn_with_system_fonts();
    conversion
}

fn pdf(sheet: &Sheet, nodes: Nodes) -> Vec<u8> {
    pdf_of(&drawn(sheet), sheet, nodes)
}

fn pdf_of(conversion: &crate::Conversion, sheet: &Sheet, nodes: Nodes) -> Vec<u8> {
    let mut settings = PdfDocument::new();
    settings.compress = false;
    let renderer = PdfRenderer::for_conversion(conversion);
    let sink = renderer.stream(settings, &sheet.fo, Vec::new());
    let mut sink = sink.expect("test: a file");
    sink.page(page(0, nodes)).expect("test: a page");
    sink.finish().expect("test: written")
}

fn ps(sheet: &Sheet, nodes: Nodes) -> String {
    let sink = PsRenderer::for_conversion(&drawn(sheet)).stream(&sheet.fo, Vec::new());
    let mut sink = sink.expect("test: a file");
    sink.page(page(0, nodes)).expect("test: a page");
    String::from_utf8(sink.finish().expect("test: written")).expect("test: ASCII")
}

fn svg_page(sheet: &Sheet, nodes: Nodes) -> String {
    let mut pages = Vec::new();
    let renderer = SvgRenderer::for_conversion(&drawn(sheet));
    let mut sink = renderer.stream(&sheet.fo, |_, page| {
        pages.push(page.to_document());
        Ok(())
    });
    sink.page(page(0, nodes)).expect("test: a page");
    sink.finish().expect("test: all pages");
    let page = pages.remove(0);
    let is_read = usvg::roxmltree::Document::parse(&page).map(drop);
    is_read.expect("test: well-formed");
    page
}

#[cfg(feature = "raster")]
fn raster(sheet: &Sheet, nodes: Nodes, dpi: u32) -> Vec<u8> {
    raster_of(&drawn(sheet), sheet, nodes, dpi).expect("test: a page")
}

#[cfg(feature = "raster")]
fn raster_of(
    conversion: &crate::Conversion,
    sheet: &Sheet,
    nodes: Nodes,
    dpi: u32,
) -> fop_types::Result<Vec<u8>> {
    let mut pages = Vec::new();
    let renderer = RasterRenderer::new(dpi).with_conversion(conversion);
    let mut sink = renderer.stream(&sheet.fo, RasterFormat::Png, |_, file| {
        pages.push(file);
        Ok(())
    });
    sink.page(page(0, nodes))?;
    sink.finish()?;
    Ok(pages.remove(0))
}

/// The colour of each pixel at 72 dpi: a point is one
#[cfg(feature = "raster")]
fn pixels(sheet: &Sheet, nodes: Nodes) -> impl Fn(usize, usize) -> [u8; 3] {
    let file = raster(sheet, nodes, 72);
    let decoder = oxiarc_png::Decoder::new(std::io::Cursor::new(file));
    let mut reader = decoder.read_info().expect("test: PNG");
    let channels = reader.info().color_type.samples();
    let mut samples = vec![0; 200 * 100 * channels];
    reader.next_frame(&mut samples).expect("test: pixels");
    move |x, y| {
        let at = (y * 200 + x) * channels;
        [samples[at], samples[at + 1], samples[at + 2]]
    }
}

/// The ids of the events in their order, each once for those that follow each other
fn ids(sheet: &Sheet) -> Vec<String> {
    let mut ids: Vec<String> = sheet.reported().into_iter().map(|(id, _)| id).collect();
    ids.dedup();
    ids
}
