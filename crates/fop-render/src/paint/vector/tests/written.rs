//! What is written into the files

use super::{ids, pdf, pdf_of, ps, svg, svg_page};
use crate::pdf::{PdfCompliance, PdfDocument, PdfRenderer, PdfValidator, ValidationResult};
use crate::sheet::{page, Nodes, Sheet};
use crate::svg::base64_encode;
use crate::text::TextRenderer;
use fop_layout::area::PageSink;

/// The figure of the document `report/statistics` of the corpus
fn bar() -> Vec<u8> {
    svg(
        r#"width="100" height="50" viewBox="0 0 100 50""#,
        r##"<rect x="0" y="0" width="100" height="50" fill="#3366cc"/>"##,
    )
}

fn sheet_with(image: Vec<u8>, place: [f64; 4]) -> (Sheet, Nodes) {
    let sheet = Sheet::new(&[]);
    let nodes = sheet.image(image, place);
    (sheet, nodes)
}

/// A strict reader finds nothing wrong.
fn valid(file: &[u8]) -> String {
    let result = PdfValidator::new_strict().validate_pdf(file);
    assert_eq!(result, ValidationResult::Valid);
    String::from_utf8_lossy(file).into_owned()
}

/// The page is 100 high, so the lower edge at 70 is 30 from its bottom.
#[test]
fn a_bar_is_the_same_rectangle_in_all_formats() {
    let (sheet, nodes) = sheet_with(bar(), [50.0, 20.0, 100.0, 50.0]);
    let file = valid(&pdf(&sheet, nodes.clone()));
    let path = "0.2 0.4 0.8 rg\n50 80 m\n150 80 l\n150 30 l\n50 30 l\nh\nf\n";
    assert!(file.contains(path), "{file}");
    assert!(!file.contains("/Image"), "{file}");
    let file = ps(&sheet, nodes.clone());
    let path = "0.2 0.4 0.8 RGB\nNP 50 80 M\n150 80 L\n150 30 L\n50 30 L CP\nfill\n";
    assert!(file.contains(path), "{file}");
    let file = svg_page(&sheet, nodes.clone());
    let path = r##"<path d="M50 20L150 20L150 70L50 70Z" fill="#3366cc" />"##;
    assert!(file.contains(path), "{file}");
    #[cfg(feature = "raster")]
    {
        let at = super::pixels(&sheet, nodes);
        for (x, y) in [(50, 20), (149, 20), (50, 69), (149, 69)] {
            assert_eq!(at(x, y), [0x33, 0x66, 0xcc], "({x}, {y})");
        }
        for (x, y) in [(49, 40), (150, 40), (100, 19), (100, 70)] {
            assert_eq!(at(x, y), [255; 3], "({x}, {y})");
        }
    }
    assert_eq!(sheet.reported(), []);
}

