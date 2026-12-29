//! Whole documents: how many pages a file has, how large they are, and what it says of itself

use super::*;
use crate::sheet::{pages, placed};
use crate::Engine;
use fop_core::FoTree;

const A4: (f64, f64) = (595.276, 841.89);

fn text(file: &[u8]) -> String {
    String::from_utf8_lossy(file).into_owned()
}

fn convert(document: &FoTree) -> Vec<u8> {
    let file = PdfRenderer::new().convert(document);
    file.expect("test: should succeed")
}

/// The numbers of every `/MediaBox`
fn media_boxes(file: &[u8]) -> Vec<String> {
    let file = text(file);
    let boxes = file.split("/MediaBox").skip(1);
    let boxes = boxes.filter_map(|rest| rest.trim_start().strip_prefix('[')?.split(']').next());
    boxes.map(|numbers| numbers.trim().to_string()).collect()
}

#[test]
fn files_have_every_page() {
    for count in [1, 2, 5, 10, 100] {
        let document = pages(&vec![(A4, ""); count]);
        let file = convert(&document);
        assert!(text(&file).contains(&format!("/Count {count}")), "{count}");
        assert_eq!(media_boxes(&file).len(), count);
    }
}

/// A4 upright and on its side, US Letter and A5
#[test]
fn pages_have_their_own_sizes() {
    let sizes = [A4, (841.89, 595.276), (612.0, 792.0), (419.528, 595.276)];
    let file = convert(&pages(&sizes.map(|size| (size, ""))));
    let expected = sizes.map(|(width, height)| format!("0 0 {width} {height}"));
    assert_eq!(media_boxes(&file), expected);
}

/// ISO 32000-1, 7.5.2, 7.5.5, 7.7.2 and 7.7.3
#[test]
fn files_have_the_parts_of_a_pdf() {
    let file = text(&convert(&placed(A4, "")));
    assert!(file.starts_with("%PDF-"));
    assert!(file.trim_end().ends_with("%%EOF"));
    for part in ["/Type /Catalog", "/Type /Pages", "/Type /Page\n"] {
        assert!(file.contains(part), "{part}");
    }
}

/// A file has the fonts that its pages use and no others.
#[test]
fn files_have_only_the_fonts_in_use() {
    let block = |family: &str| format!(r#"<fo:block font-family="{family}">text</fo:block>"#);
    let fonts = |contents: &[String]| {
        let contents: Vec<_> = contents.iter().map(|c| (A4, c.as_str())).collect();
        let file = text(&convert(&pages(&contents)));
        let fonts = file.split("/BaseFont /").skip(1);
        let names = fonts.map(|font| font.split_whitespace().next().unwrap_or_default());
        names.map(str::to_string).collect::<Vec<_>>()
    };
    assert_eq!(fonts(&[String::new()]), [""; 0]);
    assert_eq!(fonts(&[block("Courier")]), ["Courier"]);
    // Two pages share it.
    assert_eq!(
        fonts(&[block("Helvetica"), block("Helvetica")]),
        ["Helvetica"]
    );
    let mut both = fonts(&[block("Times"), block("Helvetica")]);
    both.sort();
    assert_eq!(both, ["Helvetica", "Times-Roman"]);
}

/// ISO 32000-1, table 317: `/Title` is the title of the document, so there is none if the
/// document has none.
#[test]
fn test_render_sets_no_title() {
    let document = placed(A4, "");
    assert_eq!(PdfRenderer::new().document(&document).info.title, None);
    assert!(!text(&convert(&document)).contains("/Title"));
}

#[test]
fn settings_describe_the_document() {
    let document = placed(A4, "");
    let renderer = PdfRenderer::new();
    let mut settings = renderer.document(&document);
    settings.info.title = Some("My Title".to_string());
    settings.info.author = Some("Jane Doe".to_string());
    settings.info.subject = Some("Test Subject".to_string());
    let file = renderer.convert_with(settings, &document);
    let file = text(&file.expect("test: should succeed"));
    for part in [
        "/Title (My Title)",
        "/Author (Jane Doe)",
        "/Subject (Test Subject)",
    ] {
        assert!(file.contains(part), "{part}");
    }
}

/// Page by page into another output, the file is as long as in one call.
#[test]
fn pages_go_to_any_output() {
    let document = pages(&[(A4, "one"), (A4, "two")]);
    let conversion = Conversion::standard();
    let renderer = PdfRenderer::for_conversion(&conversion);
    let output = std::io::Cursor::new(Vec::new());
    let sink = renderer.stream(renderer.document(&document), &document, output);
    let mut sink = sink.expect("test: should succeed");
    conversion
        .lay_out(&document, &mut sink)
        .expect("test: should succeed");
    let file = sink.finish().expect("test: should succeed").into_inner();
    assert!(file.starts_with(b"%PDF-"));
    assert_eq!(file.len(), convert(&document).len());
    assert!(file.len() > convert(&pages(&[(A4, "one")])).len());
}

/// The threads get the same pages, so the files have the same fonts, and not Helvetica.
/// DejaVu Sans is in the package `fonts-dejavu-core`.
#[test]
fn two_threads_embed_the_same_fonts() {
    let path = std::path::Path::new("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf");
    assert!(path.exists(), "install fonts-dejavu-core");
    let context = fop_context::Context::default();
    let fonts = fop_fonts::FontSetBuilder::new().add_file(path);
    let engine = Engine::new(fonts.build(&context).expect("test: fonts"));
    let policy = fop_fonts::FontPolicy {
        need_embedding: true,
        standard_fonts: fop_fonts::StandardFonts::ByName,
    };
    let text = r#"<fo:block font-family="DejaVu Sans">Custom font rendering test</fo:block>"#;
    let document = pages(&[(A4, text), (A4, text)]);
    let fonts = |in_two_threads: bool| {
        let conversion = engine.conversion(context.clone(), policy);
        let renderer = PdfRenderer::for_conversion(&conversion);
        let sink = renderer.stream(renderer.document(&document), &document, Vec::new());
        let mut sink = sink.expect("test: should succeed");
        let result = if in_two_threads {
            conversion.lay_out_in_two_threads(&document, &mut sink)
        } else {
            conversion.lay_out(&document, &mut sink)
        };
        result.expect("test: should succeed");
        let file = String::from_utf8_lossy(&sink.finish().expect("test: complete")).into_owned();
        let names = file.split("/BaseFont /").skip(1);
        let names = names.filter_map(|rest| rest.split(['\n', ' ', '/', '>']).next());
        names.map(str::to_string).collect::<Vec<_>>()
    };
    let names = fonts(false);
    assert!(
        names.iter().any(|name| name.ends_with("+DejaVuSans")),
        "{names:?}"
    );
    assert_eq!(names, fonts(true));
}
