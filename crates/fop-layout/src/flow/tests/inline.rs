//! Inline objects on finished pages: borders, links, leaders, graphics, page numbers
//! and baselines
//!
//! All text is Courier 10pt, 6pt wide in every character, with an ascender of 6.29pt and
//! a descender of 1.57pt. In a line of 12pt the baseline is at
//! (12 - 7.86) / 2 + 6.29 = 8.36pt.

use super::support::Rng;
use super::text::{document, lines, Job, EDGE};
use crate::area::{LinkTarget, PageArea, PageNode, PageNodeKind};
use crate::flow::inline::collect::WORK;
use fop_context::Limits;
use fop_core::FoTree;
use fop_types::{FopError, Resource, StopReason};

/// An area that is not a block or a line: what it is, and its rectangle in the body
pub(super) type Area = (String, [i32; 4]);

fn name(node: &PageNode) -> Option<String> {
    Some(match &node.kind {
        PageNodeKind::Block(_) | PageNodeKind::Line { .. } => return None,
        PageNodeKind::Text(run) => {
            let glyphs = run.line.positions().filter(|g| g.first_of_cluster);
            glyphs.map(|g| g.cluster_text).collect()
        }
        // The sides without a border
        PageNodeKind::InlineBox(decoration) => {
            let sides = ["top", "right", "bottom", "left"].into_iter();
            let open = sides.zip(decoration.open).filter(|(_, open)| *open);
            let open: Vec<&str> = open.map(|(side, _)| side).collect();
            format!("box {}", open.join(" ")).trim_end().into()
        }
        PageNodeKind::Link(LinkTarget::Id(id)) => format!("link #{id}"),
        PageNodeKind::Link(LinkTarget::Uri(uri)) => format!("link {uri}"),
        PageNodeKind::Leader(_) => "rule".into(),
        PageNodeKind::Image(_) => "image".into(),
        PageNodeKind::Viewport { clip, .. } => format!("viewport {clip}"),
        PageNodeKind::Column => return None,
        PageNodeKind::Late(_) => panic!("test: there are no late places"),
    })
}

pub(super) fn areas(page: &PageArea) -> Vec<Area> {
    let nodes = page.nodes.iter();
    let named = nodes.filter_map(|node| Some((name(node)?, node.rect)));
    named
        .map(|(name, [x, y, width, height])| (name, [x - EDGE, y - EDGE, width, height]))
        .collect()
}

/// What is on the first page; the body is `width` points wide.
fn painted(width: u32, content: &str) -> Vec<Area> {
    let job = Job::new();
    let pages = job.pages(&document((width, 400), content));
    // The marks for letters that Courier does not have are as wide as the others.
    let mut events = job.events.take();
    events.retain(|event| event.id.as_str() != "fonts.glyph-missing");
    assert!(events.is_empty(), "{events:?}");
    areas(&pages[0])
}

pub(super) fn area(name: &str, rect: [i32; 4]) -> Area {
    (name.into(), rect)
}

/// Text in the line whose top is `top`
pub(super) fn text(text: &str, left: i32, top: i32) -> Area {
    let width = 6_000 * text.chars().count() as i32;
    area(text, [left, top + 2_070, width, 7_860])
}

/// A grey image of this many pixels, without a resolution or with one in dots per metre
pub(super) fn png(width: u32, height: u32, per_metre: Option<u32>) -> String {
    let mut bytes = Vec::new();
    let mut encoder = oxiarc_png::Encoder::new(&mut bytes, width, height);
    encoder.set_color(oxiarc_png::ColorType::Grayscale);
    encoder.set_pixel_dims(per_metre.map(|density| oxiarc_png::PixelDimensions {
        xppu: density,
        yppu: density,
        unit: oxiarc_png::Unit::Meter,
    }));
    let mut writer = encoder.write_header().expect("test: a header");
    let data = vec![128; (width * height) as usize];
    writer.write_image_data(&data).expect("test: pixels");
    writer.finish().expect("test: an image");
    let encoded: String = bytes.iter().map(|byte| format!("%{byte:02X}")).collect();
    format!("data:image/png,{encoded}")
}

/// Edges at a line end are there only if they are retained (4.3.1, 7.8).
#[test]
fn borders_at_line_ends_follow_their_conditionality() {
    let inline = |attributes: &str| {
        format!(
            r#"<fo:block>x <fo:inline border="1pt solid black" padding="2pt" {attributes}>aaaa bb cccc</fo:inline></fo:block>"#
        )
    };
    // 2 characters, 3 of edge and 7 characters are 57 of 60. The box is 3 higher and
    // lower than its text.
    let box_area = |name, x, top, width| area(name, [x, top - 930, width, 13_860]);
    assert_eq!(
        painted(60, &inline("")),
        [
            text("x ", 0, 0),
            box_area("box right", 12_000, 0, 45_000),
            text("aaaa bb", 15_000, 0),
            box_area("box left", 0, 12_000, 27_000),
            text("cccc", 0, 12_000),
        ]
    );
    let retain = r#"border-start-width.conditionality="retain" border-end-width.conditionality="retain" padding-start.conditionality="retain" padding-end.conditionality="retain""#;
    assert_eq!(
        painted(60, &inline(retain)),
        [
            text("x ", 0, 0),
            box_area("box", 12_000, 0, 48_000),
            text("aaaa bb", 15_000, 0),
            box_area("box", 0, 12_000, 30_000),
            text("cccc", 3_000, 12_000),
        ]
    );
    // Padding alone moves the text, but shows no border.
    let padding = r#"padding-start.conditionality="retain""#;
    let found = painted(60, &inline(padding));
    assert_eq!(found[3], box_area("box left", 0, 12_000, 29_000));
    assert_eq!(found[4], text("cccc", 2_000, 12_000));
}

