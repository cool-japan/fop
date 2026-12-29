//! Tables against an independent computation, with fixed seeds
//!
//! Every word has three letters, so that a line of `n` words needs `24 n - 6` points, and
//! columns are multiples of 24pt wide.

use super::blocks::{areas, assert_linear};
use super::breaks::{all_words, document as pages_of, ids, words, FIRST, LAST, SIDES};
use super::lists::{check_page, on_pages};
use super::support::{in_parallel, Rng};
use super::tables::{body, cell, plain, row, table};
use super::text::{document, lines, Job};
use crate::area::PageArea;
use crate::flow::block::BoxContent;
use crate::flow::inline::collect::WORK;
use fop_core::FoTree;
use std::collections::BTreeMap;
use std::fmt::Write as _;

/// A cell with its place in the grid
#[derive(Debug)]
struct Cell {
    row: usize,
    column: usize,
    rows: usize,
    columns: usize,
    /// Its words
    first: usize,
    count: usize,
    padding: i32,
    height: i32,
}

/// A random table without errors, in points
#[derive(Debug, Default)]
struct Random {
    /// The widths of the columns in words
    widths: Vec<usize>,
    /// The least height of every row
    rows: Vec<i32>,
    cells: Vec<Cell>,
    separation: i32,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// With heights, padding and distances
    Everything,
    /// Only text, so that all heights are lines
    Lines,
}

impl Random {
    fn new(rng: &mut Rng, kind: Kind) -> Self {
        let widths: Vec<_> = (0..1 + rng.below(5))
            .map(|_| 1 + rng.below(3) as usize)
            .collect();
        let count = 1 + rng.below(9) as usize;
        let is_plain = kind == Kind::Lines;
        let mut table = Self {
            rows: (0..count)
                .map(|_| match rng.below(4) {
                    0 if !is_plain => 10 + rng.below(50) as i32,
                    _ => 0,
                })
                .collect(),
            separation: if is_plain { 0 } else { 2 * rng.below(3) as i32 },
            widths,
            cells: Vec::new(),
        };
        let columns = table.widths.len();
        let mut taken = vec![vec![false; columns]; count];
        let mut first = 0;
        for row in 0..count {
            for column in 0..columns {
                if taken[row][column] || rng.one_in(8) {
                    continue;
                }
                let free = taken[row][column..].iter().take_while(|taken| !**taken);
                let free = free.count() as u64;
                let span = |rng: &mut Rng, most: u64| {
                    let is_wide = rng.one_in(3);
                    if is_wide {
                        1 + rng.below(most) as usize
                    } else {
                        1
                    }
                };
                let wide = span(rng, free);
                let high = span(rng, (count - row) as u64);
                for taken in &mut taken[row..row + high] {
                    taken[column..column + wide].fill(true);
                }
                let words = if rng.one_in(6) {
                    0
                } else {
                    1 + rng.below(14) as usize
                };
                table.cells.push(Cell {
                    row,
                    column,
                    rows: high,
                    columns: wide,
                    first,
                    count: words,
                    padding: if is_plain { 0 } else { rng.below(4) as i32 },
                    height: if is_plain || !rng.one_in(5) {
                        0
                    } else {
                        10 + rng.below(60) as i32
                    },
                });
                first = (first + words) % 900;
            }
        }
        table
    }

