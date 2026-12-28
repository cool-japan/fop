//! Random documents with floats and containers: no text is lost or doubled, none is over a
//! float, and none is outside of its area or container unless that has been reported
//!
//! Every word has four characters and a number of its own; those in floats begin with `f`.

use super::super::containers::boxes;
use super::super::references::{alternating, events, flow, sequence, with_masters, Pages};
use super::super::support::{in_parallel, Rng};
use crate::flow::inline::collect::WORK;
use std::fmt::Write;
use std::ops::Range;

struct Content {
    rng: Rng,
    fo: String,
    words: Vec<String>,
    /// The words that each container has; its id is `c` and its number.
    containers: Vec<Range<usize>>,
    /// Whether text can be over a float because that is asked for
    is_overlaid: bool,
    /// Whether words can stand side by side, so that lines have no order
    is_beside: bool,
}

impl Content {
    fn random(seed: u64) -> Self {
        let mut content = Self {
            rng: Rng(seed * 0x9E37_79B9 + 7),
            fo: String::new(),
            words: Vec::new(),
            containers: Vec::new(),
            is_overlaid: false,
            is_beside: false,
        };
        while content.words.len() < 40 {
            content.block(0);
        }
        content
    }

    fn text(&mut self, most: u64, kind: char) {
        for _ in 0..=self.rng.below(most) {
            let word = format!("{kind}{:03}", self.words.len());
            self.fo.push(' ');
            self.fo.push_str(&word);
            self.words.push(word);
        }
        self.fo.push(' ');
    }

