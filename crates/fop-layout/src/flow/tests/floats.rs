//! Side floats: where they are, and where the text beside them is
//!
//! Courier 10pt is 6pt wide in every character, and lines are 12pt high. The page is 10pt
//! larger than its body on all sides. In a body of 120pt a line has 20 characters, and 16
//! beside a float that is 24pt wide.

mod alone;
mod mixed;
mod random;

pub(super) use random::random_floats;

use super::containers::{at, boxes, starts};
use super::references::{document, event, events, flow, quiet, sequence, REGIONS};
use crate::area::{LinkTarget, PageNodeKind};

/// A float with a content of this height and 24pt wide. If its id is `f`, that of the block in
/// it is `r`.
fn float(attributes: &str, height: u32) -> String {
    let id = if attributes.contains(r#"id="f""#) {
        r#"id="r""#
    } else {
        ""
    };
    format!(
        r#"<fo:float {attributes}><fo:block {id} line-height="{height}pt">FFFF</fo:block></fo:float>"#
    )
}

/// The lines of a page but those of floats
fn beside(pages: &super::references::Pages, page: usize) -> Vec<(String, f64, f64)> {
    let mut lines = starts(pages, page);
    lines.retain(|line| line.0 != "FFFF");
    lines
}

const WORDS: &str = "aaaa bbbb cccc dddd eeee ffff gggg hhhh iiii jjjj";

