//! The same with fonts of this machine. These tests add to those with generated
//! fonts and say why when they have nothing to check.

#![cfg(feature = "system-fonts")]

use super::*;

fn installed() -> Arc<FontSet> {
    let (ctx, _) = context();
    let set = FontSetBuilder::new().system_fonts(true);
    set.build(&ctx).expect("test: not stopped")
}

fn check(set: &Arc<FontSet>, family: &str, parts: &[&str], direction: BaseDirection) {
    let has =
        |(_, face): (_, &fop_fonts::FaceRecord)| face.families.iter().any(|name| **name == *family);
    if !set.faces().any(has) {
        eprintln!("not checked: {family} is not installed");
        return;
    }
    let session = FontSession::new(Arc::clone(set), POLICY);
    let parts: Vec<_> = parts.iter().map(|part| (*part, style(family))).collect();
    let (paragraph, sink) = shape_parts(&session, &parts, direction);
    assert_eq!(support::events(&sink, "message"), [], "{family}");
    // Some of these fonts have no Latin letters.
    let mut fonts = paragraph.runs().iter().map(|run| run.font);
    assert!(fonts.any(|font| position_of(font).is_some()), "{family}");
    super::widths::check_all_ranges(&session, &paragraph, family);
}

#[test]
fn widths_with_installed_fonts() {
    let set = installed();
    let ltr = BaseDirection::LeftToRight;
    let latin = ["AVAffine Type To office, ", "Wasser-fluß\u{AD}fi"];
    for family in ["DejaVu Sans", "DejaVu Serif", "Liberation Serif"] {
        check(&set, family, &latin, ltr);
    }
    let japanese = ["日本語の組版、", "「AVATAR」とキャッシュー々。"];
    for family in ["Noto Sans CJK JP", "Noto Serif CJK JP"] {
        check(&set, family, &japanese, ltr);
    }
    let arabic = ["السلام عليكم ", "لا إله abc 123"];
    for family in ["Noto Sans Arabic", "DejaVu Sans"] {
        check(&set, family, &arabic, BaseDirection::RightToLeft);
        check(&set, family, &["abc (", "كتاب", ") def"], ltr);
    }
    check(&set, "Noto Sans Devanagari", &["हिन्दी में लिखा क्षत्रिय"], ltr);
}

/// Found by the design with HarfBuzz's rules: DejaVu Sans has one glyph for `ffi`.
#[test]
fn the_ligature_of_dejavu_sans() {
    let set = installed();
    let session = FontSession::new(set, POLICY);
    let paragraph = shape(&session, "AVAffine", style("DejaVu Sans"));
    if position_of(paragraph.runs()[0].font).is_none() {
        eprintln!("not checked: DejaVu Sans is not installed");
        return;
    }
    let starts: Vec<_> = paragraph.clusters().iter().map(|c| c.range.start).collect();
    assert_eq!(starts, [0, 1, 2, 3, 6, 7]);
}

/// A part of a text is like a text of its own, wherever a ligature or a pair with
/// kerning is divided. Real fonts have more rules than the generated ones.
#[test]
fn parts_of_text_in_installed_fonts() {
    let set = installed();
    for (family, letters) in [
        ("DejaVu Sans", "AVTofifl. fj,y-ffiWa\u{AD}\u{301}e"),
        ("DejaVu Serif", "AVTofifl. fj,y-ffiWa\u{AD}\u{301}e"),
        ("Liberation Serif", "AVTofifl. fj,y-ffiWae"),
        ("Noto Sans CJK JP", "日本AVTo、。「々キャがa f"),
    ] {
        let has = |(_, face): (_, &fop_fonts::FaceRecord)| {
            face.families.iter().any(|name| **name == *family)
        };
        if !set.faces().any(has) {
            eprintln!("not checked: {family} is not installed");
            continue;
        }
        let session = FontSession::new(Arc::clone(&set), POLICY);
        let letters: Vec<char> = letters.chars().collect();
        let mut random = super::random::Random(77);
        for _ in 0..40 {
            let text = random.text(&letters, 10);
            let paragraph = shape(&session, &text, style(family));
            super::widths::check_parts(&session, &paragraph, &style(family));
        }
    }
}

/// Marks that move, letters that join, and syllables that are reordered
#[test]
fn random_text_in_complex_scripts() {
    let set = installed();
    for (family, letters) in [
        ("Noto Sans Arabic", "السلام عليكم لا\u{651}\u{200D} 12("),
        ("DejaVu Sans", "السلام عليكم لا\u{651}\u{200D} 12("),
        ("Noto Sans Devanagari", "हिन्दी में लिखा क्षत्रिय र्"),
        ("Noto Sans Thai", "ภาษาไทยน้ำที่ "),
    ] {
        let session = FontSession::new(Arc::clone(&set), POLICY);
        let letters: Vec<char> = letters.chars().collect();
        let mut random = super::random::Random(77);
        for _ in 0..60 {
            let text = random.text(&letters, 10);
            // Without the font, the test uses another one or marks.
            let paragraph = shape(&session, &text, style(family));
            super::widths::check_ranges(&session, &paragraph, family);
        }
    }
}
