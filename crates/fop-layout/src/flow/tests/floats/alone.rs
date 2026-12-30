//! Floats in blocks without text, and page breaks around them

use super::super::containers::{at, boxes, starts};
use super::super::references::{flow, quiet};
use super::super::support::Rng;
use super::float;
use crate::flow::inline::collect::WORK;
use std::fmt::Write;

/// How many documents [`breaks_divide_words_floats_and_nothing`] makes
const SEEDS: u64 = 400;

/// The lines of every page. Every float is there once.
fn pages(size: (u32, u32), content: &str) -> Vec<Vec<(String, f64, f64)>> {
    let pages = quiet(&flow(size, content));
    (0..pages.pages.len())
        .map(|page| starts(&pages, page))
        .collect()
}

/// A float stays before the break behind the block that it is anchored in, or around that,
/// also if it begins a page itself.
#[test]
fn a_break_behind_a_float() {
    let content = |height| {
        format!(
            r#"<fo:block break-after="page"><fo:block>x</fo:block><fo:block>y</fo:block><fo:block id="i">{}</fo:block></fo:block><fo:block>z</fo:block>"#,
            float(r#"float="start""#, height)
        )
    };
    let tree = flow((120, 96), &content(24));
    let found = quiet(&tree);
    assert_eq!(found.pages.len(), 2);
    assert_eq!(
        starts(&found, 0),
        [
            at("x", 10.0, 10.0),
            at("y", 10.0, 22.0),
            // In the middle of a line that is 24pt high
            at("FFFF", 10.0, 34.0),
        ]
    );
    assert_eq!(starts(&found, 1), [at("z", 10.0, 10.0)]);
    assert_eq!(found.id("i").0, 1);

    // 22pt are left below "y", and the float needs 30pt.
    let tree = flow((120, 46), &content(30));
    let found = quiet(&tree);
    assert_eq!(found.pages.len(), 3);
    assert_eq!(starts(&found, 1), [at("FFFF", 10.0, 10.0)]);
    assert_eq!(starts(&found, 2), [at("z", 10.0, 10.0)]);
    assert_eq!(found.id("i").0, 2);
}

/// A float goes behind the break in front of the block that it is anchored in, with or
/// without something that follows it. It is painted after that, because the background of a
/// block beside it would cover it otherwise.
#[test]
fn a_break_in_front_of_a_float() {
    let float = float(r#"float="start""#, 24);
    let begins = format!(r#"<fo:block break-before="page">{float}"#);
    let (x, one) = (at("x", 10.0, 10.0), at("FFFF", 10.0, 10.0));
    let block = "<fo:block>x</fo:block>";
    assert_eq!(
        pages((120, 96), &format!("{block}{begins}</fo:block>")),
        [vec![x.clone()], vec![one.clone()]]
    );
    // An empty block between two breaks has a page.
    let empty = r#"<fo:block break-before="page"/>"#;
    let container = "<fo:block-container><fo:block>y</fo:block></fo:block-container>";
    let y = at("y", 34.0, 10.0);
    assert_eq!(
        pages(
            (120, 96),
            &format!("{block}{empty}{begins}{container}</fo:block>")
        ),
        [vec![x], vec![], vec![y.clone(), one.clone()]]
    );
    // The first break of a flow has nothing in front of it.
    assert_eq!(
        pages(
            (120, 96),
            &format!("<fo:block/>{begins}{container}</fo:block>")
        ),
        [vec![y, one.clone()]]
    );
    // The empty block has a page, and the float in the text behind it is not on that one.
    assert_eq!(
        pages(
            (120, 96),
            &format!(
                r#"<fo:block break-before="page"><fo:block break-after="page"/>{float}z</fo:block>"#
            )
        ),
        [vec![], vec![at("z", 34.0, 10.0), one]]
    );
}

/// A float that a block clears is placed when that block begins. It is before the break
/// behind the block, and a container in front of the block is there once.
#[test]
fn a_float_that_is_cleared_in_front_of_a_break() {
    let float = float(r#"float="start""#, 24);
    let found = pages(
        (120, 96),
        &format!(
            r#"<fo:block>x</fo:block><fo:block>{float}</fo:block><fo:block-container absolute-position="absolute" width="12pt"><fo:block>p</fo:block></fo:block-container><fo:block clear="both" break-after="page"/><fo:block/>"#
        ),
    );
    let on_first = [at("x", 10.0, 10.0), at("FFFF", 10.0, 22.0)];
    assert_eq!(found[0][..2], on_first);
    let all: Vec<_> = found.iter().flatten().map(|line| &line.0).collect();
    assert_eq!(all, ["x", "FFFF", "p"]);
}

/// 10 floats of 24pt below each other, without any text, each in a block of its own or all in
/// one. After every three of them a page of 96pt can end; the last one fits below those
/// before it.
#[test]
fn floats_without_text_fill_several_pages() {
    let float = float(r#"float="start" clear="both""#, 24);
    let apart = format!("<fo:block>{float}</fo:block>").repeat(10);
    let together = format!("<fo:block>{}</fo:block>", float.repeat(10));
    let page = |count: usize| -> Vec<_> {
        let tops = [10.0, 34.0, 58.0, 82.0];
        tops[..count]
            .iter()
            .map(|&top| at("FFFF", 10.0, top))
            .collect()
    };
    for content in [apart, together] {
        assert_eq!(pages((120, 96), &content), [page(3), page(3), page(4)]);
    }
}

/// Blocks with a word, with a float or without anything, in each other and with words and
/// floats between them, with breaks, and the
/// page that each word has to be on. Breaks between the same two of them are one break. The
/// first one has no effect if nothing with content is in front of it, and one behind the last
/// block has none. Two others have a page between them, whatever is there.
struct Breaks {
    rng: Rng,
    fo: String,
    /// The page of each word, and of what is next
    words: Vec<usize>,
    page: usize,
    /// Whether nothing has been before, and whether a break is before what is next
    is_first: bool,
    is_break: bool,
}

impl Breaks {
    /// Begins a new page if there is a break.
    fn next(&mut self, is_empty: bool) {
        self.page += usize::from(self.is_break && !self.is_first);
        self.is_first &= !self.is_break && is_empty;
        self.is_break = false;
    }

    fn word(&mut self, is_float: bool) {
        self.next(false);
        let word = format!(" {:03} ", self.words.len());
        self.words.push(self.page);
        let (begin, end) = if is_float {
            (
                r#"<fo:float float="start"><fo:block>"#,
                "</fo:block></fo:float>",
            )
        } else {
            ("", "")
        };
        self.fo.extend([begin, &word, end]);
    }

    fn blocks(&mut self, depth: u32) {
        for _ in 0..=self.rng.below(4) {
            if depth > 0 && self.rng.one_in(5) {
                self.word(self.rng.0.is_multiple_of(2));
                continue;
            }
            let [before, after] = [(); 2].map(|()| self.rng.one_in(4));
            self.is_break |= before;
            self.fo.push_str("<fo:block");
            for (name, _) in [("before", before), ("after", after)]
                .iter()
                .filter(|b| b.1)
            {
                write!(self.fo, r#" break-{name}="page""#).expect("test: written");
            }
            self.fo.push('>');
            let kind = self.rng.below(5);
            if kind < 2 && depth < 3 {
                self.blocks(depth + 1);
            } else {
                match kind {
                    0 | 2 => self.next(true),
                    _ => self.word(kind != 4),
                }
            }
            self.fo.push_str("</fo:block>");
            self.is_break |= after;
        }
    }
}

#[test]
fn breaks_divide_words_floats_and_nothing() {
    for seed in 1..=SEEDS {
        let mut model = Breaks {
            rng: Rng(seed * 0x9E37_79B9 + 5),
            fo: String::new(),
            words: Vec::new(),
            page: 0,
            is_first: true,
            is_break: false,
        };
        model.blocks(0);
        let mut expected = vec![Vec::new(); model.page + 1];
        for (word, page) in model.words.iter().enumerate() {
            expected[*page].push(format!("{word:03}"));
        }
        let mut found: Vec<Vec<_>> = pages((400, 900), &model.fo)
            .into_iter()
            .map(|lines| {
                let words = lines.iter().flat_map(|line| line.0.split(' '));
                words.map(str::to_owned).collect()
            })
            .collect();
        // Floats are painted before or after the text beside them.
        found.iter_mut().for_each(|words| words.sort());
        assert_eq!(found, expected, "seed {seed}: {}", model.fo);
    }
}

/// A container has a part on each page where a float in it is. On the first one it stands
/// beside the 24pt of another float.
#[test]
fn a_container_that_begins_with_a_float() {
    let content = format!(
        r#"<fo:block>{}<fo:block-container id="c"><fo:block>{}<fo:block break-before="page">x</fo:block></fo:block></fo:block-container></fo:block>"#,
        float(r#"float="end""#, 12),
        float(r#"id="f" float="start""#, 24)
    );
    let tree = flow((120, 96), &content);
    let found = quiet(&tree);
    assert_eq!(boxes(&tree, &found, 0, "r"), [[10.0, 10.0, 24.0, 24.0]]);
    assert_eq!(boxes(&tree, &found, 0, "c"), [[10.0, 10.0, 96.0, 24.0]]);
    assert_eq!(boxes(&tree, &found, 1, "c"), [[10.0, 10.0, 120.0, 12.0]]);
}

/// Shortened from longer random documents: which words are on which page
#[test]
fn breaks_around_floats_and_empty_blocks() {
    let float =
        |word: &str| format!(r#"<fo:float float="start"><fo:block>{word}</fo:block></fo:float>"#);
    let [a, b, c] = ["a", "b", "c"].map(float);
    let (before, after) = (r#"break-before="page""#, r#"break-after="page""#);
    for (content, expected) in [
        // The block around "a" and "b" goes on behind the empty one. The last block is empty
        // and has a page.
        (
            format!(
                "<fo:block>x</fo:block><fo:block {before}>{a}<fo:block {before}/>{b}</fo:block><fo:block {after}/><fo:block/>"
            ),
            vec!["x", "a", "b", ""],
        ),
        // The empty block between "b" and "y" has no page, since there is one break.
        (
            format!(
                "<fo:block>x<fo:block {before}>{a}<fo:block {before}/></fo:block>{b}</fo:block><fo:block><fo:block {before}/>{c}y</fo:block>"
            ),
            vec!["x", "a", "b", "cy"],
        ),
        // No empty block is between the breaks around "a".
        (
            format!("<fo:block><fo:block {after}>x</fo:block>{a}</fo:block><fo:block {before}>y</fo:block>"),
            vec!["x", "a", "y"],
        ),
        // Every float has a page of its own.
        (
            format!("<fo:block {after}>{a}</fo:block><fo:block {after}>{b}</fo:block><fo:block {after}>{c}</fo:block>"),
            vec!["a", "b", "c"],
        ),
        // The break behind the outer block is not in front of "b".
        (
            format!("<fo:block>x</fo:block><fo:block {after}><fo:block {before}>{a}</fo:block><fo:block>{b}</fo:block></fo:block>"),
            vec!["x", "ab"],
        ),
    ] {
        let found: Vec<String> = pages((400, 900), &content)
            .into_iter()
            .map(|lines| {
                let mut words: Vec<_> = lines.into_iter().map(|line| line.0).collect();
                words.sort();
                words.concat()
            })
            .collect();
        assert_eq!(found, expected, "{content}");
    }
}

/// Boxes that have only floats have no height. A page is not read further than it can go.
#[test]
fn many_floats_without_text() {
    let float = |clear: &str| float(&format!(r#"float="start" clear="{clear}""#), 12);
    for part in [
        format!(
            r#"<fo:block break-after="page">{}</fo:block>"#,
            float("none")
        ),
        format!("<fo:block>{}</fo:block>", float("both")),
        float("both"),
    ] {
        let work = |count: usize| {
            let tree = flow(
                (120, 96),
                &format!("<fo:block>{}</fo:block>", part.repeat(count)),
            );
            WORK.with(|work| work.set(0));
            quiet(&tree);
            WORK.with(std::cell::Cell::get)
        };
        let (short, long) = (work(50), work(200));
        assert!(long <= short * 5, "{short} {long}: {part}");
    }
}
