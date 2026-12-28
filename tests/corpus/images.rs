//! An image in a line is at the same place in every format.

use crate::runner::convert_new_with;
use crate::support::probe::Probe;
use fop_context::Context;
use fop_fonts::{FontPolicy, StandardFonts};
use fop_render::{Engine, PdfRenderer, PsRenderer, RasterFormat, RasterRenderer, SvgRenderer};
use fop_resources::{AccessPolicy, PolicyResolver};
use std::io::Cursor;
use std::sync::Arc;

const POLICY: FontPolicy = FontPolicy {
    need_embedding: true,
    standard_fonts: StandardFonts::ByName,
};

/// A red image of 3 x 2 pixels
fn red() -> String {
    let mut bytes = Vec::new();
    let mut encoder = oxiarc_png::Encoder::new(&mut bytes, 3, 2);
    encoder.set_color(oxiarc_png::ColorType::Rgb);
    let mut writer = encoder.write_header().expect("test: header");
    writer
        .write_image_data(&[255, 0, 0].repeat(6))
        .expect("test: pixels");
    writer.finish().expect("test: image");
    let bytes: String = bytes.iter().map(|byte| format!("%{byte:02X}")).collect();
    format!("data:image/png,{bytes}")
}

/// The numbers after `before`, up to `after`
fn numbers(text: &str, before: &str, after: &str) -> Vec<f64> {
    let (_, rest) = text.split_once(before).expect("test: an image");
    let (numbers, _) = rest.split_once(after).expect("test: its size");
    let numbers = numbers.split(|c: char| !c.is_ascii_digit() && c != '.');
    let numbers = numbers.filter(|number| !number.is_empty());
    numbers
        .map(|n| n.parse().expect("test: a number"))
        .collect()
}

/// Left, top, right and bottom of the red pixels
fn red_pixels(png: &[u8]) -> [u32; 4] {
    let mut reader = oxiarc_png::Decoder::new(Cursor::new(png))
        .read_info()
        .expect("test: header");
    let mut data = vec![0; reader.output_buffer_size().expect("test: a small page")];
    let info = reader.next_frame(&mut data).expect("test: pixels");
    let size = info.color_type.samples();
    let mut found = [u32::MAX, u32::MAX, 0, 0];
    for (number, pixel) in (0..).zip(data[..info.buffer_size()].chunks(size)) {
        let (x, y) = (number % info.width, number / info.width);
        if pixel[0] > 200 && pixel[1] < 100 && pixel[2] < 100 {
            found = [
                found[0].min(x),
                found[1].min(y),
                found[2].max(x + 1),
                found[3].max(y + 1),
            ];
        }
    }
    found
}

/// The image is 30 x 20 behind a letter of 6. Its lower edge is on the baseline, and half
/// of the leading of 12 - 7.86 is above it: 20 + 2.07.
#[test]
fn an_image_in_a_line_is_at_the_same_place_in_all_formats() {
    let fo = format!(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"><fo:layout-master-set><fo:simple-page-master master-name="p" page-width="200pt" page-height="100pt" margin="20pt"><fo:region-body/></fo:simple-page-master></fo:layout-master-set><fo:page-sequence master-reference="p"><fo:flow flow-name="xsl-region-body"><fo:block font-family="Courier" font-size="10pt" line-height="12pt">a<fo:external-graphic src="{}" content-width="30pt"/>b</fo:block></fo:flow></fo:page-sequence></fo:root>"#,
        red()
    );
    let expected = [26.0, 22.07, 56.0, 42.07];
    let near = |format: &str, found: [f64; 4], limit: f64| {
        let mut pairs = found.iter().zip(expected);
        let near = pairs.all(|(a, b): (&f64, f64)| (a - b).abs() <= limit);
        assert!(near, "{format}: {found:?}");
    };
    let resolver = PolicyResolver::new(&AccessPolicy::deny_all(), []);
    let resolver = resolver.expect("test: a policy without directories");
    let engine = Engine::default().with_resolver(Arc::new(resolver));
    let conversion = engine.conversion(Context::default(), POLICY);
    let tree = convert_new_with(&fo, conversion.services()).expect("test: layout");

    let pdf = PdfRenderer::for_conversion(&conversion).render(&tree);
    let pdf = pdf.and_then(|document| document.to_bytes());
    let probe = Probe::load(&pdf.expect("test: pdf")).expect("test: a readable file");
    assert_eq!(probe.pages[0].images.len(), 1);
    near("PDF", probe.pages[0].images[0], 0.01);

    let svg = SvgRenderer::for_conversion(&conversion).render_to_svg(&tree);
    let svg = svg.expect("test: svg");
    let found = numbers(&svg, "<use xlink:href=\"#image-1\" transform=\"", "\"");
    let [x, y, width, height] = found[..] else {
        panic!("test: {found:?}");
    };
    near("SVG", [x, y, x + width, y + height], 0.002);

    let ps = PsRenderer::for_conversion(&conversion).render_to_ps(&tree);
    let ps = ps.expect("test: ps");
    let (_, page) = ps.split_once("%%EndPageSetup").expect("test: a page");
    // `x y translate width height scale`, from the lower left corner of the page
    let found = numbers(page, "(a) SH\ngsave", "scale");
    let [x, y, width, height] = found[..] else {
        panic!("test: {found:?}");
    };
    near(
        "PostScript",
        [x, 100.0 - y - height, x + width, 100.0 - y],
        0.002,
    );

    let empty = fo.replace(">a<", "><").replace(">b<", "><");
    let empty = convert_new_with(&empty, conversion.services()).expect("test: layout");
    // Ten pixels for a point, and no letters, for which there may be no font
    let raster = RasterRenderer::new(720).with_conversion(&conversion);
    let pages = raster.render_to_raster(&empty, RasterFormat::Png);
    let pixels = red_pixels(&pages.expect("test: png")[0]);
    let [left, top, right, bottom] = pixels.map(|pixel| f64::from(pixel) / 10.0);
    near("PNG", [left + 6.0, top, right + 6.0, bottom], 0.1);
}
