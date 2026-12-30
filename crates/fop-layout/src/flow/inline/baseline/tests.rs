use super::*;
use crate::flow::inline::collect::tests::{collect, Job};

/// How far the innermost text of nested inlines is above the baseline of the line. All
/// is Helvetica: ascender 0.718, descender 0.207 and letter x 0.523 of the size.
fn shift(inlines: &[&str]) -> Mpt {
    let opens = inlines.iter().map(|given| format!("<fo:inline {given}>"));
    let content = opens.collect::<String>() + "x" + &"</fo:inline>".repeat(inlines.len());
    let block = format!(
        r#"<fo:block id="b" font-family="Helvetica" font-size="20pt" line-height="24pt">{content}</fo:block>"#
    );
    let (found, _) = collect(&Job::new(), &block);
    let text = &found[0].text;
    let edges = text.reach(&text.pieces).map(|[inner, _]| inner);
    // An edge of the line is that of the text of the block here.
    edges.map_or(0, |line| line.edge(text.pieces[0].edge)) + text.pieces[0].shift
}

/// Points of the smaller text stand on baselines of the larger one: the value for 20pt
/// less that for 10pt.
#[test]
fn text_is_aligned_with_baselines() {
    for (name, expected) in [
        ("auto", 0),
        ("baseline", 0),
        ("alphabetic", 0),
        ("text-before-edge", 7_180),
        ("before-edge", 7_180),
        ("text-after-edge", -2_070),
        ("ideographic", -2_070),
        ("middle", 2_615),
        // (7.18 - 2.07) / 2, 7.18 * 4 / 5 and 7.18 / 2
        ("central", 2_555),
        ("hanging", 5_744),
        ("mathematical", 3_590),
    ] {
        let given = format!(r#"font-size="10pt" alignment-baseline="{name}""#);
        assert_eq!(shift(&[&given]), expected, "{name}");
        // The dominant baseline of an object is where its children stand by themselves.
        // Blocks do not have the property.
        if !["auto", "baseline", "before-edge"].contains(&name) {
            let outer = format!(r#"dominant-baseline="{name}""#);
            assert_eq!(shift(&[&outer, r#"font-size="10pt""#]), expected, "{name}");
        }
    }
}

#[test]
fn points_can_be_chosen() {
    // Its lower edge on the alphabetic baseline
    let given = r#"font-size="10pt" alignment-adjust="text-after-edge""#;
    assert_eq!(shift(&[given]), 2_070);
    let given = r#"font-size="10pt" alignment-adjust="3pt""#;
    assert_eq!(shift(&[given]), -3_000);
    // Of its own line height
    let given = r#"font-size="10pt" line-height="16pt" alignment-adjust="25%""#;
    assert_eq!(shift(&[given]), -4_000);
}

/// `auto` keeps the table of the parent (7.14.5): the letters of 5pt hang where those of
/// 20pt do, although there are others around them.
#[test]
fn tables_go_on_until_something_changes_them() {
    let hanging = r#"dominant-baseline="hanging""#;
    let (ten, five) = (r#"font-size="10pt""#, r#"font-size="5pt""#);
    // 0.718 * 4 / 5 of 20 - 5
    assert_eq!(shift(&[hanging, ten, five]), 8_616);
    // The shifted object has a table of its own: 10pt text hangs from its line, and is
    // 5pt higher; the letters of 5pt hang from that.
    let shifted = r#"font-size="10pt" baseline-shift="5pt""#;
    assert_eq!(shift(&[hanging, shifted, five]), 5_744 + 5_000 + 2_872);
    let reset = r#"font-size="10pt" dominant-baseline="reset-size""#;
    assert_eq!(shift(&[hanging, reset, five]), 5_744 + 2_872);
}

/// A third and a fifth of the size of the parent, and percentages of its line height
#[test]
fn shifts_refer_to_the_parent() {
    let ten = r#"font-size="10pt" line-height="11pt""#;
    assert_eq!(
        shift(&[r#"font-size="10pt" baseline-shift="super""#]),
        6_666
    );
    assert_eq!(shift(&[ten, r#"baseline-shift="sub""#]), -2_000);
    assert_eq!(shift(&[r#"font-size="10pt" baseline-shift="50%""#]), 12_000);
    assert_eq!(shift(&[ten, r#"baseline-shift="-100%""#]), -11_000);
}
