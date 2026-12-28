//! Breaks of real blocks, above all between pages of different widths
//!
//! Every character is 6pt wide and every line 12pt high. Most texts consist of words of
//! three letters, so that `n` of them need `24 n - 6` points.

use super::blocks::{areas, Area};
use super::support::Rng;
use super::text::{lines, Found, Job};
use crate::area::page::{PageArea, PageNodeKind};
use crate::flow::block::source::FlowSource;
use crate::flow::block::{BlockSource, Measure, Resume};
use crate::flow::inline::collect::WORK;
use crate::flow::LayoutContext;
use fop_context::Severity;
use fop_core::{FoNodeData, FoTree, FoTreeBuilder};
use fop_types::Color;
use std::fmt::Write as _;

/// A document with page masters of these names and sizes of their bodies, and with the
/// content of an `fo:page-sequence-master`
pub(super) fn document(masters: &[(&str, u32, u32)], sequence: &str, content: &str) -> FoTree {
    let mut set = String::new();
    for (name, width, height) in masters {
        let (width, height) = (width + 20, height + 20);
        let _ = write!(
            set,
            r#"<fo:simple-page-master master-name="{name}" page-width="{width}pt" page-height="{height}pt" margin="10pt"><fo:region-body/></fo:simple-page-master>"#
        );
    }
    let document = format!(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"><fo:layout-master-set>{set}<fo:page-sequence-master master-name="s">{sequence}</fo:page-sequence-master></fo:layout-master-set><fo:page-sequence master-reference="s"><fo:flow flow-name="xsl-region-body" font-family="Courier" font-size="10pt" line-height="12pt">{content}</fo:flow></fo:page-sequence></fo:root>"#
    );
    let tree = FoTreeBuilder::new().parse_str(&document);
    tree.expect("test: a valid document")
}

/// `a` for the first page and `b` for all others
pub(super) const FIRST: &str = r#"<fo:single-page-master-reference master-reference="a"/><fo:repeatable-page-master-reference master-reference="b"/>"#;
/// `a` for odd pages and `b` for even ones
pub(super) const SIDES: &str = r#"<fo:repeatable-page-master-alternatives><fo:conditional-page-master-reference master-reference="a" odd-or-even="odd"/><fo:conditional-page-master-reference master-reference="b" odd-or-even="even"/></fo:repeatable-page-master-alternatives>"#;
/// `b` for the last page and `a` for all others
pub(super) const LAST: &str = r#"<fo:repeatable-page-master-alternatives><fo:conditional-page-master-reference master-reference="b" page-position="last"/><fo:conditional-page-master-reference master-reference="a"/></fo:repeatable-page-master-alternatives>"#;

/// The words from `first` on, each with its number
pub(super) fn words(first: usize, count: usize) -> String {
    let words: Vec<_> = (first..first + count).map(|n| format!("{n:03}")).collect();
    words.join(" ")
}

