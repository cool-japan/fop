//! First lines with properties of their own (6.6.4)
//!
//! Every character of Courier is 0.6 em wide: 6pt at 10pt. Lines are 12pt high.

use super::breaks::document as pages_of;
use super::lists::{block, on_pages, place, places, SAME};
use super::support::Rng;
use super::text::{Job, EDGE};
use crate::area::{PageArea, PageNodeKind};
use fop_types::Color;

const SET: &str = "fo:initial-property-set";

/// 4.5: only with this strategy the line-height of an inline object counts.
const HEIGHTS: &str = r#"line-stacking-strategy="line-height""#;

fn set(attributes: &str) -> String {
    format!("<{SET} {attributes}/>")
}

fn messages(job: &Job) -> Vec<String> {
    let events = job.events.take();
    let text = |event: &fop_context::Event| format!("{}: {}", event.id.as_str(), event.message);
    events.iter().map(text).collect()
}

/// The pages of a document without events
fn on(size: (u32, u32), content: &str) -> Vec<PageArea> {
    let job = Job::new();
    let pages = on_pages(&job, size, content);
    assert_eq!(messages(&job), [""; 0], "{content}");
    pages
}

/// The texts of a page with their left end, baseline, size and colour
fn runs(page: &PageArea) -> Vec<(String, i32, i32, i64, Color)> {
    let mut found = Vec::new();
    for node in &page.nodes {
        if let PageNodeKind::Text(run) = &node.kind {
            let glyphs = run.line.positions().filter(|g| g.first_of_cluster);
            let text = glyphs.map(|g| g.cluster_text).collect();
            found.push((
                text,
                node.rect[0] - EDGE,
                run.baseline - EDGE,
                run.style.font.size.to_mpt(),
                run.style.text.color,
            ));
        }
    }
    found
}

