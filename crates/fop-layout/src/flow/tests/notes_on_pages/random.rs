//! Random documents with footnotes and before-floats in every kind of object
//!
//! Every word is there once, so that it can be found again. Words of the text begin with `t`,
//! citations with `c`, those of footnotes with `n` and those of floats with `f`. A line is
//! 12pt high everywhere.

use super::*;
use crate::flow::tests::support::{in_parallel, Rng};
use std::collections::HashMap;
use std::fmt::Write;

#[derive(Default)]
struct Writer {
    fo: String,
    words: Vec<String>,
    /// The number of footnotes, of floats and of objects with an id
    notes: usize,
    /// How many lines the first part of every footnote has at least
    least: Vec<u64>,
    floats: usize,
    ids: usize,
    /// For every float the last word of the text before it
    anchors: Vec<Option<String>>,
}

impl Writer {
    fn word(&mut self, name: String) {
        let _ = write!(self.fo, "{name} ");
        self.words.push(name);
    }

    /// Blocks with a word in each line. Returns how many lines a part of it has at least at
    /// its beginning.
    fn away(&mut self, rng: &mut Rng, name: &str) -> u64 {
        let mut least = 0;
        let count = 1 + rng.below(4) * (1 + 2 * u64::from(rng.one_in(6)));
        let mut done = 0;
        while done < count {
            let few = 1 + rng.below(2);
            let _ = write!(
                self.fo,
                r#"<fo:block start-indent="0pt" end-indent="0pt" orphans="{few}" widows="{few}" space-before="{}pt" id="i{}">"#,
                2 * rng.below(3),
                self.ids
            );
            self.ids += 1;
            let lines = 1 + rng.below(count - done);
            if done == 0 {
                // With orphans="2" and widows="2" three lines stay together.
                least = match lines {
                    1..=3 if few == 2 => lines,
                    _ => few,
                };
            }
            for _ in 0..lines {
                // It has a line of its own.
                self.word(format!("{name}.{done}xxxxxxxxxxxxxx"));
                done += 1;
            }
            self.fo.push_str("</fo:block>");
        }
        least
    }