/// The outer box goes around the edges of the inner one, wherever both are broken.
#[test]
fn nested_borders_are_broken_separately() {
    let content = r##"<fo:block><fo:inline background-color="#ff0000">aa <fo:inline border="1pt solid black" border-start-width.conditionality="retain">bbb ccc</fo:inline> d</fo:inline></fo:block>"##;
    assert_eq!(
        painted(42, content),
        [
            area("box right left", [0, 2_070, 37_000, 7_860]),
            text("aa ", 0, 0),
            area("box right", [18_000, 1_070, 19_000, 9_860]),
            text("bbb", 19_000, 0),
            area("box right left", [0, 14_070, 32_000, 7_860]),
            area("box", [0, 13_070, 20_000, 9_860]),
            text("ccc", 1_000, 12_000),
            text(" d", 20_000, 12_000),
        ]
    );
    // The boxes are around the text in the tree as well.
    let pages = Job::new().pages(&document((42, 400), content));
    let ends: Vec<u32> = pages[0].nodes.iter().map(|node| node.end).collect();
    // Block, line, outer box, text, inner box, text; in the second line the inner box is
    // the first one
    assert_eq!(ends, [11, 6, 6, 4, 6, 6, 11, 11, 10, 10, 11]);
}

/// The places of the boxes on the first page and the sides that they miss
fn boxes(width: u32, content: &str) -> Vec<(String, i32, i32)> {
    let found = painted(width, content).into_iter();
    let boxes = found.filter(|(name, _)| name.starts_with("box"));
    boxes.map(|(name, rect)| (name, rect[0], rect[2])).collect()
}

/// Text from right to left begins at the right end of its line, and its objects do so.
#[test]
fn borders_from_right_to_left_are_mirrored() {
    let content = |attributes: &str| {
        format!(
            "<fo:block {attributes}>\u{5D0} <fo:inline border=\"1pt solid black\" border-start-width=\"4pt\">\u{5D1}\u{5D2} \u{5D3}\u{5D4}</fo:inline></fo:block>"
        )
    };
    let at = |name: &str, x, width| (name.to_owned(), x, width);
    // The line is 12 + 4 + 12 long, and the box has the 16 at its left end. The body
    // itself is still laid out from the left.
    for attributes in ["writing-mode=\"rl-tb\"", "direction=\"rtl\""] {
        assert_eq!(
            boxes(36, &content(attributes)),
            [at("box left", 0, 16_000), at("box right", 0, 13_000)],
            "{attributes}"
        );
    }
}

/// A box has its edges at its own ends, whatever text is in it or beside it.
#[test]
fn boxes_in_text_of_both_directions_are_whole() {
    let inline = |before: &str, inside: &str, after: &str| {
        let content = format!(
            r#"<fo:block>{before}<fo:inline border="1pt solid black" border-start-width="4pt">{inside}</fo:inline>{after}</fo:block>"#
        );
        painted(200, &content)
    };
    for (before, inside, after) in [
        ("x", "ab", "\u{5D0}\u{5D1}"),
        ("x", "\u{5D0}\u{5D1}", "y"),
        ("x", "a\u{5D0}", "y"),
        ("x", "\u{5D0}a", "\u{5D1}"),
    ] {
        let found = inline(before, inside, after);
        // 6, then 4 + 12 + 1, and the rest without a gap
        assert_eq!(
            found[1],
            area("box", [6_000, 1_070, 17_000, 9_860]),
            "{inside}"
        );
        assert_eq!(found[2].1[0], 10_000, "{inside}");
        let last = found.last().map(|(_, rect)| rect[0]);
        assert_eq!(last, Some(23_000), "{inside}");
    }
}

/// A box in text of the other direction is parted if its text is.
#[test]
fn boxes_are_parted_by_text_of_the_other_direction() {
    let content =
        "<fo:block>a<fo:inline border=\"1pt solid black\">b\u{5D0}</fo:inline>\u{5D1}c</fo:block>";
    // On the page: a, 1 + b, then the second letter, then the first one + 1, then c. The
    // object is in text from the left, so its end is the right end of its last part.
    assert_eq!(
        boxes(100, content),
        [
            ("box right".to_owned(), 6_000, 7_000),
            ("box left".to_owned(), 19_000, 7_000)
        ]
    );
}

#[test]
fn an_empty_inline_shows_its_border() {
    let content =
        r#"<fo:block>a<fo:inline border="1pt solid black" padding-start="3pt"/>b</fo:block>"#;
    assert_eq!(
        painted(60, content),
        [
            text("a", 0, 0),
            area("box", [6_000, 1_070, 5_000, 9_860]),
            text("b", 11_000, 0),
        ]
    );
    let content = r#"<fo:block><fo:inline border="1pt solid black"/></fo:block>"#;
    assert_eq!(
        painted(60, content),
        [area("box", [0, 1_070, 2_000, 9_860])]
    );
}

/// Every line has one rectangle for a link, whatever is in it.
#[test]
fn links_have_one_rectangle_in_each_line() {
    let content = r#"<fo:block id="t">a <fo:basic-link internal-destination="t">bb <fo:inline font-weight="bold">cc dd</fo:inline> ee</fo:basic-link> <fo:basic-link external-destination="url('x:y')">f</fo:basic-link></fo:block>"#;
    let found = painted(48, content);
    let links = found.iter().filter(|(name, _)| name.starts_with("link"));
    let links: Vec<_> = links.cloned().collect();
    assert_eq!(
        links,
        [
            area("link #t", [12_000, 2_070, 30_000, 7_860]),
            area("link #t", [0, 14_070, 30_000, 7_860]),
            area("link x:y", [36_000, 14_070, 6_000, 7_860]),
        ]
    );
}

/// A link around a picture is as high as the picture.
#[test]
fn links_enclose_images() {
    let content = format!(
        r#"<fo:block id="t"><fo:basic-link internal-destination="t"><fo:external-graphic src="{}"/></fo:basic-link></fo:block>"#,
        png(30, 20, None)
    );
    // The descender of the link is below the image.
    assert_eq!(
        painted(100, &content),
        [
            area("link #t", [0, 2_070, 30_000, 21_570]),
            area("image", [0, 2_070, 30_000, 20_000]),
        ]
    );
}