    /// The document, with the number of each cell as its id. A table with separate cells
    /// is wider by the distances and the padding, so that the lines are the same.
    fn content(&self) -> String {
        let is_separate = self.separation > 0;
        let mut rows = String::new();
        for (number, least) in self.rows.iter().enumerate() {
            let _ = write!(rows, r#"<fo:table-row height="{least}pt">"#);
            let cells = self.cells.iter().enumerate();
            for (id, cell) in cells.filter(|(_, cell)| cell.row == number) {
                let _ = write!(
                    rows,
                    r#"<fo:table-cell id="c{id}" column-number="{}" number-columns-spanned="{}" number-rows-spanned="{}" padding-before="{p}pt" padding-after="{p}pt" height="{}pt"><fo:block>{}</fo:block></fo:table-cell>"#,
                    cell.column + 1,
                    cell.columns,
                    cell.rows,
                    cell.height,
                    words(cell.first, cell.count),
                    p = cell.padding,
                );
            }
            rows.push_str("</fo:table-row>");
        }
        let widths = self.widths.iter().map(|width| format!("{}pt", 24 * width));
        let widths: Vec<_> = widths.collect();
        let widths: Vec<_> = widths.iter().map(String::as_str).collect();
        let model = if is_separate { "separate" } else { "collapse" };
        let attributes = format!(
            r#"orphans="1" widows="1" border-collapse="{model}" border-separation.block-progression-direction="{}pt""#,
            self.separation
        );
        table(
            &attributes,
            &widths,
            &format!("<fo:table-body>{rows}</fo:table-body>"),
        )
    }

    /// The words in a line of a cell, and its lines
    fn lines(&self, cell: &Cell) -> (usize, usize) {
        let columns = &self.widths[cell.column..cell.column + cell.columns];
        let width = columns.iter().sum();
        (width, cell.count.div_ceil(width))
    }

    fn height(&self, cell: &Cell) -> i32 {
        let lines = 12 * self.lines(cell).1 as i32;
        lines.max(cell.height) + 2 * cell.padding + self.separation
    }

    /// The top of every row and the bottom of the last one. Half of the distance between
    /// cells is outside of the grid (6.7.3).
    fn tops(&self) -> Vec<i32> {
        let mut tops = vec![self.separation / 2];
        for (row, least) in self.rows.iter().enumerate() {
            let cells = self.cells.iter().filter(|c| c.row + c.rows == row + 1);
            let ends = cells.map(|cell| tops[cell.row] + self.height(cell));
            let bottom = ends.max().unwrap_or(0).max(tops[row] + least);
            tops.push(bottom);
        }
        tops
    }

    /// Every line: its text, left end and top
    fn all_lines(&self) -> Vec<(String, i32, i32)> {
        let tops = self.tops();
        let mut all = Vec::new();
        for cell in &self.cells {
            let (width, count) = self.lines(cell);
            let left = 24 * self.widths[..cell.column].iter().sum::<usize>() as i32;
            let top = tops[cell.row] + self.separation / 2 + cell.padding;
            for line in 0..count {
                let first = line * width;
                let text = words(cell.first + first, width.min(cell.count - first));
                all.push((text, left, top + 12 * line as i32));
            }
        }
        all
    }
}

fn found(page: &PageArea) -> Vec<(String, i32, i32)> {
    let found = lines(page).into_iter().filter(|line| !line.text.is_empty());
    let found = found.map(|l| (l.text.trim_end().to_string(), l.left / 1_000, l.top / 1_000));
    found.collect()
}

fn sorted<T: Ord>(mut all: Vec<T>) -> Vec<T> {
    all.sort();
    all
}

/// All rows on one page have the heights of the model, and all cells and lines its places.
#[test]
fn random_grids_have_the_rows_of_the_model() {
    let (mut spans, mut separate) = (0, 0);
    for seed in 1..=300 {
        let model = Random::new(&mut Rng(seed * 0x9e37_79b9), Kind::Everything);
        spans += model.cells.iter().filter(|cell| cell.rows > 1).count();
        separate += usize::from(model.separation > 0);
        let job = Job::new();
        let end = "<fo:block>end</fo:block>";
        let tree = document((400, 3_000), &(model.content() + end));
        let pages = job.pages(&tree);
        assert_eq!(ids(&job), [""; 0], "seed {seed}");
        assert_eq!(pages.len(), 1);

        let tops = model.tops();
        let mut expected = model.all_lines();
        let bottom = tops[tops.len() - 1] + model.separation / 2;
        expected.push(("end".into(), 0, bottom));
        assert_eq!(sorted(found(&pages[0])), sorted(expected), "seed {seed}");

        let half = model.separation / 2;
        let cells = model.cells.iter().enumerate().map(|(id, cell)| {
            let left = |column: usize| 24 * model.widths[..column].iter().sum::<usize>() as i32;
            let edges = [
                left(cell.column),
                tops[cell.row] + half,
                left(cell.column + cell.columns),
                tops[cell.row + cell.rows] - half,
            ];
            (format!("c{id}"), edges.map(|edge| edge * 1_000))
        });
        let boxes = areas(&tree, &pages[0]).into_iter();
        let boxes = boxes.filter(|(id, _)| id.starts_with('c'));
        let boxes: Vec<_> = boxes.map(|(id, (edges, _))| (id, edges)).collect();
        assert_eq!(sorted(boxes), sorted(cells.collect()), "seed {seed}");
    }
    assert!(spans > 300 && separate > 100, "{spans}, {separate}");
}

/// If all heights are lines and every line may be the first or the last one of a page, the
/// pages are slices of the page that has all of them.
#[test]
fn pages_are_slices_of_the_whole_table() {
    let mut count = 0;
    for seed in 1..=300 {
        let mut rng = Rng(seed * 0x51_7cc1);
        let model = Random::new(&mut rng, Kind::Lines);
        let has_header = rng.one_in(2);
        let on_page = 2 + rng.below(6) as i32;
        let header = "<fo:table-header><fo:table-row><fo:table-cell><fo:block>H</fo:block></fo:table-cell></fo:table-row></fo:table-header><fo:table-body>";
        let mut content = model.content();
        if has_header {
            content = content.replace("<fo:table-body>", header);
        }
        let job = Job::new();
        let room = on_page + i32::from(has_header);
        let pages = on_pages(&job, (400, 12 * room as u32), &content);
        assert_eq!(ids(&job), [""; 0], "seed {seed}");
        let mut slices: BTreeMap<i32, Vec<_>> = BTreeMap::new();
        for (text, left, top) in model.all_lines() {
            let page = top / (12 * on_page);
            let top = top - page * 12 * on_page + 12 * i32::from(has_header);
            slices.entry(page).or_default().push((text, left, top));
        }
        if slices.is_empty() {
            continue;
        }
        assert_eq!(pages.len(), slices.len(), "seed {seed}");
        for (page, mut expected) in pages.iter().zip(slices.into_values()) {
            if has_header {
                expected.push(("H".into(), 0, 0));
            }
            assert_eq!(sorted(found(page)), sorted(expected), "seed {seed}");
            count += 1;
        }
    }
    assert!(count > 700, "{count}");
}

/// No text is lost or doubled, no cells overlap, and nothing is outside of the page,
/// whatever the widths and heights of the pages are.
#[test]
fn random_grids_keep_their_text_on_all_pages() {
    let (mut count, mut turned) = (0, 0);
    for seed in 1..=300 {
        let mut rng = Rng(seed * 0x2545_f491);
        let model = Random::new(&mut rng, Kind::Everything);
        let mut content = model.content();
        if rng.one_in(2) {
            // The columns get narrower with the page, but have room for one word.
            for (number, width) in model.widths.iter().enumerate() {
                let share = format!("proportional-column-width({width})");
                let old = format!(r#"column-width="{}pt""#, 24 * width);
                content = content.replacen(&old, &format!(r#"column-width="{share}""#), 1);
                assert!(content.matches(&share).count() > 0, "{number}");
            }
        }
        let breaks = [
            r#"orphans="1" widows="1""#,
            r#"orphans="2" widows="2""#,
            r#"orphans="1" widows="3""#,
        ];
        let some = breaks[rng.below(3) as usize];
        content = content.replace(breaks[0], some);
        let sequence = [FIRST, SIDES, LAST][rng.below(3) as usize];
        let mut size = |name| {
            let width = 360 + 12 * rng.below(8) as u32;
            // The highest cell without a break: 59 and 6 of padding, 4 between cells and as
            // much at the edges of the table
            (name, width, 75 + 5 * rng.below(30) as u32)
        };
        let tree = pages_of(&[size("a"), size("b")], sequence, &content);
        let pages = Job::new().pages(&tree);
        let mut expected: Vec<String> = Vec::new();
        for cell in &model.cells {
            let text = words(cell.first, cell.count);
            expected.extend(text.split_whitespace().map(str::to_string));
        }
        let text = all_words(&pages);
        let text = text.split_whitespace().map(str::to_string).collect();
        assert_eq!(sorted(text), sorted(expected), "seed {seed}");
        for (n, page) in pages.iter().enumerate() {
            let place = format!("seed {seed}, page {n}");
            check_page(page, &place);
            check_cells(&tree, page, &place);
        }
        count += pages.len();
        turned += usize::from(pages.windows(2).any(|p| p[0].size.0 != p[1].size.0));
    }
    assert!(count > 700 && turned > 60, "{count}, {turned}");
}

/// The content of one of these documents
pub(super) fn random_table(rng: &mut Rng) -> String {
    Random::new(rng, Kind::Everything).content()
}

fn check_cells(tree: &FoTree, page: &PageArea, place: &str) {
    let boxes: Vec<_> = areas(tree, page)
        .into_iter()
        .filter(|(id, _)| id.starts_with('c'))
        .collect();
    let bottom = page.size.1 - 20_000;
    for (n, (id, (a, _))) in boxes.iter().enumerate() {
        assert!(a[3] <= bottom, "{place}: {id} {a:?}");
        for (other, (b, _)) in &boxes[..n] {
            let apart = a[0] >= b[2] || b[0] >= a[2] || a[1] >= b[3] || b[1] >= a[3];
            assert!(apart, "{place}: {id} {a:?} and {other} {b:?}");
        }
    }
}

/// The heights that the page breaker compares are those of the areas on the pages: a part of
/// a group is as high as its rows, and the cells in it have room for their content.
#[test]
fn parts_of_groups_are_as_high_as_their_rows() {
    let mut count = 0;
    for seed in 1..=60 {
        let model = Random::new(&mut Rng(seed * 0x9e37_79b9), Kind::Everything);
        let boxes = Job::new().boxes(&document((400, 100), &model.content()), 400_000);
        for number in 0..boxes.len() {
            let item = boxes.get(number).expect("test: a box");
            let BoxContent::Cut { group, cut: 1 } = &item.payload.content else {
                continue;
            };
            for from in 0..group.last_cut() {
                for to in from + 1..=group.last_cut() {
                    let height = group.extent(from, to).opt;
                    let tops = group.part_rows(from, to).tops;
                    assert_eq!(tops.last(), Some(&height), "seed {seed}: {from} to {to}");
                    for placed in group.placed(from, to) {
                        let [top, bottom] = placed.edges;
                        let [first, last] = placed.joints;
                        let content = placed.cell.list.extent(first, last).opt;
                        let end = top + placed.shift + content;
                        let is_inside = first == last || end <= bottom;
                        assert!(is_inside, "seed {seed}: {from} to {to}, {}", placed.number);
                        assert!(top >= 0 && bottom <= height);
                    }
                    count += 1;
                }
            }
        }
    }
    assert!(count > 5_000, "{count}");
}

fn many_rows(attributes: &str, count: usize, every: impl Fn(usize) -> String) -> FoTree {
    let rows: Vec<_> = (0..count).map(every).collect();
    let header = format!("<fo:table-header>{}</fo:table-header>", plain(&["h", "h"]));
    let columns = ["60pt", "60pt"];
    let content = table(attributes, &columns, &(header + &body(&rows)));
    document((200, 700), &content)
}

/// The exit check of the table unit: 2,500 and 10,000 rows
#[test]
fn many_rows_take_linear_work() {
    let two = |_| plain(&["word", "word word"]);
    assert_linear("rows", |count| many_rows("", count, two));
    let auto = |count| {
        let rows: Vec<_> = (0..count).map(two).collect();
        document((200, 700), &format!("<fo:table>{}</fo:table>", body(&rows)))
    };
    assert_linear("rows with measured columns", auto);
    let bordered = |_| {
        let border = r#"border="1pt solid black" padding="1pt""#;
        row("", &[cell(border, "word"), cell(border, "word")])
    };
    assert_linear("rows with borders", |count| many_rows("", count, bordered));
    // Two rows of every three belong together.
    let spanned = |number: usize| match number % 3 {
        0 => row(
            "",
            &[cell(r#"number-rows-spanned="2""#, "word"), cell("", "word")],
        ),
        1 => row("", &[cell(r#"column-number="2""#, "word")]),
        _ => plain(&["word", "word"]),
    };
    assert_linear("rows with spans", |count| many_rows("", count, spanned));
}

/// Rows that a cell spans are laid out together. 200 rows of them are no problem.
#[test]
fn a_cell_can_span_hundreds_of_rows() {
    let rows = |count: usize| {
        let first = [
            cell(&format!(r#"number-rows-spanned="{count}""#), "all"),
            cell("", "word"),
        ];
        let mut rows = vec![row("", &first)];
        rows.extend((1..count).map(|_| row("", &[cell(r#"column-number="2""#, "word")])));
        document((200, 120), &table("", &["60pt", "60pt"], &body(&rows)))
    };
    let job = Job::new();
    let pages = job.pages(&rows(200));
    assert_eq!(pages.len(), 20);
    assert_eq!(all_words(&pages).matches("word").count(), 200);
}

/// Rows that belong together take linear work as well, whatever ties them: one cell with a
/// word, one with a line for every row, one that must not be broken, or cells that overlap
/// like the steps of a stair.
#[test]
fn rows_tied_by_spans_take_linear_work() {
    let under = |attributes: &'static str, every: &'static str| {
        move |count: usize| {
            let content = every.repeat(count);
            let attributes = format!(r#"number-rows-spanned="{count}" {attributes}"#);
            let first = [cell(&attributes, &content), cell("", "word")];
            let mut rows = vec![row("", &first)];
            rows.extend((1..count).map(|_| row("", &[cell(r#"column-number="2""#, "word")])));
            document((200, 700), &table("", &["60pt", "60pt"], &body(&rows)))
        }
    };
    let one = |count: usize| {
        let first = cell(&format!(r#"number-rows-spanned="{count}""#), "all");
        let mut rows = vec![row("", &[first, cell("", "word")])];
        rows.extend((1..count).map(|_| row("", &[cell(r#"column-number="2""#, "word")])));
        document((200, 700), &table("", &["60pt", "60pt"], &body(&rows)))
    };
    let stair = |count: usize| {
        let step = |number: usize| {
            let column = number % 2 + 1;
            let span = 2.min(count - number);
            let cells = [cell(
                &format!(r#"column-number="{column}" number-rows-spanned="{span}""#),
                "word",
            )];
            if number == 0 {
                row(
                    "",
                    &[cells[0].clone(), cell(r#"column-number="2""#, "word")],
                )
            } else {
                row("", &cells)
            }
        };
        let rows: Vec<_> = (0..count).map(step).collect();
        document((200, 700), &table("", &["60pt", "60pt"], &body(&rows)))
    };
    let kept = r#"keep-together.within-page="always""#;
    in_parallel(0..=3, |case| match case {
        0 => assert_linear("rows under one cell", one),
        1 => assert_linear("rows beside a long text", under("", "aaaaaaaa ")),
        2 => assert_linear("rows beside a kept text", under(kept, "aaaaaaaa ")),
        // Its first pages take less than the others, so that it is compared for more rows.
        _ => assert_linear("a stair of cells", |count| stair(2 * count)),
    });
}

/// Automatic tables in each other are measured once for each of them, also if a container is
/// around each: its cells are kept until they are placed. If they were made again, every
/// table would double the work.
#[test]
fn automatic_tables_in_containers_are_measured_once() {
    let steps = |depth: usize, around: [&str; 2]| {
        let mut content = "<fo:block>word</fo:block>".to_owned();
        for _ in 0..depth {
            let table = format!(
                "<fo:table>{}</fo:table>",
                body(&[
                    // The first cells are kept in any case.
                    plain(&["a", "a"]),
                    plain(&["a", "a"]),
                    row("", &[cell("", "b"), cell("", &content)])
                ])
            );
            content = [around[0], &table, around[1]].concat();
        }
        let tree = document((400, 400), &content);
        WORK.with(|work| work.set(0));
        let pages = Job::new().pages(&tree);
        let steps = WORK.with(std::cell::Cell::get);
        // The word is broken where a tenth of the width is lost at every table.
        let letters = all_words(&pages).replace(' ', "");
        assert_eq!(letters.matches("word").count(), 1, "{letters}");
        steps
    };
    for around in [
        ["", ""],
        ["<fo:block-container>", "</fo:block-container>"],
        [
            r#"<fo:block-container width="90%">"#,
            "</fo:block-container>",
        ],
        [
            r#"<fo:block><fo:float float="start">"#,
            "</fo:float>x</fo:block>",
        ],
    ] {
        let [few, many] = [4, 8].map(|depth| steps(depth, around));
        // Work that is as much as the square of the depth is four times as much.
        assert!(many <= 6 * few, "{around:?}: {few} and {many} steps");
    }
}

/// On pages of alternating widths, what is left of such rows is laid out again for every
/// page, but only one page of it is made.
#[test]
fn rows_that_belong_together_on_alternating_pages() {
    let steps = |count: usize| {
        let first = cell(&format!(r#"number-rows-spanned="{count}""#), "all");
        let mut rows = vec![row("", &[first, cell("", "word")])];
        rows.extend((1..count).map(|_| row("", &[cell(r#"column-number="2""#, "word")])));
        let content = table(r#"width="100%""#, &[], &body(&rows));
        let tree = pages_of(&[("a", 200, 120), ("b", 180, 120)], SIDES, &content);
        WORK.with(|work| work.set(0));
        let pages = Job::new().pages(&tree);
        let steps = WORK.with(std::cell::Cell::get);
        assert_eq!(all_words(&pages).matches("word").count(), count);
        steps
    };
    let (few, many) = (steps(100), steps(400));
    assert!(many < few * 20, "{few} and {many} steps");
}

/// How long the rows take, in an optimised build
#[test]
#[ignore = "measures time"]
fn ten_thousand_rows() {
    for count in [2_500, 10_000] {
        let tree = many_rows("", count, |_| plain(&["word", "word word"]));
        let start = super::cpu_time::CpuTime::start();
        let pages = Job::new().pages(&tree);
        println!(
            "{count} rows: {} pages in {:?}",
            pages.len(),
            start.elapsed()
        );
    }
    let half = many_rows("", 1, |_| {
        let first = cell(r#"number-rows-spanned="2000""#, "all");
        let mut rows = vec![row("", &[first, cell("", "word")])];
        rows.extend((1..2_000).map(|_| row("", &[cell(r#"column-number="2""#, "word")])));
        rows.concat()
    });
    let start = super::cpu_time::CpuTime::start();
    let pages = Job::new().pages(&half);
    println!(
        "a span of 2000 rows: {} pages in {:?}",
        pages.len(),
        start.elapsed()
    );
}
