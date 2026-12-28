//! Tests of the fonts of a document. Embedding is checked by reading the file
//! back: with the workspace's own renderer, and by taking the font program out.

use super::objects::ObjectKind;
use super::*;
use crate::pdf::document::object::{ObjectRef, PdfDict, PdfValue};
use crate::pdf::document::{PdfDocument, PdfPage};
use fop_pdf_renderer::PdfRenderer;
use fop_types::Length;
use read_fonts::model::glyph::outline::{DrawMemory, DrawOptions, PathElement};
use read_fonts::model::Font;
use read_fonts::FileRef;

const DEJAVU_SANS: &str = "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf";

fn dejavu_bytes() -> Vec<u8> {
    assert!(
        std::path::Path::new(DEJAVU_SANS).exists(),
        "DejaVu Sans not found at {DEJAVU_SANS:?}; install fonts-dejavu-core",
    );
    std::fs::read(DEJAVU_SANS).expect("test: read DejaVu Sans")
}

/// The data of DejaVu Sans with another `fsType`. Its `OS/2` table has version 1,
/// which has to be raised for the bits of version 2.
fn dejavu_with_fs_type(fs_type: u16) -> Vec<u8> {
    let mut data = dejavu_bytes();
    let record = data[12..]
        .chunks_exact(16)
        .find(|record| record.starts_with(b"OS/2"))
        .expect("test: OS/2 table");
    let offset = u32::from_be_bytes([record[8], record[9], record[10], record[11]]) as usize;
    data[offset..offset + 2].copy_from_slice(&2u16.to_be_bytes());
    data[offset + 8..offset + 10].copy_from_slice(&fs_type.to_be_bytes());
    data
}

/// A collection of the given font files.
fn collection(fonts: &[Vec<u8>]) -> Vec<u8> {
    let mut out = b"ttcf\0\x01\0\0".to_vec();
    out.extend_from_slice(&(fonts.len() as u32).to_be_bytes());
    let mut base = (12 + fonts.len() * 4).next_multiple_of(4);
    let mut bodies = Vec::new();
    for font in fonts {
        out.extend_from_slice(&(base as u32).to_be_bytes());
        let mut body = font.clone();
        body.resize(body.len().next_multiple_of(4), 0);
        let tables = usize::from(u16::from_be_bytes([body[4], body[5]]));
        for record in body[12..12 + tables * 16].chunks_exact_mut(16) {
            let offset = u32::from_be_bytes([record[8], record[9], record[10], record[11]]);
            record[8..12].copy_from_slice(&(offset + base as u32).to_be_bytes());
        }
        base += body.len();
        bodies.extend(body);
    }
    out.extend(bodies);
    out
}

/// The objects written for the only font of a manager that shows `text`.
fn objects(font: Vec<u8>, index: u32, text: &str) -> FontObjects {
    let mut manager = FontManager::new();
    manager.embed_font_face(font, index).expect("test: embed");
    manager.record_text(0, text);
    let mut all = manager.font_objects().expect("test: objects");
    assert_eq!(all.len(), 1);
    all.remove(0)
}

fn program(objects: &FontObjects) -> Vec<u8> {
    let program = objects.program().expect("test: embedded font");
    program.data.clone()
}

/// A reference to an object that is not written
fn id(number: u32) -> ObjectRef {
    ObjectRef::from_parts(number, 0)
}

fn cid_font(objects: &FontObjects) -> PdfDict {
    match objects.widths_or_descendant(id(1)) {
        PdfValue::Dictionary(dict) => dict,
        other => panic!("not a dictionary: {other:?}"),
    }
}

fn assert_entries(dict: &PdfDict, expected: &[(&str, PdfValue)]) {
    for (key, value) in expected {
        assert_eq!(dict.get(key), Some(value), "/{key} in {dict:?}");
    }
}

/// `/W` with a single list, which starts at `first`
fn width_list(first: i32, widths: &[f64]) -> PdfValue {
    let widths: Vec<PdfValue> = widths.iter().map(|&width| width.into()).collect();
    vec![first.into(), widths.into()].into()
}