/// 7.14.3. `super` is a third of the font size of the parent and `sub` a fifth.
#[test]
fn shifts_add_up() {
    let content = r#"<fo:block>a<fo:inline baseline-shift="super">b<fo:inline font-size="5pt" baseline-shift="sub">c</fo:inline></fo:inline><fo:inline baseline-shift="-4pt">d</fo:inline><fo:inline baseline-shift="50%">e</fo:inline></fo:block>"#;
    let job = Job::new();
    let pages = job.pages(&document((100, 400), content));
    let baseline = pages[0].nodes.iter().find_map(|node| match node.kind {
        PageNodeKind::Line { baseline } => Some(baseline),
        _ => None,
    });
    let baseline = baseline.expect("test: a line");
    let shifts = pages[0].nodes.iter().filter_map(|node| match &node.kind {
        PageNodeKind::Text(run) => Some(baseline - run.baseline),
        _ => None,
    });
    // 50% of the line height of 12pt
    let shifts: Vec<i32> = shifts.collect();
    assert_eq!(shifts, [0, 3_333, 1_333, -4_000, 6_000]);
    // e reaches 6.29 + 6 above, d 1.57 + 4 below, and the leading is 4.14.
    let line = pages[0]
        .nodes
        .iter()
        .find(|node| name(node).is_none() && node.end > 2);
    assert_eq!(line.map(|node| node.rect[3]), Some(22_000));
    assert_eq!(baseline, EDGE + 2_070 + 12_290);
}

