//! The fonts of this machine. These tests add to those with generated fonts and
//! say why when they have nothing to check.

#![cfg(feature = "system-fonts")]

#[allow(dead_code)]
mod support;

use fop_fonts::{
    FaceId, FontKey, FontPolicy, FontRequest, FontSet, FontSetBuilder, FontSetView, HanForms,
    LanguageTag, Origin, StandardFonts,
};
use fop_types::font_metrics::StandardFont;
use std::sync::Arc;
use std::time::Instant;
use support::build_font::FontBuilder;
use support::{context, pdf};

fn system() -> Arc<FontSet> {
    let (ctx, _) = context();
    let set = FontSetBuilder::new().system_fonts(true);
    set.build(&ctx).expect("test: not stopped")
}

fn face(set: &FontSet, family: &str) -> Option<FaceId> {
    let mut faces = set.faces();
    let found = faces
        .find(|(_, face)| face.weight == 400 && face.families.iter().any(|name| **name == *family));
    if found.is_none() {
        eprintln!("not checked: {family} is not installed");
    }
    found.map(|(id, _)| id)
}

/// U+9AA8 is glyph 45132 in the Japanese face and 45133 in the Chinese one.
#[test]
fn noto_sans_cjk_by_language() {
    let set = system();
    let faces = ["Noto Sans CJK JP", "Noto Sans CJK SC"].map(|family| face(&set, family));
    let [Some(japanese), Some(chinese)] = faces else {
        return;
    };
    let (ctx, _) = context();
    let view = pdf(Arc::clone(&set));
    for (language, expected) in [("ja", japanese), ("zh-CN", chinese)] {
        let request = FontRequest {
            language: LanguageTag::parse(language),
            ..FontRequest::new("Helvetica")
        };
        let forms = HanForms::of(request.language.as_ref(), "骨");
        let fonts = view.choose(&ctx, &request).expect("test: a font");
        let runs = view.font_runs(&ctx, &fonts, "骨", forms, None);
        let runs = runs.expect("test: not stopped");
        assert_eq!(runs[0].font, FontKey::Face(expected), "{language}");
    }
    let glyph = |id| set.face(id).and_then(|face| face.glyph('骨'));
    assert!(glyph(japanese).is_some());
    assert_ne!(glyph(japanese), glyph(chinese));
    // hhea: 1160 and -288; OS/2: 880 and -120 without USE_TYPO_METRICS
    let metrics = set.metrics(FontKey::Face(japanese));
    assert_eq!((metrics.ascent, metrics.descent), (1160, -288));
}

#[test]
fn a_font_of_the_system_never_replaces_a_standard_one() {
    let set = system();
    assert!(set.faces().all(|(_, face)| face.origin == Origin::System));
    let (ctx, _) = context();
    let fonts = pdf(set).choose(&ctx, &FontRequest::new("Arial, Helvetica"));
    let expected = [FontKey::Standard(StandardFont::Helvetica)];
    assert_eq!(fonts.expect("test: a font").fonts(), expected);
}

/// The outlines of this font are two points for each picture.
#[test]
fn emoji_of_macos_are_not_in_documents() {
    let set = system();
    let Some(emoji) = face(&set, "Apple Color Emoji") else {
        return;
    };
    let (ctx, _) = context();
    let runs = |need_embedding| {
        let policy = FontPolicy {
            need_embedding,
            standard_fonts: StandardFonts::ByName,
        };
        let view = FontSetView::new(Arc::clone(&set), policy);
        let fonts = view.choose(&ctx, &FontRequest::new("Apple Color Emoji"));
        let runs = view.font_runs(
            &ctx,
            &fonts.expect("test: a font"),
            "😀",
            HanForms::Japanese,
            None,
        );
        runs.expect("test: not stopped")
    };
    let pixels = runs(false);
    assert_eq!(
        (pixels[0].font, pixels[0].missing),
        (FontKey::Face(emoji), false)
    );
    let document = runs(true);
    assert!(document[0].missing || document[0].font != FontKey::Face(emoji));
}

/// The font of the caller stands in for a standard one whatever the computer has, although it
/// is the last in the list of those with the same widths. (Only a font with the very name that
/// is asked for would be better, and no computer has one called sans-serif.)
#[test]
fn a_font_of_the_caller_replaces_a_standard_one_first() {
    let (ctx, _) = context();
    let set = FontSetBuilder::new()
        .add_bytes(FontBuilder::new("Arial").build().into())
        .system_fonts(true);
    let policy = FontPolicy {
        need_embedding: true,
        standard_fonts: StandardFonts::MustEmbed,
    };
    let view = FontSetView::new(set.build(&ctx).expect("test: not stopped"), policy);
    let fonts = view.choose(&ctx, &FontRequest::new("sans-serif"));
    let FontKey::Face(id) = fonts.expect("test: a font").primary() else {
        panic!("test: a font for PDF/A");
    };
    assert_eq!(id.position(), 0);
}

/// `cargo test --release -p fop-fonts --test system_fonts -- --ignored --nocapture`
#[test]
#[ignore = "measures time"]
fn time_of_a_scan() {
    for round in 1..=5 {
        let start = Instant::now();
        let set = system();
        println!(
            "scan {round}: {} faces, {} families in {:?}",
            set.faces().len(),
            set.families().count(),
            start.elapsed()
        );
        // Not in any font, so the characters of all fonts are read
        let (ctx, _) = context();
        let view = pdf(set);
        let fonts = view.choose(&ctx, &FontRequest::new("Helvetica"));
        let fonts = fonts.expect("test: a font");
        let start = Instant::now();
        let runs = view.font_runs(&ctx, &fonts, "\u{378}", HanForms::Japanese, None);
        assert!(runs.expect("test: not stopped")[0].missing);
        println!("  characters of all fonts in {:?}", start.elapsed());
    }
}