/// A page with `text` in 24pt, 72pt from the left and 700pt from the bottom.
fn document_with(font: Vec<u8>, index: u32, text: &str) -> PdfDocument {
    let mut doc = PdfDocument::new();
    let font_index = doc
        .font_manager
        .embed_font_face(font, index)
        .expect("test: embed font");
    let mut page = PdfPage::new(Length::from_pt(612.0), Length::from_pt(792.0));
    page.add_text_with_font_tracked(
        text,
        Length::from_pt(72.0),
        Length::from_pt(700.0),
        Length::from_pt(24.0),
        font_index,
        &mut doc.font_manager,
    );
    doc.add_page(page);
    doc
}

fn pdf_with(font: Vec<u8>, index: u32, text: &str) -> Vec<u8> {
    let doc = document_with(font, index, text);
    doc.to_bytes().expect("test: to_bytes")
}

fn dark_pixels(pdf: &[u8]) -> usize {
    let renderer = PdfRenderer::from_bytes(pdf).expect("test: parse generated PDF");
    let page = renderer.render_page(0, 96.0).expect("test: render page");
    page.pixels
        .chunks_exact(4)
        .filter(|px| px[0] < 96 && px[1] < 96 && px[2] < 96 && px[3] > 0)
        .count()
}

// ── Font manager ─────────────────────────────────────────────────────────────

#[test]
fn test_font_manager_default_empty() {
    for mut manager in [FontManager::default(), FontManager::new()] {
        assert_eq!(manager.font_count(), 0);
        assert!(manager.get_font(0).is_none());
        assert!(manager.find_by_name("Arial").is_none());
        assert!(!manager.has_font_streams());
        // Without the font there is nothing to record.
        manager.record_text(0, "test");
        let objects = manager.font_objects().expect("test: objects");
        assert!(objects.is_empty());
    }
}

#[test]
fn glyphs_are_recorded_once_in_the_order_of_their_use() {
    let mut manager = FontManager::new();
    manager.embed_font(dejavu_bytes()).expect("test: embed");
    // H, e, l, o are glyphs 1 to 4 of the subset.
    assert_eq!(manager.encode_text(0, "Hello"), "<00010002000300030004>");
    // The codes stay the same when more text follows.
    assert_eq!(manager.encode_text(0, "oX!"), "<000400050006>");
}

#[test]
fn a_standard_font_is_added_once() {
    let mut manager = FontManager::new();
    let bold = manager.standard_font(StandardFont::TimesBold);
    let symbol = manager.standard_font(StandardFont::Symbol);
    assert_eq!((bold, symbol), (0, 1));
    assert_eq!(manager.standard_font(StandardFont::TimesBold), bold);
    assert_eq!(manager.find_by_name("times-bold"), Some(bold));
    assert_eq!(manager.encode_text(bold, "(ä€"), "<28E480>");
}

#[test]
fn widths_are_in_thousandths_and_missing_characters_have_none() {
    let font = PdfFont::from_ttf_data(dejavu_bytes()).expect("test: font");
    assert_eq!(font.font_name, "DejaVuSans");
    // Advances of 1401 and 1300 units, with 2048 units per em: 684.082 and 634.766
    assert_eq!(font.char_width('A'), Some(684.08));
    assert_eq!(font.char_width('\u{E000}'), None);
    assert_eq!(font.char_width('b'), Some(634.77));
    assert!((font.measure_text("Ab", 10.0) - 13.1885).abs() < 1e-9);
    // hhea: ascender 1901, descender -483. Layout works with the same ones
    // (`fop_fonts::FontMetrics`), as the font does not set USE_TYPO_METRICS.
    assert_eq!(font.vertical_extent(), (928, -236));
}

// ── Objects ──────────────────────────────────────────────────────────────────