/// 7.16.5: the shifts do not count for the height of the line, but larger text does.
#[test]
fn shifts_can_be_disregarded() {
    let lines_of = |attributes: &str| {
        let content = format!(
            r#"<fo:block line-height-shift-adjustment="disregard-shifts">a<fo:inline {attributes}>b</fo:inline></fo:block>"#
        );
        let pages = Job::new().pages(&document((100, 400), &content));
        let heights = pages[0].nodes.iter().filter_map(|node| match node.kind {
            PageNodeKind::Line { baseline } => Some((node.rect[3], baseline - EDGE)),
            _ => None,
        });
        heights.collect::<Vec<_>>()
    };
    assert_eq!(lines_of(r#"baseline-shift="super""#), [(12_000, 8_360)]);
    // 12.58 + 3.14 + 4.14, and 2.07 + 12.58
    let large = r#"baseline-shift="super" font-size="20pt" line-height="12pt""#;
    assert_eq!(lines_of(large), [(19_860, 14_650)]);
}

/// The end of a line shows how wide a leader is.
#[test]
fn leaders_take_what_a_justified_line_has_left() {
    let ends = |align: &str, length: &str| {
        let content = format!(
            r#"<fo:block text-align-last="{align}">a<fo:leader leader-pattern="rule" {length}/>b</fo:block>"#
        );
        let found = painted(100, &content);
        assert_eq!(found[1].0, "rule");
        // The rule is 1pt thick and stands on the baseline.
        assert_eq!([found[1].1[1], found[1].1[3]], [7_360, 1_000]);
        assert_eq!(found[2].1[0], found[1].1[0] + found[1].1[2]);
        (found[1].1[0], found[1].1[2])
    };
    // 7.22.4: 12pt, at most as long as the line
    assert_eq!(ends("start", ""), (6_000, 12_000));
    assert_eq!(ends("justify", ""), (6_000, 88_000));
    let maximum = r#"leader-length.maximum="50pt""#;
    assert_eq!(ends("justify", maximum), (6_000, 50_000));
    let fixed = r#"leader-length="30pt""#;
    assert_eq!(ends("justify", fixed), (6_000, 30_000));
    // (100 - 42) / 2
    assert_eq!(ends("center", fixed), (35_000, 30_000));
}

/// The left ends of the patterns between `a`, 6pt wide, and what follows
fn patterns(attributes: &str, content: &str) -> Vec<(String, i32)> {
    let content = format!(
        r#"<fo:block>a<fo:leader leader-length="60pt" {attributes}>{content}</fo:leader>b</fo:block>"#
    );
    let mut found = painted(100, &content);
    assert_eq!(found.pop(), Some(text("b", 66_000, 0)));
    assert_eq!(found.remove(0), text("a", 0, 0));
    found
        .into_iter()
        .map(|(name, rect)| (name, rect[0]))
        .collect()
}

/// The places of single dots
fn dots(attributes: &str) -> Vec<i32> {
    let content = format!(
        r#"<fo:block>a<fo:leader leader-length="60pt" leader-pattern="dots" {attributes}/>b</fo:block>"#
    );
    let job = Job::new();
    let pages = job.pages(&document((100, 400), &content));
    let runs = pages[0].nodes.iter().filter_map(|node| match &node.kind {
        PageNodeKind::Text(run) => Some((node.rect[0] - EDGE, run)),
        _ => None,
    });
    let dots = runs.flat_map(|(x, run)| {
        let glyphs = run.line.positions().filter(|g| g.cluster_text == ".");
        glyphs.map(|g| x + g.x.millipoints()).collect::<Vec<_>>()
    });
    dots.collect()
}

#[test]
fn dots_are_as_far_apart_as_the_pattern_is_wide() {
    let every = |first: i32, step: i32, count: i32| -> Vec<i32> {
        (0..count).map(|n| first + n * step).collect()
    };
    // 60 / 6, from the end of the letter before
    assert_eq!(dots(""), every(6_000, 6_000, 10));
    assert_eq!(
        dots(r#"leader-pattern-width="use-font-metrics""#),
        every(6_000, 6_000, 10)
    );
    // The last one needs only its own width: 5 * 10 + 6.
    assert_eq!(
        dots(r#"leader-pattern-width="10pt""#),
        every(6_000, 10_000, 6)
    );
    // Dots do not overlap, and zero does not say anything.
    for width in ["0pt", "2pt", "-3pt"] {
        let attribute = format!(r#"leader-pattern-width="{width}""#);
        assert_eq!(dots(&attribute), every(6_000, 6_000, 10), "{width}");
    }
}

/// 7.22.2: in step with the leaders of other lines
#[test]
fn leaders_are_aligned() {
    let aligned = |to: &str| {
        let attributes = format!(r#"leader-pattern-width="7pt" leader-alignment="{to}""#);
        let found = dots(&attributes);
        assert!(found.windows(2).all(|pair| pair[1] - pair[0] == 7_000));
        (found[0], found.len())
    };
    // 6 + 7 * 7 + 6 are 61 of 66, and so is one more dot too many.
    assert_eq!(aligned("none"), (6_000, 8));
    // 7, 14, ... 56 from the start of the column
    assert_eq!(aligned("reference-area"), (7_000, 8));
    // The column is 10pt from the edge of the page: 21, 28, ... 70 there
    assert_eq!(aligned("page"), (11_000, 8));
}

/// 7.22.1: the content is repeated, and left out if it is wider than the leader.
#[test]
fn leaders_repeat_their_content() {
    let at = |places: &[i32], text: &str| -> Vec<(String, i32)> {
        places.iter().map(|x| (text.to_owned(), *x)).collect()
    };
    let content = r#"leader-pattern="use-content""#;
    assert_eq!(
        patterns(content, "xyz"),
        at(&[6_000, 24_000, 42_000], "xyz")
    );
    let wide = format!(r#"{content} leader-pattern-width="25pt""#);
    assert_eq!(patterns(&wide, "xyz"), at(&[6_000, 31_000], "xyz"));
    assert_eq!(patterns(content, "xxxxxxxxxxx"), []);
    assert_eq!(patterns(content, ""), []);
    assert_eq!(patterns(content, "  "), []);
    // Boxes in it are repeated as well, and no other pattern shows it.
    let boxed = patterns(
        content,
        r#"<fo:inline padding="2pt" background-color="red">x</fo:inline>"#,
    );
    assert_eq!(boxed.len(), 12);
    assert_eq!(
        boxed[2..4],
        [
            ("box right left".to_owned(), 16_000),
            ("x".to_owned(), 18_000)
        ]
    );
    assert_eq!(patterns(r#"leader-pattern="space""#, "x"), []);
}

/// The content of a leader stands inside of a line, so that the space of `. ` is a part of
/// the pattern.
#[test]
fn spaces_are_a_part_of_the_pattern() {
    let content = r#"leader-pattern="use-content""#;
    let every = |text: &str| -> Vec<(String, i32)> {
        let places = (0..5).map(|n| 6_000 + 12_000 * n);
        places.map(|x| (text.to_owned(), x)).collect()
    };
    assert_eq!(patterns(content, ". "), every(". "));
    assert_eq!(patterns(content, " ."), every(" ."));
    assert_eq!(patterns(content, "\n  .\n").len(), 3);
}

/// What a leader repeats needs its height as well.
#[test]
fn lines_are_as_high_as_what_leaders_repeat() {
    let height = |content: &str, attributes: &str| {
        let content = format!(
            r#"<fo:block>a<fo:leader leader-pattern="use-content" leader-length="30pt" {attributes}>{content}</fo:leader></fo:block>"#
        );
        let pages = Job::new().pages(&document((100, 400), &content));
        let mut lines = pages[0].nodes.iter().filter_map(|node| match node.kind {
            PageNodeKind::Line { baseline } => Some((node.rect[3], baseline - EDGE)),
            _ => None,
        });
        lines.next().expect("test: a line")
    };
    assert_eq!(height("x", ""), (12_000, 8_360));
    // 2.07 + 12.58 above the baseline and 3.14 + 2.07 below it
    let large = r#"<fo:inline font-size="20pt" line-height="12pt">x</fo:inline>"#;
    assert_eq!(height(large, ""), (19_860, 14_650));
    // The leader is 3 higher, and what it repeats with it. The text of the block still
    // has 1.57 below.
    assert_eq!(
        height(large, r#"baseline-shift="3pt""#),
        (4_140 + 15_580 + 1_570, 2_070 + 15_580)
    );
    let image = format!(r#"<fo:external-graphic src="{}"/>"#, png(10, 20, None));
    assert_eq!(height(&image, ""), (4_140 + 20_000 + 1_570, 22_070));
}

/// 7.22.4: any length from the minimum to the maximum will do, in ragged lines as well.
#[test]
fn leaders_become_shorter_before_a_line_is_broken() {
    for attributes in ["", r#"text-align-last="justify""#, r#"text-align="end""#] {
        let content = format!(
            r#"<fo:block {attributes}>ab <fo:leader leader-pattern="rule" leader-length.minimum="20pt" leader-length.optimum="100%"/> 12</fo:block>"#
        );
        // 100 - 3 - 3 characters of 6
        let expected = [
            text("ab ", 0, 0),
            area("rule", [18_000, 7_360, 64_000, 1_000]),
            text(" 12", 82_000, 0),
        ];
        assert_eq!(painted(100, &content), expected, "{attributes}");
    }
    // It is not shorter than it has to be, and not shorter than its minimum.
    let content = |width: u32| {
        let content = r#"<fo:block>ab<fo:leader leader-pattern="rule" leader-length.minimum="20pt" leader-length.optimum="40pt"/>cd</fo:block>"#;
        painted(width, content)
    };
    assert_eq!(content(70)[1].1[2], 40_000);
    assert_eq!(content(50)[1].1[2], 26_000);
    // 12 + 20 + 12 do not fit into 43.
    assert_eq!(content(43)[2], text("cd", 0, 12_000));
}

/// Percentages of both properties refer to the block around the leader.
#[test]
fn percentages_of_leaders_refer_to_their_block() {
    let content = r#"<fo:block start-indent="50pt"><fo:leader leader-pattern="use-content" leader-pattern-width="40%" leader-length="100%">x</fo:leader></fo:block>"#;
    let expected = [50_000, 70_000, 90_000].map(|x| text("x", x, 0));
    assert_eq!(painted(100, content), expected);
}

/// 6.6.9 forbids it, and the patterns of both would multiply.
#[test]
fn leaders_in_leaders_are_left_out() {
    let content = r#"<fo:block>a<fo:leader leader-pattern="use-content" leader-length="18pt">x<fo:leader leader-length="6pt" leader-pattern="use-content">y</fo:leader></fo:leader></fo:block>"#;
    let job = Job::new();
    let pages = job.pages(&document((100, 400), content));
    let expected = [0, 6_000, 12_000, 18_000].map(|x| text(if x == 0 { "a" } else { "x" }, x, 0));
    assert_eq!(areas(&pages[0]), expected);
    let events: Vec<_> = job.events.take().iter().map(|e| e.id.to_string()).collect();
    assert_eq!(events, ["fo.unsupported-element"]);
}

/// A link around blocks has every line in them, but not what follows it.
#[test]
fn links_around_blocks_have_all_their_lines() {
    let content = r#"<fo:block id="t">a<fo:basic-link internal-destination="t">b<fo:block id="u">c<fo:block start-indent="20pt">d <fo:basic-link internal-destination="u">e</fo:basic-link></fo:block></fo:block>f</fo:basic-link></fo:block><fo:block>g</fo:block>"#;
    let found = painted(100, content);
    let links = found.iter().filter(|(name, _)| name.starts_with("link"));
    let links: Vec<_> = links.cloned().collect();
    assert_eq!(
        links,
        [
            area("link #t", [6_000, 2_070, 6_000, 7_860]),
            area("link #t", [0, 14_070, 6_000, 7_860]),
            area("link #t", [20_000, 26_070, 18_000, 7_860]),
            // The inner one is painted later, so it is above the other.
            area("link #u", [32_000, 26_070, 6_000, 7_860]),
            area("link #t", [0, 38_070, 6_000, 7_860]),
        ]
    );
}

/// A graphic stands on the baseline and makes room for itself.
#[test]
fn images_stand_in_lines() {
    let content = format!(
        r#"<fo:block>a<fo:external-graphic src="{}"/>b</fo:block>"#,
        png(30, 20, None)
    );
    // The baseline is 2.07 + 20 below the top, and the text 6.29 above it.
    assert_eq!(
        painted(100, &content),
        [
            area("a", [0, 15_780, 6_000, 7_860]),
            area("image", [6_000, 2_070, 30_000, 20_000]),
            area("b", [36_000, 15_780, 6_000, 7_860]),
        ]
    );
    // 144 dots per inch are 5669.3 per metre.
    let content = format!(
        r#"<fo:block><fo:external-graphic src="{}" border="1pt solid black" padding="1pt" padding-after="4pt"/></fo:block>"#,
        png(60, 40, Some(5_669))
    );
    let found = painted(100, &content);
    assert_eq!(found[0].0, "box");
    assert_eq!(found[1].0, "image");
    let near = |[a, b]: [i32; 2]| (a - b).abs() <= 3;
    let (outer, image) = (found[0].1, found[1].1);
    // 30 + 4 wide, 20 + 7 high, and 5 of that below the image
    assert!(
        [[outer[2], 34_000], [outer[3], 27_000]]
            .into_iter()
            .all(near),
        "{outer:?}"
    );
    assert!(
        [[image[2], 30_000], [image[3], 20_000]]
            .into_iter()
            .all(near),
        "{image:?}"
    );
    assert_eq!([image[0], image[1]], [outer[0] + 2_000, outer[1] + 2_000]);
}

/// 7.14.1, 7.14.2: the middle of the image is half an x-height above the baseline.
#[test]
fn images_are_aligned_with_baselines() {
    let bottom = |attributes: &str| {
        let content = format!(
            r#"<fo:block>a<fo:external-graphic src="{}" {attributes}/></fo:block>"#,
            png(30, 20, None)
        );
        let found = painted(100, &content);
        let baseline = found[0].1[1] + 6_290;
        baseline - (found[1].1[1] + found[1].1[3])
    };
    assert_eq!(bottom(""), 0);
    // Courier: the letter x is 4.26 high.
    assert_eq!(bottom(r#"alignment-baseline="middle""#), 2_130 - 10_000);
    assert_eq!(bottom(r#"vertical-align="middle""#), 2_130 - 10_000);
    assert_eq!(bottom(r#"alignment-baseline="central""#), 2_360 - 10_000);
    assert_eq!(
        bottom(r#"alignment-baseline="text-before-edge""#),
        6_290 - 20_000
    );
    assert_eq!(bottom(r#"alignment-baseline="text-after-edge""#), -1_570);
    // 25% of 20pt above its lower edge
    assert_eq!(bottom(r#"alignment-adjust="25%""#), -5_000);
    assert_eq!(bottom(r#"alignment-adjust="before-edge""#), -20_000);
    assert_eq!(bottom(r#"baseline-shift="3pt""#), 3_000);
}

/// 7.14.1: the edges of a line are those of everything in it that is not aligned with an
/// edge itself. Courier 20pt has an ascender of 12.58pt and a descender of 3.14pt.
#[test]
fn objects_are_aligned_with_the_edges_of_their_line() {
    let content = r#"<fo:block><fo:inline font-size="20pt">T</fo:inline><fo:inline vertical-align="top">a</fo:inline><fo:inline vertical-align="bottom">b</fo:inline></fo:block><fo:block>c<fo:inline alignment-baseline="before-edge">d</fo:inline></fo:block>"#;
    let height = 2_070 + 15_720 + 2_070;
    assert_eq!(
        painted(100, content),
        [
            area("T", [0, 2_070, 12_000, 15_720]),
            area("a", [12_000, 2_070, 6_000, 7_860]),
            // 2.07 + 15.72 - 7.86
            area("b", [18_000, 9_930, 6_000, 7_860]),
            // The large letter is not in this line.
            text("c", 0, height),
            text("d", 6_000, height),
        ]
    );
    // What is inside of such an object goes with it: its background, what is raised in it,
    // and a leader.
    let content = r#"<fo:block><fo:inline font-size="20pt">T</fo:inline><fo:inline vertical-align="top" background-color="red">a<fo:inline baseline-shift="-2pt">b</fo:inline></fo:inline></fo:block>"#;
    assert_eq!(
        painted(100, content)[1..],
        [
            area("box right left", [12_000, 2_070, 12_000, 7_860]),
            area("a", [12_000, 2_070, 6_000, 7_860]),
            area("b", [18_000, 4_070, 6_000, 7_860]),
        ]
    );
    // A picture that is higher than the line reaches below it, and the line has room for it.
    let picture = png(30, 20, None);
    let content = format!(
        r#"<fo:block>a<fo:external-graphic src="{picture}" vertical-align="top"/></fo:block><fo:block>b</fo:block>"#
    );
    assert_eq!(
        painted(100, &content),
        [
            text("a", 0, 0),
            area("image", [6_000, 2_070, 30_000, 20_000]),
            text("b", 0, 2_070 + 20_000 + 2_070),
        ]
    );
}

/// With this strategy the half-leading belongs to the objects (4.5): 10pt text in 12pt
/// reaches from 8.36 above its baseline to 3.64 below it, and 20pt text from 10.72 to 1.28.
#[test]
fn edges_of_lines_can_have_the_half_leading() {
    let content = r#"<fo:block line-stacking-strategy="line-height"><fo:inline font-size="20pt">T</fo:inline><fo:inline vertical-align="top">a</fo:inline><fo:inline vertical-align="bottom">b</fo:inline></fo:block><fo:block>c</fo:block>"#;
    assert_eq!(
        painted(100, content),
        [
            // The baseline is at 10.72.
            area("T", [0, 10_720 - 12_580, 12_000, 15_720]),
            text("a", 12_000, 0),
            text("b", 18_000, 10_720 - 8_360),
            text("c", 0, 10_720 + 3_640),
        ]
    );
}

/// What is outside of the viewport is not painted if `overflow` says so.
#[test]
fn large_images_are_clipped() {
    let graphic = |overflow: &str| {
        let content = format!(
            r#"<fo:block><fo:external-graphic src="{}" width="20pt" height="10pt" overflow="{overflow}" text-align="center"/></fo:block>"#,
            png(30, 20, None)
        );
        let job = Job::new();
        let pages = job.pages(&document((100, 400), &content));
        let events: Vec<_> = job.events.take().iter().map(|e| e.id.to_string()).collect();
        (areas(&pages[0]), events)
    };
    let top = 2_070;
    let image = area("image", [-5_000, top, 30_000, 20_000]);
    let viewport = area("viewport true", [0, top, 20_000, 10_000]);
    let none: Vec<String> = Vec::new();
    assert_eq!(graphic("visible"), (vec![image.clone()], none.clone()));
    let clipped = vec![viewport, image];
    assert_eq!(graphic("hidden"), (clipped.clone(), none));
    let event = vec!["layout.content-overflow".to_owned()];
    assert_eq!(graphic("error-if-overflow"), (clipped, event.clone()));
    // The document has not said what to do, so it is told that lines can be covered.
    assert_eq!(graphic("auto"), (graphic("visible").0, event));
}

/// 7.21.1: `clip` moves the sides of the window inwards, unless `overflow` is `visible`.
#[test]
fn images_have_a_window() {
    let graphic = |properties: &str| {
        let content = format!(
            r#"<fo:block><fo:external-graphic src="{}" clip="rect(1pt 2pt 3pt 4pt)" {properties}/></fo:block>"#,
            png(30, 20, None)
        );
        let job = Job::new();
        let pages = job.pages(&document((100, 400), &content));
        assert!(job.events.take().is_empty());
        areas(&pages[0])
    };
    let visible = graphic("");
    let [(_, [x, top, width, height])] = visible[..] else {
        panic!("test: only an image in {visible:?}");
    };
    assert_eq!([x, width, height], [0, 30_000, 20_000]);
    let window = [4_000, top + 1_000, 24_000, 16_000];
    let expected = vec![area("viewport true", window), visible[0].clone()];
    assert_eq!(graphic(r#"overflow="hidden""#), expected);
}

/// A graphic that cannot be shown is reported and keeps the room that is given for it.
#[test]
fn graphics_that_cannot_be_shown_keep_their_room() {
    for (object, id, place) in [
        (
            r#"<fo:external-graphic src="x.png" width="20pt"/>"#,
            "resources.not-found",
            26_000,
        ),
        (
            r#"<fo:external-graphic src="x.png"/>"#,
            "resources.not-found",
            6_000,
        ),
        (
            r#"<fo:instream-foreign-object width="30pt"><math xmlns="http://www.w3.org/1998/Math/MathML"/></fo:instream-foreign-object>"#,
            "fo.unsupported-element",
            36_000,
        ),
    ] {
        let job = Job::new();
        let pages = job.pages(&document(
            (100, 400),
            &format!("<fo:block>a{object}b</fo:block>"),
        ));
        let ids: Vec<_> = job.events.take().iter().map(|e| e.id.to_string()).collect();
        assert_eq!(ids, [id], "{object}");
        // Without any room there is one text.
        let expected = if place == 6_000 {
            vec![text("ab", 0, 0)]
        } else {
            vec![text("a", 0, 0), text("b", place, 0)]
        };
        assert_eq!(areas(&pages[0]), expected, "{object}");
    }
}

/// 40 and 8 pixels are 30pt and 6pt, and with `content-width` the image keeps its shape.
#[test]
fn svg_images_have_their_own_size() {
    for (attributes, size) in [
        ("", [30_000, 6_000]),
        (r#"content-width="60pt""#, [60_000, 12_000]),
        (r#"content-height="50%""#, [15_000, 3_000]),
        (
            r#"content-width="10pt" content-height="10pt" scaling="non-uniform""#,
            [10_000, 10_000],
        ),
    ] {
        let job = Job::new();
        let object = format!(
            r#"<fo:instream-foreign-object {attributes}><svg xmlns="http://www.w3.org/2000/svg" width="40" height="8"/></fo:instream-foreign-object>"#
        );
        let pages = job.pages(&document(
            (100, 400),
            &format!("<fo:block>{object}</fo:block>"),
        ));
        let images = pages[0].nodes.iter().filter_map(|node| match node.kind {
            PageNodeKind::Image(_) => Some([node.rect[2], node.rect[3]]),
            _ => None,
        });
        assert_eq!(images.collect::<Vec<_>>(), [size], "{attributes}");
        assert!(job.events.take().is_empty(), "{attributes}");
    }
}

/// The room for three digits is not in the line any more.
#[test]
fn page_numbers_take_the_place_of_reserved_text() {
    let content = |align: &str| {
        format!(
            r##"<fo:block text-align="{align}" text-align-last="{align}">p <fo:page-number color="#ff0000"/> q r</fo:block>"##
        )
    };
    let places = |align: &str| {
        let found = painted(100, &content(align)).into_iter();
        found
            .map(|(text, rect)| (text, rect[0], rect[2]))
            .collect::<Vec<_>>()
    };
    let expected = |shift: i32| {
        [
            ("p ", 0, 12_000),
            ("1", 12_000, 6_000),
            (" q r", 18_000, 24_000),
        ]
        .map(|(text, x, width)| (text.to_owned(), x + shift, width))
    };
    assert_eq!(places("start"), expected(0));
    assert_eq!(places("end"), expected(58_000));
    assert_eq!(places("center"), expected(29_000));
    // Three spaces share 58pt, with rounded sums.
    let justified = places("justify");
    let last = justified.last().map(|(_, x, width)| x + width);
    assert_eq!(last, Some(100_000));
    let number = (19_333 + 12_000 - 1..=19_333 + 12_000 + 1).contains(&justified[1].1);
    assert!(number, "{justified:?}");
}

#[test]
fn page_numbers_count_the_pages() {
    let block = r#"<fo:block break-before="page"><fo:page-number/></fo:block>"#;
    let tree = document((100, 50), &block.repeat(12));
    let pages = Job::new().pages(&tree);
    let numbers: Vec<String> = pages
        .iter()
        .map(|page| lines(page)[0].text.clone())
        .collect();
    let expected: Vec<String> = (1..=12).map(|number| number.to_string()).collect();
    assert_eq!(numbers, expected);
}

/// 6.6.3: a character is an inline object of its own.
#[test]
fn characters_have_borders() {
    let content =
        r#"<fo:block>a<fo:character character="b" border="1pt solid black"/>c</fo:block>"#;
    assert_eq!(
        painted(60, content),
        [
            text("a", 0, 0),
            area("box", [6_000, 1_070, 8_000, 9_860]),
            text("b", 7_000, 0),
            text("c", 14_000, 0),
        ]
    );
}

/// Small letters are capitals of 80% of the size, as Courier has none of its own.
#[test]
fn small_capitals_are_made_of_capitals() {
    let content = r#"<fo:block font-variant="small-caps">Ab c</fo:block>"#;
    let found = painted(60, content);
    let places: Vec<_> = found
        .iter()
        .map(|(text, rect)| (&**text, rect[0], rect[2]))
        .collect();
    assert_eq!(
        places,
        [
            ("A", 0, 6_000),
            ("B", 6_000, 4_800),
            (" ", 10_800, 6_000),
            ("C", 16_800, 4_800)
        ]
    );
}

/// Checks the lines of a page `width` points wide: nothing overlaps, and justified lines
/// with room in them reach their ends. The last one is not justified if the text `ends`
/// there. Returns how many lines were justified.
pub(super) fn check_lines(nodes: &[PageNode], (width, ends): (i32, bool), source: &str) -> usize {
    let tops = nodes.iter().enumerate();
    let tops = tops.filter(|(_, node)| matches!(node.kind, PageNodeKind::Line { .. }));
    let tops: Vec<usize> = tops.map(|(number, _)| number).collect();
    let mut justified = 0;
    let has_leader = source.contains("use-content") || source.contains("dots");
    for (count, &number) in tops.iter().enumerate() {
        let inside = &nodes[number + 1..nodes[number].end as usize];
        let is_leaf = |node: &&PageNode| {
            let kind = &node.kind;
            let is_box = matches!(kind, PageNodeKind::InlineBox(_) | PageNodeKind::Link(_));
            !is_box && node.rect[2] > 0
        };
        let mut leaves: Vec<&PageNode> = inside.iter().filter(is_leaf).collect();
        leaves.sort_by_key(|node| node.rect[0]);
        for pair in leaves.windows(2) {
            let end = pair[0].rect[0] + pair[0].rect[2];
            assert!(pair[1].rect[0] >= end - 2, "{pair:?} in {source}");
        }
        // A space that is not at an end of the line can be wider. The room of a leader is
        // not seen where no pattern fits.
        let text: String = leaves.iter().filter_map(|node| name(node)).collect();
        let is_last = ends && count + 1 == tops.len();
        if is_last || has_leader || !text.trim().contains(' ') {
            continue;
        }
        // The graphics have a padding that nothing shows.
        let ends = inside.iter().map(|node| {
            let padding = i32::from(matches!(node.kind, PageNodeKind::Image(_))) * 1_000;
            node.rect[0] + node.rect[2] + padding
        });
        let right = ends.max();
        let right = right.unwrap_or_default() - EDGE;
        assert!(
            (right - width * 1_000).abs() <= 50,
            "{right}: {text:?} in {source}"
        );
        justified += 1;
    }
    justified
}

/// How often each letter and object of the source is on the pages
pub(super) fn check_content(pages: &[PageArea], source: &str) {
    // What leaders repeat has letters of its own.
    let count = |c: char, text: &str| text.chars().filter(|&other| other == c).count();
    let nodes = || pages.iter().flat_map(|page| &page.nodes);
    let shown: String = nodes()
        .filter(|node| matches!(node.kind, PageNodeKind::Text(_)))
        .filter_map(name)
        .collect();
    let mut text = String::new();
    let mut in_tag = false;
    for c in source.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => text.push(c),
            _ => {}
        }
    }
    for c in ['a', 'b', 'c', 'd', 'e', '\u{5D0}', '\u{5D1}', '\u{5D2}'] {
        assert_eq!(count(c, &shown), count(c, &text), "{c:?}: {source}");
    }
    assert_eq!(count('q', &shown), source.matches("character='q'").count());
    // Each page has its own number.
    let numbers = pages.iter().map(|page| {
        let is_number = |text: &String| **text == *page.label;
        page.nodes.iter().filter_map(name).filter(is_number).count()
    });
    let expected = source.matches("page-number").count();
    assert_eq!(numbers.sum::<usize>(), expected, "{source}");
    let digits = |c: &char| c.is_ascii_digit();
    let labels = pages
        .iter()
        .flat_map(|page| page.nodes.iter().filter_map(name));
    let labels = labels.filter(|text| text.chars().any(|c| digits(&c)));
    let labels = labels.filter(|text| text.chars().all(|c| digits(&c)));
    assert_eq!(labels.count(), expected, "{source}");
    let images = nodes().filter(|node| matches!(node.kind, PageNodeKind::Image(_)));
    assert_eq!(images.count(), source.matches("graphic").count());
    let rules = nodes().filter(|node| matches!(node.kind, PageNodeKind::Leader(_)));
    assert_eq!(rules.count(), source.matches("'rule'").count());
}

/// A block with any mixture of inline objects, up to `most` tags and texts. Two of five
/// numbers give leaders with patterns, too, which do not show how long they are.
pub(super) fn random_objects(rng: &mut Rng, number: usize, most: u64) -> String {
    let image = png(9, 7, None);
    let graphic = format!(r#"<fo:external-graphic src="{image}" padding="1pt"/>"#);
    let kinds = [
        "ab ",
        "cde",
        " ",
        "\u{5D0}\u{5D1} ",
        "\u{5D2}",
        "&#xAD;",
        "<fo:page-number/>",
        "<fo:leader leader-pattern='dots' leader-length.maximum='20pt'/>",
        "<fo:leader leader-pattern='rule' leader-length='7pt' border='1pt solid black'/>",
        "<fo:leader leader-pattern='use-content'>x<fo:inline border='1pt solid red'>y</fo:inline></fo:leader>",
        "<fo:inline border='1pt solid black'/>",
        "<fo:character character='q' background-color='red'/>",
        &graphic,
    ];
    let opens = [
        "<fo:inline border='1pt solid black'>",
        "<fo:inline background-color='red' padding='1pt' padding-start.conditionality='retain'>",
        "<fo:inline font-size='7pt' baseline-shift='super'>",
        "<fo:basic-link internal-destination='t'>",
        "<fo:bidi-override unicode-bidi='embed' direction='rtl'>",
    ];
    // Only lines without elastic leaders show how long they are.
    let rigid: Vec<&str> = kinds
        .into_iter()
        .filter(|kind| !kind.contains("dots") && !kind.contains("use-content"))
        .collect();
    let (kinds, direction) = match number % 5 {
        0 | 1 => (&kinds[..], "ltr"),
        2 => (&rigid[..], "rtl"),
        _ => (&rigid[..], "ltr"),
    };
    let mut content = String::new();
    let mut open: Vec<&str> = Vec::new();
    for _ in 0..rng.below(most) {
        match rng.below(6) {
            0 => {
                let start = opens[rng.below(opens.len() as u64) as usize];
                content.push_str(start);
                open.push(start);
            }
            1 => {
                if let Some(start) = open.pop() {
                    let name = start.split(' ').next().unwrap_or_default();
                    content.push_str(&format!("</{}>", &name[1..]));
                }
            }
            _ => content.push_str(kinds[rng.below(kinds.len() as u64) as usize]),
        }
    }
    while let Some(start) = open.pop() {
        let name = start.split(' ').next().unwrap_or_default();
        content.push_str(&format!("</{}>", &name[1..]));
    }
    format!(
        r#"<fo:block text-align="justify" direction="{direction}" orphans="1" widows="1">{content}</fo:block>"#
    )
}

/// Checks that areas are in those around them. Returns how many have others inside.
pub(super) fn check_boxes(nodes: &[PageNode], block: &str) -> usize {
    let mut boxes = 0;
    for (number, node) in nodes.iter().enumerate() {
        let [x, _, width, height] = node.rect;
        assert!(width >= 0 && height >= 0, "{block}");
        let is_box = matches!(
            node.kind,
            PageNodeKind::InlineBox(_) | PageNodeKind::Link(_)
        );
        if !is_box {
            continue;
        }
        boxes += 1;
        for inner in &nodes[number + 1..node.end as usize] {
            let ends = (inner.rect[0], inner.rect[0] + inner.rect[2]);
            // Every place is rounded once.
            assert!(
                ends.0 >= x - 2 && ends.1 <= x + width + 2,
                "{:?} in {:?}: {block}",
                name(inner),
                name(node)
            );
        }
    }
    boxes
}

/// Any mixture of inline objects: nothing is lost, areas are in those around them, and
/// justified lines reach their ends.
#[test]
fn random_inline_objects() {
    let mut rng = Rng(7);
    let (mut boxes, mut justified) = (0, 0);
    for number in 0..500 {
        let block = random_objects(&mut rng, number, 40);
        let pages = Job::new().pages(&document((90, 2_000), &block));
        assert_eq!(pages.len(), 1);
        check_content(&pages, &block);
        justified += check_lines(&pages[0].nodes, (90, true), &block);
        boxes += check_boxes(&pages[0].nodes, &block);
    }
    assert!(boxes > 1_000 && justified > 200, "{boxes} {justified}");
}

/// A few bytes can ask for any number of patterns.
#[test]
fn patterns_count_against_the_limit_of_areas() {
    let content = r#"<fo:block font-size="1pt"><fo:leader leader-pattern="use-content" leader-length="100000pt">x</fo:leader></fo:block>"#;
    let tree = document((100, 400), content);
    let limits = Limits::default().with_max_areas(Some(5_000));
    let stopped = Job::limited(limits).run(&tree);
    let reason = StopReason::LimitExceeded {
        resource: Resource::Areas,
        maximum: 5_000,
    };
    assert_eq!(
        stopped.err().map(|error| error.to_string()),
        Some(FopError::from(reason).to_string())
    );
}

/// Steps for a document with this many objects in one paragraph
fn work(tree: &FoTree) -> u64 {
    WORK.with(|work| work.set(0));
    Job::new().pages(tree);
    WORK.with(std::cell::Cell::get)
}

#[test]
fn many_objects_take_linear_work() {
    let paragraph = |count: usize| {
        let one = r#"a <fo:inline border="1pt solid black">b <fo:basic-link internal-destination="t">c</fo:basic-link></fo:inline><fo:leader leader-pattern="dots"/> <fo:page-number/> "#;
        document(
            (200, 400),
            &format!("<fo:block>{}</fo:block>", one.repeat(count)),
        )
    };
    let (small, large) = (work(&paragraph(500)), work(&paragraph(2_000)));
    assert!(large < 4 * small + small / 10, "{small} {large}");
}