pub(super) fn all_words(pages: &[PageArea]) -> String {
    let lines: Vec<_> = pages.iter().flat_map(lines).map(|line| line.text).collect();
    let text = lines.join(" ");
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The number of words in every line of every page
pub(super) fn shape(pages: &[PageArea]) -> Vec<Vec<usize>> {
    let count = |line: &Found| line.text.split_whitespace().count();
    let of = |page| lines(page).iter().map(count).collect();
    pages.iter().map(of).collect()
}

pub(super) fn ids(job: &Job) -> Vec<String> {
    let events = job.events.take();
    events.iter().map(|e| e.id.as_str().to_string()).collect()
}

/// The bodies are 114pt and 78pt wide, of which the indents take 18pt: four words in a
/// line of the first page, two of the second.
#[test]
fn a_paragraph_goes_on_at_another_width() {
    let block = |count, attributes: &str| {
        let text = words(0, count);
        format!(
            r##"<fo:block id="p" start-indent="12pt" end-indent="6pt" border="2pt solid black" padding="3pt" text-indent="0pt" {attributes}>{text}</fo:block>"##
        )
    };
    for (count, expected) in [
        // At the old width a line and a widow would follow, but here these are two lines.
        (15, vec![vec![4, 4, 4], vec![2, 1]]),
        // Here it is a widow, so that a line of the first page goes with it.
        (13, vec![vec![4, 4], vec![2, 2, 1]]),
        (12, vec![vec![4, 4, 4]]),
    ] {
        let job = Job::new();
        // 2 + 3 + 3 x 12 + 3 + 2 is 46.
        let tree = document(&[("a", 114, 47), ("b", 78, 100)], FIRST, &block(count, ""));
        let pages = job.pages(&tree);
        assert_eq!(shape(&pages), expected, "{count}");
        assert_eq!(all_words(&pages), words(0, count));
        assert_eq!(ids(&job), [""; 0], "{count}");
        if count != 13 {
            continue;
        }
        // 7.8.16: the edges at the break are discarded.
        let first = areas(&tree, &pages[0]);
        let open = [false, false, true, false];
        assert_eq!(first, [("p".into(), ([7_000, 0, 113_000, 29_000], open))]);
        let second = areas(&tree, &pages[1]);
        let open = [true, false, false, false];
        assert_eq!(second, [("p".into(), ([7_000, 0, 77_000, 41_000], open))]);
        let places = |page| -> Vec<_> { lines(page).iter().map(|l| (l.left, l.top)).collect() };
        assert_eq!(places(&pages[0]), [(12_000, 5_000), (12_000, 17_000)]);
        assert_eq!(
            places(&pages[1]),
            [(12_000, 0), (12_000, 12_000), (12_000, 24_000)]
        );
    }

    // Edges that are retained take their place on both pages: 2 x 5 + 3 x 12 is 46.
    let retain = r#"border-before-width.conditionality="retain" border-after-width.conditionality="retain" padding-before.conditionality="retain" padding-after.conditionality="retain""#;
    let tree = document(&[("a", 114, 47), ("b", 78, 100)], FIRST, &block(15, retain));
    let pages = Job::new().pages(&tree);
    let of = |page: &PageArea| areas(&tree, page)[0].1;
    assert_eq!(of(&pages[0]), ([7_000, 0, 113_000, 46_000], [false; 4]));
    assert_eq!(of(&pages[1]), ([7_000, 0, 77_000, 34_000], [false; 4]));
}

/// Percentages, nested blocks and inline objects around a block follow the new width.
#[test]
fn everything_that_is_open_gets_the_new_width() {
    let text = words(0, 12);
    // 10% of the column; the outer block has a background only.
    let content = format!(
        r##"<fo:block id="o" background-color="#00ff00" start-indent="10%"><fo:inline color="#ff0000"><fo:block id="i" start-indent="20%" end-indent="10%" orphans="1" widows="1">{text}</fo:block></fo:inline>end</fo:block>"##
    );
    let tree = document(&[("a", 100, 24), ("b", 200, 100)], FIRST, &content);
    let job = Job::new();
    let pages = job.pages(&tree);
    // 70pt hold three words and 140pt six.
    assert_eq!(shape(&pages), [vec![3, 3], vec![6, 1]]);
    let [first, second] = [0, 1].map(|page| areas(&tree, &pages[page]));
    let edges = |found: &[(String, Area)]| -> Vec<_> {
        found
            .iter()
            .map(|(id, area)| (id.clone(), area.0))
            .collect()
    };
    assert_eq!(
        edges(&first),
        [
            ("o".to_string(), [10_000, 0, 100_000, 24_000]),
            ("i".to_string(), [20_000, 0, 90_000, 24_000]),
        ]
    );
    assert_eq!(
        edges(&second),
        [
            ("o".to_string(), [20_000, 0, 200_000, 24_000]),
            ("i".to_string(), [40_000, 0, 180_000, 12_000]),
        ]
    );
    let nodes = pages.iter().flat_map(|page| &page.nodes);
    let colours = nodes.filter_map(|node| match &node.kind {
        PageNodeKind::Text(run) => Some(run.style.text.color),
        _ => None,
    });
    let colours: Vec<Color> = colours.collect();
    let red = Color::rgb(255, 0, 0);
    assert_eq!(colours, [red, red, red, Color::rgb(0, 0, 0)]);
    assert_eq!(ids(&job), [""; 0]);
}

/// A blank page and a page for another side have the width of their own master.
#[test]
fn forced_breaks_lead_to_the_right_width() {
    // `b` holds two words in a line and `a` four.
    let (one, two) = (words(0, 4), words(4, 4));
    for (at, expected, sizes) in [
        ("page", vec![vec![4], vec![2, 2]], vec![120, 80]),
        ("even-page", vec![vec![4], vec![2, 2]], vec![120, 80]),
        (
            "odd-page",
            vec![vec![4], vec![], vec![4]],
            vec![120, 80, 120],
        ),
    ] {
        for content in [
            format!(r#"<fo:block>{one}</fo:block><fo:block break-before="{at}">{two}</fo:block>"#),
            format!(r#"<fo:block break-after="{at}">{one}</fo:block><fo:block>{two}</fo:block>"#),
        ] {
            let tree = document(&[("a", 100, 60), ("b", 60, 60)], SIDES, &content);
            let pages = Job::new().pages(&tree);
            assert_eq!(shape(&pages), expected, "{at}");
            let found: Vec<_> = pages.iter().map(|page| page.size.0 / 1_000).collect();
            assert_eq!(found, sizes, "{at}");
            let blank: Vec<_> = pages.iter().map(|page| page.nodes.is_empty()).collect();
            let empty: Vec<_> = expected.iter().map(Vec::is_empty).collect();
            assert_eq!(blank, empty, "{at}");
        }
    }
    // A break before the first block: page 1 stays blank, and page 2 has its own width.
    let content = format!(r#"<fo:block break-before="even-page">{one}</fo:block>"#);
    let tree = document(&[("a", 100, 60), ("b", 60, 60)], SIDES, &content);
    assert_eq!(shape(&Job::new().pages(&tree)), [vec![], vec![2, 2]]);
}

/// 6.4.12: which page is the last one depends on its own width.
#[test]
fn the_last_page_has_a_width_of_its_own() {
    // Pages of three lines with four words, and a last one with two words in a line
    let masters = [("a", 100, 36), ("b", 60, 36)];
    for (count, expected, events) in [
        (6, vec![vec![2, 2, 2]], vec![]),
        (18, vec![vec![4, 4, 4], vec![2, 2, 2]], vec![]),
        // Eight words fit two lines of `a`, but not three of `b`. Another page comes
        // before the last one.
        (20, vec![vec![4, 4, 4], vec![4], vec![2, 2]], vec![]),
        // Nothing is left to break.
        (3, vec![vec![3]], vec!["layout.last-page-too-small"]),
    ] {
        let job = Job::new();
        let content = format!("<fo:block>{}</fo:block>", words(0, count));
        let mut masters = masters;
        if count == 3 {
            masters[1].2 = 12;
        }
        let pages = job.pages(&document(&masters, LAST, &content));
        assert_eq!(shape(&pages), expected, "{count}");
        assert_eq!(all_words(&pages), words(0, count));
        assert_eq!(ids(&job), events, "{count}");
        let wide = pages.iter().filter(|page| page.size.0 == 120_000).count();
        let fits = usize::from(events.is_empty());
        assert_eq!(wide, pages.len() - fits, "{count}");
    }
}

/// 6.4.8: the masters are used in their order. When none is left, the last one goes on.
#[test]
fn page_masters_are_used_up() {
    let masters = [("a", 100, 24), ("b", 60, 24), ("c", 200, 24)];
    let blocks = |n: usize| r#"<fo:block break-after="page">x</fo:block>"#.repeat(n);
    let widths = |sequence: &str, count| {
        let job = Job::new();
        let pages = job.pages(&document(&masters, sequence, &blocks(count)));
        let widths: Vec<_> = pages.iter().map(|p| p.size.0 / 1_000 - 20).collect();
        (widths, ids(&job))
    };
    let twice = r#"<fo:single-page-master-reference master-reference="c"/><fo:repeatable-page-master-reference master-reference="b" maximum-repeats="2"/>"#;
    assert_eq!(widths(twice, 3), (vec![200, 60, 60], vec![]));
    let event = vec!["layout.no-page-master-left".to_string()];
    assert_eq!(widths(twice, 5), (vec![200, 60, 60, 60, 60], event.clone()));
    // Nothing comes after a run without a limit, and one of no page is skipped.
    let endless = r#"<fo:repeatable-page-master-reference master-reference="b" maximum-repeats="0"/><fo:repeatable-page-master-reference master-reference="a"/><fo:single-page-master-reference master-reference="c"/>"#;
    assert_eq!(widths(endless, 3), (vec![100, 100, 100], vec![]));
    let positions = r#"<fo:repeatable-page-master-alternatives><fo:conditional-page-master-reference master-reference="c" page-position="only"/><fo:conditional-page-master-reference master-reference="a" page-position="first"/><fo:conditional-page-master-reference master-reference="b" page-position="rest"/><fo:conditional-page-master-reference master-reference="c" page-position="last"/></fo:repeatable-page-master-alternatives>"#;
    assert_eq!(widths(positions, 1), (vec![200], vec![]));
    assert_eq!(widths(positions, 4), (vec![100, 60, 60, 200], vec![]));
    let odd = r#"<fo:repeatable-page-master-alternatives><fo:conditional-page-master-reference master-reference="a" odd-or-even="odd"/></fo:repeatable-page-master-alternatives>"#;
    assert_eq!(widths(odd, 2), (vec![100, 100], event));
}

/// 4.8: the constraint that costs least is broken, and it is reported.
#[test]
fn constraints_that_are_broken_are_reported() {
    let text = |n: usize| words(0, 4 * n);
    // Bodies of two lines with four words each
    for (content, expected, events) in [
        // Three lines cannot have two orphans and two widows.
        (
            format!("<fo:block>{}</fo:block>", text(3)),
            vec![2, 1],
            vec!["layout.too-few-lines"],
        ),
        (
            format!(r#"<fo:block widows="1">{}</fo:block>"#, text(3)),
            vec![2, 1],
            vec![],
        ),
        (
            format!(r#"<fo:block orphans="1">{}</fo:block>"#, text(3)),
            vec![1, 2],
            vec![],
        ),
        (
            format!(
                r#"<fo:block keep-together.within-page="always" orphans="1" widows="1">{}</fo:block>"#,
                text(3)
            ),
            vec![2, 1],
            vec!["layout.keep-broken"],
        ),
    ] {
        let job = Job::new();
        let tree = document(&[("a", 100, 24), ("b", 100, 24)], FIRST, &content);
        let pages = job.pages(&tree);
        let found: Vec<_> = pages.iter().map(|page| lines(page).len()).collect();
        assert_eq!(found, expected, "{content}");
        assert_eq!(ids(&job), events, "{content}");
    }
}

/// Steps for a long paragraph, or for many short ones, over pages of two widths
fn steps(pages: usize, is_long: bool) -> u64 {
    // Pages of ten lines, by turns with four and two words
    let count = pages * 30;
    let content = if is_long {
        format!("<fo:block>{}</fo:block>", vec!["abc"; count].join(" "))
    } else {
        "<fo:block>abc abc abc abc abc</fo:block>".repeat(count / 5)
    };
    let tree = document(&[("a", 100, 120), ("b", 60, 120)], SIDES, &content);
    let job = Job::new();
    WORK.with(|work| work.set(0));
    let made = job.pages(&tree);
    let steps = WORK.with(std::cell::Cell::get);
    assert_eq!(all_words(&made), vec!["abc"; count].join(" "));
    assert!(made.len() >= pages, "{}", made.len());
    assert_eq!(ids(&job), [""; 0]);
    steps
}

#[test]
fn alternating_widths_take_linear_work() {
    for is_long in [true, false] {
        let (few, many) = (steps(50, is_long), steps(200, is_long));
        assert!(many < few * 5, "{is_long}: {few} and {many} steps");
        // Only a few pages are made more than once.
        let count = 200 * 30 * 4;
        assert!(many < count * 40, "{is_long}: {many} steps");
    }
}

/// A random document of nested blocks. Returns its content and its words.
fn random_content(rng: &mut Rng) -> (String, String) {
    let (mut content, mut count, mut depth) = (String::new(), 0, 0);
    for _ in 0..3 + rng.below(12) {
        content.push_str("<fo:block");
        for (chance, name, values) in [
            (4, "start-indent", &["6pt", "10%", "12pt"][..]),
            (4, "end-indent", &["6pt", "5%"]),
            (4, "text-indent", &["12pt", "-6pt"]),
            (5, "padding", &["3pt", "1pt"]),
            (5, "border", &["1pt solid black", "2pt solid black"]),
            (3, "space-before", &["6pt", "14pt"]),
            (6, "space-after.conditionality", &["retain"]),
            (4, "space-after", &["5pt", "12pt"]),
            (6, "keep-together.within-page", &["always", "3"]),
            (6, "keep-together.within-column", &["always", "1"]),
            (6, "keep-with-next.within-page", &["always", "2"]),
            (8, "keep-with-previous.within-column", &["always", "5"]),
            (
                7,
                "break-before",
                &["page", "even-page", "odd-page", "column"],
            ),
            (9, "break-after", &["page", "odd-page"]),
            (4, "orphans", &["1", "3", "4"]),
            (4, "widows", &["1", "3", "5"]),
            (4, "text-align", &["justify", "end", "center"]),
        ] {
            if rng.one_in(chance) {
                let value = values[rng.below(values.len() as u64) as usize];
                let _ = write!(content, r#" {name}="{value}""#);
            }
        }
        content.push('>');
        if !rng.one_in(5) {
            let most = if rng.one_in(4) { 90 } else { 12 };
            let number = 1 + rng.below(most) as usize;
            content.push_str(&words(count, number));
            count += number;
        }
        depth += 1;
        while depth > 0 && !rng.one_in(3) {
            content.push_str("</fo:block>");
            depth -= 1;
            if depth > 0 && rng.one_in(3) {
                content.push_str(&words(count, 1));
                count += 1;
            }
        }
    }
    content.push_str(&"</fo:block>".repeat(depth));
    (content, words(0, count))
}

/// No text is lost or doubled at any break, lines have the width of their page, and
/// nothing is below a page.
#[test]
fn random_blocks_keep_their_text() {
    let mut turned = 0;
    for seed in 1..=600 {
        let mut rng = Rng(seed * 0x9e37_79b9);
        let (content, expected) = random_content(&mut rng);
        let sequence = [FIRST, SIDES, LAST][rng.below(3) as usize];
        let mut size = |name| {
            let width = 72 + 6 * rng.below(20) as u32;
            (name, width, 60 + 5 * rng.below(20) as u32)
        };
        let masters = [size("a"), size("b")];
        let job = Job::new();
        let pages = job.pages(&document(&masters, sequence, &content));
        assert_eq!(all_words(&pages), expected, "seed {seed}: {content}");
        let widths: Vec<_> = pages.iter().map(|page| page.size.0).collect();
        turned += usize::from(widths.windows(2).any(|pair| pair[0] != pair[1]));
        for (number, page) in pages.iter().enumerate() {
            let (width, height) = (page.size.0 - 20_000, page.size.1 - 20_000);
            for line in lines(page) {
                // A hanging indent of 6pt
                assert!(
                    line.left >= -6_000 && line.right <= width,
                    "seed {seed}, page {number} of width {width}: {line:?}"
                );
                assert!(
                    line.top >= 0 && line.top + line.height <= height,
                    "seed {seed}, page {number} of height {height}: {line:?}"
                );
            }
        }
    }
    assert!(turned > 200, "{turned}");
}

/// Pieces of text with their widths in characters. The font has no ideographs; the mark
/// for one is as wide as the font is high, 10pt.
const PIECES: [(&str, usize); 9] = [
    ("abcdefg", 7),
    ("ab-cd", 5),
    ("&#160;a&#160;&#160;b", 5),
    ("soft\u{AD}ware", 8),
    ("<fo:inline color=\"red\">in li</fo:inline>ne", 7),
    ("日本語", 5),
    ("a", 1),
    ("<fo:inline font-weight=\"bold\">bold</fo:inline>", 4),
    ("&#x3A9;mega", 5),
];

/// A break in a paragraph takes away what a line end takes away, and nothing else.
#[test]
fn a_rest_begins_where_the_page_before_ends() {
    let visible = |text: &str| -> String {
        let is_visible = |c: &char| !matches!(c, ' ' | '\n' | '\u{AD}');
        text.chars().filter(is_visible).collect()
    };
    for seed in 1..=80 {
        let mut rng = Rng(seed * 0x1234_5679);
        // Lines that end at a line feed have the same pieces on every page of 16 to 22
        // characters. Without line feeds, only the text as a whole is known.
        let is_fixed = seed % 2 == 0;
        let (mut content, mut line) = (String::new(), 0);
        for _ in 0..100 + rng.below(200) {
            let (piece, len) = PIECES[rng.below(PIECES.len() as u64) as usize];
            if is_fixed && line + 1 + len > 16 {
                content.push('\n');
                line = 0;
            } else if line > 0 {
                content.push(' ');
                line += 1;
            }
            content.push_str(piece);
            line += len;
        }
        let content = format!(r#"<fo:block linefeed-treatment="preserve">{content}</fo:block>"#);
        let text = |sequence| {
            let job = Job::new();
            let tree = document(&[("a", 100, 60), ("b", 132, 60)], sequence, &content);
            let pages = job.pages(&tree);
            let lines: Vec<_> = pages.iter().flat_map(lines).map(|l| l.text).collect();
            (lines, ids(&job))
        };
        let same = r#"<fo:repeatable-page-master-reference master-reference="a"/>"#;
        let [(whole, few), (parts, many)] = [same, SIDES].map(text);
        if is_fixed {
            assert_eq!(whole, parts, "seed {seed}");
        }
        assert_eq!(
            visible(&whole.concat()),
            visible(&parts.concat()),
            "seed {seed}"
        );
        // The characters without a glyph are reported as often as before.
        assert_eq!(few, many, "seed {seed}");
    }
}

/// A word that goes on after a page break is broken, and reported once.
#[test]
fn a_long_word_goes_on_at_another_width() {
    let word: String = ('a'..='z').cycle().take(100).collect();
    let job = Job::new();
    let content = format!("<fo:block>{word}</fo:block>");
    let tree = document(&[("a", 60, 24), ("b", 120, 24)], SIDES, &content);
    let pages = job.pages(&tree);
    let text: String = pages.iter().flat_map(lines).map(|line| line.text).collect();
    assert_eq!(text, word);
    assert!(pages.len() > 2);
    assert_eq!(ids(&job), ["layout.word-broken"]);
    assert_eq!(job.services().ctx.summary().count(Severity::Warning), 1);
}

/// Too few lines on one side of a break are exactly what is reported.
#[test]
fn widows_and_orphans_are_counted_at_their_own_width() {
    let (mut broken, mut breaks, mut avoidable) = (0, 0, 0);
    for seed in 1..=400 {
        let mut rng = Rng(seed * 0x0765_4321);
        let count = 1 + rng.below(80) as usize;
        let [orphans, widows] = [(); 2].map(|()| 1 + rng.below(4) as usize);
        let mut size = |name| {
            let lines = 2 + rng.below(7) as u32;
            (name, 42 + 24 * rng.below(6) as u32, 12 * lines)
        };
        let masters = [size("a"), size("b")];
        let sequence = [FIRST, SIDES, LAST][rng.below(3) as usize];
        let text = words(0, count);
        let content =
            format!(r#"<fo:block orphans="{orphans}" widows="{widows}">{text}</fo:block>"#);
        let job = Job::new();
        let pages = job.pages(&document(&masters, sequence, &content));
        assert_eq!(all_words(&pages), text, "seed {seed}");
        let counts: Vec<_> = pages.iter().map(|page| lines(page).len()).collect();
        let (mut before, mut left, mut expected) = (0, count, 0);
        for (page, words) in shape(&pages).iter().enumerate().take(pages.len() - 1) {
            before += words.len();
            left -= words.iter().sum::<usize>();
            breaks += 1;
            // The lines that the text would have if all of it had the next width
            let after = left.div_ceil((pages[page + 1].size.0 as usize - 14_000) / 24_000);
            expected += usize::from(before < orphans || after < widows);
        }
        // An event about the same paragraph is delivered once, but counted.
        let others = ids(&job)
            .iter()
            .filter(|id| *id != "layout.too-few-lines")
            .count();
        let events = job.services().ctx.summary().count(Severity::Warning);
        assert_eq!(
            events,
            (expected + others) as u64,
            "seed {seed}: {counts:?} {content}"
        );
        broken += expected;
        // If every page has place for the orphans and widows of the wider one, there is
        // always a way without any.
        let words_of = |(_, width, _): (&str, u32, u32)| (width as usize + 6) / 24;
        let least = masters
            .map(|m| words_of(m) * m.2 as usize / 12)
            .into_iter()
            .min();
        let widest = masters.map(words_of).into_iter().max();
        let needed = widest.map(|words| words * (orphans + widows));
        if sequence != LAST && least >= needed && Some(count) >= needed && counts.len() > 1 {
            assert_eq!(expected, 0, "seed {seed}: {counts:?} {content}");
            avoidable += 1;
        }
    }
    let found = (breaks, broken, avoidable);
    assert!(breaks > 500 && broken > 50 && avoidable > 20, "{found:?}");
}

/// A number that no paragraph has does not make every page lay out the whole rest.
#[test]
fn a_large_number_of_widows_takes_linear_work() {
    let steps = |count: usize| {
        let text = vec!["abc"; count].join(" ");
        let content = format!(r#"<fo:block widows="1000000">{text}</fo:block>"#);
        let tree = document(&[("a", 100, 120), ("b", 60, 120)], SIDES, &content);
        let job = Job::new();
        WORK.with(|work| work.set(0));
        let pages = job.pages(&tree);
        assert_eq!(all_words(&pages), text);
        // Every break is reported.
        let breaks = pages.len() as u64 - 1;
        assert_eq!(
            job.services().ctx.summary().count(Severity::Warning),
            breaks
        );
        WORK.with(std::cell::Cell::get)
    };
    let (few, many) = (steps(1_000), steps(4_000));
    assert!(many < few * 6, "{few} and {many} steps");
}

/// What is on a page is what a document with only the rest of the text begins with, laid
/// out at the width of this page alone.
#[test]
fn a_page_is_like_the_first_one_of_the_rest() {
    let same = r#"<fo:repeatable-page-master-reference master-reference="a"/>"#;
    let (mut compared, mut different) = (0, 0);
    for seed in 1..=100 {
        let mut rng = Rng(seed * 0x1357_9bdf);
        let word = |number| {
            let len = 1 + rng.below(9) as usize;
            format!("{number}{}", &"abcdefghi"[..len])
        };
        let text: Vec<_> = (0..120).map(word).collect();
        let align = ["start", "justify", "end"][rng.below(3) as usize];
        let others = [
            "",
            r#"last-line-end-indent="20pt""#,
            r#"start-indent="11pt""#,
        ];
        let others = others[rng.below(3) as usize];
        let mut size = |name| {
            let height = 36 + 12 * rng.below(6) as u32;
            (name, 90 + rng.below(150) as u32, height)
        };
        let masters = [size("a"), size("b")];
        let block = |words: &[String]| {
            let words = words.join(" ");
            format!(
                r#"<fo:block orphans="1" widows="1" text-align="{align}" {others}>{words}</fo:block>"#
            )
        };
        let pages = Job::new().pages(&document(&masters, SIDES, &block(&text)));
        let mut from = 0;
        for (number, page) in pages.iter().enumerate() {
            let found = lines(page);
            let alone = [("a", masters[number % 2].1, 5_000)];
            let rest = Job::new().pages(&document(&alone, same, &block(&text[from..])));
            let rest = lines(&rest[0]);
            compared += 1;
            // Which lines are best depends a little on the text far behind them, which is
            // not looked at.
            different += usize::from(found != rest[..found.len()]);
            let words = found.iter().map(|l| l.text.split_whitespace().count());
            from += words.sum::<usize>();
        }
        assert_eq!(from, text.len(), "seed {seed}");
    }
    let found = (compared, different);
    assert!(compared > 500 && different * 50 < compared, "{found:?}");
}

/// Breaks between empty blocks, and blocks inside of inline objects that go on
#[test]
fn random_empty_blocks_and_inlines_keep_their_text() {
    const ATTRIBUTES: [&str; 7] = [
        "",
        r#"break-before="page""#,
        r#"break-after="even-page""#,
        r#"break-before="odd-page""#,
        r#"space-before="7pt" space-before.conditionality="retain""#,
        r#"padding="2pt" border="1pt solid red""#,
        r#"keep-with-next="always""#,
    ];
    for seed in 1..=120 {
        let mut rng = Rng(seed * 0x2468_ace1);
        let (mut content, mut open, mut count) = (String::new(), Vec::new(), 0);
        for _ in 0..60 {
            match rng.below(9) {
                0 | 1 => {
                    let attributes = ATTRIBUTES[rng.below(7) as usize];
                    let _ = write!(content, "<fo:block {attributes}>");
                    open.push("</fo:block>");
                }
                2 => {
                    content.push_str(r#"<fo:inline color="red">"#);
                    open.push("</fo:inline>");
                }
                3..=5 => content.push_str(open.pop().unwrap_or_default()),
                6 => content.push_str(r#"<fo:block break-before="page"/>"#),
                _ => {
                    let number = 1 + rng.below(25) as usize;
                    let _ = write!(content, "{} ", words(count, number));
                    count += number;
                }
            }
        }
        open.iter().rev().for_each(|end| content.push_str(end));
        let content = format!("<fo:block>{content}</fo:block>");
        let width = 60 + 6 * rng.below(20) as u32;
        for sequence in [FIRST, SIDES, LAST] {
            let tree = document(&[("a", 100, 60), ("b", width, 50)], sequence, &content);
            let pages = Job::new().pages(&tree);
            assert_eq!(all_words(&pages), words(0, count), "seed {seed}: {content}");
        }
    }
}

/// If the source does not know how a box was made, the text behind it would be lost.
#[test]
fn an_unknown_place_is_an_error() {
    let tree = document(&[("a", 100, 60)], FIRST, "<fo:block>abc</fo:block>");
    let is_flow = |data: &FoNodeData| matches!(data, FoNodeData::Flow { .. });
    let flow = tree.iter().find(|(_, node)| is_flow(&node.data));
    let flow = flow.expect("test: a flow").0;
    let job = Job::new();
    let (mut inserts, mut ids, markers) = Default::default();
    let mut cx = LayoutContext {
        tree: &tree,
        services: job.services(),
        inserts: &mut inserts,
        ids: &mut ids,
        markers: &markers,
        numbers: crate::flow::Numbers::default(),
    };
    let measure = Measure {
        column: 100_000,
        span: 100_000,
    };
    let mut source = FlowSource::new(&tree, flow, measure, &mut cx);
    let place = Resume {
        joint: 7,
        node: flow,
        offset: 0,
        cells: Vec::new(),
        lines_before: 0,
    };
    let error = source.resume(&place, measure).expect_err("test: unknown");
    assert_eq!(
        error.to_string(),
        "Layout error: box 7 cannot be made at another width"
    );
}

/// For the time that it takes, in a release build
#[test]
#[ignore = "measures time"]
fn thousands_of_pages_of_alternating_widths() {
    for is_long in [true, false] {
        for pages in [500, 2_000] {
            let start = std::time::Instant::now();
            let steps = steps(pages, is_long);
            let time = start.elapsed();
            println!("{pages} pages, {is_long}: {steps} steps in {time:?}");
            assert!(time.as_secs_f64() < 5.0);
        }
    }
}