/// ISO 32000-1, 9.6.2: a Type 1 font with widths, whose encoding is implied only
/// for the symbolic fonts.
#[test]
fn standard_fonts_are_type_1_fonts() {
    let mut manager = FontManager::new();
    let times = manager.standard_font(StandardFont::TimesItalic);
    let symbol = manager.standard_font(StandardFont::Symbol);
    manager.record_text(symbol, "α");
    let all = manager.font_objects().expect("test: objects");

    let times = &all[times];
    assert!(times.to_unicode().is_none());
    let name = PdfValue::name;
    assert_entries(
        &times.font_dict(id(20), id(22), None),
        &[
            ("Subtype", name("Type1")),
            ("BaseFont", name("Times-Italic")),
            ("Encoding", name("WinAnsiEncoding")),
            ("Widths", id(22).into()),
            ("FontDescriptor", id(20).into()),
        ],
    );
    let widths = times.widths_or_descendant(id(20));
    let widths = widths.as_array().expect("test: array");
    // Times-Italic.afm: space 250, A 611
    assert_eq!(widths.len(), 224);
    assert_eq!((&widths[0], &widths[65 - 32]), (&250.into(), &611.into()));
    let descriptor = times.descriptor(None);
    // Serif, Nonsymbolic, Italic
    assert_entries(&descriptor, &[("Flags", 98.into())]);
    assert!(!descriptor
        .iter()
        .any(|(key, _)| key.starts_with("FontFile")));

    let symbol = &all[symbol];
    let dict = symbol.font_dict(id(27), id(28), Some(id(30)));
    assert!(dict.get("Encoding").is_none());
    assert_entries(&dict, &[("ToUnicode", id(30).into())]);
    let cmap = symbol.to_unicode().expect("test: CMap");
    assert!(cmap.contains("<61> <03B1>"));
}

/// ISO 32000-1, 9.7.4.3 and 9.8.1: widths and metrics are in thousandths, with
/// DejaVu Sans having 2048 units per em.
#[test]
fn embedded_truetype_fonts_have_scaled_metrics() {
    let objects = objects(dejavu_bytes(), 0, "Ab");
    let name = PdfValue::name;
    assert_entries(
        &cid_font(&objects),
        &[
            ("Subtype", name("CIDFontType2")),
            ("CIDToGIDMap", name("Identity")),
            ("W", width_list(1, &[684.08, 634.77])),
            // .notdef: 1229 units, which are 600.1; table 117 asks for an integer.
            ("DW", 600.into()),
        ],
    );
    // hhea: ascender 1901, descender -483; OS/2: capital height 1493
    assert_entries(
        &objects.descriptor(Some(id(11))),
        &[
            ("Ascent", 928.into()),
            ("Descent", (-236).into()),
            ("CapHeight", 729.into()),
            ("Flags", 32.into()),
            ("FontFile2", id(11).into()),
        ],
    );
    let data = program(&objects);
    let stream = objects.program().expect("test: embedded").stream_dict();
    assert_entries(&stream, &[("Length1", (data.len() as i64).into())]);

    let dict = objects.font_dict(id(10), id(12), None);
    assert_entries(
        &dict,
        &[
            ("Subtype", name("Type0")),
            ("DescendantFonts", vec![id(12).into()].into()),
        ],
    );
    assert!(dict.get("ToUnicode").is_none());
    let cmap = objects.to_unicode().expect("test: CMap");
    assert!(cmap.contains("2 beginbfchar\n<0001> <0041>\n<0002> <0062>\nendbfchar"));
}

/// ISO 32000-1, 9.6.4: six upper-case letters and a plus sign, different for
/// different subsets.
#[test]
fn subsets_have_a_tag_that_depends_on_the_glyphs() {
    let name = |text| {
        let dict = objects(dejavu_bytes(), 0, text).font_dict(id(1), id(2), None);
        let name = dict.get("BaseFont").and_then(PdfValue::as_name);
        name.expect("test: name").to_string()
    };
    let first = name("abc");
    let (tag, rest) = first.split_once('+').expect("test: tag");
    assert_eq!(rest, "DejaVuSans");
    assert!(tag.len() == 6 && tag.bytes().all(|b| b.is_ascii_uppercase()));
    assert_eq!(first, name("abc"));
    assert_ne!(first, name("abd"));
}

