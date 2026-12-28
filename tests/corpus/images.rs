//! Images are at the same place in every format.

use crate::formats::Files;
use crate::runner::{convert_new_with, parse, source_of};
use crate::support::probe::Probe;
use crate::written::{ps_pages, svg_filled, svg_letters};
use fop_context::{CollectSink, Context};
use fop_fonts::{FontPolicy, StandardFonts};
use fop_render::{Engine, PdfRenderer, PsRenderer, RasterFormat, RasterRenderer, SvgRenderer};
use fop_resources::{AccessPolicy, PolicyResolver, Uri};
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

/// A figure in a file shows another file beside it, whose name is relative to it, but not
/// one that is outside of what the policy allows.
#[test]
fn the_policy_decides_what_a_figure_can_load() {
    let directory = tempfile::tempdir().expect("test: a directory");
    let allowed = directory.path().join("allowed");
    std::fs::create_dir(&allowed).expect("test: created");
    let figure = |color: &str, more: &str| {
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect width="10" height="10" fill="{color}"/>{more}</svg>"##
        )
    };
    let parts = r#"<image x="10" width="10" height="5" href="part.svg"/><image width="4" height="4" href="../secret.svg"/>"#;
    for (path, content) in [
        (allowed.join("figure.svg"), figure("#0000ff", parts)),
        (allowed.join("part.svg"), figure("#00ff00", "")),
        (directory.path().join("secret.svg"), figure("#ff0000", "")),
    ] {
        std::fs::write(path, content).expect("test: written");
    }
    let uri = Uri::from_file_path(&allowed.join("figure.svg")).expect("test: a URI");
    let fo = format!(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"><fo:layout-master-set><fo:simple-page-master master-name="p" page-width="200pt" page-height="100pt" margin="20pt"><fo:region-body/></fo:simple-page-master></fo:layout-master-set><fo:page-sequence master-reference="p"><fo:flow flow-name="xsl-region-body"><fo:block line-height="12pt" font="10pt Courier"><fo:external-graphic src="{uri}" content-width="80pt"/></fo:block></fo:flow></fo:page-sequence></fo:root>"#
    );
    let events = Arc::new(CollectSink::default());
    let context = Context::builder().sink(Arc::clone(&events) as _).build();
    let resolver = PolicyResolver::new(&AccessPolicy::below([allowed]), []);
    let engine = Engine::default().with_resolver(Arc::new(resolver.expect("test: a policy")));
    let conversion = engine.conversion(context.expect("test: a context"), POLICY);
    let tree = parse(&fo).expect("test: parsed");
    let [files, _] = Files::of_pages(&conversion, &tree).expect("test: files");
    let fills = &Probe::load(&files.pdf).expect("test: read").pages[0].fills;
    // At 4 times the size, below 2.07 of half-leading: the part of 20 x 10 fits into 10 x 5
    // at half of its size, and its square is 5 wide.
    let expected = [
        ([0.0, 0.0, 1.0], [20.0, 22.07, 60.0, 62.07]),
        ([0.0, 1.0, 0.0], [60.0, 22.07, 80.0, 42.07]),
    ];
    assert_eq!(fills.len(), expected.len(), "{fills:?}");
    for (found, expected) in fills.iter().zip(expected) {
        assert_eq!(found.0, expected.0);
        let mut sides = found.1.iter().zip(expected.1);
        assert!(sides.all(|(a, b)| (a - b).abs() < 0.003), "{found:?}");
    }
    let mut events = events.take().into_iter();
    let denied = events.any(|event| {
        event.id.to_string() == "resources.denied" && event.message.contains("secret.svg")
    });
    assert!(denied);
}

/// The document of the corpus with a text in one of its figures. Its expectations tell how
/// the places were worked out; from the lower edge of the page they are 300 less.
#[test]
fn figures_are_shapes_and_text_at_the_same_place_in_all_formats() {
    let fo = source_of("block/svg-figures");
    let shape = r#"fill="purple"/>"#;
    let text = r#"<text x="2" y="10" font-family="Courier" font-size="5" fill="white">Bar</text>"#;
    assert_eq!(fo.matches(shape).count(), 1);
    let fo = fo.replace(shape, &format!("{shape}{text}"));
    let conversion = Engine::default().conversion(Context::default(), POLICY);
    let tree = parse(&fo).expect("test: parsed");
    let [files, _] = Files::of_pages(&conversion, &tree).expect("test: files");
    let figures = [
        ([0x33, 0x66, 0xcc], [100.0, 32.107, 200.0, 82.107]),
        ([0, 128, 0], [36.0, 84.441, 46.0, 104.441]),
        ([128, 0, 128], [40.0, 108.188, 120.0, 148.188]),
    ];
    let is_near = |a: &[f64], b: &[f64]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.003);

    let probe = Probe::load(&files.pdf).expect("test: a readable file");
    let page = &probe.pages[0];
    assert_eq!(page.images.len(), 0);
    let from_above =
        |[left, bottom, right, top]: [f64; 4]| [left, 300.0 - top, right, 300.0 - bottom];
    let of_ps = &ps_pages(&files.ps)[0];
    let of_svg = svg_filled(&files.svg[0]);
    let [of_ps_filled, of_svg] = [&of_ps.filled, &of_svg].map(|filled| {
        let filled = filled.iter().map(|one| (one.color, from_above(one.bounds)));
        filled.collect::<Vec<_>>()
    });
    for (format, filled) in [
        ("PDF", &page.fills),
        ("PostScript", &of_ps_filled),
        ("SVG", &of_svg),
    ] {
        for (color, area) in figures {
            let color = color.map(|part| f64::from(part) / 255.0);
            let is_there =
                |(c, found): &([f64; 3], [f64; 4])| is_near(c, &color) && is_near(found, &area);
            assert!(
                filled.iter().any(is_there),
                "{format} {area:?}: {filled:#?}"
            );
        }
    }

    // (2, 10) at twice the size of the image
    let word = page.words.iter().find(|word| word.text == "Bar");
    let word = word.expect("test: text in PDF");
    assert!(is_near(
        &[word.x0, word.baseline, word.size],
        &[44.0, 128.188, 10.0]
    ));
    assert_eq!((word.fill, word.font.as_str()), ([1.0; 3], "Courier"));
    for (format, letters) in [
        ("PostScript", &of_ps.letters),
        ("SVG", &svg_letters(&files.svg[0])),
    ] {
        let is_there = letters.iter().any(|letter| {
            letter.text.starts_with('B') && is_near(&[letter.x, letter.y], &[44.0, 300.0 - 128.188])
        });
        assert!(is_there, "{format}: {letters:?}");
    }
}