    fn one_of(&mut self, values: &[&'static str]) -> &'static str {
        values[self.rng.below(values.len() as u64) as usize]
    }

    fn float(&mut self) {
        let side = self.one_of(&["start", "end", "left", "right", "inside", "outside"]);
        let clear = self.one_of(&["none", "none", "none", "both", "start", "end"]);
        write!(self.fo, r#"<fo:float float="{side}" clear="{clear}">"#).expect("test: written");
        for _ in 0..=self.rng.below(3) {
            let space = self.rng.below(8);
            write!(
                self.fo,
                r#"<fo:block start-indent="0pt" end-indent="0pt" text-indent="0pt" space-before="{space}pt">"#
            )
            .expect("test: written");
            self.text(2, 'f');
            self.fo.push_str("</fo:block>");
        }
        self.fo.push_str("</fo:float>");
    }

    fn block(&mut self, depth: u32) {
        let displace = self.one_of(&["auto", "auto", "line", "indent", "block", "none"]);
        let displace = if self.rng.one_in(3) { displace } else { "auto" };
        self.is_overlaid |= displace == "none";
        let clear = self.one_of(&["none", "none", "none", "both", "start", "end"]);
        let [start, end, indent] = [3, 3, 2].map(|most| 6 * self.rng.below(most));
        let [space, padding] = [9, 4].map(|most| self.rng.below(most));
        write!(
            self.fo,
            r#"<fo:block start-indent="{start}pt" end-indent="{end}pt" text-indent="{indent}pt" space-before="{space}pt" space-after.maximum="{space}pt" padding-before="{padding}pt" intrusion-displace="{displace}" clear="{clear}""#
        )
        .expect("test: written");
        if self.rng.one_in(12) {
            self.fo.push_str(r#" break-before="page""#);
        }
        self.fo.push('>');
        for _ in 0..=self.rng.below(4) {
            match self.rng.below(9) {
                0..=2 => self.float(),
                3 if depth < 3 => self.block(depth + 1),
                4 if depth < 2 => self.container(depth + 1),
                5 if depth < 2 => self.item(),
                6 if depth < 2 => self.table(),
                _ => self.text(12, 'w'),
            }
        }
        self.fo.push_str("</fo:block>");
    }

    fn container(&mut self, depth: u32) {
        let width = self.one_of(&["", r#" width="100pt""#, r#" width="60%""#]);
        let height = self.one_of(&["", "", "", r#" height="90pt""#]);
        let (number, first) = (self.containers.len(), self.words.len());
        self.containers.push(first..first);
        write!(
            self.fo,
            r#"<fo:block-container id="c{number}" start-indent="0pt" end-indent="0pt"{width}{height}>"#
        )
        .expect("test: written");
        for _ in 0..=self.rng.below(2) {
            self.block(depth.max(2));
        }
        self.fo.push_str("</fo:block-container>");
        self.containers[number].end = self.words.len();
    }

    fn item(&mut self) {
        self.is_beside = true;
        self.fo.push_str(r#"<fo:list-block start-indent="0pt" end-indent="0pt" text-indent="0pt" provisional-distance-between-starts="36pt" provisional-label-separation="6pt"><fo:list-item><fo:list-item-label end-indent="label-end()"><fo:block>"#);
        self.text(1, 'w');
        self.fo.push_str(r#"</fo:block></fo:list-item-label><fo:list-item-body start-indent="body-start()"><fo:block>"#);
        self.text(9, 'w');
        self.fo
            .push_str("</fo:block></fo:list-item-body></fo:list-item></fo:list-block>");
    }

    fn table(&mut self) {
        self.is_beside = true;
        self.fo.push_str(r#"<fo:table start-indent="0pt" end-indent="0pt" text-indent="0pt" width="120pt"><fo:table-column column-width="60pt"/><fo:table-column column-width="60pt"/><fo:table-body><fo:table-row>"#);
        for _ in 0..2 {
            self.fo.push_str("<fo:table-cell><fo:block>");
            if self.rng.one_in(2) {
                self.fo.push_str(r#"<fo:float float="end"><fo:block>"#);
                self.text(1, 'f');
                self.fo.push_str("</fo:block></fo:float>");
            }
            self.text(5, 'w');
            self.fo.push_str("</fo:block></fo:table-cell>");
        }
        self.fo
            .push_str("</fo:table-row></fo:table-body></fo:table>");
    }
}

/// Blocks, lists, tables and containers with floats
pub(in crate::flow::tests) fn random_floats(seed: u64) -> String {
    Content::random(seed).fo
}

/// The words of a page with their rectangles, 12pt high. A word that has been broken is one
/// for each of its parts.
fn words(pages: &Pages, page: usize) -> Vec<(String, [f64; 4])> {
    let mut words = Vec::new();
    for (text, start, _, top) in pages.lines(page) {
        let mut at = start;
        for word in text.split(' ') {
            let end = at + 6.0 * word.len() as f64;
            if !word.is_empty() {
                words.push((word.to_owned(), [at, top, end, top + 12.0]));
            }
            at = end + 6.0;
        }
    }
    words
}

/// What is between two columns, in points
const GAP: u32 = 20;

/// Checks a document on pages with columns of these sizes, the odd and the even ones. Tells
/// whether nothing has been reported.
fn check(seed: u64, sizes: [(u32, u32); 2], columns: u32) -> bool {
    let content = Content::random(seed);
    let sequence = sequence("", "", &content.fo);
    let regions = format!(r#"<fo:region-body column-count="{columns}" column-gap="{GAP}pt"/>"#);
    let pages = sizes.map(|(width, height)| (columns * (width + GAP) - GAP, height));
    let tree = alternating(pages, &regions, &sequence);
    let (pages, found) = events(&tree);
    let context = || {
        format!(
            "seed {seed}, {columns} of {sizes:?}, {found:?}\n{}",
            content.fo
        )
    };

    let of_page: Vec<_> = (0..pages.pages.len())
        .map(|page| words(&pages, page))
        .collect();
    let mut all: Vec<&str> = of_page
        .iter()
        .flatten()
        .map(|(word, _)| word.as_str())
        .collect();
    if found.iter().any(|(id, _)| id == "layout.word-broken") {
        // It is not known which parts belong together.
        let sorted = |words: &[&str]| {
            let mut all: Vec<char> = words.iter().flat_map(|word| word.chars()).collect();
            all.sort_unstable();
            all
        };
        let given: Vec<&str> = content.words.iter().map(String::as_str).collect();
        assert_eq!(sorted(&all), sorted(&given), "{}", context());
        return false;
    }
    if !content.is_beside {
        let flow = all.iter().filter(|word| word.starts_with('w'));
        assert!(flow.is_sorted(), "{}", context());
    }
    // Their numbers are in the order of the document.
    all.sort_unstable_by_key(|word| &word[1..]);
    assert_eq!(all, content.words, "{}", context());

    if !found.is_empty() {
        return false;
    }
    for (page, words) in of_page.iter().enumerate() {
        let (width, height) = sizes[page % 2];
        let bottom = 10.01 + f64::from(height);
        for (word, [left, top, right, end]) in words {
            let is_in = |column: u32| {
                let start = 10.0 + f64::from(column * (width + GAP));
                *left >= start - 0.01 && *right <= start + f64::from(width) + 0.01
            };
            assert!(
                (0..columns).any(is_in) && *top >= 9.99 && *end <= bottom,
                "{word} at {left} {top}: {}",
                context()
            );
        }
        for (number, held) in content.containers.iter().enumerate() {
            let boxes = boxes(&tree, &pages, page, &format!("c{number}"));
            for (word, [left, top, right, end]) in words {
                let is_held = held.contains(&word[1..].parse().expect("test: a number"));
                let is_inside = |area: &[f64; 4]| {
                    let [x, y, width, height] = *area;
                    *left >= x - 0.01
                        && *top >= y - 0.01
                        && *right <= x + width + 0.01
                        && *end <= y + height + 0.01
                };
                assert!(
                    !is_held || boxes.iter().any(is_inside),
                    "{word} at {left} {top} is outside of c{number} {boxes:?}: {}",
                    context()
                );
            }
        }
        for (number, (word, a)) in words.iter().enumerate() {
            for (other, b) in &words[..number] {
                let is_apart = (0..2)
                    .any(|axis| a[axis] >= b[axis + 2] - 0.01 || b[axis] >= a[axis + 2] - 0.01);
                assert!(
                    is_apart || content.is_overlaid,
                    "{word} is over {other}: {}",
                    context()
                );
            }
        }
    }
    true
}

#[test]
fn random_documents_keep_their_text() {
    let mut quiet = 0;
    for seed in 1..=80 {
        for sizes in [
            [(180, 400); 2],
            [(180, 100); 2],
            [(180, 60); 2],
            [(180, 100), (150, 90)],
        ] {
            quiet += u32::from(check(seed, sizes, 1));
        }
    }
    // Most of them have nothing that sticks out.
    assert!(quiet > 160, "{quiet}");
}

/// The text after the end of a column has nothing of the floats before it beside it, and is laid
/// out again, on the same page or on one of another width.
#[test]
fn random_documents_keep_their_text_in_columns() {
    let quiet = in_parallel(1..=300, |seed| {
        let sizes = [
            [(180, 200); 2],
            [(180, 100); 2],
            [(180, 60); 2],
            [(180, 100), (150, 90)],
        ];
        let columns = 2 + (seed % 2) as u32;
        let quiet = sizes.map(|sizes| u32::from(check(seed, sizes, columns)));
        quiet.iter().sum::<u32>()
    });
    let quiet: u32 = quiet.iter().sum();
    assert!(quiet > 600, "{quiet}");
}

/// Parts with floats, of which some are over all columns, below a heading over all of them or in
/// a column of their own, on pages of different sizes: no word is lost or over another one.
#[test]
fn random_sections_are_below_the_floats_before_them() {
    let counts = in_parallel(1..=600, |seed| {
        let mut rng = Rng(seed * 0x9E37_79B9 + 17);
        let (mut fo, mut expected) = (String::new(), Vec::new());
        for part in 0..2 + rng.below(3) {
            let content = Content::random(5 * seed + part);
            // Nothing is over something else because that is asked for.
            let text = content.fo.replace(r#"="none""#, r#"="auto""#);
            let text = text.replace(r#"clear="auto""#, r#"clear="none""#);
            let text = text.replace(r#" height="90pt""#, "");
            let text = text.replace("id=\"c", &format!("id=\"p{part}-"));
            fo += &match rng.below(4) {
                0 => format!(r#"<fo:block span="all">{text}</fo:block>"#),
                1 => {
                    expected.push("heading".to_owned());
                    format!(r#"<fo:block span="all">heading</fo:block>{text}"#)
                }
                2 => format!(r#"<fo:block break-before="column">{text}</fo:block>"#),
                _ => text,
            };
            expected.extend(content.words);
        }
        let masters = ["last", "odd", "even"].map(|name| {
            let count = 1 + rng.below(3) as u32;
            let width = [180, 200][rng.below(2) as usize];
            let height = 60 + 10 * rng.below(12) as u32;
            let size = (count * (width + GAP) - GAP, height);
            let regions =
                format!(r#"<fo:region-body column-count="{count}" column-gap="{GAP}pt"/>"#);
            (name, size, regions)
        });
        let masters = &masters[rng.below(2) as usize..];
        let (pages, found) = events(&with_masters(masters, &sequence("", "", &fo)));
        let context = format!("seed {seed}: {masters:?} {found:?}\n{fo}");
        assert!(
            !found.iter().any(|(id, _)| id == "layout.word-broken"),
            "{context}"
        );
        let mut all = Vec::new();
        for page in 0..pages.pages.len() {
            let words = words(&pages, page);
            let edge = f64::from(pages.pages[page].size.0) / 1_000.0 - 9.99;
            for (number, (word, a)) in words.iter().enumerate() {
                assert!(a[2] <= edge, "{word} on page {page}: {context}");
                for (other, b) in &words[..number] {
                    let is_apart = (0..2)
                        .any(|axis| a[axis] >= b[axis + 2] - 0.01 || b[axis] >= a[axis + 2] - 0.01);
                    assert!(is_apart, "{word} is over {other} on page {page}: {context}");
                }
            }
            all.extend(words.into_iter().map(|(word, _)| word));
        }
        all.sort_unstable();
        expected.sort_unstable();
        assert_eq!(all, expected, "{context}");
        pages.pages.len()
    });
    assert!(counts.iter().sum::<usize>() > 3_000, "{counts:?}");
}

/// A document that is twice as long is no more than twice the work.
#[test]
fn the_work_grows_with_the_document() {
    let work = |count: usize| {
        let mut content = String::new();
        for number in 0..count {
            let side = ["start", "end"][number % 2];
            write!(
                content,
                r#"<fo:block><fo:float float="{side}"><fo:block>f000 f000</fo:block><fo:block>f000</fo:block></fo:float>{}</fo:block>"#,
                "w000 ".repeat(20)
            )
            .expect("test: written");
        }
        let tree = flow((180, 100), &content);
        WORK.with(|work| work.set(0));
        super::quiet(&tree);
        WORK.with(std::cell::Cell::get)
    };
    let (short, long) = (work(50), work(200));
    assert!(long <= short * 5, "{short} {long}");
}

/// The same for floats in one paragraph
#[test]
fn many_floats_in_one_paragraph() {
    let work = |count: usize| {
        let part = format!(
            r#"{}<fo:float float="end"><fo:block>f000</fo:block></fo:float>"#,
            "w000 ".repeat(8)
        );
        let tree = flow(
            (180, 100),
            &format!("<fo:block>{}</fo:block>", part.repeat(count)),
        );
        WORK.with(|work| work.set(0));
        super::quiet(&tree);
        WORK.with(std::cell::Cell::get)
    };
    let (short, long) = (work(50), work(200));
    assert!(long <= short * 5, "{short} {long}");
}
