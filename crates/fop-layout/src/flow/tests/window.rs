//! What is kept of a long page sequence: only what an open way may still need

use super::breaks::{document as pages_of, words, FIRST, LAST, SIDES};
use super::floats::random_floats;
use super::lists::{random_blocks, Kind};
use super::notes_on_pages::{random_columns, random_notes, random_together};
use super::references::{alternating, before, document as pages_with, sequence, Pages, REGIONS};
use super::references_in_cells::random_objects;
use super::support::{in_parallel, Rng};
use super::table_oracle::random_table;
use super::tables::{body, cell, plain, row, table};
use super::text::{document, lines, Job};
use crate::area::page::{PageArea, PageNode, PageNodeKind, PageSink};
use crate::flow::block::source::FlowSource;
use crate::flow::block::{BlockItem, BoxContent};
use crate::flow::element::List;
use crate::flow::inline::collect::WORK;
use crate::flow::page::breaker::PageBreaker;
use crate::flow::page::inserts::Inserts;
use crate::flow::reference::References;
use crate::flow::style::WORD_BROKEN;
use crate::flow::DocumentLayout;
use crate::Services;
use fop_context::{CancelToken, Clock, CollectSink, Context, Limits};
use fop_core::FoTree;
use fop_types::{FopError, Resource, Result, StopReason};
use std::cell::{Cell, RefCell};
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

thread_local! {
    /// Whether the layout drops nothing
    pub(in crate::flow) static KEEPS_ALL: Cell<bool> = const { Cell::new(false) };
    /// Whether it loads everything at once
    pub(in crate::flow) static LOADS_ALL: Cell<bool> = const { Cell::new(false) };
    /// Set while [`kept`] counts
    static KEPT: RefCell<Option<Kept>> = const { RefCell::new(None) };
}

/// How much there has been at most after a step of the breaker, before the pages were
/// dropped
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Kept {
    /// The boxes in the list, with those of the cells of rows
    boxes: usize,
    /// The frames and paragraphs that they refer to
    shared: usize,
    done: usize,
    to_come: usize,
    tables: usize,
    states: usize,
    notes: u32,
    rows: usize,
}

/// Counts what is there, if a test asks for it.
pub(in crate::flow) fn count(
    list: &List<BlockItem>,
    source: &FlowSource<'_>,
    breaker: &PageBreaker,
    inserts: &Inserts,
    references: &References<'_>,
) {
    if KEPT.with(|kept| kept.borrow().is_none()) {
        return;
    }
    let mut known = std::collections::HashSet::new();
    let boxes = boxes(list, &mut known);
    let [done, to_come, tables] = source.kept();
    let notes = [&inserts.notes, &inserts.floats].map(|series| series.end() - series.start());
    KEPT.with(|kept| {
        let mut kept = kept.borrow_mut();
        let Some(kept) = kept.as_mut() else {
            return;
        };
        *kept = Kept {
            boxes: kept.boxes.max(boxes),
            shared: kept.shared.max(known.len()),
            done: kept.done.max(done),
            to_come: kept.to_come.max(to_come),
            tables: kept.tables.max(tables),
            states: kept.states.max(breaker.kept()),
            notes: kept.notes.max(notes.iter().sum()),
            rows: kept.rows.max(references.kept()),
        };
    });
}

fn boxes(list: &List<BlockItem>, known: &mut std::collections::HashSet<usize>) -> usize {
    let mut count = 0;
    for item in (0..list.len()).filter_map(|number| list.get(number)) {
        count += 1;
        let mut around = Some(&item.payload.frame);
        while let Some(frame) = around.filter(|frame| known.insert(Arc::as_ptr(frame) as usize)) {
            around = frame.parent.as_ref();
        }
        match &item.payload.content {
            BoxContent::Line { paragraph, .. } => {
                known.insert(Arc::as_ptr(paragraph) as usize);
            }
            BoxContent::Cut { group, .. } => {
                if known.insert(Arc::as_ptr(group) as usize) {
                    let cells = group.cells.iter();
                    count += cells.map(|cell| boxes(&cell.list, known)).sum::<usize>();
                }
            }
            BoxContent::Viewport(_) | BoxContent::Empty => {}
        }
        let own = match &item.payload.content {
            BoxContent::Viewport(viewport) => Some(viewport),
            _ => None,
        };
        let placed = item.payload.placed.iter().map(|placed| &placed.viewport);
        let beside = item.payload.beside.iter();
        let floats = beside.flat_map(|beside| beside.floats.iter().map(|float| &float.viewport));
        for window in own.into_iter().chain(placed).chain(floats) {
            if known.insert(Arc::as_ptr(window) as usize) {
                count += boxes(&window.list, known);
            }
        }
    }
    count
}

