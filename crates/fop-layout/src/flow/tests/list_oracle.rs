//! Lists against an independent computation, and against pages that differ in width without
//! any other line break

use super::breaks::{all_words, document as pages_of, ids, words, FIRST, SIDES};
use super::lists::{block, item, list, random_blocks, Kind};
use super::support::{in_parallel, Rng};
use super::text::{lines, Job};
use crate::area::page::{PageArea, PageNodeKind};
use crate::flow::block::source::FlowSource;
use crate::flow::block::{BlockItem, BlockSource, Measure, Progress, Resume};
use crate::flow::element::{BreakTo, List};
use crate::flow::inline::collect::WORK;
use crate::flow::page::breaker::{PageBreaker, Part, Parts, Place, Section};
use crate::flow::{LayoutContext, Mpt};
use fop_core::{FoNodeData, FoTree, Result};
use std::fmt::Write as _;

/// The words of a part of an item that are still to be placed, paragraph by paragraph
type Rest = Vec<(usize, usize)>;

/// Places up to `rows` lines with `most` words each, from the row `top` on.
fn fill(rest: &mut Rest, rows: usize, most: usize, top: usize, out: &mut Vec<(usize, String)>) {
    for row in 0..rows {
        let Some((first, count)) = rest.first_mut() else {
            return;
        };
        let now = most.min(*count);
        out.push((top + row, words(*first, now)));
        *first += now;
        *count -= now;
        if *count == 0 {
            rest.remove(0);
        }
    }
}

/// Where every line stands if each page takes as many lines of both parts as it can
fn expected(
    items: &[[Rest; 2]],
    sizes: impl Fn(usize) -> (usize, usize),
) -> Vec<Vec<(usize, String)>> {
    let mut pages = vec![Vec::new()];
    let mut used = 0;
    for parts in items {
        let [mut label, mut body] = parts.clone();
        while !label.is_empty() || !body.is_empty() {
            let (rows, most) = sizes(pages.len() - 1);
            if used == rows {
                pages.push(Vec::new());
                used = 0;
                continue;
            }
            let page = pages.last_mut().expect("test: a page");
            let mut found = [Vec::new(), Vec::new()];
            fill(&mut label, rows - used, 1, used, &mut found[0]);
            fill(&mut body, rows - used, most, used, &mut found[1]);
            used += found[0].len().max(found[1].len());
            page.extend(found.concat());
        }
    }
    pages
}