/// The examples of 6.5.2.1 and of a colour, a size and a background: only the first line has
/// them, and it ends where its own letters are at the edge.
#[test]
fn the_first_line_has_its_own_letters() {
    // 60pt have 10 letters of 6pt, but 5 of 12pt.
    let text = "aa bb cc dd ee";
    let large = set(r#"font-size="200%" line-height="24pt" color="red""#);
    let pages = on((60, 100), &block(HEIGHTS, &(large + text)));
    assert_eq!(
        places(&pages[0]),
        [place("aa bb", 0, 0), place("cc dd ee", 0, 24)]
    );
    let sizes: Vec<_> = runs(&pages[0])
        .into_iter()
        .map(|run| (run.3, run.4))
        .collect();
    assert_eq!(sizes, [(20_000, Color::RED), (10_000, Color::BLACK)]);

    // Small capitals are 0.8 of the size, spaces are not small: 7 letters of 4.8pt and a space
    // of 6pt are 39.6pt, and with another one and three letters 60pt.
    let small = set(r#"font-variant="small-caps""#);
    let pages = on((59, 100), &block("", &(small.clone() + "abcd efg hij kl")));
    assert_eq!(
        places(&pages[0]),
        [place("ABCD EFG", 0, 0), place("hij kl", 0, 12)]
    );
    let pages = on((60, 100), &block("", &(small + "abcd efg hij kl")));
    assert_eq!(
        places(&pages[0]),
        [place("ABCD EFG HIJ", 0, 0), place("kl", 0, 12)]
    );
}

/// An object in the line inherits from the set, but keeps what it has itself. One that goes
/// on in the next line has there what it has without the set.
#[test]
fn objects_in_the_line_inherit_from_the_set() {
    let content = format!(
        r#"{}a<fo:inline font-size="2em">b</fo:inline><fo:inline color="blue">cc dd</fo:inline>"#,
        set(r#"font-size="5pt" color="red""#)
    );
    // 3pt, 6pt, and 2 of 3pt in 15pt; "dd" is on the next line.
    let pages = on((20, 100), &block("", &content));
    let found = runs(&pages[0]);
    let found: Vec<_> = found
        .iter()
        .map(|(text, left, _, size, color)| (text.trim_end(), *left, *size, *color))
        .collect();
    assert_eq!(
        found,
        [
            ("a", 0, 5_000, Color::RED),
            ("b", 3_000, 10_000, Color::RED),
            ("cc", 9_000, 5_000, Color::BLUE),
            ("dd", 0, 10_000, Color::BLUE),
        ]
    );
}

/// The set stands for an inline object around the content of the line, with both ends.
#[test]
fn the_object_around_the_line_has_all_its_borders() {
    let around = set(r#"border="2pt solid red" padding="1pt" background-color="yellow""#);
    // 3pt on both sides leave 24pt, that is 4 letters.
    let pages = on((30, 100), &block("", &(around + "ab c def")));
    assert_eq!(
        places(&pages[0]),
        [place("ab c", 3, 0), place("def", 0, 12)]
    );
    let boxes: Vec<_> = pages[0]
        .nodes
        .iter()
        .filter_map(|node| match &node.kind {
            PageNodeKind::InlineBox(decoration) => Some((node.rect, decoration.open)),
            _ => None,
        })
        .collect();
    assert_eq!(boxes.len(), 1);
    assert_eq!((boxes[0].0[0] - EDGE, boxes[0].0[2]), (0, 30_000));
    assert_eq!(boxes[0].1, [false; 4]);
}

/// The text goes on with the character after the line, whatever the letters have become there.
#[test]
fn letters_that_become_two_are_one() {
    let capitals = set(r#"text-transform="uppercase""#);
    let pages = on((42, 100), &block("", &(capitals.clone() + "ßa ßb ßc ß")));
    assert_eq!(
        places(&pages[0]),
        [place("SSA SSB", 0, 0), place("ßc ß", 0, 12)]
    );
    // The word is broken before the letter, not within it.
    let job = Job::new();
    let pages = on_pages(&job, (24, 100), &block("", &(capitals + "abcßdef")));
    assert_eq!(
        places(&pages[0]),
        [place("ABC", 0, 0), place("ßdef", 0, 12)]
    );
    // The other way round: the block has the capitals and the first line has not.
    let small = set(r#"text-transform="none""#);
    let content = block(r#"text-transform="uppercase""#, &(small + "ßa ßb ßc ß"));
    let pages = on((36, 100), &content);
    assert_eq!(
        places(&pages[0]),
        [place("ßa ßb", 0, 0), place("SSC SS", 0, 12)]
    );
}

/// Orphans count the line, and it is broken again on a page of another width.
#[test]
fn a_first_line_on_a_page_of_another_width() {
    let set = set(r#"font-size="20pt" line-height="24pt""#);
    let text = "aa bb cc dd ee ff gg";
    let masters = r#"<fo:single-page-master-reference master-reference="a"/><fo:repeatable-page-master-reference master-reference="b"/>"#;
    let on = |orphans: u32, rest: &str| {
        let content = block("", "x")
            + &block(
                &format!(r#"{HEIGHTS} orphans="{orphans}" widows="1""#),
                &(set.clone() + rest),
            );
        let job = Job::new();
        let pages = job.pages(&pages_of(
            &[("a", 60, 36), ("b", 96, 100)],
            masters,
            &content,
        ));
        assert_eq!(messages(&job), [""; 0]);
        let pages: Vec<_> = pages.iter().map(places).collect();
        pages
    };
    // 5 letters of 12pt fit in the first line of the first page, 16 of 6pt in the others.
    assert_eq!(
        on(1, text),
        [
            vec![place("x", 0, 0), place("aa bb", 0, 12)],
            vec![place("cc dd ee ff gg", 0, 0)],
        ]
    );
    // With two orphans all of it is on the second page, where the first line has 8 letters.
    assert_eq!(
        on(2, text),
        [
            vec![place("x", 0, 0)],
            vec![place("aa bb cc", 0, 0), place("dd ee ff gg", 0, 24)],
        ]
    );
}

/// Beside a float, and with a float and a footnote in the first and in a later line
#[test]
fn a_first_line_beside_floats() {
    let float = |text: &str| {
        format!(
            r#"<fo:float float="end"><fo:block-container inline-progression-dimension="24pt"><fo:block>{text}</fo:block></fo:block-container></fo:float>"#
        )
    };
    let large = set(r#"font-size="20pt" line-height="24pt""#);
    // 72pt less 24pt have 4 letters of 12pt; below the float are 12 of 6pt.
    let content = block(HEIGHTS, &format!("{large}{}aa bb cc dd ee ff", float("F")));
    let pages = on((72, 100), &content);
    let mut found = places(&pages[0]);
    found.sort_by_key(|(_, left, top)| (*top, *left));
    assert_eq!(
        found,
        [
            place("aa", 0, 0),
            place("F", 48, 0),
            place("bb cc dd ee", 0, 24),
            place("ff", 0, 36)
        ]
    );
    let note = |text: &str| {
        format!(
            r#"<fo:footnote><fo:inline>*</fo:inline><fo:footnote-body><fo:block>{text}</fo:block></fo:footnote-body></fo:footnote>"#
        )
    };
    let content = block(
        HEIGHTS,
        &format!("{large}aa{} bb cc{} dd", note("N"), note("M")),
    );
    let pages = on((72, 100), &content);
    assert_eq!(
        places(&pages[0]),
        [
            place("aa* bb", 0, 0),
            place("cc* dd", 0, 24),
            place("N", 0, 76),
            place("M", 0, 88),
        ]
    );
}

/// A block in the block ends its first line. If it comes first there is none.
#[test]
fn blocks_in_a_block_with_a_first_line() {
    let red = set(r#"color="red""#);
    let content = block("", &format!("{red}one{}two", block("", "in")));
    let pages = on((60, 100), &content);
    let colors: Vec<_> = runs(&pages[0])
        .into_iter()
        .map(|run| (run.0, run.4))
        .collect();
    let expected = [
        ("one", Color::RED),
        ("in", Color::BLACK),
        ("two", Color::BLACK),
    ];
    assert_eq!(
        colors,
        expected.map(|(text, color)| (text.to_string(), color))
    );

    let job = Job::new();
    let pages = on_pages(
        &job,
        (60, 100),
        &block("", &(red + &block("", "in") + "two")),
    );
    assert!(runs(&pages[0]).iter().all(|run| run.4 == Color::BLACK));
    assert_eq!(
        messages(&job),
        ["fo.unsupported-element: fo:initial-property-set: this formatting object has no effect on a block that begins with another one"]
    );
}

/// 6.13.5: a block in a marker inherits where it is retrieved, and so does its first line.
#[test]
fn first_lines_of_blocks_in_markers() {
    let marked = block(
        "",
        &format!(
            r#"{}a<fo:inline font-size="50%">b</fo:inline> c"#,
            set(r#"font-size="2em""#)
        ),
    );
    let document = format!(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"><fo:layout-master-set><fo:simple-page-master master-name="m" page-width="40pt" page-height="100pt"><fo:region-body margin-top="50pt"/><fo:region-before extent="50pt"/></fo:simple-page-master></fo:layout-master-set><fo:page-sequence master-reference="m" font-family="Courier"><fo:static-content flow-name="xsl-region-before" font-size="15pt"><fo:block><fo:retrieve-marker retrieve-class-name="m"/></fo:block></fo:static-content><fo:flow flow-name="xsl-region-body" font-size="8pt"><fo:block><fo:marker marker-class-name="m">{marked}</fo:marker>x</fo:block></fo:flow></fo:page-sequence></fo:root>"#
    );
    let tree = fop_core::FoTreeBuilder::new().parse_str(&document);
    let job = Job::new();
    let pages = job.pages(&tree.expect("test: a document"));
    let sizes: Vec<_> = runs(&pages[0])
        .into_iter()
        .map(|run| (run.0.trim().to_string(), run.3))
        .collect();
    // 18pt and 9pt wide; the space and "c" do not fit the 40pt.
    let expected = [("x", 8_000), ("a", 30_000), ("b", 15_000), ("c", 15_000)];
    let mut found = sizes.clone();
    found.sort_by_key(|(text, _)| text != "x");
    assert_eq!(found, expected.map(|(text, size)| (text.to_string(), size)));

    // The retriever is in the first line itself.
    let document = document.replace(
        "<fo:block><fo:retrieve-marker",
        &format!(
            "<fo:block>{}<fo:retrieve-marker",
            set(r#"font-size="10pt""#)
        ),
    );
    let document = document.replace(&marked, r#"<fo:inline font-size="2em">y</fo:inline>"#);
    let tree = fop_core::FoTreeBuilder::new().parse_str(&document);
    let pages = Job::new().pages(&tree.expect("test: a document"));
    assert!(runs(&pages[0])
        .iter()
        .any(|run| run.0 == "y" && run.3 == 20_000));
}

/// The first line is that of the whole text in an `fo:inline` with the same properties, and
/// the others are those of the text that is left.
#[test]
fn random_first_lines_agree_with_two_paragraphs() {
    let mut rng = Rng(5);
    let mut lines = 0;
    for round in 0..300 {
        let below = |rng: &mut Rng, n: usize| rng.below(n as u64) as usize;
        let count = below(&mut rng, 25) + 1;
        let words: Vec<String> = (0..count)
            .map(|_| {
                let letters = ["a", "b", "ß", "i", "é"];
                let word: String = (0..below(&mut rng, 5) + 1)
                    .map(|_| letters[below(&mut rng, letters.len())])
                    .collect();
                match below(&mut rng, 5) {
                    0 => format!(r#"<fo:inline font-size="0.8em">{word}</fo:inline>"#),
                    1 => format!(r#"<fo:inline color="blue" padding="1pt">{word}</fo:inline>"#),
                    2 => format!(r#"<fo:inline text-transform="none">{word}</fo:inline>"#),
                    _ => word,
                }
            })
            .collect();
        let properties = [
            r#"font-size="7pt""#,
            r#"font-size="15pt" color="red""#,
            r#"text-transform="uppercase""#,
            r#"font-variant="small-caps" letter-spacing="1pt""#,
            r#"border="1pt solid black" padding="1pt" font-weight="bold""#,
        ][below(&mut rng, 5)];
        let own = [
            "",
            r#"text-align="justify""#,
            r#"text-align="end""#,
            r#"text-indent="12pt" text-transform="uppercase""#,
        ][below(&mut rng, 4)];
        let width = 80 + below(&mut rng, 80) as u32;
        let text = words.join(" ");
        let page = |content: &str| {
            let pages = on((width, 2_000), content);
            runs(&pages[0])
        };
        let found = page(&block(own, &(set(properties) + &text)));
        // The object ends with the line.
        let ends = ["border-end-width", "padding-end"]
            .map(|end| format!(r#" {end}.conditionality="retain""#));
        let properties = properties.to_string() + &ends.concat();
        let whole = page(&block(
            own,
            &format!("<fo:inline {properties}>{text}</fo:inline>"),
        ));
        let end = |runs: &[(String, i32, i32, i64, Color)]| {
            let baseline = runs[0].2;
            runs.iter()
                .position(|run| run.2 != baseline)
                .unwrap_or(runs.len())
        };
        let context = format!("{round}: {width} {own} {properties} {text}");
        let (first, rest) = found.split_at(end(&found));
        if end(&whole) == whole.len() {
            // One line, whose content is the last of its block in both
            assert_eq!(found, whole, "{context}");
            continue;
        }
        assert_eq!(first, &whole[..end(&whole)], "{context}");
        // How many words are in it
        let line: String = first.iter().map(|run| run.0.as_str()).collect();
        let taken = line.split_whitespace().count();
        let own = own.replace(r#"text-indent="12pt""#, "");
        let others = page(&block(&own, &words[taken..].join(" ")));
        assert_eq!(rest.len(), others.len(), "{context}");
        let down = rest[0].2 - others[0].2;
        for (found, expected) in rest.iter().zip(&others) {
            let mut expected = expected.clone();
            expected.2 += down;
            assert_eq!(*found, expected, "{context}");
            lines += 1;
        }
    }
    assert!(lines > 300, "{lines}");
}

/// The masters of all pages are the same in these tests unless they say otherwise.
#[test]
fn an_empty_set_changes_nothing() {
    let text = "aa bb cc dd ee";
    let tree = |content: &str| pages_of(&[("a", 40, 50)], SAME, content);
    let job = Job::new();
    let with = job.pages(&tree(&block("", &(set("") + text))));
    let without = job.pages(&tree(&block("", text)));
    let of = |pages: &[PageArea]| pages.iter().map(runs).collect::<Vec<_>>();
    assert_eq!(of(&with), of(&without));

    // Beside a float: where the first line ends depends on how narrow the second one is.
    let float = r#"<fo:float float="start"><fo:block-container inline-progression-dimension="40pt"><fo:block>F</fo:block><fo:block>F</fo:block></fo:block-container></fo:float>"#;
    let text = float.to_string()
        + "cdcgbaf bad\u{ad}cb badaec ceacfcagd dffadgfaf cgdefg eg fed aadfddgdb cf dagfg";
    let page = |content: &str| on((150, 200), &block(r#"widows="4""#, content));
    assert_eq!(of(&page(&(set("") + &text))), of(&page(&text)));
}