/// An image of 40 x 20 is put into 80 x 80. By `preserveAspectRatio` the view box of
/// 10 x 10 has a scale of 2 (`meet`) in its own viewport, which is then stretched by 2 and 4.
#[test]
fn the_view_box_keeps_its_shape_in_the_image_only() {
    for (ratio, expected) in [
        ("xMidYMid", "M30 10L50 10L50 50L30 50Z"),
        ("xMinYMid meet", "M10 10L30 10L30 50L10 50Z"),
        ("none", "M10 10L50 10L50 50L10 50Z"),
        ("xMidYMin slice", "M10 10L50 10L50 90L10 90Z"),
    ] {
        let attributes =
            format!(r#"width="40" height="20" viewBox="0 0 10 10" preserveAspectRatio="{ratio}""#);
        let image = svg(&attributes, r#"<path d="M0 0H5V5H0z"/>"#);
        let (sheet, nodes) = sheet_with(image, [10.0, 10.0, 80.0, 80.0]);
        let file = svg_page(&sheet, nodes);
        assert!(file.contains(expected), "{ratio}: {file}");
    }
}

/// Without a view box a unit is a pixel, whatever is in the image: the width of 40 becomes
/// 80, and there is nothing to fit the content into.
#[test]
fn without_a_view_box_a_unit_is_a_pixel() {
    let image = svg(r#"width="40" height="20""#, r#"<path d="M0 0H60V5H0z"/>"#);
    let (sheet, nodes) = sheet_with(image, [10.0, 10.0, 80.0, 40.0]);
    let file = svg_page(&sheet, nodes);
    assert!(file.contains("M10 10L130 10L130 20L10 20Z"), "{file}");
    assert!(
        file.contains(r#"<rect x="10" y="10" width="80" height="40"/></clipPath>"#),
        "{file}"
    );
}

#[test]
fn text_stays_text() {
    let content = r#"<text x="10" y="50" font-family="Courier" font-size="10">two words</text>
        <text x="10" y="70" font-family="Courier" font-size="10" fill-opacity="0.5">pale</text>"#;
    let image = svg(r#"viewBox="0 0 100 100" width="100" height="100""#, content);
    let (sheet, nodes) = sheet_with(image, [20.0, 0.0, 200.0, 200.0]);
    // At twice the size: from 20 + 2 * 10, and with letters that are 12 wide
    let file = valid(&pdf(&sheet, nodes.clone()));
    assert!(file.contains("/BaseFont /Courier"), "{file}");
    assert!(file.contains("(two words) Tj"), "{file}");
    assert!(
        file.contains("40 0 Td") || file.contains("1 0 0 1 40 0 Tm"),
        "{file}"
    );
    let file = ps(&sheet, nodes.clone());
    assert!(
        file.contains("40 0 M\n/Courier-FopWinAnsi 20 FN\n(two words) SH"),
        "{file}"
    );
    let file = svg_page(&sheet, nodes);
    assert!(file.contains(">two words</text>"), "{file}");
    assert!(file.contains(r#"font-size="20""#), "{file}");
    assert!(file.contains(r#"font-family="Courier"#), "{file}");
}

/// The first use is in the page, the second one in a form, and the third one shows that at
/// another place: 60 to the right and 10 down.
#[test]
fn an_image_that_comes_again_is_written_once() {
    let sheet = Sheet::new(&[]);
    let image = |x, y| sheet.image(bar(), [x, y, 40.0, 20.0]);
    let nodes = crate::sheet::all([image(0.0, 0.0), image(50.0, 0.0), image(110.0, 10.0)]);
    let file = valid(&pdf(&sheet, nodes));
    assert_eq!(file.matches("0.2 0.4 0.8 rg").count(), 2, "{file}");
    assert!(file.contains("q\n1 0 0 1 60 -10 cm\n/Fs"), "{file}");
}

#[test]
fn transparency_has_groups_and_masks() {
    let content = r##"<defs>
        <mask id="m"><rect width="10" height="10" fill="white"/></mask>
        <linearGradient id="g"><stop stop-color="red"/><stop offset="1" stop-opacity="0"/>
        </linearGradient></defs>
        <g opacity="0.5"><path d="M0 0H9V9z"/><path d="M0 0H9V9z"/></g>
        <rect width="10" height="10" mask="url(#m)"/>
        <rect width="10" height="10" fill="url(#g)"/>
        <rect width="10" height="10" opacity="0.25" fill="red"/>"##;
    let image = svg(r#"viewBox="0 0 10 10" width="10" height="10""#, content);
    let (sheet, nodes) = sheet_with(image.clone(), [0.0, 0.0, 10.0, 10.0]);
    let file = valid(&pdf(&sheet, nodes));
    // The group of two shapes and the one with a mask; one shape alone needs none.
    assert_eq!(file.matches("/I true").count(), 2 + 2, "{file}");
    assert_eq!(file.matches("/S /Luminosity").count(), 2, "{file}");
    assert_eq!(file.matches("/ColorSpace /DeviceGray").count(), 1, "{file}");
    assert!(
        file.contains("/ca 0.5") && file.contains("/ca 0.25"),
        "{file}"
    );

    // PDF/A-1 has no transparency (ISO 19005-1, 6.4).
    let (sheet, nodes) = sheet_with(image, [0.0, 0.0, 10.0, 10.0]);
    let error = pdf_a(&sheet, nodes).expect_err("test: transparency");
    assert!(
        error.contains("masks or modes of mixing are used on page 1"),
        "{error}"
    );
    let (sheet, nodes) = sheet_with(bar(), [0.0, 0.0, 10.0, 10.0]);
    assert!(pdf_a(&sheet, nodes).is_ok());
}

fn pdf_a(sheet: &Sheet, nodes: Nodes) -> Result<Vec<u8>, String> {
    let mut settings = PdfDocument::new();
    let result = settings.set_compliance(PdfCompliance::PdfA1b);
    result.expect("test: PDF/A");
    let renderer = PdfRenderer::for_conversion(&sheet.conversion);
    let sink = renderer.stream(settings, &sheet.fo, Vec::new());
    let mut sink = sink.expect("test: a file");
    sink.page(page(0, nodes)).expect("test: a page");
    sink.finish().map_err(|error| error.to_string())
}

fn text(sheet: &Sheet, nodes: Nodes) -> String {
    let mut sink = TextRenderer::new().stream(&sheet.fo, &sheet.conversion, Vec::new());
    sink.page(page(0, nodes)).expect("test: written");
    let file = sink.finish().expect("test: complete");
    String::from_utf8(file).expect("test: UTF-8")
}

#[test]
fn a_text_file_tells_what_it_loses() {
    let (sheet, nodes) = sheet_with(bar(), [0.0, 0.0, 100.0, 50.0]);
    assert_eq!(text(&sheet, nodes).trim(), "[IMAGE]");
    assert_eq!(sheet.reported(), []);
    let image = svg(
        r#"width="100" height="50""#,
        r#"<text y="20">Sales 2025</text>"#,
    );
    let (sheet, nodes) = sheet_with(image, [0.0, 0.0, 100.0, 50.0]);
    let _ = text(&sheet, nodes);
    let expected = "the text \"Sales 2025\" in an SVG image is left out";
    let expected = ("render.svg-text-left-out".to_string(), expected.to_string());
    assert_eq!(sheet.reported(), [expected]);
}

/// The background is 40 wide and 20 high, an image 20 x 10 points, or 26.667 pixels wide.
#[test]
fn backgrounds_are_repeated_as_shapes() {
    let image = svg(
        r#"width="20pt" height="10pt" viewBox="0 0 20 10""#,
        r#"<rect width="10" height="10" fill="red"/>"#,
    );
    let image = format!(
        "background-image=\"url(data:image/svg+xml;base64,{})\"",
        base64_encode(&image)
    );
    let sheet = Sheet::new(&[("b", &image)]);
    let nodes = sheet.block("b", [30.0, 10.0, 45.0, 15.0], Vec::new());
    let file = valid(&pdf(&sheet, nodes.clone()));
    assert!(file.contains("/PatternType 1"), "{file}");
    assert!(file.contains("/XStep 20"), "{file}");
    #[cfg(feature = "raster")]
    {
        let at = super::pixels(&sheet, nodes);
        let row = [28, 35, 45, 55, 65, 72, 78].map(|x| at(x, 22) == [255, 0, 0]);
        assert_eq!(row, [false, true, false, true, false, true, false]);
    }
}

#[test]
fn what_is_shown_in_another_way_is_reported() {
    let filter = r##"<filter id="f"><feOffset dx="1"/></filter>
        <rect width="5" height="5" filter="url(#f)"/><rect width="5" filter="url(#f)" height="5"/>"##;
    let image = svg(r#"width="10" height="10""#, filter);
    let (sheet, nodes) = sheet_with(image.clone(), [0.0, 0.0, 10.0, 10.0]);
    let file = pdf(&sheet, nodes);
    let has_pixels = valid(&file).contains("/Subtype /Image");
    assert_eq!(has_pixels, cfg!(feature = "raster"));
    let way = if has_pixels {
        "as-pixels"
    } else {
        "simplified"
    };
    assert_eq!(ids(&sheet), [format!("render.svg-{way}")]);
    #[cfg(feature = "raster")]
    {
        // All of a PNG file consists of pixels.
        let (sheet, nodes) = sheet_with(image, [0.0, 0.0, 10.0, 10.0]);
        let _ = super::pixels(&sheet, nodes);
        assert_eq!(sheet.reported(), []);
    }
    let foreign = r##"<foreignObject width="5" height="5"/><use href="other.svg#a"/>"##;
    let (sheet, nodes) = sheet_with(
        svg(r#"width="10" height="10""#, foreign),
        [0.0, 0.0, 10.0, 10.0],
    );
    let _ = pdf(&sheet, nodes);
    let messages: Vec<String> = sheet.reported().into_iter().map(|(_, m)| m).collect();
    assert_eq!(messages.len(), 2, "{messages:?}");
    assert!(messages[0].contains("foreignObject") && messages[1].contains("\"use\""));
}

/// The second page is 60 higher, so the same distance from the top is 60 more from the
/// bottom.
#[test]
fn a_form_is_at_its_place_on_pages_of_any_height() {
    let sheet = Sheet::new(&[]);
    let image = |x, y| sheet.image(bar(), [x, y, 40.0, 20.0]);
    let mut settings = PdfDocument::new();
    settings.compress = false;
    let renderer = PdfRenderer::for_conversion(&sheet.conversion);
    let sink = renderer.stream(settings, &sheet.fo, Vec::new());
    let mut sink = sink.expect("test: a file");
    let first = crate::sheet::all([image(0.0, 0.0), image(50.0, 10.0)]);
    sink.page(page(0, first)).expect("test: a page");
    let mut second = page(1, image(60.0, 30.0));
    second.size.1 = 160_000;
    sink.page(second).expect("test: a page");
    let file = valid(&sink.finish().expect("test: written"));
    // In the form the upper edge is at 100 - 10, and it has to be at 160 - 30.
    assert!(
        file.contains("\n50 90 m\n") || file.contains(" 50 90 m\n"),
        "{file}"
    );
    assert!(file.contains("q\n1 0 0 1 10 40 cm\n/Fs"), "{file}");
}

/// Both names lead to the same font, but another reader can have others for them. The own
/// name is the first one in the file.
#[test]
fn texts_keep_the_names_of_their_own_fonts() {
    let content = r#"<text y="10" font-family="Courier">one</text>
        <text y="30" font-family="Courier New">two</text>"#;
    let image = svg(r#"width="100" height="50""#, content);
    let (sheet, nodes) = sheet_with(image, [0.0, 0.0, 100.0, 50.0]);
    let file = svg_page(&sheet, nodes);
    let family = |text: &str| {
        let before = file.split(&format!(">{text}</text>")).next();
        let tag = before.and_then(|before| before.rsplit("<text").next());
        tag.expect("test: a tag").to_string()
    };
    assert!(family("one").contains("font-family=\"Courier"), "{file}");
    let other = family("two").replace("&apos;", "'");
    assert!(other.contains("font-family=\"'Courier New'"), "{file}");
}

#[test]
fn letters_without_a_font_are_reported() {
    let content = "<text x='1' y='20' font-family='Helvetica'>A\u{65E5}B</text>";
    let image = svg(r#"width="100" height="50""#, content);
    let (sheet, nodes) = sheet_with(image, [0.0, 0.0, 100.0, 50.0]);
    let file = svg_page(&sheet, nodes);
    let reported = sheet.reported();
    assert!(
        reported.iter().any(|(_, message)| message.contains("65E5")),
        "{reported:?} {file}"
    );
}

/// The reader has another number of glyphs for `e` with its accent in the font Symbol, and
/// then it does not look for the alpha there.
#[test]
fn a_line_can_need_several_fonts() {
    let accent = "e\u{301}";
    let content = format!(
        "<g font-family='Helvetica' font-size='10'>
         <text x='5' y='20'>{accent} \u{3B1}{accent}</text>
         <text x='100' y='40' text-anchor='end'>{accent}<tspan dx='3' dy='2'>\u{3B1}</tspan></text>
         <text x='50' y='60' text-anchor='middle' text-decoration='underline'>{accent}\u{3B1}</text>
         </g>"
    );
    let image = svg(r#"width="100" height="70""#, &content);
    let (sheet, nodes) = sheet_with(image, [0.0, 0.0, 100.0, 70.0]);
    let file = svg_page(&sheet, nodes);
    // Widths in the AFM files: eacute 556, space 278, alpha 631
    let places = [
        ("5", "20", "Helvetica"),
        ("13.34", "20", "Symbol"),
        ("19.65", "20", "Helvetica"),
        ("85.13", "40", "Helvetica"),
        ("93.69", "42", "Symbol"),
        ("44.065", "60", "Helvetica"),
        ("49.625", "60", "Symbol"),
    ];
    let tags: Vec<&str> = file.split("<text").skip(1).collect();
    assert_eq!(tags.len(), places.len(), "{file}");
    for (tag, (x, y, font)) in tags.iter().zip(places) {
        assert!(tag.contains(&format!(" y=\"{y}\"")), "{y}: {tag}");
        // The first place is that of the text or of its first part.
        let first = tag.split(" x=\"").nth(1).unwrap_or_default();
        assert!(first.starts_with(&format!("{x}\"")), "{x}: {tag}");
        assert_eq!(tag.contains(" Symbol,"), font == "Symbol", "{tag}");
    }
    // 11.87 wide; the middle is 100 below the baseline, and it is 50 thick.
    assert!(
        file.contains("M44.065 60.75L55.935 60.75L55.935 61.25"),
        "{file}"
    );
    assert_eq!(sheet.reported(), Vec::new());

    let on_path = format!(
        "<path id='p' d='M0 20H90'/><text font-family='Helvetica'><textPath
         xlink:href='#p'>{accent} \u{3B1}</textPath></text>"
    );
    let image = svg(r#"width="100" height="50""#, &on_path);
    let (sheet, nodes) = sheet_with(image, [0.0, 0.0, 100.0, 50.0]);
    svg_page(&sheet, nodes);
    let reported = sheet.reported();
    let is_told = |(_, message): &(String, String)| message.contains("several fonts or scripts");
    assert!(reported.iter().any(is_told), "{reported:?}");
}

#[test]
fn links_in_images_are_reported() {
    let content = r#"<a href="https://example.org/"><rect width="9" height="9"/></a>"#;
    let image = svg(r#"width="10" height="10""#, content);
    let (sheet, nodes) = sheet_with(image, [0.0, 0.0, 10.0, 10.0]);
    assert!(valid(&pdf(&sheet, nodes)).contains(" m\n"));
    let reported = sheet.reported();
    assert_eq!(reported.len(), 1, "{reported:?}");
    assert!(reported[0].1.contains("a link"), "{reported:?}");
}

/// A line of 100 with dashes of 0.01 and gaps of 0.03: a quarter of it is black.
#[cfg(feature = "raster")]
#[test]
fn dashes_too_fine_for_pixels_are_pale() {
    let content = r#"<path d="M0 10H100" stroke="black" stroke-width="10"
        stroke-dasharray="0.01 0.03"/>"#;
    let image = svg(r#"width="100" height="50" viewBox="0 0 100 50""#, content);
    let (sheet, nodes) = sheet_with(image, [0.0, 0.0, 100.0, 50.0]);
    let at = super::pixels(&sheet, nodes);
    let value = at(50, 10)[0];
    assert!((189..=193).contains(&value), "{value}");
}

/// A standard font has no outlines here. Lines around its letters are those of a font that
/// stands in for it, and then the letters have to be of the same font.
#[test]
fn lines_around_letters_fit_them() {
    use fop_fonts::{FontPolicy, FontSetBuilder, StandardFonts};
    let written = |stroke: &str, has_font: bool| {
        let content = format!(r#"<text y="20" font-family="Helvetica" {stroke}>Sum</text>"#);
        let mut sheet = Sheet::new(&[]);
        if has_font {
            let font = crate::installed_font::dejavu_sans(400);
            let font = font.expect("test: install fonts-dejavu-core");
            let context = fop_context::Context::default();
            let fonts = FontSetBuilder::new().add_bytes(font).build(&context);
            let policy = FontPolicy {
                need_embedding: false,
                standard_fonts: StandardFonts::ByName,
            };
            let engine = crate::Engine::new(fonts.expect("test: fonts"));
            sheet.conversion = engine.conversion(context, policy);
        }
        let image = svg(r#"width="100" height="50""#, &content);
        let nodes = sheet.image(image, [0.0, 0.0, 100.0, 50.0]);
        let file = valid(&pdf_of(&sheet.conversion, &sheet, nodes));
        (file.contains("(Sum) Tj"), file.contains("\nS\n"))
    };
    let stroke = r#"stroke="red""#;
    assert_eq!(written(stroke, true), (false, true));
    assert_eq!(written("", true), (true, false));
    // Without another font, the letters are all that there is.
    assert_eq!(written(stroke, false), (true, false));
}