/// The float is 24pt high. Two lines are beside it, and the third one has the whole width.
#[test]
fn text_is_beside_a_float_down_to_the_line_where_it_ends() {
    for (side, float_at, text_at) in [
        ("start", 10.0, 34.0),
        ("left", 10.0, 34.0),
        ("end", 106.0, 10.0),
        ("right", 106.0, 10.0),
    ] {
        let float = float(&format!(r#"id="f" float="{side}""#), 24);
        let content = format!("<fo:block>x</fo:block><fo:block>{float}{WORDS}</fo:block>");
        let tree = flow((120, 96), &content);
        let pages = quiet(&tree);
        assert_eq!(pages.id("f"), (1, float_at, 22.0), "{side}");
        assert_eq!(boxes(&tree, &pages, 0, "r"), [[float_at, 22.0, 24.0, 24.0]]);
        assert_eq!(
            beside(&pages, 0),
            [
                at("x", 10.0, 10.0),
                at("aaaa bbbb cccc", text_at, 22.0),
                at("dddd eeee ffff", text_at, 34.0),
                at("gggg hhhh iiii jjjj", 10.0, 46.0),
            ],
            "{side}"
        );
    }
}

/// A float that ends 1pt lower takes room from the third line as well.
#[test]
fn a_line_is_beside_a_float_if_a_part_of_it_is() {
    let float = float(r#"float="start""#, 25);
    let tree = flow((120, 96), &format!("<fo:block>{float}{WORDS}</fo:block>"));
    assert_eq!(
        beside(&quiet(&tree), 0),
        [
            at("aaaa bbbb cccc", 34.0, 10.0),
            at("dddd eeee ffff", 34.0, 22.0),
            at("gggg hhhh iiii", 34.0, 34.0),
            at("jjjj", 10.0, 46.0),
        ]
    );
}

/// The first page has room for 46pt. "x" is on it, the float of 30pt from 12pt on and two
/// lines beside it. The third line would be beside it as well, but is on the next page,
/// where there is no float.
#[test]
fn text_after_a_page_break_beside_a_float_has_the_whole_width() {
    let float = float(r#"id="f" float="start""#, 30);
    let content = format!("<fo:block>x</fo:block><fo:block>{float}{WORDS} kkkk</fo:block>");
    let tree = flow((120, 46), &content);
    let pages = quiet(&tree);
    assert_eq!(pages.pages.len(), 2);
    assert_eq!(boxes(&tree, &pages, 0, "r"), [[10.0, 22.0, 24.0, 30.0]]);
    assert_eq!(
        beside(&pages, 0),
        [
            at("x", 10.0, 10.0),
            at("aaaa bbbb cccc", 34.0, 22.0),
            at("dddd eeee ffff", 34.0, 34.0),
        ]
    );
    assert_eq!(
        starts(&pages, 1),
        [
            at("gggg hhhh iiii jjjj", 10.0, 10.0),
            at("kkkk", 10.0, 22.0)
        ]
    );
}

/// The float has no room below "y" on the first page. It goes to the next one with the line
/// where it is anchored.
#[test]
fn a_float_goes_to_the_next_page_with_its_line() {
    let float = float(r#"id="f" float="start""#, 30);
    let content =
        format!("<fo:block>x</fo:block><fo:block>y</fo:block><fo:block>{float}{WORDS}</fo:block>");
    let tree = flow((120, 50), &content);
    let pages = quiet(&tree);
    assert_eq!(
        starts(&pages, 0),
        [at("x", 10.0, 10.0), at("y", 10.0, 22.0)]
    );
    assert_eq!(boxes(&tree, &pages, 1, "r"), [[10.0, 10.0, 24.0, 30.0]]);
    assert_eq!(
        beside(&pages, 1),
        [
            at("aaaa bbbb cccc", 34.0, 10.0),
            at("dddd eeee ffff", 34.0, 22.0),
            at("gggg hhhh iiii", 34.0, 34.0),
            at("jjjj", 10.0, 46.0),
        ]
    );
}

/// 9.5.1 of CSS2, rule 6: a float is not above the line where it is anchored. "eeee" is in
/// the second line. If the text before it had no room any more beside the float, that would
/// be below the line.
#[test]
fn floats_in_the_middle_of_a_text() {
    // 20 characters: "aaaa bbbb cccc dddd", "eeee ffff"
    let one = float(r#"id="f" float="end""#, 12);
    let content = format!("<fo:block>aaaa bbbb cccc dddd eeee {one}ffff gggg hhhh iiii</fo:block>");
    let tree = flow((120, 96), &content);
    let pages = quiet(&tree);
    assert_eq!(boxes(&tree, &pages, 0, "r"), [[106.0, 22.0, 24.0, 12.0]]);
    assert_eq!(
        beside(&pages, 0),
        [
            at("aaaa bbbb cccc dddd", 10.0, 10.0),
            at("eeee ffff gggg", 10.0, 22.0),
            at("hhhh iiii", 10.0, 34.0),
        ]
    );

    // The 19 characters before the anchor fill the line.
    let one = float(r#"id="f" float="end""#, 12);
    let content = format!("<fo:block>aaaa bbbb cccc dddd{one} eeee ffff gggg hhhh</fo:block>");
    let tree = flow((120, 96), &content);
    let pages = quiet(&tree);
    assert_eq!(boxes(&tree, &pages, 0, "r"), [[106.0, 22.0, 24.0, 12.0]]);
    assert_eq!(
        beside(&pages, 0),
        [
            at("aaaa bbbb cccc dddd", 10.0, 10.0),
            at("eeee ffff gggg", 10.0, 22.0),
            at("hhhh", 10.0, 34.0),
        ]
    );
}

/// A word that has no room beside the float goes below it. Seven characters are left.
#[test]
fn a_word_without_room_goes_below() {
    let wide = r#"<fo:float float="start"><fo:block line-height="18pt">FFFFFFFFFFFFF</fo:block></fo:float>"#;
    let content = format!("<fo:block>{wide}abcdefgh ij</fo:block>");
    let tree = flow((120, 96), &content);
    let mut lines = starts(&quiet(&tree), 0);
    lines.retain(|line| !line.0.starts_with('F'));
    assert_eq!(lines, [at("abcdefgh ij", 10.0, 28.0)]);
}

/// The block begins below the float, at 10 + 30, and what follows it is not moved again.
#[test]
fn clear() {
    for (side, clear, top) in [
        ("start", "start", 40.0),
        ("start", "left", 40.0),
        ("start", "both", 40.0),
        ("start", "end", 22.0),
        ("start", "none", 22.0),
        ("end", "right", 40.0),
        ("end", "both", 40.0),
        ("end", "start", 22.0),
    ] {
        let float = float(&format!(r#"float="{side}""#), 30);
        let content = format!(
            r#"<fo:block>{float}a</fo:block><fo:block clear="{clear}" id="c">b</fo:block><fo:block id="d">c</fo:block>"#
        );
        let pages = quiet(&flow((120, 96), &content));
        assert_eq!(pages.id("c"), (1, 10.0, top), "{side} {clear}");
        assert_eq!(pages.id("d"), (1, 10.0, top + 12.0), "{side} {clear}");
    }
}

/// `clear` at the top of a page asks for nothing: the float is on the page before.
#[test]
fn clear_after_a_page_break() {
    let float = float(r#"float="start""#, 30);
    let content =
        format!(r#"<fo:block>{float}a</fo:block><fo:block clear="both" id="c">b</fo:block>"#);
    let pages = quiet(&flow((120, 36), &content));
    assert_eq!(pages.id("c"), (2, 10.0, 10.0));
}

/// Two floats at one side stand side by side, and the third one, at the other side, has room
/// beside them; a fourth one has none.
#[test]
fn several_floats() {
    let floats: String = [("start", 24), ("start", 12), ("end", 12), ("end", 12)]
        .iter()
        .enumerate()
        .map(|(number, (side, height))| {
            let attributes = format!(r#"id="f{number}" float="{side}""#);
            // 36pt wide
            float(&attributes, *height).replace("FFFF", "FFFFFF")
        })
        .collect();
    let tree = flow((120, 96), &format!("<fo:block>{floats}ab cd</fo:block>"));
    let pages = quiet(&tree);
    let places = ["f0", "f1", "f2", "f3"].map(|id| pages.id(id));
    let expected = [
        (1, 10.0, 10.0),
        (1, 46.0, 10.0),
        (1, 94.0, 10.0),
        // 36pt at the start and 36pt at the end are taken up to 22pt at first; below there
        // is room again.
        (1, 94.0, 22.0),
    ];
    assert_eq!(places, expected);
    let mut lines = starts(&pages, 0);
    lines.retain(|line| !line.0.starts_with('F'));
    // 12pt are left in the first line, 48pt in the second one.
    assert_eq!(lines, [at("ab", 82.0, 10.0), at("cd", 46.0, 22.0)]);
}

/// 7.19.3: a block that is indented by 12pt. Its lines are moved by what the float reaches
/// into them, 12pt, or the block is with its border. If it is in a block with a line beside
/// the float, `indent` and `block` keep the distance from that line (4.4.2): it is 24pt then.
#[test]
fn intrusion_displace() {
    for (value, is_nested, beside_it, below) in [
        ("auto", false, 34.0, 22.0),
        ("line", true, 34.0, 22.0),
        ("indent", false, 34.0, 22.0),
        ("indent", true, 46.0, 22.0),
        ("block", false, 34.0, 34.0),
        ("block", true, 46.0, 46.0),
        ("none", true, 22.0, 22.0),
    ] {
        let float = float(r#"float="start""#, 30);
        let block = format!(
            r#"<fo:block intrusion-displace="{value}" id="b" start-indent="12pt">b<fo:block/>c<fo:block/>d</fo:block>"#
        );
        let content = if is_nested {
            format!("<fo:block>{float}a{block}</fo:block>")
        } else {
            format!("<fo:block>{float}a</fo:block>{block}")
        };
        let tree = flow((120, 96), &content);
        let pages = quiet(&tree);
        assert_eq!(
            beside(&pages, 0),
            [
                at("a", 34.0, 10.0),
                at("b", beside_it, 22.0),
                at("c", beside_it, 34.0),
                at("d", below, 46.0)
            ],
            "{value} {is_nested}"
        );
        // Its end edge is at 130 in any case.
        let area = [below, 22.0, 130.0 - below, 36.0];
        assert_eq!(boxes(&tree, &pages, 0, "b"), [area], "{value} {is_nested}");
    }
}

/// After a page break the rest of a block that has been moved as a whole is where it would
/// be without the float.
#[test]
fn a_moved_block_is_not_moved_on_the_next_page() {
    let float = float(r#"float="start""#, 24);
    let content = format!(
        r#"<fo:block>{float}a</fo:block><fo:block intrusion-displace="block" id="b">b<fo:block/>c<fo:block/>dddd dddd dddd dddd</fo:block>"#
    );
    let tree = flow((120, 36), &content);
    let pages = quiet(&tree);
    assert_eq!(boxes(&tree, &pages, 0, "b"), [[34.0, 22.0, 96.0, 24.0]]);
    assert_eq!(boxes(&tree, &pages, 1, "b"), [[10.0, 10.0, 120.0, 12.0]]);
    assert_eq!(starts(&pages, 1), [at("dddd dddd dddd dddd", 10.0, 10.0)]);
}

/// A container and a list item are moved as a whole, a table goes below the float.
#[test]
fn containers_lists_and_tables() {
    let float = float(r#"float="start""#, 40);
    let content = format!(
        r#"<fo:block>{float}a</fo:block><fo:block-container id="c"><fo:block>bbbb bbbb bbbb bbbb</fo:block></fo:block-container>"#
    );
    let tree = flow((120, 96), &content);
    let pages = quiet(&tree);
    assert_eq!(boxes(&tree, &pages, 0, "c"), [[34.0, 22.0, 96.0, 24.0]]);
    assert_eq!(
        beside(&pages, 0),
        [
            at("a", 34.0, 10.0),
            at("bbbb bbbb bbbb", 34.0, 22.0),
            at("bbbb", 34.0, 34.0)
        ]
    );

    let content = format!(
        r#"<fo:block>{float}a</fo:block><fo:list-block provisional-distance-between-starts="18pt" provisional-label-separation="6pt"><fo:list-item><fo:list-item-label end-indent="label-end()"><fo:block>1.</fo:block></fo:list-item-label><fo:list-item-body start-indent="body-start()"><fo:block>bbbb bbbb bbbb</fo:block></fo:list-item-body></fo:list-item></fo:list-block>"#
    );
    let pages = quiet(&flow((120, 96), &content));
    // 78pt are left for the body: 13 characters
    assert_eq!(
        beside(&pages, 0),
        [
            at("a", 34.0, 10.0),
            at("1.", 34.0, 22.0),
            at("bbbb bbbb", 52.0, 22.0),
            at("bbbb", 52.0, 34.0)
        ]
    );

    let content = format!(
        r#"<fo:block>{float}a</fo:block><fo:table width="100%"><fo:table-body><fo:table-cell id="t"><fo:block>b</fo:block></fo:table-cell></fo:table-body></fo:table>"#
    );
    let pages = quiet(&flow((120, 96), &content));
    assert_eq!(pages.id("t"), (1, 10.0, 50.0));
}

/// A container is a reference-area: the float stands at its edge, and the container is not
/// lower than it.
#[test]
fn floats_in_a_container() {
    let float = float(r#"id="f" float="end""#, 30);
    let content = format!(
        r#"<fo:block-container id="c" width="60pt" margin-left="12pt"><fo:block start-indent="0pt">{float}aaaa bbbb</fo:block></fo:block-container><fo:block>z</fo:block>"#
    );
    let tree = flow((120, 96), &content);
    let pages = quiet(&tree);
    assert_eq!(boxes(&tree, &pages, 0, "c"), [[22.0, 10.0, 60.0, 30.0]]);
    assert_eq!(boxes(&tree, &pages, 0, "r"), [[58.0, 10.0, 24.0, 30.0]]);
    assert_eq!(
        beside(&pages, 0),
        [
            at("aaaa", 22.0, 10.0),
            at("bbbb", 22.0, 22.0),
            at("z", 10.0, 40.0)
        ]
    );
}

/// The part of a container on a page is as high as the floats in it, and its border, which is
/// retained, is below them.
#[test]
fn floats_in_a_part_of_a_container() {
    let float = float(r#"id="f" float="end""#, 30);
    let content = format!(
        r#"<fo:block-container id="c" width="60pt" border-after-style="solid" border-after-width.length="2pt" border-after-width.conditionality="retain"><fo:block>{float}aaaa</fo:block><fo:block break-before="page">bbbb</fo:block></fo:block-container><fo:block>z</fo:block>"#
    );
    let tree = flow((120, 60), &content);
    let pages = quiet(&tree);
    assert_eq!(boxes(&tree, &pages, 0, "r"), [[46.0, 10.0, 24.0, 30.0]]);
    assert_eq!(boxes(&tree, &pages, 0, "c"), [[10.0, 10.0, 60.0, 32.0]]);
    assert_eq!(boxes(&tree, &pages, 1, "c"), [[10.0, 10.0, 60.0, 14.0]]);
    assert_eq!(
        beside(&pages, 1),
        [at("bbbb", 10.0, 10.0), at("z", 10.0, 24.0)]
    );
}

/// A line without room and a block that clears go below floats, but not the containers and
/// blocks around them that begin there. 12pt are left between the floats of `c`, and 36pt when
/// the first one has ended.
#[test]
fn only_what_has_no_room_is_moved() {
    let [low, high] = [("start", 12), ("end", 24)]
        .map(|(side, height)| float(&format!(r#"float="{side}""#), height));
    let content = format!(
        r#"<fo:block-container id="c" width="60pt"><fo:block id="i">{low}{high}aaaa</fo:block></fo:block-container><fo:block-container id="d" width="60pt"><fo:block>{low}</fo:block><fo:block id="k" clear="both">bbbb</fo:block></fo:block-container>"#
    );
    let tree = flow((120, 96), &content);
    let pages = quiet(&tree);
    assert_eq!(boxes(&tree, &pages, 0, "c"), [[10.0, 10.0, 60.0, 24.0]]);
    assert_eq!(boxes(&tree, &pages, 0, "i"), [[10.0, 10.0, 60.0, 24.0]]);
    assert_eq!(boxes(&tree, &pages, 0, "d"), [[10.0, 34.0, 60.0, 24.0]]);
    assert_eq!(boxes(&tree, &pages, 0, "k"), [[10.0, 46.0, 60.0, 12.0]]);
    assert_eq!(
        beside(&pages, 0),
        [at("aaaa", 10.0, 22.0), at("bbbb", 10.0, 46.0)]
    );
}

/// Page 1 is bound at the left, page 2 at the right.
#[test]
fn floats_inside_and_outside() {
    let part = |side: &str, number: u32| {
        let float = float(&format!(r#"id="{side}{number}" float="{side}""#), 12);
        format!("<fo:block>{float}{side}{number}</fo:block>")
    };
    let content = format!(
        r#"{}{}<fo:block break-before="page"/>{}{}"#,
        part("inside", 1),
        part("outside", 1),
        part("inside", 2),
        part("outside", 2)
    );
    let pages = quiet(&flow((120, 48), &content));
    assert_eq!(pages.id("inside1"), (1, 10.0, 10.0));
    assert_eq!(pages.id("outside1"), (1, 106.0, 22.0));
    assert_eq!(pages.id("inside2"), (2, 106.0, 10.0));
    assert_eq!(pages.id("outside2"), (2, 10.0, 22.0));
    let left = |page: usize| -> Vec<f64> { beside(&pages, page).iter().map(|l| l.1).collect() };
    assert_eq!(left(0), [34.0, 10.0]);
    assert_eq!(left(1), [10.0, 34.0]);
}

/// A float without any text after it, one before a break, and one with `float="none"`
#[test]
fn floats_without_text() {
    let one = float(r#"id="f" float="start""#, 30);
    let content = format!(
        r#"<fo:block>a</fo:block><fo:block>{one}</fo:block><fo:block break-before="page">b</fo:block>"#
    );
    let pages = quiet(&flow((120, 60), &content));
    assert_eq!(pages.id("f"), (1, 10.0, 22.0));
    assert_eq!(beside(&pages, 1), [at("b", 10.0, 10.0)]);

    let content = format!("<fo:block>a</fo:block><fo:block>{one}</fo:block>");
    let pages = quiet(&flow((120, 60), &content));
    assert_eq!(pages.pages.len(), 1);
    assert_eq!(pages.id("f"), (1, 10.0, 22.0));
    // It has no room below "a" here.
    let pages = quiet(&flow((120, 36), &content));
    assert_eq!(pages.id("f"), (2, 10.0, 10.0));

    let none = float(r#"id="f" float="none""#, 12);
    let content = format!("<fo:block>a{none}b</fo:block>");
    let pages = quiet(&flow((120, 60), &content));
    let expected = [
        at("a", 10.0, 10.0),
        at("FFFF", 10.0, 22.0),
        at("b", 10.0, 34.0),
    ];
    assert_eq!(starts(&pages, 0), expected);
}

/// The space between blocks and the edges of a block are above the float: it is anchored in
/// the block.
#[test]
fn a_float_is_inside_of_its_block() {
    let float = float(r#"id="f" float="start""#, 24);
    let content = format!(
        r#"<fo:block>a</fo:block><fo:block space-before="5pt" padding-before="3pt" id="b">{float}<fo:block padding-before="2pt">b</fo:block></fo:block>"#
    );
    let pages = quiet(&flow((120, 60), &content));
    assert_eq!(pages.id("b"), (1, 10.0, 27.0));
    assert_eq!(pages.id("f"), (1, 10.0, 30.0));
    assert_eq!(beside(&pages, 0)[1], at("b", 34.0, 32.0));
}

/// What has no room is reported. The container is as wide as the float, which grows with it:
/// only the float is too wide.
#[test]
fn floats_that_are_too_large() {
    let wide = r#"<fo:float float="start"><fo:block-container width="130pt"><fo:block>w</fo:block></fo:block-container></fo:float>"#;
    let content = format!("<fo:block>{wide}a</fo:block>");
    let (pages, found) = events(&flow((120, 60), &content));
    assert_eq!(found, [event("layout.content-overflow", "float")]);
    assert_eq!(
        starts(&pages, 0),
        [at("a", 10.0, 22.0), at("w", 10.0, 10.0)]
    );

    let high = float(r#"float="start""#, 80);
    let (pages, found) = events(&flow((120, 60), &format!("<fo:block>{high}a</fo:block>")));
    let ids: Vec<&str> = found.iter().map(|event| event.0.as_str()).collect();
    assert_eq!(ids, ["layout.content-overflow"]);
    assert_eq!(beside(&pages, 0), [at("a", 34.0, 10.0)]);
}

/// There is no place for a float in a leader.
#[test]
fn floats_that_are_left_out() {
    let start = float(r#"float="start""#, 12);
    let leader = format!(
        r#"<fo:block>a<fo:leader leader-pattern="use-content" leader-length="24pt">{start}-</fo:leader>b</fo:block>"#
    );
    let (pages, found) = events(&flow((120, 60), &leader));
    assert_eq!(found, [event("fo.unsupported-element", "float")]);
    // Four dashes are 24pt, and no float moves the line.
    assert_eq!(starts(&pages, 0), [at("a----b", 10.0, 10.0)]);
}

/// Floats in cells, static content and floats
#[test]
fn floats_in_other_places() {
    let one = float(r#"id="f" float="end""#, 24);
    let statics = super::references::before(&format!("<fo:block>{one}s</fo:block>"));
    let two = float(r#"id="g" float="start""#, 24);
    let cell = format!(
        r#"<fo:table width="100%"><fo:table-column column-width="60pt"/><fo:table-column column-width="60pt"/><fo:table-body><fo:table-row><fo:table-cell><fo:block>x</fo:block></fo:table-cell><fo:table-cell id="t"><fo:block>{two}y</fo:block></fo:table-cell></fo:table-row></fo:table-body></fo:table><fo:block>z</fo:block>"#
    );
    let tree = document((120, 96), REGIONS, &sequence("", &statics, &cell));
    let pages = quiet(&tree);
    assert_eq!(pages.id("f"), (1, 106.0, 10.0));
    assert_eq!(pages.id("g"), (1, 70.0, 34.0));
    assert_eq!(
        beside(&pages, 0),
        [
            at("s", 10.0, 10.0),
            at("x", 10.0, 34.0),
            at("y", 94.0, 34.0),
            at("z", 10.0, 58.0),
        ]
    );
}

/// Ids in a float and that of the float itself have places, a citation in it gets its number,
/// a marker in it is found, and a link around it leads to its target. It is 24pt wide.
#[test]
fn references_in_floats() {
    let head = super::references::before(
        r#"<fo:block><fo:retrieve-marker retrieve-class-name="m"/></fo:block>"#,
    );
    let content = r#"<fo:block id="w">x</fo:block><fo:block break-before="page">a<fo:basic-link internal-destination="z"><fo:float id="f" float="end"><fo:block id="i"><fo:marker marker-class-name="m">mark</fo:marker>p<fo:page-number-citation ref-id="w"/></fo:block><fo:block>qqqq</fo:block></fo:float></fo:basic-link></fo:block><fo:block break-before="page" id="z">z</fo:block>"#;
    let tree = document((120, 72), REGIONS, &sequence("", &head, content));
    let pages = quiet(&tree);
    assert_eq!(pages.id("f"), (2, 106.0, 34.0));
    assert_eq!(pages.id("i"), (2, 106.0, 34.0));
    assert_eq!(
        starts(&pages, 1),
        [
            at("mark", 10.0, 10.0),
            // The float is over the text around it.
            at("a", 10.0, 34.0),
            at("p1", 106.0, 34.0),
            at("qqqq", 106.0, 46.0),
        ]
    );
    let nodes = pages.pages[1].nodes.iter();
    let links = nodes.filter(
        |node| matches!(&node.kind, PageNodeKind::Link(LinkTarget::Id(id)) if &**id == "z"),
    );
    let places: Vec<_> = links.map(|node| [node.rect[0], node.rect[2]]).collect();
    assert_eq!(places, [[106_000, 12_000], [106_000, 24_000]]);
}

/// The names of the blocks of a page that have an id, in the order in which they are painted
fn painted(tree: &fop_core::FoTree, pages: &super::references::Pages, page: usize) -> Vec<String> {
    let nodes = pages.pages[page].nodes.iter();
    let blocks = nodes.filter(|node| matches!(node.kind, PageNodeKind::Block(_)));
    let names = blocks.filter_map(|node| tree.get(node.node?)?.id.clone());
    names.collect()
}

/// A float is over the backgrounds of all blocks that it stands beside (9.9 of CSS2), also if
/// it is higher than the block where it is anchored: half of the page, and all of it. Blocks
/// have an area as wide as the page, with the float in it.
#[test]
fn a_float_is_over_the_blocks_after_it() {
    for height in [60, 96] {
        let float = float(r#"id="f" float="start""#, height);
        let content = format!(
            r#"<fo:block id="a">{float}a</fo:block><fo:block id="b" background-color="yellow">b</fo:block><fo:block id="c" background-color="yellow">c</fo:block>"#
        );
        let tree = flow((120, 96), &content);
        let pages = quiet(&tree);
        assert_eq!(painted(&tree, &pages, 0), ["a", "b", "c", "r"]);
        let wide = |top| [[10.0, top, 120.0, 12.0]];
        assert_eq!(boxes(&tree, &pages, 0, "b"), wide(22.0));
        assert_eq!(
            boxes(&tree, &pages, 0, "r"),
            [[10.0, 10.0, 24.0, f64::from(height)]]
        );
    }
}

/// A float in a container is over what is in that, but not over what follows it. One in a list
/// is over the blocks after the list.
#[test]
fn a_float_is_over_all_in_its_container() {
    let one = float(r#"id="f" float="start""#, 36);
    let other = float(r#"float="start""#, 48).replace("<fo:block ", r#"<fo:block id="o" "#);
    let content = format!(
        r#"<fo:block-container id="t"><fo:block id="a">{one}a</fo:block><fo:block id="b">b</fo:block></fo:block-container><fo:block id="c">c</fo:block><fo:list-block><fo:list-item><fo:list-item-label><fo:block/></fo:list-item-label><fo:list-item-body start-indent="60pt"><fo:block id="d">{other}d</fo:block></fo:list-item-body></fo:list-item></fo:list-block><fo:block id="e">e</fo:block>"#
    );
    let tree = flow((120, 144), &content);
    let pages = quiet(&tree);
    assert_eq!(
        painted(&tree, &pages, 0),
        ["t", "a", "b", "r", "c", "d", "e", "o"]
    );
}

/// Beside the float the outer container would be 96pt wide, and the inner one 14pt too wide for
/// it. But this has no room on the page any more. On the next one there is no float, and both
/// fit.
#[test]
fn a_container_is_not_too_wide_where_it_is_not() {
    let float = float(r#"float="start""#, 24);
    let content = format!(
        r#"<fo:block>x</fo:block><fo:block>y</fo:block><fo:block>{float}a</fo:block><fo:block-container id="o"><fo:block-container id="i" width="110pt" height="40pt"><fo:block>b</fo:block></fo:block-container></fo:block-container>"#
    );
    let tree = flow((120, 60), &content);
    let pages = quiet(&tree);
    assert_eq!(boxes(&tree, &pages, 1, "o"), [[10.0, 10.0, 120.0, 40.0]]);
    assert_eq!(boxes(&tree, &pages, 1, "i"), [[10.0, 10.0, 110.0, 40.0]]);
}

/// One that is too wide everywhere is reported once, with how much that is: on the page that
/// it is on in the end.
#[test]
fn a_container_that_is_too_wide_is_reported_once() {
    let float = float(r#"float="start""#, 40);
    let content = format!(
        r#"<fo:block>{float}a</fo:block><fo:block-container id="c" width="130pt"><fo:block>b</fo:block><fo:block>c</fo:block></fo:block-container>"#
    );
    let (pages, found) = events(&flow((120, 60), &content));
    assert_eq!(pages.pages.len(), 2);
    assert_eq!(found, [event("layout.content-overflow", "block-container")]);
}

/// The outer block begins with a break and so does the one with the float, so that the first
/// empty block has a page of its own. However many are there, the table is below the float of
/// the second page.
#[test]
fn a_table_is_below_a_float_behind_two_breaks() {
    let float = float(r#"float="start""#, 24);
    let table = "<fo:table><fo:table-body><fo:table-row><fo:table-cell><fo:block>x</fo:block></fo:table-cell></fo:table-row></fo:table-body></fo:table>";
    for count in 1..=3 {
        let content = format!(
            r#"<fo:block break-before="page">{}<fo:block break-before="page">{float}{table}</fo:block></fo:block>"#,
            "<fo:block/>".repeat(count)
        );
        let pages = quiet(&flow((120, 96), &content));
        assert_eq!(pages.pages.len(), 2, "{count}");
        assert_eq!(beside(&pages, 1), [at("x", 10.0, 34.0)], "{count}");
    }
}

/// The row is 54pt high like the page, and can break after its first line. The part above that
/// break is as high as the float of 48pt, so the float does not reach 36pt below the first box
/// of the row, as it does below the line.
#[test]
fn a_row_with_a_float_fills_the_page() {
    let float = float(r#"float="start""#, 48);
    let line = r#"<fo:block space-before="9pt">"#;
    let content = format!(
        r#"<fo:table table-layout="fixed" width="100%"><fo:table-body><fo:table-row><fo:table-cell><fo:block>{float}a</fo:block>{line}b</fo:block>{line}c</fo:block></fo:table-cell></fo:table-row></fo:table-body></fo:table><fo:block>d</fo:block>"#
    );
    let pages = quiet(&flow((120, 54), &content));
    assert_eq!(pages.pages.len(), 2);
    let first = [
        at("a", 34.0, 10.0),
        at("b", 34.0, 31.0),
        at("c", 34.0, 52.0),
    ];
    assert_eq!(beside(&pages, 0), first);
    assert_eq!(beside(&pages, 1), [at("d", 10.0, 10.0)]);
}

/// 6.12.2: a float is as wide as its content. That of a container or a table with a width is
/// not that of the text in it on one line.
#[test]
fn floats_are_as_wide_as_the_containers_and_tables_in_them() {
    let text = "<fo:block>FFFF FFFF FFFF FFFF</fo:block>";
    let body = format!(
        "<fo:table-body><fo:table-row><fo:table-cell>{text}</fo:table-cell></fo:table-row></fo:table-body>"
    );
    let share = r#"<fo:table-column column-width="proportional-column-width(1)"/>"#;
    let share = format!("{share}{share}");
    for (name, content) in [
        (
            "width",
            format!(r#"<fo:block-container width="30pt">{text}</fo:block-container>"#),
        ),
        (
            "inline-progression-dimension",
            format!(
                r#"<fo:block-container inline-progression-dimension="30pt">{text}</fo:block-container>"#
            ),
        ),
        (
            "fixed",
            format!(r#"<fo:table table-layout="fixed" width="30pt">{body}</fo:table>"#),
        ),
        (
            "auto",
            format!(r#"<fo:table table-layout="auto" width="30pt">{body}</fo:table>"#),
        ),
        (
            "shares",
            format!(r#"<fo:table table-layout="fixed" width="30pt">{share}{body}</fo:table>"#)
                .replace(
                    "<fo:table-cell>",
                    r#"<fo:table-cell number-columns-spanned="2">"#,
                ),
        ),
        // One is beside the other in the container.
        (
            "float in a container",
            format!(
                r#"<fo:block-container width="30pt"><fo:block>FFFF FFFF FFFF<fo:float float="end"><fo:block>FFFF</fo:block></fo:float></fo:block></fo:block-container>"#
            ),
        ),
    ] {
        for (side, text_at) in [("start", 40.0), ("end", 10.0)] {
            let float = format!(r#"<fo:float float="{side}">{content}</fo:float>"#);
            let tree = flow((120, 200), &format!("<fo:block>{float}{WORDS}</fo:block>"));
            let lines = beside(&quiet(&tree), 0);
            // 90pt are left for 15 characters.
            assert_eq!(
                lines[0],
                at("aaaa bbbb cccc", text_at, 10.0),
                "{name} {side}"
            );
        }
    }
}