/// What there was at most, and the number of pages
fn kept(tree: &FoTree) -> (Kept, u64) {
    KEPT.with(|kept| kept.replace(Some(Kept::default())));
    let job = Job::new();
    let mut pages = Counted::default();
    let layout = DocumentLayout::new(tree, job.services());
    layout.run(&mut pages).expect("test: laid out");
    let kept = KEPT.with(RefCell::take);
    (kept.expect("test: counted"), pages.0)
}

/// The number of pages, which are forgotten
#[derive(Default)]
pub(super) struct Counted(pub(super) u64);

impl PageSink for Counted {
    fn page(&mut self, _: PageArea) -> Result<()> {
        self.0 += 1;
        Ok(())
    }

    fn late(&mut self, _: u32, _: u32, _: Vec<PageNode>) -> Result<()> {
        Ok(())
    }
}

/// Kinds of documents, for [`long`]
pub(super) const KINDS: [&str; 19] = [
    "blocks",
    "paragraphs",
    "list",
    "table",
    "tied",
    "bodies",
    "tables",
    "measured",
    "nested",
    "marked",
    "empty",
    "containers",
    "windows",
    "floats",
    "notes",
    "before",
    "columns",
    "sections",
    "column-floats",
];

/// One page sequence with about so many pages. The body has room for ten lines, each of
/// ten characters.
pub(super) fn long(kind: &str, pages: usize) -> FoTree {
    let mut fo = String::new();
    let row = |a: &str, b: &str| {
        format!("<fo:table-row><fo:table-cell><fo:block>{a}</fo:block></fo:table-cell><fo:table-cell><fo:block>{b}</fo:block></fo:table-cell></fo:table-row>")
    };
    const TABLE: &str = r#"<fo:table table-layout="fixed" width="100%">"#;
    let header = format!("<fo:table-header>{}</fo:table-header>", row("h", "h"));
    match kind {
        "blocks" => {
            for n in 0..10 * pages {
                let _ = write!(fo, "<fo:block>w{n}</fo:block>");
            }
        }
        "paragraphs" => {
            for _ in 0..pages {
                // Nine lines of five words and a space as high as one
                let text = "aaa bbb ".repeat(22);
                let _ = write!(fo, r#"<fo:block space-after="12pt">{text}</fo:block>"#);
            }
        }
        "list" => {
            fo.push_str(r#"<fo:list-block provisional-distance-between-starts="24pt" provisional-label-separation="6pt">"#);
            for n in 0..10 * pages {
                let _ = write!(
                    fo,
                    r#"<fo:list-item><fo:list-item-label end-indent="label-end()"><fo:block>-</fo:block></fo:list-item-label><fo:list-item-body start-indent="body-start()"><fo:block>w{n}</fo:block></fo:list-item-body></fo:list-item>"#
                );
            }
            fo.push_str("</fo:list-block>");
        }
        // 9 rows and the header on each page
        "table" => {
            let _ = write!(fo, "{TABLE}{header}<fo:table-body>");
            for n in 0..9 * pages {
                fo.push_str(&row("a", &n.to_string()));
            }
            fo.push_str("</fo:table-body></fo:table>");
        }
        "tied" => {
            let _ = write!(fo, "{TABLE}<fo:table-body>");
            for n in 0..5 * pages {
                let _ = write!(
                    fo,
                    r#"<fo:table-row><fo:table-cell number-rows-spanned="2"><fo:block>a</fo:block></fo:table-cell><fo:table-cell><fo:block>{n}</fo:block></fo:table-cell></fo:table-row><fo:table-row><fo:table-cell column-number="2"><fo:block>b</fo:block></fo:table-cell></fo:table-row>"#
                );
            }
            fo.push_str("</fo:table-body></fo:table>");
        }
        "bodies" => {
            let _ = write!(fo, "{TABLE}{header}");
            for n in 0..9 * pages {
                let _ = write!(
                    fo,
                    "<fo:table-body>{}</fo:table-body>",
                    row("a", &n.to_string())
                );
            }
            fo.push_str("</fo:table>");
        }
        "tables" => {
            for n in 0..5 * pages {
                let row = row("a", &n.to_string());
                let _ = write!(
                    fo,
                    "{TABLE}{header}<fo:table-body>{row}</fo:table-body></fo:table>"
                );
            }
        }
        "measured" => {
            let _ = write!(fo, "<fo:table>{header}<fo:table-body>");
            for n in 0..9 * pages {
                fo.push_str(&row("a", &n.to_string()));
            }
            fo.push_str("</fo:table-body></fo:table>");
        }
        "nested" => {
            for n in 0..2 * pages {
                let inner = row("a", &n.to_string()).repeat(3);
                let _ = write!(
                    fo,
                    r#"<fo:list-block><fo:list-item><fo:list-item-label><fo:block/></fo:list-item-label><fo:list-item-body><fo:block>{TABLE}{header}<fo:table-body>{inner}</fo:table-body></fo:table><fo:block>c</fo:block></fo:block></fo:list-item-body></fo:list-item></fo:list-block>"#
                );
            }
        }
        "marked" => {
            for n in 0..10 * pages {
                let _ = write!(
                    fo,
                    r#"<fo:block><fo:marker marker-class-name="m">{n}</fo:marker>w{n}</fo:block>"#
                );
            }
        }
        "empty" => {
            for n in 0..10 * pages {
                let _ = write!(
                    fo,
                    r#"<fo:block/><fo:block><fo:block space-before="1pt"/></fo:block><fo:block>w{n}</fo:block>"#
                );
            }
        }
        // Containers of two lines, all of them in one
        "containers" => {
            fo.push_str("<fo:block-container>");
            for n in 0..5 * pages {
                let _ = write!(
                    fo,
                    r#"<fo:block-container><fo:block>w{n}</fo:block><fo:block-container><fo:block>c</fo:block></fo:block-container></fo:block-container>"#
                );
            }
            fo.push_str("</fo:block-container>");
        }
        // Three lines high: turned, with one at a place of its own in it
        "windows" => {
            for n in 0..3 * pages {
                let _ = write!(
                    fo,
                    r#"<fo:block-container width="40pt" height="40pt" reference-orientation="90"><fo:block>w{n}</fo:block><fo:block-container absolute-position="absolute" left="0pt" top="20pt" width="24pt" height="12pt"><fo:block>a</fo:block></fo:block-container></fo:block-container>"#
                );
            }
        }
        // A line of its own and one beside each float
        "floats" => {
            for n in 0..5 * pages {
                let _ = write!(
                    fo,
                    r#"<fo:block><fo:float float="start"><fo:block>f</fo:block></fo:float>w{n}</fo:block><fo:block clear="both">c</fo:block>"#
                );
            }
        }
        // One line and three of its footnote, so that every fifth footnote is on two pages
        "notes" => {
            for n in 0..5 * pages / 2 {
                let note = "<fo:block>n</fo:block>".repeat(3);
                let _ = write!(
                    fo,
                    r#"<fo:block>w{n}<fo:footnote><fo:inline>*</fo:inline><fo:footnote-body>{note}</fo:footnote-body></fo:footnote></fo:block>"#
                );
            }
        }
        // A line in one cell, its footnote and its before-float
        "before" => {
            for n in 0..10 * pages / 3 {
                let cell = format!(
                    r#"w{n}<fo:footnote><fo:inline>*</fo:inline><fo:footnote-body><fo:block>n</fo:block></fo:footnote-body></fo:footnote><fo:float float="before"><fo:block>f</fo:block></fo:float>"#
                );
                let _ = write!(
                    fo,
                    "{TABLE}<fo:table-body>{}</fo:table-body></fo:table>",
                    row(&cell, "a")
                );
            }
        }
        // Two columns of ten lines
        "columns" => {
            for n in 0..20 * pages {
                let _ = write!(fo, "<fo:block>w{n}</fo:block>");
            }
        }
        // Three lines in columns and two over all of them: 2 + 2 with a note of one line
        "sections" => {
            for n in 0..2 * pages {
                let _ = write!(
                    fo,
                    r#"<fo:block>a{n}</fo:block><fo:block>b</fo:block><fo:block>c</fo:block><fo:block span="all">d<fo:footnote><fo:inline>*</fo:inline><fo:footnote-body><fo:block>n</fo:block></fo:footnote-body></fo:footnote></fo:block><fo:block span="all">e</fo:block>"#
                );
            }
        }
        // Lines beside floats in columns
        "column-floats" => {
            for n in 0..10 * pages {
                let _ = write!(
                    fo,
                    r#"<fo:block><fo:float float="start"><fo:block>f</fo:block></fo:float>w{n}</fo:block><fo:block clear="both">c</fo:block>"#
                );
            }
        }
        _ => panic!("test: {kind} is unknown"),
    }
    if ["columns", "sections", "column-floats"].contains(&kind) {
        let regions = r#"<fo:region-body column-count="2" column-gap="12pt"/>"#;
        return pages_with((252, 120), regions, &sequence("", "", &fo));
    }
    document((120, 120), &fo)
}

/// Everything on the pages, the lines that came later, and the events
fn all_of(tree: &FoTree) -> Vec<String> {
    let job = Job::new();
    let mut pages = Pages::default();
    let result = DocumentLayout::new(tree, job.services()).run(&mut pages);
    let mut all = vec![format!("{:?}", result.err())];
    for page in &pages.pages {
        let mut out = format!(
            "{} {:?} {} {:?}\n",
            page.label, page.size, page.blank, page.late
        );
        for (id, point) in &page.ids {
            let _ = writeln!(out, "{id} {point:?}");
        }
        write_nodes(&page.nodes, &mut out);
        for late in &page.late {
            let _ = writeln!(out, "late {late}");
            let nodes = pages.late.get(&(page.index, *late));
            write_nodes(nodes.expect("test: a line"), &mut out);
        }
        all.push(out);
    }
    let events = job.events.take();
    all.extend(events.iter().map(|event| format!("{event:?}")));
    all
}

fn write_nodes(nodes: &[PageNode], out: &mut String) {
    for PageNode {
        end,
        node,
        rect,
        kind,
    } in nodes
    {
        let _ = write!(out, "{end} {node:?} {rect:?} ");
        let _ = match kind {
            PageNodeKind::Viewport { transform, clip } => {
                writeln!(out, "viewport {transform:?} {clip}")
            }
            PageNodeKind::Block(decoration) => writeln!(out, "block {:?}", decoration.open),
            PageNodeKind::InlineBox(decoration) => writeln!(out, "inline {:?}", decoration.open),
            PageNodeKind::Line { baseline } => writeln!(out, "line {baseline}"),
            PageNodeKind::Text(run) => {
                let glyphs = run.line.positions().filter(|glyph| glyph.first_of_cluster);
                let text: String = glyphs.map(|glyph| glyph.cluster_text).collect();
                writeln!(out, "text {} {text}", run.baseline)
            }
            PageNodeKind::Column => writeln!(out, "column"),
            PageNodeKind::Leader(_) => writeln!(out, "leader"),
            PageNodeKind::Image(id) => writeln!(out, "image {id:?}"),
            PageNodeKind::Link(target) => writeln!(out, "link {target:?}"),
            PageNodeKind::Late(number) => writeln!(out, "late {number}"),
        };
    }
}

/// A random document, one kind after the other, and whether it can be loaded at once
///
/// An automatic table is measured at the width of the page that is being filled when it is
/// read. If a table in it is as wide as the page, the widths depend on that page, and so on
/// how far ahead the breaker reads.
fn random(seed: u64, has_containers: bool) -> (FoTree, bool) {
    let mut rng = Rng(seed * 0x9e37_79b9);
    let sequences = [FIRST, SIDES, LAST];
    let order = sequences[rng.below(3) as usize];
    match seed % 4 {
        // Blocks and lists with spaces, borders, keeps, breaks, orphans and widows
        0 => {
            let (mut content, mut texts) = (String::new(), Vec::new());
            for _ in 0..3 {
                random_blocks(&mut rng, 2, Kind::Everything, &mut texts, &mut content);
            }
            let mut size = |name| {
                let width = 180 + 6 * rng.below(20) as u32;
                (name, width, 60 + 5 * rng.below(20) as u32)
            };
            (pages_of(&[size("a"), size("b")], order, &content), true)
        }
        // Grids with spans, and text with spaces that can be shrunk
        1 => {
            let mut content = String::new();
            for _ in 0..3 {
                content.push_str(&random_table(&mut rng));
                let text = words(0, 1 + rng.below(80) as usize);
                let _ = write!(
                    content,
                    r#"<fo:block space-before.minimum="1pt" space-before.optimum="6pt" space-before.maximum="8pt" keep-with-next.within-page="{}">{text}</fo:block>"#,
                    ["auto", "1", "always"][rng.below(3) as usize]
                );
            }
            let mut size = |name| {
                let width = 360 + 12 * rng.below(3) as u32;
                (name, width, 75 + 5 * rng.below(30) as u32)
            };
            (pages_of(&[size("a"), size("b")], order, &content), true)
        }
        // Ids, markers and citations before and after what they cite, on pages of one or
        // two sizes, in two page sequences
        _ => {
            let positions = [
                "first-starting-within-page",
                "first-including-carryover",
                "last-starting-within-page",
                "last-ending-within-page",
            ];
            let head = positions.map(|position| {
                format!(r#"<fo:retrieve-marker retrieve-class-name="m" retrieve-position="{position}"/>/"#)
            });
            let head = format!(
                r#"<fo:block>{}<fo:page-number/> of <fo:page-number-citation-last ref-id="end"/></fo:block>"#,
                head.concat()
            );
            let head = before(&head);
            let mut parts = [0, 1].map(|part| {
                let (mut content, count) =
                    random_objects(Rng(rng.below(1 << 40) + 1), has_containers);
                if has_containers && seed.is_multiple_of(3) {
                    // Rows that are higher than a page with their header
                    content = content.replace(r#"height="24pt""#, r#"height="60pt""#);
                }
                let mut fo = content;
                for _ in 0..12 {
                    let id = rng.below(count as u64);
                    let _ = write!(fo, r#"<fo:block>p <fo:page-number-citation ref-id="b{id}"/>-<fo:page-number-citation-last ref-id="b{id}"/></fo:block>"#);
                }
                if part == 0 {
                    fo
                } else {
                    // Every id is there once.
                    fo.replace("id=\"b", "id=\"c")
                }
            });
            parts[1].push_str(r#"<fo:block id="end"/>"#);
            let sequences = parts.map(|part| sequence("", &head, &part));
            let other = [480, 400][rng.below(2) as usize];
            let sizes = [(480, 132), (other, 144)];
            let tree = alternating(sizes, REGIONS, &sequences.concat());
            (tree, other == 480)
        }
    }
}

/// Neither when the content is loaded nor what is dropped has an influence on any area, id,
/// marker, citation or event.
#[test]
fn dropping_changes_nothing() {
    let [pages, loaded] = compare_kept(|n| random(n, false));
    assert!(pages > 1_500 && loaded > 150, "{pages} {loaded}");
}

/// The same with containers of every kind and floats, in the flow, in lists, in cells and in
/// headers that are repeated
#[test]
fn dropping_changes_nothing_of_containers_and_floats() {
    // The seeds of the third and fourth kind, which has them
    let [pages, loaded] = compare_kept(|n| random(4 * (n / 2) + 2 + n % 2, true));
    assert!(pages > 2_500 && loaded > 80, "{pages} {loaded}");
}

/// Floats that are beside several blocks, lists, tables and containers, on pages of one or two
/// widths
#[test]
fn dropping_changes_nothing_beside_floats() {
    let [pages, loaded] = compare_kept(|seed| {
        let height = 60 + 20 * (seed % 4) as u32;
        let other = [180, 150][seed as usize % 2];
        // Long enough that much of it is dropped. Every id is there once.
        let parts = [0, 1, 2].map(|part| {
            let fo = random_floats(3 * seed + part);
            fo.replace("id=\"c", &format!("id=\"p{part}-"))
        });
        let content = sequence("", "", &parts.concat());
        let sizes = [(180, height), (other, height)];
        (
            alternating(sizes, "<fo:region-body/>", &content),
            other == 180,
        )
    });
    assert!(pages > 3_000 && loaded == 120, "{pages} {loaded}");
}

/// Footnotes and before-floats in blocks, lists, tables and containers, on pages of one or two
/// sizes
#[test]
fn dropping_changes_nothing_with_notes() {
    let [pages, loaded] = compare_kept(|seed| random_notes(1_000 + seed));
    assert!(pages > 1_500 && loaded > 120, "{pages} {loaded}");
}

/// The same in columns, with parts that are over all of them
#[test]
fn dropping_changes_nothing_in_columns() {
    let [pages, loaded] = compare_kept(|seed| random_columns(1_000 + seed));
    assert!(pages > 700 && loaded == 240, "{pages} {loaded}");
}

/// The same with containers that are turned or have a place of their own, side floats and SVG
/// images, with notes and before-floats in all of them
#[test]
fn dropping_changes_nothing_of_everything_together() {
    let [pages, loaded] = compare_kept(|seed| random_together(1_000 + seed));
    assert!(pages > 700 && loaded > 50, "{pages} {loaded}");
}

/// Floats beside the text of columns. What follows the end of a column is laid out again if a
/// float has been beside it.
#[test]
fn dropping_changes_nothing_beside_floats_in_columns() {
    let [pages, _] = compare_kept(|seed| {
        let height = 60 + 20 * (seed % 4) as u32;
        let parts = [0, 1, 2].map(|part| {
            let fo = random_floats(3 * seed + part);
            let fo = fo.replace("id=\"c", &format!("id=\"p{part}-"));
            let heading = r#"<fo:block span="all">heading</fo:block>"#;
            fo + if seed % 3 == 0 { heading } else { "" }
        });
        let content = sequence("", "", &parts.concat());
        // Two columns of 180pt
        let regions = r#"<fo:region-body column-count="2" column-gap="18pt"/>"#;
        (pages_with((378, height), regions, &content), false)
    });
    assert!(pages > 1_500, "{pages}");
}

/// The pages of the documents, and how many of these have been loaded at once
fn compare_kept(random: fn(u64) -> (FoTree, bool)) -> [usize; 2] {
    let counts = in_parallel(1..=240, |seed| {
        let (tree, is_independent) = random(seed);
        let window = all_of(&tree);
        let with = |switch: &'static std::thread::LocalKey<Cell<bool>>| {
            switch.with(|switch| switch.set(true));
            let all = all_of(&tree);
            switch.with(|switch| switch.set(false));
            all
        };
        let mut others = vec![with(&KEEPS_ALL)];
        if is_independent {
            // What is found while loading is then reported before what is found while breaking.
            let mut loaded = with(&LOADS_ALL);
            let events = |all: &[String]| -> Vec<String> {
                let events = all.iter().filter(|part| part.starts_with("Event"));
                let mut events: Vec<_> = events.cloned().collect();
                events.sort();
                events
            };
            assert_eq!(events(&window), events(&loaded), "seed {seed}");
            loaded.retain(|part| !part.starts_with("Event"));
            let pages = window.iter().filter(|part| !part.starts_with("Event"));
            assert_eq!(pages.count(), loaded.len(), "seed {seed}");
            loaded.extend(window[loaded.len()..].iter().cloned());
            others.push(loaded);
        }
        for other in others {
            for (n, (a, b)) in window.iter().zip(&other).enumerate() {
                assert_eq!(a, b, "seed {seed}, page {n}");
            }
            assert_eq!(window.len(), other.len(), "seed {seed}");
        }
        (window.len(), is_independent)
    });
    let pages: usize = counts.iter().map(|(pages, _)| pages).sum();
    let loaded = counts.iter().filter(|(_, is_independent)| *is_independent);
    [pages, loaded.count()]
}

/// The cells of an automatic table are made to measure them. Only the first ones are kept
/// until they are placed, but that cannot be seen: rows with the same content are alike, and
/// what is wrong in the last one is reported as in the first one.
#[test]
fn measured_cells_that_are_not_kept_are_like_the_others() {
    let leader = r#"a<fo:leader leader-pattern="dots" leader-length="10%"/>b"#;
    // It has a header as high as a page, and a word that is too long.
    let inner = |word: &str| {
        let header = plain(&["h"]).replacen("table-row", r#"table-row height="70pt""#, 1);
        let header = format!("<fo:table-header>{header}</fo:table-header>");
        table("", &["30pt"], &(header + &body(&[plain(&[word])])))
    };
    let rows = (0..8).map(|n| {
        let inner = inner(&format!("w{n}xxxxx"));
        row("", &[cell("", leader), cell("", &inner), cell("", "c c")])
    });
    let rows: Vec<_> = rows.collect();
    let tree = document((300, 72), &format!("<fo:table>{}</fo:table>", body(&rows)));
    let job = Job::new();
    let pages = job.pages(&tree);
    let found: Vec<_> = pages.iter().map(lines).collect();
    // The header leaves no room for the second half of the word.
    assert_eq!(found.len(), 16);
    let number = |n: usize, text: &str| text.replace(&format!("w{n}"), "w");
    let of_row = |n: usize| -> Vec<_> {
        let lines = found[2 * n..2 * n + 2].iter().flatten();
        lines
            .map(|line| (number(n, &line.text), line.left, line.right, line.top))
            .collect()
    };
    let mut events = vec![Vec::new(); 8];
    for event in job.events.take() {
        if let Some((_, word)) = event.params.first() {
            let n = (0..8).find(|n| word.starts_with(&format!("w{n}")));
            events[n.expect("test: a row")].push(event.id);
        }
    }
    assert_eq!(events[0], [WORD_BROKEN]);
    for n in 1..8 {
        assert_eq!(of_row(n), of_row(0), "row {n}");
        assert_eq!(events[n], events[0], "row {n}");
    }
}

/// The areas of a line that waits for a number count once, when it is there.
#[test]
fn late_lines_count_once_against_the_limit() {
    let citation = r#"<fo:page-number-citation ref-id="z"/>"#;
    let citations = format!("<fo:block>a {citation} b {citation}</fo:block>").repeat(20);
    let tree = document(
        (120, 120),
        &format!(r#"{citations}<fo:block id="z">z</fo:block>"#),
    );
    let mut pages = Pages::default();
    DocumentLayout::new(&tree, Job::new().services())
        .run(&mut pages)
        .expect("test: laid out");
    let late: usize = pages.late.values().map(Vec::len).sum();
    let nodes: usize = pages.pages.iter().map(|page| page.nodes.len()).sum();
    assert_eq!(pages.late.len(), 20);
    let areas = (nodes + late) as u64;
    let (reason, ..) = stopped(&tree, Stop::Limit(Resource::Areas, areas));
    assert_eq!(reason, None);
    let (reason, ..) = stopped(&tree, Stop::Limit(Resource::Areas, areas - 1));
    let expected = StopReason::LimitExceeded {
        resource: Resource::Areas,
        maximum: areas - 1,
    };
    assert_eq!(reason, Some(expected));
}

/// The exit check of the unit: as many boxes, frames, steps, states and tables are kept for
/// 2,000 pages as for 200.
#[test]
fn a_long_page_sequence_keeps_no_more_than_a_short_one() {
    // The last one is the other exit check: a table of 20,000 rows.
    in_parallel(0..=KINDS.len() as u64, |number| {
        let Some(kind) = KINDS.get(number as usize) else {
            let (short, _) = kept(&long("table", 100));
            let (longer, _) = kept(&long("table", 20_000 / 9 + 1));
            assert_eq!(short, longer);
            return;
        };
        let (short, few) = kept(&long(kind, 200));
        let (longer, many) = kept(&long(kind, 2_000));
        assert!((200..=230).contains(&few), "{kind}: {few} pages");
        assert!((2_000..=2_300).contains(&many), "{kind}: {many} pages");
        assert_eq!(short, longer, "{kind}");
        // Less than ten pages of ten lines, each of them in one cell of two
        assert!(
            short.boxes < 1_000 && short.boxes >= 10,
            "{kind}: {short:?}"
        );
    });
}

/// How a job is stopped
#[derive(Clone, Copy, Debug)]
enum Stop {
    /// By a limit for this resource
    Limit(Resource, u64),
    /// By a token that is cancelled when there are so many pages
    Cancel(u64),
    /// By a clock that jumps behind the deadline when there are so many pages
    Deadline(u64),
}

/// A clock that stands still until it is moved
#[derive(Default)]
struct Hands(AtomicU64);

impl Clock for Hands {
    fn now(&self) -> Duration {
        Duration::from_secs(self.0.load(Ordering::Relaxed))
    }
}

/// Counts the pages and stops the job after one of them.
struct Stopper {
    stop: Stop,
    pages: u64,
    token: CancelToken,
    clock: Arc<Hands>,
}

impl PageSink for Stopper {
    fn page(&mut self, _: PageArea) -> Result<()> {
        self.pages += 1;
        match self.stop {
            Stop::Cancel(pages) if pages == self.pages => self.token.cancel(),
            Stop::Deadline(pages) if pages == self.pages => {
                self.clock.0.store(60, Ordering::Relaxed)
            }
            _ => {}
        }
        Ok(())
    }

    fn late(&mut self, _: u32, _: u32, _: Vec<PageNode>) -> Result<()> {
        Ok(())
    }
}

/// The reason why a job stops, the pages before, and the steps
fn stopped(tree: &FoTree, stop: Stop) -> (Option<StopReason>, u64, u64) {
    let limits = match stop {
        Stop::Limit(Resource::Pages, most) => Limits::default().with_max_pages(Some(most)),
        Stop::Limit(_, most) => Limits::default().with_max_areas(Some(most)),
        _ => Limits::default(),
    };
    let mut sink = Stopper {
        stop,
        pages: 0,
        token: CancelToken::default(),
        clock: Arc::default(),
    };
    let clock: Arc<dyn Clock> = sink.clock.clone();
    let ctx = Context::builder().limits(limits).clock(clock);
    let ctx = ctx.cancel_token(sink.token.clone());
    let ctx = ctx.deadline(Duration::from_secs(1));
    let ctx = ctx.sink(Arc::new(CollectSink::default()));
    let ctx = ctx.build().expect("test: a context");
    let job = Job::new();
    let services = Services {
        ctx: &ctx,
        ..job.services()
    };
    WORK.with(|work| work.set(0));
    let result = DocumentLayout::new(tree, services).run(&mut sink);
    let reason = match result {
        Err(FopError::Stopped(reason)) => Some(reason),
        Err(error) => panic!("test: {error}"),
        Ok(()) => None,
    };
    (reason, sink.pages, WORK.with(Cell::get))
}

/// A limit, the deadline and cancelling stop the work, not only the output: after five pages
/// of 2,000, no more has been done than for a document of 25 pages, which is all that the
/// breaker looks at.
#[test]
fn a_stopped_job_does_no_more_work() {
    for kind in ["blocks", "list", "table"] {
        let tree = long(kind, 2_000);
        let nothing = Stop::Limit(Resource::Pages, 1_000_000);
        let (reason, pages, most) = stopped(&long(kind, 25), nothing);
        assert_eq!((reason, pages), (None, 25), "{kind}");
        // The areas of the first five pages and one of the sixth
        let job = Job::new();
        let nodes = job.pages(&long(kind, 25));
        let nodes: usize = nodes[..5].iter().map(|page| page.nodes.len()).sum();
        let areas = nodes as u64 + 1;
        let limit = |resource, maximum| StopReason::LimitExceeded { resource, maximum };
        let stops = [
            (Stop::Limit(Resource::Pages, 5), limit(Resource::Pages, 5)),
            (
                Stop::Limit(Resource::Areas, areas),
                limit(Resource::Areas, areas),
            ),
            (Stop::Cancel(5), StopReason::Cancelled),
            (Stop::Deadline(5), StopReason::DeadlineExceeded),
        ];
        for (stop, expected) in stops {
            let (reason, pages, work) = stopped(&tree, stop);
            assert_eq!((reason, pages), (Some(expected), 5), "{kind}: {stop:?}");
            assert!(work < most, "{kind}: {stop:?}: {work} and {most} steps");
        }
    }
}

/// A clock that goes on by a second whenever it is read
#[derive(Default)]
struct Ticks(AtomicU64);

impl Clock for Ticks {
    fn now(&self) -> Duration {
        Duration::from_secs(self.0.fetch_add(1, Ordering::Relaxed))
    }
}

/// A page with 40 columns of 20 lines has thousands of places where a column can begin. The
/// deadline stops the job while these are looked at, not only when the page is complete.
#[test]
fn the_deadline_stops_inside_a_page_with_many_columns() {
    let lines: String = (0..800)
        .map(|n| format!("<fo:block>w{n}</fo:block>"))
        .collect();
    let regions = r#"<fo:region-body column-count="40" column-gap="6pt"/>"#;
    let tree = pages_with((1_434, 240), regions, &sequence("", "", &lines));
    let run = |seconds: u64| {
        let clock: Arc<dyn Clock> = Arc::new(Ticks::default());
        let ctx = Context::builder().clock(clock);
        let ctx = ctx.deadline(Duration::from_secs(seconds));
        let ctx = ctx.build().expect("test: a context");
        let job = Job::new();
        let services = Services {
            ctx: &ctx,
            ..job.services()
        };
        WORK.with(|work| work.set(0));
        let result = DocumentLayout::new(&tree, services).run(&mut Pages::default());
        (result, WORK.with(Cell::get))
    };
    let (result, all) = run(1_000_000);
    assert!(result.is_ok(), "{result:?}");
    // After 60 readings all boxes are there. Without one in the search, the page would be complete
    // before the 80th.
    let (result, some) = run(80);
    assert!(
        matches!(result, Err(FopError::Stopped(StopReason::DeadlineExceeded))),
        "{result:?}"
    );
    assert!(some < all / 2, "{some} and {all} steps");
}

/// The areas of a page are counted while it is made: the limit stops the job inside of a
/// page with 20,000 lines.
#[test]
fn the_limit_of_areas_stops_inside_a_page() {
    let mut content = String::new();
    for n in 0..20_000 {
        let _ = write!(content, "<fo:block>w{n}</fo:block>");
    }
    let tree = document((120, 250_000), &content);
    let (reason, pages, all) = stopped(&tree, Stop::Limit(Resource::Areas, 1_000_000));
    assert_eq!((reason, pages), (None, 1));
    let (reason, pages, some) = stopped(&tree, Stop::Limit(Resource::Areas, 30));
    let expected = StopReason::LimitExceeded {
        resource: Resource::Areas,
        maximum: 30,
    };
    assert_eq!((reason, pages), (Some(expected), 0));
    // At least one step for each line that has no area
    assert!(some + 19_000 < all, "{some} and {all} steps");
}
