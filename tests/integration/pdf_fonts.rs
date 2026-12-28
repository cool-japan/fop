//! One engine gives layout and renderer the same fonts.
//!
//! The fonts are made here, so that their widths, and what is wrong with them, are known.

#[allow(dead_code)]
#[path = "../../crates/fop-fonts/tests/support/build_font.rs"]
mod build_font;

use crate::support::content::Painted;
use crate::support::pipeline::{page_streams, painted_pages, text_runs};
use build_font::FontBuilder;
use fop_context::{CollectSink, Context, Event};
use fop_core::FoTreeBuilder;
use fop_fonts::{FontPolicy, FontSet, FontSetBuilder, StandardFonts};
use fop_layout::LayoutEngine;
use fop_render::pdf::{PdfCompliance, PdfDocument};
use fop_render::{Engine, PdfRenderer, PdfValidator, ValidationResult};
use std::sync::Arc;

/// 300pt wide and 200pt high with margins of 20pt; 10pt text of the family "Own"
fn document(flow: &str) -> String {
    format!(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format" font-family="Own" font-size="10pt">
             <fo:layout-master-set>
               <fo:simple-page-master master-name="p" page-width="300pt" page-height="200pt"
                                      margin="20pt">
                 <fo:region-body/>
               </fo:simple-page-master>
             </fo:layout-master-set>
             <fo:page-sequence master-reference="p">
               <fo:flow flow-name="xsl-region-body">{flow}</fo:flow>
             </fo:page-sequence>
           </fo:root>"#
    )
}

fn fonts(files: impl IntoIterator<Item = Vec<u8>>) -> Arc<FontSet> {
    let builder = FontSetBuilder::new();
    let builder = files
        .into_iter()
        .fold(builder, |all, file| all.add_bytes(file.into()));
    builder.build(&Context::default()).expect("test: fonts")
}

fn convert(engine: &Engine, flow: &str, standard: StandardFonts) -> (PdfDocument, Vec<Event>) {
    try_convert(engine, flow, standard).expect("test: a document")
}

fn try_convert(
    engine: &Engine,
    flow: &str,
    standard: StandardFonts,
) -> fop_types::Result<(PdfDocument, Vec<Event>)> {
    let sink = Arc::new(CollectSink::default());
    let ctx = engine.context().sink(Arc::<CollectSink>::clone(&sink));
    let policy = FontPolicy {
        need_embedding: true,
        standard_fonts: standard,
    };
    let conversion = engine.conversion(ctx.build().expect("test: context"), policy);
    let fo = FoTreeBuilder::new()
        .parse_str(&document(flow))
        .expect("test: parse");
    let areas = LayoutEngine::with_services(conversion.services()).layout(&fo)?;
    let pdf = PdfRenderer::for_conversion(&conversion).render_with_fo(&areas, &fo)?;
    let mut events = sink.take();
    events.retain(|event| event.id.as_str().starts_with("fonts."));
    Ok((pdf, events))
}

fn by_name(files: impl IntoIterator<Item = Vec<u8>>, flow: &str) -> (Vec<u8>, Vec<Event>) {
    let (pdf, events) = convert(&Engine::new(fonts(files)), flow, StandardFonts::ByName);
    (pdf.to_bytes().expect("test: PDF"), events)
}

fn ids(events: &[Event]) -> Vec<&str> {
    events.iter().map(|event| event.id.as_str()).collect()
}

fn content(pdf: &[u8]) -> String {
    let bytes = page_streams(pdf).concat();
    bytes.into_iter().map(char::from).collect()
}

fn near(found: f64, expected: f64) {
    assert!(
        (found - expected).abs() < 0.011,
        "{found}, expected {expected}"
    );
}

