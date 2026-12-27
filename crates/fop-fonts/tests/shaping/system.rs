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
