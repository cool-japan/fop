//! Direction: UAX #9 for lines, and the forms of Arabic letters

use super::*;
use fop_fonts::RunKind;

const BEH_ISOLATED: char = '\u{FE8F}';
const BEH_FINAL: char = '\u{FE90}';
const BEH_INITIAL: char = '\u{FE91}';
const BEH_MEDIAL: char = '\u{FE92}';
const ALEF_FINAL: char = '\u{FE8E}';

fn forms(line: &ShapedLine) -> Vec<char> {
    let font = arabic();
    let all = [BEH_ISOLATED, BEH_FINAL, BEH_INITIAL, BEH_MEDIAL, ALEF_FINAL];
    let form = |glyph| all.into_iter().find(|&c| font.glyph(c) == glyph);
    glyphs(line)
        .into_iter()
        .map(|glyph| form(glyph).unwrap_or('?'))
        .collect()
}

/// The text of each run from left to right
fn order(line: &ShapedLine) -> Vec<&str> {
    let text = |run: &fop_fonts::ShapedRun| &line.text[bytes(&run.range)];
    line.runs.iter().map(text).collect()
}

/// beh alef beh: alef joins only the letter before it.
#[test]
fn arabic_letters_by_their_place() {
    let session = session();
    let paragraph = shape(&session, "باب", any());
    let whole = line(&session, &paragraph, 0..6);
    assert_eq!(forms(&whole), [BEH_ISOLATED, ALEF_FINAL, BEH_INITIAL]);
    // 610, 211 and 612 units
    assert_eq!(places(&whole), [0, 6_100, 8_210]);
    assert_eq!(whole.width().to_mpt(), 14_330);
    let texts: Vec<_> = whole.positions().map(|g| g.cluster_text).collect();
    assert_eq!(texts, ["ب", "ا", "ب"]);
    let positions: Vec<_> = [0, 2, 4, 6].map(|at| paragraph.position(at)).into();
    assert_eq!(positions, [0, 6_120, 8_230, 14_330]);
}

/// CSS Text Level 3, 5.1: letters keep the forms that they have without the break.
#[test]
fn a_broken_word_keeps_its_forms() {
    let session = session();
    let paragraph = shape(&session, "ببب", any());
    let safe: Vec<_> = paragraph
        .clusters()
        .iter()
        .map(|c| c.safe_to_break)
        .collect();
    assert_eq!(safe, [true, false, false]);
    let parts = [0..4, 4..6].map(|range| forms(&line(&session, &paragraph, range)));
    assert_eq!(parts, [vec![BEH_MEDIAL, BEH_INITIAL], vec![BEH_FINAL]]);
    assert!(paragraph.emergency_breaks(0..6).eq([2, 4]));
    // The same across two spans
    let (paragraph, _) = shape_parts(
        &session,
        &[("بب", any()), ("ب", any())],
        BaseDirection::RightToLeft,
    );
    let whole = line(&session, &paragraph, 0..6);
    assert_eq!(forms(&whole), [BEH_FINAL, BEH_MEDIAL, BEH_INITIAL]);
}

#[test]
fn runs_from_left_to_right() {
    let session = session();
    let text = "ab باب بب cd";
    let (paragraph, _) = shape_parts(&session, &[(text, any())], BaseDirection::LeftToRight);
    let end = text.len() as u32;
    // The runs of a level are divided by font, and the spaces are in the first one.
    let joined = |line: &ShapedLine| {
        let mut parts: Vec<(u8, String)> = Vec::new();
        for run in &line.runs {
            let text = &line.text[bytes(&run.range)];
            match parts.last_mut() {
                Some((level, before)) if *level == run.level && level.is_multiple_of(2) => {
                    before.push_str(text);
                }
                Some((level, before)) if *level == run.level => before.insert_str(0, text),
                _ => parts.push((run.level, text.into())),
            }
        }
        parts
    };
    let own = |parts: &[(u8, &str)]| -> Vec<(u8, String)> {
        parts
            .iter()
            .map(|&(level, text)| (level, text.into()))
            .collect()
    };
    let whole = line(&session, &paragraph, 0..end);
    assert_eq!(
        joined(&whole),
        own(&[(0, "ab "), (1, "باب بب"), (0, " cd")])
    );
    // A line that ends after the first Arabic word: the space goes to its end (L1).
    let first = line(&session, &paragraph, 0..10);
    assert_eq!(joined(&first), own(&[(0, "ab "), (1, "باب"), (0, " ")]));

    let (paragraph, _) = shape_parts(&session, &[(text, any())], BaseDirection::RightToLeft);
    let whole = line(&session, &paragraph, 0..end);
    assert_eq!(
        joined(&whole),
        own(&[(2, "cd"), (1, " باب بب "), (2, "ab")])
    );
    let first = line(&session, &paragraph, 0..3);
    assert_eq!(joined(&first), own(&[(1, " "), (2, "ab")]));
    assert_eq!(paragraph.runs()[0].level, 2);
}

/// `بب [image] باب` in a paragraph from left to right: the image is between two
/// words of the other direction, so the second word is to its left.
#[test]
fn an_object_is_a_run_in_visual_order() {
    let session = session();
    let paragraph = shape(&session, "بب\u{FFFC}باب", any());
    let whole = line(&session, &paragraph, 0..13);
    assert_eq!(order(&whole), ["باب", "\u{FFFC}", "بب"]);
    let object = &whole.runs[1];
    assert_eq!((object.kind, object.level), (RunKind::Object, 1));
    assert_eq!(object.glyphs.len(), 0);
    assert_eq!(whole.run_width(1), Length::ZERO);
    // A line can end on both sides of the image.
    let offsets: Vec<_> = paragraph.breaks().iter().map(|b| b.offset).collect();
    assert_eq!(offsets, [4, 7, 13]);
}

/// The first letter decides, for each part up to a line feed.
#[test]
fn direction_of_the_text_itself() {
    let session = session();
    let text = "(ب) a\nb ب";
    let (paragraph, _) = shape_parts(&session, &[(text, any())], BaseDirection::Auto);
    let first = line(&session, &paragraph, 0..6);
    assert_eq!(first.runs.last().map(|run| run.level), Some(1));
    assert_eq!(order(&first)[0], "a");
    let second = line(&session, &paragraph, 7..11);
    assert_eq!(order(&second)[0], "b ");
    // Brackets are mirrored.
    let font = arabic();
    let [open, close] = ['(', ')'].map(|c| font.glyph(c));
    let bracketed = shape(&session, "ب(ب", style("Arabic"));
    assert!(glyphs(&line(&session, &bracketed, 0..5)).contains(&close));
    assert!(!glyphs(&line(&session, &bracketed, 0..5)).contains(&open));
}

/// LRO and PDF have no glyph of their own, but they reorder and stay in the text.
#[test]
fn marks_of_direction_have_no_width() {
    let session = session();
    let text = "a\u{202E}bc\u{202C}d";
    let paragraph = shape(&session, text, any());
    let line = line(&session, &paragraph, 0..text.len() as u32);
    assert_eq!(line.width().to_mpt(), 20_000);
    let shown: String = line.positions().map(|g| g.cluster_text).collect();
    let letters: String = shown.chars().filter(char::is_ascii).collect();
    assert_eq!(letters, "acbd");
}
