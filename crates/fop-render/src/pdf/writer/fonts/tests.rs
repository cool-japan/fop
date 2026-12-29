use super::*;
use crate::cpu_time::CpuTime;
use fop_context::{CollectSink, Context};
use fop_fonts::{FontPolicy, FontRequest, FontSetBuilder, StandardFonts, TextStyle};
use fop_types::font_metrics::win_ansi_code;
use std::sync::Arc;

struct Collected {
    fonts: TextFonts,
    doc: PdfDocument,
    /// Id of each event with its first parameter
    events: Vec<(&'static str, String)>,
    lines: Vec<Arc<ShapedLine>>,
}

fn collect(fonts: FontSetBuilder, texts: &[(&str, &str, Option<u16>)]) -> Collected {
    let sink = Arc::new(CollectSink::default());
    let context = Context::builder().sink(Arc::<CollectSink>::clone(&sink));
    let context = context.build().expect("test: context");
    let engine = crate::Engine::new(fonts.build(&context).expect("test: fonts"));
    let policy = FontPolicy {
        need_embedding: true,
        standard_fonts: StandardFonts::ByName,
    };
    let conversion = engine.conversion(context, policy);
    let services = conversion.services();
    let lines = texts.iter().map(|&(text, family, weight)| {
        let mut font = FontRequest::new(family);
        font.weight = weight.unwrap_or(400);
        let style = TextStyle::new(font, Length::from_pt(12.0));
        let line = services.fonts.shape_line(services.ctx, text, &style);
        line.expect("test: shaped")
    });
    let lines: Vec<Arc<ShapedLine>> = lines.collect();
    let mut doc = PdfDocument::new();
    let mut fonts = TextFonts::default();
    // Twice, as for two pages: nothing is added or reported again.
    for _ in 0..2 {
        fonts
            .collect_lines(&conversion, lines.iter().map(|line| &**line), &mut doc)
            .expect("test: collect");
    }
    let events = sink.take().into_iter().map(|event| {
        let (_, value) = event.params.first().cloned().unwrap_or_default();
        (event.id.as_str(), value.to_string())
    });
    Collected {
        events: events.collect(),
        fonts,
        doc,
        lines,
    }
}

fn standard(texts: &[(&str, &str, Option<u16>)]) -> Collected {
    collect(FontSetBuilder::new(), texts)
}

fn names(doc: &PdfDocument) -> Vec<&str> {
    let fonts = doc.font_manager.fonts();
    fonts.iter().map(|font| font.font_name.as_str()).collect()
}

#[test]
fn helvetica_needs_no_font_of_its_own() {
    let doc = standard(&[("abc", "sans-serif", None)]).doc;
    assert!(names(&doc).is_empty());
    let doc = standard(&[("abc", "serif", Some(700)), ("d", "Courier", None)]).doc;
    let mut names = names(&doc);
    names.sort_unstable();
    assert_eq!(names, ["Courier", "Times-Bold"]);
}

/// XSL-FO 1.1, 7.9.2: the families are tried in order for each character. The first
/// one that exists sets the baseline.
#[test]
fn each_character_takes_the_first_family_that_has_it() {
    let found = standard(&[("aα✓", "Unknown, Courier, Symbol", None)]);
    let doc = &found.doc;
    assert_eq!(names(doc), ["Courier", "Symbol", "ZapfDingbats"]);
    let line = &found.lines[0];
    let fonts = line.positions().map(|glyph| {
        let code = found.fonts.code(&glyph).expect("test: code");
        assert_eq!(code.text.as_deref(), Some(glyph.cluster_text));
        code.font
    });
    assert_eq!(fonts.collect::<Vec<_>>(), [2, 3, 4]);
    let courier = FontKey::Standard(StandardFont::Courier);
    assert_eq!(line.runs[0].primary, courier);
}

/// Only the fonts that contribute a glyph are embedded, although others have
/// the same characters and one character is in none of them.
#[test]
fn fallback_fonts_are_embedded_only_if_they_are_needed() {
    let mut fonts = FontSetBuilder::new();
    for style in ["", "-Bold"] {
        let path = format!("/usr/share/fonts/truetype/dejavu/DejaVuSans{style}.ttf");
        let path = std::path::Path::new(&path);
        assert!(path.exists(), "install fonts-dejavu-core");
        fonts = fonts.add_file(path);
    }
    let found = collect(fonts, &[("Ж\u{E000}", "Helvetica", None)]);
    assert_eq!(names(&found.doc), ["DejaVuSans"]);
    let missing = ("fonts.glyph-missing", "U+E000 in Helvetica".to_string());
    assert_eq!(found.events, [missing]);
}

/// The family that is asked for is not replaced silently; each list is
/// reported once, and only if nothing in it is available.
#[test]
fn unavailable_families_are_noted() {
    let found = standard(&[
        ("a", "Lato", None),
        ("b", "Lato", Some(700)),
        ("c", "Lato, serif", None),
        ("d", "Arial", None),
    ]);
    let lost = ("fonts.family-not-found", "Lato".to_string());
    assert_eq!(found.events, [lost]);
}

#[test]
fn characters_without_a_glyph_are_marked_and_invisible_ones_are_not() {
    let found = standard(&[("字\u{200B}Ж", "serif", None)]);
    let mut seen = Vec::new();
    items(&found.lines[0], |item| {
        if let Item::Cluster(glyphs, text) = item {
            assert_eq!(found.fonts.code(&glyphs[0]), None);
            // 12pt: a full em for an ideograph, half of it for others
            seen.push((text.to_string(), glyphs[0].advance.to_pt()));
        }
    });
    assert_eq!(seen, [("字".to_string(), 12.0), ("Ж".to_string(), 6.0)]);
    let codes: Vec<_> = found.events.iter().map(|(id, _)| *id).collect();
    assert_eq!(codes, ["fonts.glyph-missing"; 2]);
}

/// ISO 32000-1, D.2
#[test]
fn characters_of_win_ansi_codes() {
    let codes = [0x20, 0x41, 0x80, 0x8C, 0x99, 0x9F, 0xE4, 0x1F, 0x81];
    let characters = codes.map(win_ansi_char);
    let expected = [' ', 'A', '€', 'Œ', '™', 'Ÿ', 'ä'].map(Some);
    assert_eq!(characters[..7], expected);
    assert_eq!(characters[7..], [None, None]);
}

/// A code stands for the plain character, whichever text comes first.
#[test]
fn the_shortest_text_of_a_glyph_counts() {
    let mut wanted = Wanted::default();
    for text in ["", "x\u{FE00}", "x", "xy"] {
        wanted.add(GlyphId(7), text, text);
    }
    assert_eq!(wanted.glyphs, [(GlyphId(7), "x".to_string())]);
}

/// The runs are gone through once, and not again for each object.
#[test]
fn a_line_of_many_objects_does_not_take_long() {
    let found = standard(&[(&"\u{FFFC}".repeat(100_000), "serif", None)]);
    let start = CpuTime::start();
    let mut count = 0;
    items(&found.lines[0], |_| count += 1);
    assert_eq!(count, 100_000);
    start.assert_below(5);
}

/// ISO 32000-1, D.2, as the reader of this workspace has it
#[test]
fn codes_agree_with_the_table_of_the_reader() {
    let table = fop_pdf_renderer::font::WIN_ANSI_TABLE;
    for (byte, &code) in table.iter().enumerate().filter(|(_, code)| **code != 0) {
        let c = char::from_u32(u32::from(code)).expect("test: scalar value");
        assert_eq!(win_ansi_code(c).map(usize::from), Some(byte), "{c:?}");
    }
    for code in 0..=0xFFFF {
        if let Some(byte) = char::from_u32(code).and_then(win_ansi_code) {
            assert_eq!(u32::from(table[usize::from(byte)]), code);
        }
    }
}

/// Thai: the vowel U+0E33 is drawn with U+0E4D and U+0E32, and the tone mark U+0E49 with a glyph
/// that no character has by itself. What the others leave is its text.
#[test]
fn a_glyph_has_the_text_that_the_others_leave() {
    let left = |text: &str, others: &[char]| without(text, others.iter());
    assert_eq!(left("\u{E49}\u{E33}", &['\u{E4D}', '\u{E32}']), "\u{E49}");
    // Devanagari: the conjunct in front of a vowel sign
    assert_eq!(
        left("\u{915}\u{94D}\u{937}\u{93F}", &['\u{93F}']),
        "\u{915}\u{94D}\u{937}"
    );
    // Nothing is taken twice.
    assert_eq!(left("aba", &['a', 'c']), "ba");
}