/// Kerning, a ligature and right-aligned text: the glyphs are where the widths of the
/// font put them, with 1000 units per em.
#[test]
fn layout_and_file_have_the_same_glyphs() {
    let font = FontBuilder::new("Own")
        .chars("AVfix", 600)
        .char(' ', 300)
        .ligature("fi", 700)
        .kern('A', 'V', -100);
    let (pdf, events) = by_name(
        [font.build()],
        r#"<fo:block text-align="end">AV fix</fo:block>"#,
    );
    assert_eq!(ids(&events), [""; 0]);
    let glyphs: Vec<_> = text_runs(&pdf)
        .into_iter()
        .flat_map(|run| run.glyphs)
        .collect();
    let texts: Vec<&str> = glyphs.iter().map(|glyph| glyph.text.as_str()).collect();
    assert_eq!(texts, ["A", "V", " ", "fi", "x"]);
    // 5 + 6 + 3 + 7 + 6 = 27pt up to the edge at 280pt
    for (glyph, x) in glyphs.iter().zip([253.0, 258.0, 264.0, 267.0, 274.0]) {
        near(glyph.start.0, x);
    }
    near(glyphs[4].end.0, 280.0);
}

/// Fonts that are exchanged count for the next document. The old conversion keeps its own.
#[test]
fn fonts_can_be_exchanged() {
    let engine = Engine::new(fonts([FontBuilder::new("Own").char('a', 400).build()]));
    let width = |engine: &Engine| {
        let (pdf, _) = convert(engine, "<fo:block>aa</fo:block>", StandardFonts::ByName);
        let runs = text_runs(&pdf.to_bytes().expect("test: PDF"));
        let glyphs = &runs[0].glyphs;
        glyphs[1].start.0 - glyphs[0].start.0
    };
    near(width(&engine), 4.0);
    engine.reload_fonts(fonts([FontBuilder::new("Own").char('a', 900).build()]));
    near(width(&engine), 9.0);
}

/// Loca with offsets in units of two bytes, or of one for the long format
fn with_glyphs(font: FontBuilder, glyphs: &[Vec<u8>]) -> Vec<u8> {
    let long = {
        let file = font.build();
        let tables = usize::from(u16::from_be_bytes([file[4], file[5]]));
        let head = file[12..12 + 16 * tables]
            .chunks(16)
            .find(|record| record.starts_with(b"head"))
            .map(|r| u32::from_be_bytes([r[8], r[9], r[10], r[11]]) as usize)
            .expect("test: head");
        file[head + 51] == 1
    };
    let mut data = Vec::new();
    let mut offsets = Vec::new();
    let mut end = |at: usize| {
        if long {
            offsets.extend((at as u32).to_be_bytes());
        } else {
            offsets.extend((at as u16 / 2).to_be_bytes());
        }
    };
    end(0);
    for glyph in glyphs {
        data.extend(glyph);
        data.resize(data.len().next_multiple_of(4), 0);
        end(data.len());
    }
    font.table(b"glyf", data).table(b"loca", offsets).build()
}

/// A glyph that consists of another one: -1 contours, a box, flags for word offsets
/// that are x and y, the number of the part, and no movement (OpenType, "glyf")
fn made_of(part: u16) -> Vec<u8> {
    let words = [0xFFFF, 0, 0, 500, 700, 0x0003, part, 0, 0];
    words
        .iter()
        .flat_map(|word: &u16| word.to_be_bytes())
        .collect()
}

/// A triangle: one contour with three points on it, no instructions
fn triangle() -> Vec<u8> {
    let mut glyph: Vec<u8> = [1u16, 0, 0, 500, 700, 2, 0]
        .iter()
        .flat_map(|word| word.to_be_bytes())
        .collect();
    glyph.extend([1, 1, 1]);
    for change in [0i16, 500, -250, 0, 0, 700] {
        glyph.extend(change.to_be_bytes());
    }
    glyph
}