#[test]
fn a_face_of_a_collection_is_embedded_alone() {
    let bold = std::fs::read(DEJAVU_SANS.replace(".ttf", "-Bold.ttf")).expect("test: bold font");
    let both = collection(&[dejavu_bytes(), bold]);
    let objects = objects(both, 1, "A");
    assert!(objects.base_font.ends_with("+DejaVuSans-Bold"));
    // Advance of A in DejaVu Sans Bold: 1585 units
    assert_entries(&cid_font(&objects), &[("W", width_list(1, &[773.93]))]);
    let program = program(&objects);
    assert!(matches!(FileRef::new(&program), Ok(FileRef::Font(_))));
    let file = TrueTypeProgram::parse(&program).expect("test: embedded program");
    assert_eq!(file.advance(1), Some(1585));
    assert_eq!((file.glyph_count, file.advance(2)), (2, None));
}

// ── Embedding permissions ────────────────────────────────────────────────────

/// OpenType, OS/2 table, fsType: 0x0002 forbids embedding unless a less
/// restrictive bit is set, 0x0100 forbids subsetting, 0x0200 allows bitmaps only.
#[test]
fn embedding_permissions_are_respected() {
    let embed = |fs_type| PdfFont::from_ttf_data(dejavu_with_fs_type(fs_type));
    let error = embed(0x0002).expect_err("test: restricted").to_string();
    assert!(
        error.contains("licence of the font forbids embedding"),
        "{error}"
    );
    let error = embed(0x0200).expect_err("test: bitmaps").to_string();
    assert!(error.contains("bitmaps only"), "{error}");
    for allowed in [0, 0x0004, 0x0008, 0x000A] {
        assert!(embed(allowed).is_ok(), "{allowed:#x}");
    }
}

#[test]
fn a_font_that_forbids_subsets_is_embedded_as_a_whole() {
    let font = dejavu_with_fs_type(0x0100);
    let objects = objects(font.clone(), 0, "A");
    assert_eq!(objects.base_font, "DejaVuSans");
    assert_eq!(program(&objects), font);
    // The glyph number of A in the font
    let glyph = self::font(&font).charmap().map_unicode('A');
    let glyph = glyph.expect("test: glyph").to_u32();
    let widths = width_list(glyph as i32, &[684.08]);
    assert_entries(&cid_font(&objects), &[("W", widths)]);
    assert!(dark_pixels(&pdf_with(font, 0, "Hello Subset")) > 200);
}

#[test]
fn data_that_is_no_font_is_refused() {
    assert!(PdfFont::from_ttf_data(b"not a font".to_vec()).is_err());
    assert!(PdfFont::from_face(dejavu_bytes(), 1).is_err());
}

// ── Round trips ──────────────────────────────────────────────────────────────

/// The file is smaller than the font, and the text can be extracted.
#[test]
fn pdf_embedded_subset_text_roundtrips() {
    let text = "Café Subset 42";
    let pdf = pdf_with(dejavu_bytes(), 0, text);
    assert!(pdf.len() < 30_000, "{} bytes", pdf.len());
    let renderer = PdfRenderer::from_bytes(&pdf).expect("test: parse generated PDF");
    let extracted = renderer.extract_text(0).expect("test: extract text");
    assert_eq!(extracted.trim(), text);
}

/// The codes lead to real outlines; `.notdef` of DejaVu Sans is a hollow box.
#[test]
fn pdf_embedded_subset_renders_glyph_ink() {
    let dark = dark_pixels(&pdf_with(dejavu_bytes(), 0, "Hello Subset"));
    assert!(dark > 200, "only {dark} dark pixels");
}