/// Without `orphans` and `widows` each page is filled, whatever its width and height.
#[test]
fn parts_of_items_fill_every_page() {
    let mut turned = 0;
    for seed in 1..=300 {
        let mut rng = Rng(seed * 0x9e37_79b9);
        let mut next = 0;
        let mut part = |rng: &mut Rng, most: u64| -> Rest {
            let count = 1 + rng.below(3);
            (0..count)
                .map(|_| {
                    let count = 1 + rng.below(most) as usize;
                    let first = next;
                    next = (next + count) % 800;
                    (first, count)
                })
                .collect()
        };
        let items: Vec<_> = (0..1 + rng.below(6))
            .map(|_| [part(&mut rng, 9), part(&mut rng, 50)])
            .collect();
        let text = |rest: &Rest| -> String {
            rest.iter()
                .map(|&(first, count)| block("", &words(first, count)))
                .collect()
        };
        let content: Vec<_> = items
            .iter()
            .map(|[l, b]| item("", &text(l), &text(b)))
            .collect();
        let content = list(r#"orphans="1" widows="1""#, &content);
        // Lines of a page, and words of a body in a line
        let sizes = [0; 2].map(|_| (2 + rng.below(9) as usize, 1 + rng.below(5) as usize));
        let masters: Vec<_> = ["a", "b"]
            .into_iter()
            .zip(sizes)
            .map(|(name, (rows, most))| (name, 24 + 24 * most as u32, 12 * rows as u32 + 5))
            .collect();
        let sequence = if rng.one_in(2) { FIRST } else { SIDES };
        let job = Job::new();
        let pages = job.pages(&pages_of(&masters, sequence, &content));
        let of = |page: usize| {
            sizes[usize::from(if sequence == FIRST {
                page > 0
            } else {
                page % 2 == 1
            })]
        };
        let found: Vec<Vec<_>> = pages
            .iter()
            .map(|page| {
                let lines = lines(page).into_iter();
                let mut found: Vec<_> = lines
                    .map(|l| (l.top as usize / 12_000, l.text.trim_end().to_string()))
                    .collect();
                found.sort();
                found
            })
            .collect();
        let mut expected = expected(&items, of);
        expected.iter_mut().for_each(|page| page.sort());
        assert_eq!(found, expected, "seed {seed}");
        assert_eq!(ids(&job), [""; 0]);
        turned += usize::from(sizes[0].1 != sizes[1].1 && pages.len() > 3);
    }
    assert!(turned > 100, "{turned}");
}

/// The top, the bottom and the text of every line, and those of every block
fn heights(page: &PageArea) -> String {
    let mut out = String::new();
    let mut texts = lines(page).into_iter();
    for node in &page.nodes {
        let [_, y, _, h] = node.rect;
        match &node.kind {
            PageNodeKind::Block(decoration) => {
                let _ = writeln!(out, "{:?} {y} {h} {:?}", node.node, decoration.open);
            }
            PageNodeKind::Line { .. } => {
                let line = texts.next().expect("test: a line");
                let _ = writeln!(out, "{} {y} {h} {}", line.left, line.text);
            }
            _ => {}
        }
    }
    out
}

/// Every page is made again at another width, but the lines are the same. All lines are
/// equally high and nothing is between them: otherwise the parts of an item may be shifted
/// against each other after a break, and the best place for the next one can be another.
#[test]
fn making_an_item_again_changes_nothing() {
    let pages = in_parallel(1..=300, |seed| {
        let mut rng = Rng(seed * 0x517c_c1b7);
        let (mut content, mut texts) = (String::new(), Vec::new());
        random_blocks(&mut rng, 3, Kind::Plain, &mut texts, &mut content);
        let content = format!(r#"<fo:block orphans="1" widows="1">{content}</fo:block>"#);
        let width = 180 + 6 * rng.below(20) as u32;
        let height = 60 + 5 * rng.below(20) as u32;
        let of = |other: u32| {
            let masters = [("a", width, height), ("b", width + other, height)];
            let job = Job::new();
            let pages = job.pages(&pages_of(&masters, SIDES, &content));
            pages.iter().map(heights).collect::<Vec<_>>()
        };
        let (same, turned) = (of(0), of(1));
        for (n, (a, b)) in same.iter().zip(&turned).enumerate() {
            assert_eq!(a, b, "seed {seed}, page {n}");
        }
        assert_eq!(same.len(), turned.len(), "seed {seed}");
        same.len()
    });
    let pages_seen: usize = pages.iter().sum();
    assert!(pages_seen > 1_000, "{pages_seen}");
}

/// Pages of two sizes by turns, or one of the first size and then all of the other
struct Sizes {
    sizes: [(Mpt, Mpt); 2],
    is_first_only: bool,
}

impl Parts for Sizes {
    fn part(&self, at: Place, _: Section, _: bool) -> Part {
        let number = if self.is_first_only {
            at.page.min(1)
        } else {
            at.page % 2
        };
        let (width, len) = self.sizes[number as usize];
        Part {
            len,
            width,
            ends_page: true,
        }
    }

    fn after(&self, at: Place, _: Section, to: BreakTo) -> Place {
        let next = at.page + 1;
        let is_wrong = match to {
            BreakTo::OddPage => next % 2 == 1,
            BreakTo::EvenPage => next.is_multiple_of(2),
            _ => false,
        };
        let page = next + u32::from(is_wrong);
        Place { page, ..at }
    }

    fn class(&self, page: u32) -> u32 {
        if page == 0 {
            0
        } else {
            1 + page % 2
        }
    }
}

/// A source that takes no notice of [`BlockSource::limit`], or does
struct Limited<'t> {
    source: FlowSource<'t>,
    has_limit: bool,
}

impl BlockSource for Limited<'_> {
    fn more(
        &mut self,
        len: Mpt,
        out: &mut List<BlockItem>,
        cx: &mut LayoutContext<'_>,
    ) -> Result<Progress> {
        self.source.more(len, out, cx)
    }

    fn limit(&mut self, height: Mpt) {
        if self.has_limit {
            self.source.limit(height);
        }
    }

    fn resume(&mut self, at: &Resume, measure: Measure) -> Result<()> {
        self.source.resume(at, measure)
    }

    fn lines_after(
        &self,
        at: &Resume,
        measure: Measure,
        most: u32,
        cx: &LayoutContext<'_>,
    ) -> Result<u32> {
        self.source.lines_after(at, measure, most, cx)
    }

    fn has_few_lines(&self, at: &Resume, measure: Measure, cx: &LayoutContext<'_>) -> Result<bool> {
        self.source.has_few_lines(at, measure, cx)
    }
}