/// b is a part of itself. It is a box with its text, and a and c are not affected.
#[test]
fn a_damaged_glyph_is_a_box_and_is_reported_once() {
    let font = FontBuilder::new("Own").chars("abc", 600);
    let font = with_glyphs(font, &[Vec::new(), triangle(), made_of(2), triangle()]);
    let flow = "<fo:block>abc</fo:block><fo:block>bb</fo:block>";
    let (pdf, events) = by_name([font], flow);
    assert_eq!(ids(&events), ["fonts.glyph-damaged"]);
    assert_eq!(events[0].param("character"), Some("b"));
    let runs = text_runs(&pdf);
    let visible: String = runs
        .iter()
        .filter(|r| r.visible)
        .map(|r| r.text.as_str())
        .collect();
    assert_eq!(visible, "ac");
    let c = runs.iter().find(|run| run.text == "c").expect("test: c");
    near(c.x, 32.0);
    let content = content(&pdf);
    assert_eq!(
        content.matches("/ActualText <FEFF0062>").count(),
        1,
        "{content}"
    );
    assert_eq!(content.matches("/ActualText <FEFF00620062>").count(), 1);
    // Three boxes with four sides each
    let painted = painted_pages(&pdf).concat();
    let sides = painted.iter().filter(|p| matches!(p, Painted::Line { .. }));
    assert_eq!(sides.count(), 12);
}

/// Without the outlines of all glyphs nothing can be embedded: one message for the font.
#[test]
fn a_font_that_cannot_be_embedded_leaves_boxes() {
    let font = FontBuilder::new("Own").chars("ab", 600);
    let font = font.table(b"maxp", vec![0, 1, 0, 0, 0, 3]).build();
    let flow = "<fo:block>ab</fo:block><fo:block>ba</fo:block>";
    let (pdf, events) = by_name([font], flow);
    assert_eq!(ids(&events), ["fonts.unreadable"], "{events:?}");
    assert!(text_runs(&pdf).iter().all(|run| !run.visible));
    assert!(content(&pdf).contains("/ActualText <FEFF00610062>"));
}

/// Two faces of a family are two fonts, and two problems.
#[test]
fn each_face_that_cannot_be_embedded_is_reported() {
    let damaged = |weight: u16| {
        let font = FontBuilder::new("Own").chars("ab", 600).weight(weight);
        // The PostScript name
        let font = font.name(6, &format!("Own-{weight}"));
        font.table(b"maxp", vec![0, 1, 0, 0, 0, 3]).build()
    };
    let flow = r#"<fo:block>ab</fo:block><fo:block font-weight="bold">ab</fo:block>
        <fo:block break-before="page">ab</fo:block>"#;
    let (_, events) = by_name([damaged(400), damaged(700)], flow);
    assert_eq!(ids(&events), ["fonts.unreadable"; 2], "{events:?}");
    let mut names: Vec<_> = events.iter().map(|event| event.param("subject")).collect();
    names.sort_unstable();
    assert_eq!(names, [Some("Own-400"), Some("Own-700")]);
}

/// U+FFFC stands for an image in the text of a paragraph. A user who types it gets
/// neither an image nor silence.
#[test]
fn an_object_replacement_character_is_kept_and_reported() {
    let font = FontBuilder::new("Own").chars("ab", 600).build();
    let flow = "<fo:block>a\u{FFFC}b</fo:block><fo:block>\u{FFFC}</fo:block>";
    let (pdf, events) = by_name([font], flow);
    assert_eq!(ids(&events), ["fonts.glyph-missing"], "{events:?}");
    assert_eq!(events[0].param("subject"), Some("U+FFFC"));
    assert_eq!(content(&pdf).matches("/ActualText <FEFFFFFC>").count(), 2);
    let runs = text_runs(&pdf);
    let b = runs.iter().find(|run| run.text == "b").expect("test: b");
    assert!(b.visible && b.x < 27.0, "{b:?}");
}

