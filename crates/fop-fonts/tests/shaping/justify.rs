//! Gaps and justification

use super::*;
use fop_fonts::{Gaps, JustifyRule};

const RULE: JustifyRule = JustifyRule {
    space: Length::from_millipoints(1_250),
    ideograph: Length::from_millipoints(1_250),
};

fn gaps(spaces: u32, ideographs: u32) -> Gaps {
    Gaps { spaces, ideographs }
}

/// Six ideographs with punctuation have five places between them, three of which
/// allow no line end.
#[test]
fn gaps_of_japanese_and_mixed_text() {
    let session = session();
    for (text, expected) in [
        ("東京、「大阪", gaps(0, 5)),
        ("a bc  d", gaps(3, 0)),
        ("東京 ab大阪", gaps(1, 2)),
        ("東\u{200B}京", gaps(0, 1)),
        ("東\u{FFFC}京", gaps(0, 0)),
        ("", gaps(0, 0)),
    ] {
        let paragraph = shape(&session, text, any());
        let all = paragraph.gaps(0..text.len() as u32);
        assert_eq!(all, expected, "{text}");
        // The boxes and what is between them add up to the line.
        let mut start = 0;
        let mut sum = gaps(0, 0);
        for at in paragraph.breaks() {
            let mut parts = vec![paragraph.gaps(start..at.content_end)];
            if at.offset < text.len() as u32 {
                parts.push(paragraph.gaps(at.content_end..at.offset));
            }
            for part in parts {
                sum.spaces += part.spaces;
                sum.ideographs += part.ideographs;
            }
            start = at.offset;
        }
        assert_eq!(sum, expected, "{text}");
    }
}

/// Without a break opportunity between `京` and `、` the room is there, too.
#[test]
fn a_japanese_line_ends_at_the_margin() {
    let session = session();
    let paragraph = shape(&session, "東京、大阪", any());
    let mut line = line(&session, &paragraph, 0..15);
    assert_eq!(line.width().to_mpt(), 50_000);
    let left = line.justify(Length::from_millipoints(1_002), RULE);
    assert_eq!(left, Length::ZERO);
    assert_eq!(line.width().to_mpt(), 51_002);
    // 1002 * n / 4 = 250.5, 501, 751.5, 1002, cut to whole numbers
    assert_eq!(places(&line), [0, 10_250, 20_501, 30_751, 41_002]);
}

/// Words get twice as much as ideographs here: a space 2 and each of the two places
/// 1 of 4 shares.
#[test]
fn proportions_of_the_rule() {
    let session = session();
    let text = "東京 a大阪";
    let paragraph = shape(&session, text, any());
    let mut line = line(&session, &paragraph, 0..text.len() as u32);
    let natural = places(&line);
    assert_eq!(natural, [0, 10_000, 20_000, 22_500, 27_500, 37_500]);
    let rule = JustifyRule {
        space: Length::from_millipoints(200),
        ideograph: Length::from_millipoints(100),
    };
    assert_eq!(
        line.justify(Length::from_millipoints(4_000), rule),
        Length::ZERO
    );
    let moved: Vec<_> = places(&line)
        .iter()
        .zip(natural)
        .map(|(b, a)| b - a)
        .collect();
    assert_eq!(moved, [0, 1_000, 1_000, 3_000, 3_000, 4_000]);
    // Narrower, with spaces only
    let rule = JustifyRule {
        ideograph: Length::ZERO,
        ..rule
    };
    assert_eq!(
        line.justify(Length::from_millipoints(-1_500), rule),
        Length::ZERO
    );
    assert_eq!(line.width().to_mpt(), 47_500 + 4_000 - 1_500);
}

#[test]
fn a_line_without_gaps_gives_the_room_back() {
    let session = session();
    let paragraph = shape(&session, "abc", any());
    let mut line = line(&session, &paragraph, 0..3);
    let extra = Length::from_millipoints(5_000);
    assert_eq!(line.justify(extra, RULE), extra);
    assert_eq!(line.width().to_mpt(), 15_000);
}

/// From right to left, the room of a space is to its left.
#[test]
fn justified_arabic() {
    let session = session();
    let paragraph = shape(&session, "ب ب", style("Arabic"));
    let mut line = line(&session, &paragraph, 0..5);
    // 610, 200, 610
    assert_eq!(places(&line), [0, 6_100, 8_100]);
    line.justify(Length::from_millipoints(700), RULE);
    assert_eq!(places(&line), [0, 6_800, 8_800]);
    assert_eq!(line.width().to_mpt(), 14_900);
}