/// Characters beyond the BMP have ordinary two-byte codes and map to a surrogate
/// pair (ISO 32000-1, 9.10.3).
#[test]
fn astral_characters_roundtrip() {
    let text = "A\u{10300}";
    let mut document = document_with(dejavu_bytes(), 0, text);
    document.compress = false;
    let pdf = document.to_bytes().expect("test: to_bytes");
    let raw = String::from_utf8_lossy(&pdf);
    assert!(raw.contains("<00010002> Tj"));
    assert!(raw.contains("<0002> <D800DF00>"));
    let renderer = PdfRenderer::from_bytes(&pdf).expect("test: parse PDF");
    let extracted = renderer.extract_text(0).expect("test: extract text");
    assert_eq!(extracted.trim(), text);
}

/// CFF outlines are embedded as a bare CFF program in a CIDFontType0
/// (ISO 32000-1, 9.7.4.2 and table 126). Needs a font with such outlines.
#[test]
fn cff_fonts_are_embedded_as_cid_font_type_0() {
    let directories = ["opentype", "OTF", "truetype"];
    let root = std::path::Path::new("/usr/share/fonts");
    let mut open: Vec<_> = directories.iter().map(|name| root.join(name)).collect();
    let mut files = Vec::new();
    while let Some(directory) = open.pop() {
        for entry in std::fs::read_dir(directory).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                open.push(path);
            } else if path.extension().is_some_and(|e| e == "otf") {
                files.push(path);
            }
        }
    }
    files.sort();
    let cff = files.iter().find_map(|path| {
        let data = std::fs::read(path).ok()?;
        let font = PdfFont::from_ttf_data(data.clone()).ok()?;
        let usable = "Hamburg".chars().all(|c| font.char_width(c).is_some())
            && matches!(&font.source, Source::Embedded(p) if p.subset.kind() == ProgramKind::CffCid);
        usable.then_some((data, font))
    });
    let Some((data, font)) = cff else {
        eprintln!("SKIPPED: no OpenType font with CFF outlines is installed");
        return;
    };
    let objects = objects(data.clone(), 0, "Hamburg");
    let dict = cid_font(&objects);
    assert_entries(&dict, &[("Subtype", PdfValue::name("CIDFontType0"))]);
    assert!(dict.get("CIDToGIDMap").is_none());
    let descriptor = objects.descriptor(Some(id(9)));
    assert_entries(&descriptor, &[("FontFile3", id(9).into())]);
    let stream = objects.program().expect("test: embedded").stream_dict();
    assert_entries(&stream, &[("Subtype", PdfValue::name("CIDFontType0C"))]);
    let program = program(&objects);
    let cff = self::font(&program);
    assert!(cff.is_cid_keyed() && FileRef::new(&program).is_err());
    assert_eq!(cff.num_glyphs(), 8);
    for (cid, c) in (1u16..).zip("Hamburg".chars()) {
        // CIDs are glyph numbers, and the width is that of the original font.
        assert_eq!(cff.glyph_by_cid(cid.into()), Some(cid.into()));
        let listed = match &objects.kind {
            ObjectKind::Embedded(program) => program.widths[usize::from(cid) - 1],
            ObjectKind::Standard(_) => panic!("must be embedded"),
        };
        assert_eq!(Some(listed.1), font.char_width(c));
    }
    // The outline of H is the one of the original font.
    let original = self::font(&data);
    let glyph = original.charmap().map_unicode('H').expect("test: glyph");
    let expected = outline(&original, glyph.to_u32());
    assert_eq!(outline(&cff, 1), expected);
    assert!(expected.len() > 8);
}

/// A font file, or a bare CFF program
fn font(data: &[u8]) -> Font {
    let bytes: Arc<dyn AsRef<[u8]> + Send + Sync> = Arc::new(data.to_vec());
    Font::new(bytes, 0).expect("test: a font")
}

fn outline(font: &Font, glyph: u32) -> Vec<PathElement> {
    let glyph = font.outline_glyphs().get(glyph.into());
    let mut path: Vec<PathElement> = Vec::new();
    glyph
        .expect("test: a glyph")
        .draw(&DrawOptions::new(), DrawMemory::Scratch, &mut path)
        .expect("test: an outline");
    path
}