/// The object takes no place of its own: with letter-spacing and word-spacing the
/// others are where they are without it (XSL-FO 1.1, 7.17.2 and 7.17.8).
#[test]
fn an_object_replacement_character_does_not_move_spaced_text() {
    let font = || {
        let font = FontBuilder::new("Own").chars("abcd", 600);
        font.char(' ', 300).build()
    };
    let starts = |flow: &str| -> Vec<(String, f64)> {
        let (pdf, _) = by_name([font()], flow);
        let glyphs = text_runs(&pdf).into_iter().filter(|run| run.visible);
        let glyphs = glyphs.flat_map(|run| run.glyphs);
        glyphs.map(|glyph| (glyph.text, glyph.start.0)).collect()
    };
    let spaced = r#"<fo:block letter-spacing="8pt">ab"#;
    let found = starts(&format!("{spaced}\u{FFFC}cd</fo:block>"));
    // 6pt and 8pt for each letter
    for ((text, x), (letter, expected)) in
        found
            .iter()
            .zip([("a", 20.0), ("b", 34.0), ("c", 48.0), ("d", 62.0)])
    {
        assert_eq!(text, letter);
        near(*x, expected);
    }
    let words = r#"<fo:block word-spacing="10pt">ab "#;
    let found = starts(&format!("{words}\u{FFFC} cd</fo:block>"));
    let c = found.iter().find(|(text, _)| text == "c").expect("test: c");
    // Two letters, and two spaces of 3pt and 10pt
    near(c.1, 20.0 + 12.0 + 26.0);
}

/// The characters of a family belong together with joiners between them. Layout says
/// that there is no glyph for it, and the renderer finds three marks, and that is one
/// problem.
#[test]
fn a_missing_group_of_characters_is_reported_once() {
    let font = FontBuilder::new("Own").chars("ab", 600).build();
    let family = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}";
    let (_, events) = by_name([font], &format!("<fo:block>a{family}b</fo:block>"));
    assert_eq!(ids(&events), ["fonts.glyph-missing"], "{events:?}");
}

/// 30 damaged glyphs: 20 are named, and one message stands for the others.
#[test]
fn many_damaged_glyphs_are_summed_up() {
    let text: String = ('A'..='Z').chain('a'..='d').collect();
    let mut glyphs = vec![Vec::new()];
    glyphs.extend((1..=30).map(made_of));
    let font = with_glyphs(FontBuilder::new("Own").chars(&text, 600), &glyphs);
    let (pdf, events) = by_name([font], &format!("<fo:block>{text}</fo:block>"));
    assert_eq!(ids(&events), ["fonts.glyph-damaged"; 21]);
    let subject = events[20].param("subject").expect("test: subject");
    assert!(subject.starts_with("other glyphs of"), "{subject}");
    let codes: String = text.bytes().map(|byte| format!("00{byte:02X}")).collect();
    assert!(content(&pdf).contains(&format!("/ActualText <FEFF{codes}>")));
}

/// Each problem once, for layout and renderer together, on several pages.
#[test]
fn problems_are_reported_once() {
    let font = FontBuilder::new("Own").chars("ab", 600).build();
    let flow = r#"<fo:block>a字</fo:block>
        <fo:block break-before="page">字b</fo:block>
        <fo:block font-family="Lost">a</fo:block>
        <fo:block font-family="Lost">b</fo:block>"#;
    let (_, events) = by_name([font], flow);
    let mut ids = ids(&events);
    ids.sort_unstable();
    assert_eq!(
        ids,
        ["fonts.family-not-found", "fonts.glyph-missing"],
        "{events:?}"
    );
}

/// ISO 19005-1, 6.3.4: all fonts have to be embedded. Without a font for a standard one
/// there is no file, and the message says what helps.
#[test]
fn standard_fonts_in_pdfa() {
    let flow = r#"<fo:block font-family="serif">Times</fo:block>"#;
    let engine = Engine::default();
    let error = try_convert(&engine, flow, StandardFonts::MustEmbed);
    let error = error.err().expect("test: no fonts").to_string();
    let reason = "the output must contain its fonts, but there is no font for \"serif\"";
    assert!(error.contains(reason), "{error}");

    let ascii: String = (' '..='~').collect();
    let own = FontBuilder::new("Own").chars(&ascii, 600).build();
    let engine = Engine::new(fonts([own]));
    let flow = "<fo:block>Own</fo:block>";
    let (mut pdf, _) = convert(&engine, flow, StandardFonts::MustEmbed);
    let set = pdf.set_compliance(PdfCompliance::PdfA1b);
    set.expect("test: supported");
    let pdf = pdf.to_bytes().expect("test: PDF/A");
    let result = PdfValidator::new_strict().validate_pdf(&pdf);
    assert_eq!(result, ValidationResult::Valid);
}
