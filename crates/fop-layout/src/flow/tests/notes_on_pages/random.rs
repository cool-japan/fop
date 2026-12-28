//! Random documents with footnotes and before-floats in every kind of object
//!
//! Every word is there once, so that it can be found again. Words of the text begin with `t`,
//! citations with `c`, those of footnotes with `n` and those of floats with `f`. A line is
//! 12pt high everywhere.

use super::*;
use crate::flow::tests::support::{in_parallel, Rng};
use std::collections::HashMap;
use std::fmt::Write;
use std::ops::Range;

#[derive(Default)]
struct Writer {
    fo: String,
    words: Vec<String>,
    /// Whether paragraphs have ids and markers and can begin in another column
    has_columns: bool,
    /// Whether there are containers with a height or place, side floats and SVG images
    has_windows: bool,
    /// Whether there is a side float
    has_beside: bool,
    /// The words of blocks over all columns, of those in lists and tables, and the first word
    /// of every paragraph
    spanning: Vec<Range<usize>>,
    aside: Vec<Range<usize>>,
    firsts: Vec<usize>,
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
    /// The number of each word
    fn numbers(&self) -> HashMap<&str, usize> {
        let words = self.words.iter().enumerate();
        words
            .map(|(number, word)| (word.as_str(), number))
            .collect()
    }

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
        let mut attributes = attributes.to_owned();
        let mut marker = String::new();
        if self.has_columns {
            let number = self.words.len();
            self.firsts.push(number);
            if rng.one_in(2) {
                attributes = attributes.replace("\"page\"", "\"column\"");
            }
            let _ = write!(attributes, r#" id="p{number}""#);
            marker = format!(r#"<fo:marker marker-class-name="m">m{number}</fo:marker>"#);
        }
        let _ = write!(
            self.fo,
            r#"<fo:block orphans="{}" widows="{}" {attributes}>{marker}"#,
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

    /// A turned container, one with another at a place of its own in it, text beside a float,
    /// or an SVG image. Notes and before-floats can be cited in all of the text.
    fn window(&mut self, rng: &mut Rng) {
        let from = self.words.len();
        let turn = 90 * rng.below(4);
        let height = 48 + 12 * rng.below(3);
        let container = format!(
            r#"<fo:block-container start-indent="0pt" width="90pt" height="{height}pt" reference-orientation="{turn}""#
        );
        match rng.below(4) {
            0 => {
                let _ = write!(self.fo, "{container}>");
                self.paragraph(rng, "");
                self.fo.push_str("</fo:block-container>");
            }
            1 => {
                let _ = write!(self.fo, r#"{container} overflow="hidden">"#);
                self.paragraph(rng, "");
                let _ = write!(
                    self.fo,
                    r#"{container} absolute-position="absolute" left="12pt" top="{turn}pt">"#
                );
                self.paragraph(rng, "");
                self.fo
                    .push_str("</fo:block-container></fo:block-container>");
            }
            2 => {
                self.has_beside = true;
                let side = ["start", "end"][rng.below(2) as usize];
                let _ = write!(
                    self.fo,
                    r#"<fo:block><fo:float float="{side}">{container}>"#
                );
                self.paragraph(rng, "");
                self.fo.push_str("</fo:block-container></fo:float>");
                self.word(format!("t{}", self.words.len()));
                self.fo.push_str("</fo:block>");
            }
            _ => {
                let _ = write!(
                    self.fo,
                    r##"<fo:block><fo:instream-foreign-object content-width="{height}pt"><svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 4 3"><rect width="{turn}" height="3" fill="#336699"/></svg></fo:instream-foreign-object></fo:block>"##
                );
            }
        }
        self.aside.push(from..self.words.len());
    }

    fn content(&mut self, rng: &mut Rng, depth: u32) {
        for _ in 0..1 + rng.below(3) {
            if self.has_windows && rng.one_in(2) {
                self.window(rng);
            }
            let kind = if depth == 0 { 0 } else { rng.below(9) };
            let from = self.words.len();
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
                    // Alone, 6pt would put it before the body of a list that it is in.
                    let around = if self.has_columns {
                        "inherited-property-value(start-indent) + "
                    } else {
                        ""
                    };
                    let _ = write!(
                        self.fo,
                        r#"<fo:block-container start-indent="{around}6pt">"#
                    );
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
                    // With indents 100% are too wide for a column.
                    let layout = if self.has_columns { "" } else { layout };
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
            if kind >= 6 {
                self.aside.push(from..self.words.len());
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

/// The columns of a page in points
struct Columns {
    /// The left end of each of them
    lefts: Vec<f64>,
    width: f64,
}

impl Columns {
    fn new(count: usize, width: usize) -> Self {
        let lefts = (0..count).map(|column| (10 + column * (width + GAP)) as f64);
        Self {
            lefts: lefts.collect(),
            width: width as f64,
        }
    }

    /// The right end of the last one
    fn end(&self) -> f64 {
        self.lefts[self.lefts.len() - 1] + self.width
    }
}

/// By how much a line can be too wide: the breaker of lines allows as much, since the widths of
/// words and columns are rounded
const ROUNDING: f64 = 0.05;

/// The width of every column in points, and what is between two of them
const COLUMN: usize = 240;
const GAP: usize = 20;

/// A document like those above on pages with columns, of which some parts are over all of them
fn write_columns(seed: u64) -> (Writer, FoTree, Columns) {
    write_with(seed, false)
}

/// The same, with containers of every kind, side floats and SVG images if `has_windows`
fn write_with(seed: u64, has_windows: bool) -> (Writer, FoTree, Columns) {
    let mut rng = Rng(seed * 0x9E37_79B9 + 7);
    let mut writer = Writer {
        has_columns: true,
        has_windows,
        ..Writer::default()
    };
    for _ in 0..2 + rng.below(4) {
        let from = writer.words.len();
        let spans = rng.one_in(3);
        if spans {
            writer.fo.push_str("<fo:block span=\"all\">");
        }
        let depth = if spans { 1 } else { 2 };
        writer.content(&mut rng, depth);
        if spans {
            writer.fo.push_str("</fo:block>");
            writer.spanning.push(from..writer.words.len());
        }
    }
    let count = 2 + rng.below(2) as usize;
    let height = 96 + 12 * rng.below(8) as u32;
    let mut statics = String::new();
    if !rng.one_in(3) {
        statics += &separator("footnote", r#"<fo:block line-height="6pt">-</fo:block>"#);
        statics += &separator(
            "before-float",
            r#"<fo:block line-height="4pt">=</fo:block>"#,
        );
    }
    let marker = ["first", "last"].map(|which| {
        format!(r#"<fo:retrieve-marker retrieve-class-name="m" retrieve-position="{which}-starting-within-page"/>"#)
    });
    statics += &before(&block(&marker.join("|")));
    let width = COLUMN * count + GAP * (count - 1);
    let regions = format!(
        r#"<fo:region-body margin-top="12pt" column-count="{count}" column-gap="{GAP}pt"/><fo:region-before extent="12pt"/>"#
    );
    let tree = document(
        (width as u32, height + 12),
        &regions,
        &sequence("", &statics, &writer.fo),
    );
    (writer, tree, Columns::new(count, COLUMN))
}

/// A document in columns for other tests
pub(in crate::flow::tests) fn random_columns(seed: u64) -> (FoTree, bool) {
    (write_columns(seed).1, true)
}

/// Such a document with containers, side floats and SVG images, and whether it can be loaded at
/// once
pub(in crate::flow::tests) fn random_together(seed: u64) -> (FoTree, bool) {
    let (writer, tree, _) = write_with(seed, true);
    (tree, !writer.has_beside)
}

/// Pages of different sizes with one to three columns, and mostly another kind for the last one.
/// The text is laid out again on the way, also in the middle of a page.
#[test]
fn nothing_is_lost_on_pages_with_other_columns() {
    let pages = in_parallel(1..=800, |seed| {
        let mut rng = Rng(seed * 0x9E37_79B9 + 13);
        let (writer, ..) = write_columns(seed + 500);
        // The first one that fits a page is taken.
        let names = ["last", "odd", "even"];
        let masters = names.map(|name| {
            let count = 1 + rng.below(3) as usize;
            let column = [180, COLUMN][rng.below(2) as usize];
            let width = column * count + GAP * (count - 1);
            let height = 72 + 12 * rng.below(8) as u32;
            let regions =
                format!(r#"<fo:region-body column-count="{count}" column-gap="{GAP}pt"/>"#);
            let columns = Columns::new(count, column);
            ((name, (width as u32, height), regions), columns)
        });
        let first = usize::from(rng.one_in(4));
        let (masters, columns): (Vec<_>, Vec<_>) = masters.into_iter().skip(first).unzip();
        let tree = with_masters(&masters, &sequence("", "", &writer.fo));
        let (pages, found) = events(&tree);
        let context = format!("seed {seed}: {masters:?} {found:?}\n{}", writer.fo);
        check_pages(&writer, &pages, &context);
        let numbers = writer.numbers();
        if let [("last", (width, height), _), ..] = &masters[..] {
            let size = pages.pages.last().map(|page| page.size);
            let [width, height] = [width, height].map(|len| (len + 20) as i32 * 1_000);
            let is_told = found
                .iter()
                .any(|event| event.0 == "layout.last-page-too-small");
            assert!(
                size == Some((width, height)) || is_told,
                "{size:?}: {context}"
            );
        }
        for page in 0..pages.pages.len() {
            // Pages with other columns have another width.
            let end = f64::from(pages.pages[page].size.0) / 1_000.0 - 10.0;
            let columns = columns.iter().find(|columns| columns.end() == end);
            let columns = columns.expect("test: one of the masters");
            check_columns(&writer, &numbers, &pages, page, columns, &context);
        }
        pages.pages.len()
    });
    assert!(pages.iter().sum::<usize>() > 2_500, "{pages:?}");
}

/// A line of the text of a page
#[derive(Debug)]
struct TextLine {
    /// The numbers of its words
    words: Vec<usize>,
    column: usize,
    /// Whether it is in a block over all columns
    spans: bool,
    left: f64,
    right: f64,
    top: f64,
}

fn is_in(ranges: &[Range<usize>], word: usize) -> bool {
    ranges.iter().any(|range| range.contains(&word))
}

/// The lines of the text on a page: they end where their column or the page does, and none covers
/// another one. Footnotes and floats end where the page does as well.
fn check_columns(
    writer: &Writer,
    numbers: &HashMap<&str, usize>,
    pages: &Pages,
    page: usize,
    columns: &Columns,
    context: &str,
) -> Vec<TextLine> {
    let mut lines = Vec::new();
    for (text, left, right, top) in pages.lines(page) {
        assert!(right <= columns.end() + ROUNDING, "{text}: {context}");
        let words = text.split_whitespace();
        let words: Vec<usize> = words
            .filter(|word| word.starts_with(['t', 'c']))
            .filter_map(|word| numbers.get(word).copied())
            .collect();
        let Some(&word) = words.first() else {
            continue;
        };
        let mut lefts = columns.lefts.iter();
        let column = lefts.rposition(|&start| start <= left + 0.01);
        let column = column.expect("test: in the body");
        let spans = is_in(&writer.spanning, word);
        let end = columns.lefts[column] + columns.width;
        assert!(
            spans || right <= end + ROUNDING,
            "{text} in {column} of page {page}: {context}"
        );
        lines.push(TextLine {
            words,
            column,
            spans,
            left,
            right,
            top,
        });
    }
    for (number, a) in lines.iter().enumerate() {
        for b in &lines[number + 1..] {
            let is_beside = a.right <= b.left + ROUNDING || b.right <= a.left + ROUNDING;
            let is_apart = (a.top - b.top).abs() > 11.99;
            assert!(
                is_apart || is_beside && a.spans == b.spans,
                "page {page}, {} and {}, {a:?} {b:?}: {context}",
                writer.words[a.words[0]],
                writer.words[b.words[0]]
            );
        }
    }
    lines
}

/// Documents in columns with sections over all of them, notes, floats, lists and tables: no
/// word is lost or there twice, nothing overlaps, every line is in its column, and the columns
/// are read one after the other. Ids and markers follow the lines.
#[test]
fn random_columns_keep_everything_apart() {
    let counts = in_parallel(1..=500, |seed| {
        let (writer, tree, columns) = write_columns(seed);
        let (mut pages, found) = events(&tree);
        let context = format!("seed {seed}: {found:?}\n{}", writer.fo);
        // The line in the region above the columns is the first or the last one.
        let mut heads = Vec::new();
        for page in 0..pages.pages.len() {
            let lines = pages.lines(page);
            let head = lines.iter().find(|line| line.0.contains('|'));
            heads.push(head.map(|line| line.0.clone()).unwrap_or_default());
        }
        for page in &mut pages.pages {
            // Its area is the only one above the body.
            page.nodes
                .retain(|node| node.rect[1] >= 22_000 || node.rect[3] > 12_000);
        }
        check_pages(&writer, &pages, &context);

        let numbers = writer.numbers();
        // Page, column and top of the text words
        let mut place: HashMap<usize, (usize, usize, f64)> = HashMap::new();
        let mut second = 0;
        for page in 0..pages.pages.len() {
            let lines = check_columns(&writer, &numbers, &pages, page, &columns, &context);
            for line in lines {
                second += usize::from(line.column > 0 && !line.spans);
                let at = (page, line.column, line.top);
                place.extend(line.words.iter().map(|&word| (word, at)));
            }
        }
        // What is not in a list or table is read in the order of the document.
        let is_text = |word: &usize| place.contains_key(word) && !is_in(&writer.aside, *word);
        let text: Vec<usize> = (0..writer.words.len()).filter(is_text).collect();
        for two in text.windows(2) {
            let [a, b] = [place[&two[0]], place[&two[1]]];
            let spans = is_in(&writer.spanning, two[0]) || is_in(&writer.spanning, two[1]);
            let is_after = if a.0 != b.0 {
                a.0 < b.0
            } else if spans || a.1 == b.1 {
                a.2 <= b.2
            } else {
                // Something over all columns can be between them.
                a.1 < b.1 || a.2 < b.2
            };
            assert!(is_after, "{two:?}: {a:?} {b:?}: {context}");
        }

        let ids: HashMap<String, (u32, f64)> = {
            let ids = pages.ids().into_iter();
            ids.map(|(id, page, _, y)| (id, (page, y))).collect()
        };
        let mut started: Vec<Vec<usize>> = vec![Vec::new(); pages.pages.len()];
        for &first in &writer.firsts {
            let (page, _, top) = place[&first];
            assert_eq!(
                ids[&format!("p{first}")],
                (page as u32 + 1, top),
                "{context}"
            );
            started[page].push(first);
        }
        for (started, head) in started.iter().zip(&heads) {
            if let (Some(first), Some(last)) = (started.first(), started.last()) {
                assert_eq!(*head, format!("m{first}|m{last}"), "{context}");
            }
        }
        [
            pages.pages.len(),
            second,
            writer.spanning.len(),
            writer.notes + writer.floats,
        ]
    });
    let sum = |n: usize| counts.iter().map(|counts| counts[n]).sum::<usize>();
    let sums = [sum(0), sum(1), sum(2), sum(3)];
    assert!(
        sums[0] > 1_500 && sums[1] > 5_000 && sums[2] > 400 && sums[3] > 1_000,
        "{sums:?}"
    );
}

/// Every word is there once, wherever the containers around it are turned to.
#[test]
fn nothing_is_lost_with_containers_and_side_floats() {
    let counts = in_parallel(1..=400, |seed| {
        let (writer, tree, _) = write_with(seed, true);
        let (pages, found) = events(&tree);
        // A word can be broken, but its parts follow each other.
        let mut letters = String::new();
        for node in pages.pages.iter().flat_map(|page| &page.nodes) {
            if let PageNodeKind::Text(run) = &node.kind {
                let glyphs = run.line.positions().filter(|glyph| glyph.first_of_cluster);
                let text = glyphs.map(|glyph| glyph.cluster_text);
                letters.extend(text.filter(|text| !text.trim().is_empty()));
            }
        }
        let count = |word: &str| {
            let after = letters.match_indices(word).map(|(at, _)| at + word.len());
            let is_whole = |&at: &usize| !letters[at..].starts_with(|c: char| c.is_ascii_digit());
            after.filter(is_whole).count()
        };
        let wrong: Vec<_> = writer
            .words
            .iter()
            .filter(|word| count(word) != 1)
            .collect();
        assert!(
            wrong.is_empty(),
            "seed {seed}: {wrong:?} {found:?}\n{}",
            writer.fo
        );
        [pages.pages.len(), writer.notes + writer.floats]
    });
    let [pages, notes] = [0, 1].map(|n| counts.iter().map(|counts| counts[n]).sum::<usize>());
    assert!(pages > 1_000 && notes > 1_000, "{pages} {notes}");
}