/// The parts of a flow and what is after each of them, and the work
fn broken(tree: &FoTree, parts: &Sizes, has_limit: bool) -> (Vec<String>, u64) {
    let job = Job::new();
    let (mut inserts, mut ids, markers) = Default::default();
    let mut cx = LayoutContext {
        tree,
        services: job.services(),
        inserts: &mut inserts,
        ids: &mut ids,
        markers: &markers,
        numbers: Default::default(),
    };
    let is_flow = |data: &FoNodeData| matches!(data, FoNodeData::Flow { .. });
    let flow = tree.iter().find(|(_, node)| is_flow(&node.data));
    let flow = flow.expect("test: a flow").0;
    let width = parts.sizes[0].0;
    let measure = Measure {
        column: width,
        span: width,
    };
    WORK.with(|work| work.set(0));
    let mut source = Limited {
        source: FlowSource::new(tree, flow, measure, &mut cx),
        has_limit,
    };
    let mut list = List::new();
    let mut breaker = PageBreaker::new(Place::default());
    let mut found = Vec::new();
    loop {
        let chosen = breaker.next(&mut list, &mut source, parts, &mut cx);
        let chosen = chosen.expect("test: parts");
        let Some(last) = chosen.last() else {
            return (found, WORK.with(std::cell::Cell::get));
        };
        for part in &chosen {
            // A row that is cut off has other numbers for its cuts, so that only the
            // places in the text count.
            let place = list.resume(part.to).map(|at| texts(&at));
            let height = list.extent(part.from, part.to);
            found.push(format!(
                "{:?} {} {height:?} {place:?}",
                part.place, part.last
            ));
        }
        list.drop_before(last.to);
    }
}

/// The places in the text without the numbers of boxes
fn texts(at: &Resume) -> String {
    let cells: Vec<_> = at.cells.iter().map(texts).collect();
    format!("{:?}+{} {cells:?}", at.node, at.offset)
}

/// That the rest of an item is not made up to its end before a page of another width
/// changes no break.
#[test]
fn the_limit_for_rows_changes_no_break() {
    let steps = in_parallel(1..=150, |seed| {
        let mut rng = Rng(seed * 0x2545_f491);
        let (mut content, mut texts) = (String::new(), Vec::new());
        random_blocks(&mut rng, 3, Kind::Everything, &mut texts, &mut content);
        // Everything is in one item, and the first page is of no importance.
        let content = list("", &[item("", &block("", "1."), &content)]);
        let tree = pages_of(&[("a", 200, 100), ("b", 200, 100)], FIRST, &content);
        let size = |rng: &mut Rng| {
            let width = 180_000 + 6_000 * rng.below(20) as Mpt;
            // Some are lower than a line, or high enough for many of them.
            let height = [5_000, 60_000, 150_000][rng.below(3) as usize];
            (width, height + 5_000 * rng.below(10) as Mpt)
        };
        let parts = Sizes {
            sizes: [size(&mut rng), size(&mut rng)],
            is_first_only: rng.one_in(4),
        };
        let (limited, steps) = broken(&tree, &parts, true);
        let (all, all_steps) = broken(&tree, &parts, false);
        assert_eq!(limited, all, "seed {seed}");
        (steps, all_steps)
    });
    let with: u64 = steps.iter().map(|(with, _)| with).sum();
    let without: u64 = steps.iter().map(|(_, without)| without).sum();
    assert!(with < without, "{with} and {without} steps");
}

/// One item with everything in it: paragraphs, one long paragraph, or another list
#[test]
fn a_long_item_takes_linear_work_at_any_width() {
    let paragraphs = |count| (0..count).map(|_| block("", "abc abc abc abc")).collect();
    let text = |count| block("", &"abc abc abc abc ".repeat(count));
    let inner = |count| {
        let items: Vec<_> = (0..count)
            .map(|_| item("", &block("", "-"), &block("", "abc abc abc abc")))
            .collect();
        list("", &items)
    };
    let contents: [&dyn Fn(usize) -> String; 3] = [&paragraphs, &text, &inner];
    for content in contents {
        let steps = |count| {
            let content = list("", &[item("", &block("", "1."), &content(count))]);
            let tree = pages_of(&[("a", 1, 1), ("b", 1, 1)], FIRST, &content);
            let parts = Sizes {
                sizes: [(120_000, 120_000), (140_000, 120_000)],
                is_first_only: false,
            };
            let (pages, steps) = broken(&tree, &parts, true);
            assert!(pages.len() > count / 20, "{}", pages.len());
            steps
        };
        let (few, many) = (steps(500), steps(2_000));
        assert!(many < few * 5, "{few} and {many} steps");
    }
}

/// If boxes are higher than the limit, it is raised for all lists in each other at once.
#[test]
fn high_boxes_in_nested_lists() {
    let mut content = block(r#"line-height="3000pt""#, "aaaaa bbbbb") + &block("", "end");
    for _ in 0..25 {
        content = list(
            r#"provisional-distance-between-starts="3pt" provisional-label-separation="0pt""#,
            &[item("", &block("", ""), &content)],
        );
    }
    let content = block("", "first") + &content;
    let sizes = [("a", 130, 40), ("b", 110, 40)];
    let job = Job::new();
    let pages = job.pages(&pages_of(&sizes, SIDES, &content));
    let texts: Vec<_> = pages
        .iter()
        .map(|page| all_words(std::slice::from_ref(page)))
        .collect();
    assert_eq!(texts, ["first", "aaaaa", "bbbbb", "end"]);
}