    fn paragraph(&mut self, rng: &mut Rng, attributes: &str) {
        let _ = write!(
            self.fo,
            r#"<fo:block orphans="{}" widows="{}" {attributes}>"#,
            1 + rng.below(2),
            1 + rng.below(2)
        );
        for number in 0..1 + rng.below(9) {
            let name = format!("t{}", self.words.len());
            self.word(name);
            if rng.one_in(8) {
                let number = self.notes;
                self.notes += 1;
                // On a line of its own, because events about one line count as the same.
                self.fo.push_str("\n<fo:footnote><fo:inline>");
                self.word(format!("c{number}"));
                self.fo.push_str("</fo:inline><fo:footnote-body>");
                let least = self.away(rng, &format!("n{number}"));
                self.least.push(least);
                self.fo.push_str("</fo:footnote-body></fo:footnote>");
            }
            if rng.one_in(14) {
                let float = self.floats;
                self.floats += 1;
                let is_text = |word: &&String| word.starts_with('t');
                let before = self.words.iter().rev().find(is_text);
                self.anchors.push(before.cloned().filter(|_| number > 0));
                self.fo.push_str(r#"<fo:float float="before">"#);
                self.away(rng, &format!("f{float}"));
                self.fo.push_str("</fo:float>");
            }
        }
        self.fo.push_str("</fo:block>");
    }

    fn content(&mut self, rng: &mut Rng, depth: u32) {
        for _ in 0..1 + rng.below(3) {
            let kind = if depth == 0 { 0 } else { rng.below(9) };
            match kind {
                0..=3 => {
                    let keep = ["auto", "1", "always"][rng.below(3) as usize];
                    let forced = if rng.one_in(9) {
                        r#"break-before="page""#
                    } else {
                        ""
                    };
                    let space = 3 * rng.below(4);
                    let attributes = format!(
                        r#"space-before="{space}pt" space-before.minimum="0pt" keep-with-next.within-page="{keep}" {forced}"#
                    );
                    self.paragraph(rng, &attributes);
                }
                4 => {
                    self.fo.push_str("<fo:block padding=\"2pt\">");
                    self.content(rng, depth - 1);
                    self.fo.push_str("</fo:block>");
                }
                5 => {
                    self.fo
                        .push_str("<fo:block-container start-indent=\"6pt\">");
                    self.content(rng, depth - 1);
                    self.fo.push_str("</fo:block-container>");
                }
                6 => {
                    self.fo.push_str(r#"<fo:list-block provisional-distance-between-starts="36pt"><fo:list-item><fo:list-item-label end-indent="label-end()">"#);
                    self.paragraph(rng, "");
                    self.fo.push_str(
                        r#"</fo:list-item-label><fo:list-item-body start-indent="body-start()">"#,
                    );
                    self.content(rng, depth - 1);
                    self.fo
                        .push_str("</fo:list-item-body></fo:list-item></fo:list-block>");
                }
                _ => {
                    let (layout, header) = if rng.one_in(2) {
                        (r#"table-layout="fixed" width="100%""#, "")
                    } else {
                        ("", "<fo:table-header><fo:table-row><fo:table-cell number-columns-spanned=\"2\"><fo:block>head</fo:block></fo:table-cell></fo:table-row></fo:table-header>")
                    };
                    let _ = write!(self.fo, "<fo:table {layout}>{header}<fo:table-body>");
                    for _ in 0..1 + rng.below(3) {
                        self.fo.push_str("<fo:table-row>");
                        for _ in 0..2 {
                            self.fo.push_str("<fo:table-cell>");
                            self.paragraph(rng, "");
                            self.fo.push_str("</fo:table-cell>");
                        }
                        self.fo.push_str("</fo:table-row>");
                    }
                    self.fo.push_str("</fo:table-body></fo:table>");
                }
            }
        }
    }
}

fn write(seed: u64) -> (Writer, FoTree, bool) {
    let mut rng = Rng(seed * 0x9E37_79B9 + 5);
    let mut writer = Writer::default();
    for _ in 0..3 {
        writer.content(&mut rng, 2);
    }
    let height = 96 + 12 * rng.below(5) as u32;
    let is_other = rng.one_in(3);
    let sizes = if is_other {
        [(240, height), (180, height + 12)]
    } else {
        [(240, height); 2]
    };
    let mut statics = String::new();
    if !rng.one_in(3) {
        statics += &separator("footnote", r#"<fo:block line-height="6pt">-</fo:block>"#);
        statics += &separator(
            "before-float",
            r#"<fo:block line-height="4pt">=</fo:block>"#,
        );
    }
    let tree = alternating(
        sizes,
        "<fo:region-body/>",
        &sequence("", &statics, &writer.fo),
    );
    (writer, tree, is_other)
}

/// A document of this kind for other tests, and whether all of its pages have the same width
pub(in crate::flow::tests) fn random_notes(seed: u64) -> (FoTree, bool) {
    let (_, tree, is_other) = write(seed);
    (tree, !is_other)
}

/// The number of a footnote or float, and of the line in it
fn numbers(word: &str) -> (usize, usize) {
    let word = word.trim_end_matches('x');
    let (insert, line) = word[1..].split_once('.').expect("test: two numbers");
    let number = |digits: &str| digits.parse().expect("test: a number");
    (number(insert), number(line))
}

/// What a page has: words with the top of their line
type Words = Vec<(String, f64)>;

/// The words of the pages: no word is lost or there twice, and the parts of a page are below
/// each other: floats, text, footnotes.
fn check_pages(writer: &Writer, pages: &Pages, context: &str) -> Vec<Words> {
    let all: Vec<Words> = (0..pages.pages.len())
        .map(|page| {
            let lines = starts(pages, page).into_iter();
            let words = lines.flat_map(|(text, _, top)| {
                let words = text.split_whitespace();
                words.map(|word| (word.to_owned(), top)).collect::<Vec<_>>()
            });
            words.filter(|(word, _)| word != "head").collect()
        })
        .collect();
    let of_text = |word: &str| !["-", "="].contains(&word);
    let found = all.iter().flatten().map(|(word, _)| word.as_str());
    let mut found: Vec<&str> = found.filter(|word| of_text(word)).collect();
    let mut expected: Vec<&str> = writer.words.iter().map(String::as_str).collect();
    found.sort_unstable();
    expected.sort_unstable();
    assert_eq!(found, expected, "{context}");
    for (number, page) in all.iter().enumerate() {
        // The lines of the separators are lower than the others.
        let ranks = page.iter().map(|(word, top)| {
            let (rank, height) = match &word[..1] {
                "f" => (0, 12.0),
                "=" => (1, 4.0),
                "-" => (3, 6.0),
                "n" => (4, 12.0),
                _ => (2, 12.0),
            };
            (rank, *top, top + height)
        });
        let ranks: Vec<(u32, f64, f64)> = ranks.collect();
        for a in &ranks {
            for b in ranks.iter().filter(|b| b.0 > a.0) {
                assert!(a.2 <= b.1 + 0.01, "page {number}: {a:?} {b:?}: {context}");
            }
        }
    }
    all
}

/// The numbers of the inserts of a kind on a page with their lines, from the top on
fn inserts(page: &Words, kind: char) -> Vec<(usize, usize)> {
    let of_kind = page.iter().filter(|(word, _)| word.starts_with(kind));
    of_kind.map(|(word, _)| numbers(word)).collect()
}

/// Documents with footnotes and before-floats in blocks, lists, tables and containers, on pages
/// of one or two sizes
#[test]
fn random_documents_keep_notes_and_text_apart() {
    let counts = in_parallel(1..=400, |seed| {
        let (writer, tree, _) = write(seed);
        let (pages, found) = events(&tree);
        let context = format!("seed {seed}: {found:?}\n{}", writer.fo);
        let all = check_pages(&writer, &pages, &context);
        let mut place: HashMap<&str, usize> = HashMap::new();
        for (number, page) in all.iter().enumerate() {
            place.extend(page.iter().map(|(word, _)| (word.as_str(), number)));
        }

        // A note begins on the page of its citation, or an event tells that it does not.
        let begins = |note: &usize| place[&*format!("n{note}.0xxxxxxxxxxxxxx")];
        let cited = |note: &usize| place[&*format!("c{note}")];
        let late = (0..writer.notes).filter(|note| begins(note) != cited(note));
        let late: Vec<usize> = late.collect();
        assert!(
            late.iter().all(|note| begins(note) > cited(note)),
            "{context}"
        );
        // There is no room for even a part of the first one that is late. A footnote that ends
        // the page in the middle has taken it.
        for (number, page) in all.iter().enumerate() {
            let is_first = |note: &&usize| cited(note) <= number && begins(note) > number;
            let Some(&first) = late.iter().find(is_first) else {
                continue;
            };
            let on_page = inserts(page, 'n');
            let goes_on = |note: usize| {
                place
                    .iter()
                    .any(|(word, &at)| at > number && word.starts_with(&format!("n{note}.")))
            };
            if on_page.iter().any(|&(note, _)| goes_on(note)) {
                continue;
            }
            let bottom = |of: &dyn Fn(&str) -> bool| {
                let words = page.iter().filter(|(word, _)| of(word));
                words.map(|(_, top)| top + 12.0).fold(10.0, f64::max)
            };
            let text = bottom(&|word| !word.starts_with(['n', '-', '=']));
            let is_below = |word: &&(String, f64)| word.0.starts_with(['-', 'n']);
            let end = f64::from(pages.pages[number].size.1) / 1000.0 - 10.0;
            let below = page.iter().filter(is_below);
            let end = below.map(|(_, top)| *top).fold(end, f64::min);
            // With the space before the first line and the separator
            let height = 12.0 * writer.least[first] as f64 + 10.0;
            let is_full = end - text < height;
            assert!(is_full, "note {first} fits page {number}: {context}");
        }
        let told = found
            .iter()
            .filter(|event| event.0 == "layout.late-footnote");
        assert_eq!(told.count(), late.len(), "{late:?}: {context}");

        // The lines of every one are in order, over all pages. One that goes on is the last
        // one of its page and the first one of the next.
        for kind in ['n', 'f'] {
            let mut lines = HashMap::new();
            let on_pages: Vec<_> = all.iter().map(|page| inserts(page, kind)).collect();
            for (insert, line) in on_pages.iter().flatten() {
                let next = lines.entry(*insert).or_insert(0);
                assert_eq!(line, next, "{kind}{insert}: {context}");
                *next += 1;
            }
            for two in on_pages.windows(2) {
                let (Some(last), Some(first)) = (two[0].last(), two[1].first()) else {
                    continue;
                };
                let goes_on = two[1].iter().find(|(_, line)| {
                    *line > 0 && {
                        let begun = two[0].iter().any(|(insert, _)| *insert == first.0);
                        begun && first.1 > 0
                    }
                });
                if goes_on.is_some() {
                    assert_eq!(last.0, first.0, "{kind}: {context}");
                }
            }
        }

        // Floats are in order, and not before what is in front of them.
        let floats: Vec<usize> = all
            .iter()
            .flat_map(|page| inserts(page, 'f'))
            .map(|f| f.0)
            .collect();
        let first = |float: usize| place[&*format!("f{float}.0xxxxxxxxxxxxxx")];
        for (float, anchor) in writer.anchors.iter().enumerate() {
            let anchor = anchor.as_deref().map_or(0, |word| place[word]);
            assert!(anchor <= first(float), "f{float}: {context}");
        }
        (all.len(), writer.notes, floats.len(), late.len())
    });
    let sum = |of: fn(&(usize, usize, usize, usize)) -> usize| counts.iter().map(of).sum::<usize>();
    let (pages, notes) = (sum(|c| c.0), sum(|c| c.1));
    let (floats, late) = (sum(|c| c.2), sum(|c| c.3));
    assert!(
        pages > 2_000 && notes > 1_000 && floats > 1_000,
        "{pages} {notes} {floats}"
    );
    assert!(late < notes / 10, "{late} of {notes} are late");
}

/// The last page is wider or narrower, higher or lower than the others, so that what is left can
/// fit one of them and not the other. Its size is known only when nothing follows.
#[test]
fn nothing_is_lost_before_a_last_page_of_another_size() {
    let pages = in_parallel(1..=600, |seed| {
        let mut rng = Rng(seed * 0x9E37_79B9 + 11);
        let mut writer = Writer::default();
        writer.content(&mut rng, 1);
        let height = 60 + 12 * rng.below(5) as u32;
        let last = [
            [180, 210, 240, 300][rng.below(4) as usize],
            height + 24 - 12 * rng.below(5) as u32,
        ];
        let tree = with_last(
            [(240, height); 2],
            Some(last.into()),
            "<fo:region-body/>",
            &sequence("", "", &writer.fo),
        );
        let (pages, found) = events(&tree);
        let context = format!("seed {seed}, {last:?}: {found:?}\n{}", writer.fo);
        check_pages(&writer, &pages, &context);
        let size = pages.pages.last().map(|page| page.size);
        let is_last = size == Some(((last[0] + 20) as i32 * 1000, (last[1] + 20) as i32 * 1000));
        let is_told = found
            .iter()
            .any(|event| event.0 == "layout.last-page-too-small");
        assert!(is_last || is_told, "{size:?}: {context}");
        pages.pages.len()
    });
    assert!(pages.iter().sum::<usize>() > 1_500, "{pages:?}");
}
