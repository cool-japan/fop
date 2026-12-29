//! Text on finished pages: heights, alignment and breaks of lines
//!
//! Courier 10pt is 6pt wide in every character, with an ascender of 6.29pt and a
//! descender of 1.57pt; Times has 6.83pt and 2.17pt.

use super::support::{Rng, FONT_POLICY};
use crate::area::{PageArea, PageNodeKind, PageSink};
use crate::events::{CONTENT_OVERFLOW, KEEP_BROKEN, WORD_BROKEN};
use crate::flow::axes::{LogicalPoint, LogicalSize};
use crate::flow::block::source::FlowSource;
use crate::flow::block::{Anchor, BlockItem, BlockSource, BoxContent, Measure, Progress};
use crate::flow::element::{BreakTo, List};
use crate::flow::inline::collect::WORK;
use crate::flow::inline::place::{place_line, Reference};
use crate::flow::inline::slot::Numbers;
use crate::flow::page::inserts::Inserts;
use crate::flow::tree::FrameIds;
use crate::flow::{DocumentLayout, LayoutContext, Mpt};
use crate::hyphenation::Hyphenator;
use crate::Services;
use build_font::{collection, FontBuilder};
use fop_context::{CollectSink, Context, Event, Limits};
use fop_core::{FoNodeData, FoTree, FoTreeBuilder};
use fop_fonts::{FontSession, FontSet, FontSetBuilder};
use fop_resources::{AccessPolicy, ImageStore, ImageStoreOptions, PolicyResolver};
use fop_types::Result;
use std::collections::HashMap;
use std::sync::Arc;

#[path = "../../../../fop-fonts/tests/support/build_font.rs"]
#[allow(dead_code)]
mod build_font;

/// A flow of one page sequence. The body has the given size in points, and is 10pt
/// from all edges of the page.
pub(super) fn document((width, height): (u32, u32), content: &str) -> FoTree {
    let (page_width, page_height) = (width + 20, height + 20);
    let document = format!(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"><fo:layout-master-set><fo:simple-page-master master-name="m" page-width="{page_width}pt" page-height="{page_height}pt" margin="10pt"><fo:region-body/></fo:simple-page-master></fo:layout-master-set><fo:page-sequence master-reference="m"><fo:flow flow-name="xsl-region-body" font-family="Courier" font-size="10pt" line-height="12pt">{content}</fo:flow></fo:page-sequence></fo:root>"#
    );
    let tree = FoTreeBuilder::new().parse_str(&document);
    tree.expect("test: a valid document")
}

#[derive(Default)]
struct Pages(Vec<PageArea>);

impl PageSink for Pages {
    fn page(&mut self, page: PageArea) -> Result<()> {
        self.0.push(page);
        Ok(())
    }

    fn late(&mut self, _: u32, _: u32, _: Vec<crate::area::PageNode>) -> Result<()> {
        panic!("test: there are no late places");
    }
}

pub(super) struct Job {
    pub(super) events: Arc<CollectSink>,
    ctx: Context,
    fonts: FontSession,
    pub(super) images: ImageStore,
}

impl Job {
    pub(super) fn new() -> Self {
        Self::with(FontSet::standard_only())
    }

    fn with(fonts: Arc<FontSet>) -> Self {
        Self::build(fonts, Limits::default())
    }

    pub(super) fn limited(limits: Limits) -> Self {
        Self::build(FontSet::standard_only(), limits)
    }

    fn build(fonts: Arc<FontSet>, limits: Limits) -> Self {
        let events = Arc::new(CollectSink::default());
        let ctx = Context::builder().limits(limits).sink(events.clone());
        let ctx = ctx.build();
        // Images are in the documents.
        let resolver = PolicyResolver::new(&AccessPolicy::deny_all(), []);
        let resolver = resolver.expect("test: a policy without directories");
        Self {
            events,
            ctx: ctx.expect("test: context"),
            fonts: FontSession::new(fonts, FONT_POLICY),
            images: ImageStore::new(Arc::new(resolver), ImageStoreOptions::default()),
        }
    }

    pub(super) fn services(&self) -> Services<'_> {
        Services {
            ctx: &self.ctx,
            fonts: &self.fonts,
            images: &self.images,
            base: None,
            hyphenation: Hyphenator::built_in(),
        }
    }

    pub(super) fn pages(&self, tree: &FoTree) -> Vec<PageArea> {
        self.run(tree).expect("test: laid out")
    }

    pub(super) fn run(&self, tree: &FoTree) -> Result<Vec<PageArea>> {
        let mut pages = Pages::default();
        DocumentLayout::new(tree, self.services()).run(&mut pages)?;
        Ok(pages.0)
    }

    /// All boxes of the flow in a document
    pub(super) fn boxes(&self, tree: &FoTree, width: Mpt) -> List<BlockItem> {
        let (mut inserts, mut ids) = (Inserts::default(), FrameIds::default());
        let markers = HashMap::new();
        let mut cx = LayoutContext {
            tree,
            services: self.services(),
            inserts: &mut inserts,
            ids: &mut ids,
            markers: &markers,
            numbers: Numbers::default(),
        };
        let is_flow = |data: &FoNodeData| matches!(data, FoNodeData::Flow { .. });
        let flow = tree.iter().find(|(_, node)| is_flow(&node.data));
        let flow = flow.expect("test: a flow").0;
        let measure = Measure {
            column: width,
            span: width,
        };
        let mut source = FlowSource::new(tree, flow, measure, &mut cx);
        let mut list = List::new();
        while source.more(0, &mut list, &mut cx).expect("test: boxes") != Progress::Finished {}
        assert!(list.is_closed());
        list
    }
}

/// A line on a page, relative to the body
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Found {
    pub(super) text: String,
    /// The ends of its glyphs
    pub(super) left: i32,
    pub(super) right: i32,
    pub(super) top: i32,
    pub(super) height: i32,
    pub(super) baseline: i32,
}

pub(super) const EDGE: i32 = 10_000;

pub(super) fn lines(page: &PageArea) -> Vec<Found> {
    let mut found: Vec<Found> = Vec::new();
    for node in &page.nodes {
        let [x, y, width, height] = node.rect;
        match &node.kind {
            PageNodeKind::Line { baseline } => found.push(Found {
                text: String::new(),
                left: i32::MAX,
                right: i32::MIN,
                top: y - EDGE,
                height,
                baseline: baseline - EDGE,
            }),
            PageNodeKind::Text(run) => {
                let line = found.last_mut().expect("test: text is in a line");
                assert_eq!(run.baseline - EDGE, line.baseline);
                assert_eq!(run.line.width().millipoints(), width);
                let glyphs = run.line.positions().filter(|g| g.first_of_cluster);
                line.text.extend(glyphs.map(|g| g.cluster_text));
                line.left = line.left.min(x - EDGE);
                line.right = line.right.max(x + width - EDGE);
            }
            PageNodeKind::Late(_) => panic!("test: there are no late places"),
            // The tests in `blocks` and `inline` look at them.
            _ => {}
        }
    }
    found
}

/// The lines on the first page of a document
fn first(size: (u32, u32), content: &str) -> Vec<Found> {
    let pages = Job::new().pages(&document(size, content));
    lines(&pages[0])
}

/// The text of each line with its left and right end
fn ends(size: (u32, u32), content: &str) -> Vec<(String, i32, i32)> {
    let lines = first(size, content).into_iter();
    lines.map(|l| (l.text, l.left, l.right)).collect()
}

fn line(text: &str, left: i32, right: i32) -> (String, i32, i32) {
    (text.into(), left, right)
}

fn baselines(content: &str) -> Vec<i32> {
    let lines = first((200, 400), content).into_iter();
    lines.map(|line| line.baseline).collect()
}

/// The example of the design: Times 10pt in lines of 14pt, with a word of 20pt.
#[test]
fn each_strategy_has_its_own_heights() {
    for (strategy, height, baseline) in [
        // 2.5 + 13.66 + 4.34 + 2.5
        ("max-height", 23_000, 16_160),
        ("font-height", 14_000, 9_330),
        // The word has 14pt for 18pt: 13.66 - 2 above, and the block 4.67 below
        ("line-height", 16_330, 11_660),
    ] {
        let block = format!(
            r#"<fo:block font-family="Times" line-height="14pt" line-stacking-strategy="{strategy}">a <fo:inline font-size="20pt">b</fo:inline></fo:block><fo:block>c</fo:block>"#
        );
        let found = first((200, 200), &block);
        assert_eq!(found[0].height, height, "{strategy}");
        assert_eq!(found[0].baseline, baseline, "{strategy}");
        assert_eq!(found[1].top, height, "{strategy}");
    }
}

/// Only the lines that have the large word are higher, and an empty inline does not
/// count.
#[test]
fn a_line_has_the_height_of_what_is_in_it() {
    // Three words to a line of 10 characters
    let found = first(
        (60, 200),
        r#"<fo:block>aa bb cc <fo:inline font-size="20pt">d</fo:inline> ee ff gg<fo:inline id="i" font-size="50pt"/> hh</fo:block>"#,
    );
    let texts: Vec<_> = found.iter().map(|line| line.text.trim_end()).collect();
    assert_eq!(texts, ["aa bb cc", "d ee ff", "gg hh"]);
    // Twice as large: 7.86 more
    let heights: Vec<_> = found.iter().map(|line| line.height).collect();
    assert_eq!(heights, [12_000, 19_860, 12_000]);
}

/// White space that vanishes at the end of a line does not count either.
#[test]
fn a_space_at_a_line_end_has_no_height() {
    let found = first(
        (60, 200),
        r#"<fo:block>aa bb cc<fo:inline font-size="20pt"> </fo:inline>dddddddd</fo:block>"#,
    );
    let heights: Vec<_> = found.iter().map(|line| line.height).collect();
    assert_eq!(heights, [12_000, 12_000]);
}

/// 7.16.4: numbers are inherited as numbers, `normal` is 1.2 here.
#[test]
fn line_heights_follow_the_font_size() {
    for (value, height) in [("normal", 24_000), ("1.5", 30_000), ("150%", 30_000)] {
        let block = format!(r#"<fo:block line-height="{value}" font-size="20pt">a</fo:block>"#);
        assert_eq!(first((200, 200), &block)[0].height, height, "{value}");
    }
    let inherited =
        r#"<fo:block line-height="1.5"><fo:block font-size="20pt">a</fo:block></fo:block>"#;
    assert_eq!(first((200, 200), inherited)[0].height, 30_000);
}

/// Times 10pt in 14pt has a half-leading of 2.5pt.
#[test]
fn leading_can_vanish_or_merge() {
    let two = |attributes: &str| {
        baselines(&format!(
            r#"<fo:block font-family="Times" line-height="14pt" linefeed-treatment="preserve" {attributes}>a&#10;b</fo:block><fo:block font-family="Times" line-height="14pt">c</fo:block>"#
        ))
    };
    assert_eq!(two(""), [9_330, 23_330, 37_330]);
    // Discarded at the top of the page; everywhere else it stays.
    let discard = two(r#"line-height.conditionality="discard""#);
    assert_eq!(discard, [6_830, 20_830, 34_830]);
    // With a precedence other than force only one of two equal spaces stays (4.3.1).
    // The one after the last line gives way to that of the next block, which is forced:
    // the spaces of all lines without anything between them are one sequence.
    let merged = two(r#"line-height.precedence="0""#);
    assert_eq!(merged, [9_330, 9_330 + 11_500, 9_330 + 2 * 11_500]);
}

/// Lines of Times have 6.83pt above and 2.17pt below the baseline, here with 2.5pt of
/// leading before and after them that can merge or vanish.
#[test]
fn leading_of_lines_in_different_blocks() {
    let two = |first: &str, second: &str| {
        let height = r#"font-family="Times" line-height="14pt""#;
        let soft = r#"line-height.precedence="1" line-height.conditionality="discard""#;
        baselines(&format!(
            r#"<fo:block {height} {soft} {first}>a</fo:block><fo:block {height} {soft} {second}>b</fo:block>"#
        ))
    };
    // The first one vanishes at the top of the page, two in the middle are one.
    assert_eq!(two("", ""), [6_830, 6_830 + 11_500]);
    // The space of a block neither merges with them nor keeps them apart.
    let spaced = two(r#"space-after="4pt""#, r#"space-before="3pt""#);
    assert_eq!(spaced, [6_830, 6_830 + 15_500]);
    // Padding does, also from the top of the page.
    let padded = two(r#"padding-before="1pt""#, r#"padding-before="1pt""#);
    assert_eq!(padded, [1_000 + 9_330, 1_000 + 9_330 + 15_000]);
    // The one with the higher precedence stays, although it is smaller.
    // The one with the higher precedence stays, although it is smaller.
    let higher = baselines(
        r#"<fo:block font-family="Times" line-height="14pt" line-height.precedence="1">a</fo:block><fo:block font-family="Times" line-height="11pt" line-height.precedence="2">b</fo:block>"#,
    );
    assert_eq!(higher, [9_330, 9_330 + 2_170 + 1_000 + 6_830]);
    // With `line-height` as the strategy, a line has no space that could merge (4.5).
    let inside = two("", r#"line-stacking-strategy="line-height""#);
    assert_eq!(inside, [6_830, 6_830 + 2_170 + 2_500 + 9_330]);
}

/// At the end of a page, the leading vanishes only if no padding is after it.
#[test]
fn padding_keeps_leading_at_the_end_of_a_page() {
    // 9 for the font, and 2.5 and 1 after it
    for (padding, len) in [("0pt", 9_000), ("1pt", 12_500)] {
        let block = format!(
            r#"<fo:block font-family="Times" line-height="14pt" line-height.conditionality="discard" padding-after="{padding}">a</fo:block>"#
        );
        let list = Job::new().boxes(&document((100, 100), &block), 100_000);
        assert_eq!(list.extent(0, 1).opt, len, "{padding}");
    }
    // The same where the block goes on on the next page and its padding is retained
    for (conditionality, len) in [("discard", 9_000), ("retain", 12_500)] {
        let block = format!(
            r#"<fo:block font-family="Times" line-height="14pt" line-height.conditionality="discard" padding-after="1pt" padding-after.conditionality="{conditionality}" linefeed-treatment="preserve">a&#10;b</fo:block>"#
        );
        let list = Job::new().boxes(&document((100, 100), &block), 100_000);
        assert_eq!(list.extent(0, 1).opt, len, "{conditionality}");
    }
}

/// Two lines of 9pt with twice 2.5pt between them fill 23pt exactly if the leading
/// around them vanishes, and need 28pt if it stays.
#[test]
fn leading_at_the_ends_of_a_page_can_vanish() {
    for (height, conditionality, pages) in [
        (23, "discard", 1),
        (22, "discard", 2),
        (28, "retain", 1),
        (27, "retain", 2),
    ] {
        let block = format!(
            r#"<fo:block font-family="Times" line-height="14pt" line-height.conditionality="{conditionality}" orphans="1" widows="1" linefeed-treatment="preserve">a&#10;b</fo:block>"#
        );
        let found = Job::new().pages(&document((100, height), &block));
        assert_eq!(found.len(), pages, "{height} {conditionality}");
    }
}

/// The left and right end of every text on the first page
fn texts(content: &str) -> Vec<(i32, i32)> {
    let pages = Job::new().pages(&document((60, 200), content));
    let texts = pages[0].nodes.iter();
    let texts = texts.filter(|node| matches!(node.kind, PageNodeKind::Text(_)));
    let ends = texts.map(|node| node.rect);
    ends.map(|[x, _, width, _]| (x - EDGE, x + width - EDGE))
        .collect()
}

/// Courier has no Hebrew letters; the marks for them are as wide as all its glyphs,
/// 6pt. The second word is to the left of the first one, with its start edge on its right.
#[test]
fn padding_is_on_the_side_that_the_text_begins() {
    let found = texts(
        "<fo:block direction=\"rtl\">\u{5D0}\u{5D1}<fo:inline padding-start=\"5pt\" padding-end=\"3pt\">\u{5D2}\u{5D3}</fo:inline></fo:block>",
    );
    assert_eq!(found, [(3_000, 15_000), (20_000, 32_000)]);
}

/// 36pt are left over. A word space can take 3pt and the space of the inline 3pt as
/// well, so that each gets a half.
#[test]
fn spaces_of_inlines_take_their_share() {
    let found = texts(
        r#"<fo:block text-align-last="justify">a b<fo:inline space-start.optimum="0pt" space-start.maximum="3pt" space-start.minimum="0pt">c</fo:inline></fo:block>"#,
    );
    assert_eq!(found, [(0, 36_000), (54_000, 60_000)]);
}

#[test]
fn alignment_of_lines_and_last_lines() {
    // Room for 20 characters; the first line has 14, the last one 9.
    let text = "aaaa bbbb cccc dddddd eeee";
    let (first_line, last) = ("aaaa bbbb cccc", "dddddd eeee");
    for (attributes, left, right) in [
        (r#"text-align="start""#, [0, 0], [84, 66]),
        (r#"text-align="center""#, [18, 27], [102, 93]),
        (r#"text-align="end""#, [36, 54], [120, 120]),
        (r#"text-align="justify""#, [0, 0], [120, 66]),
        (r#"text-align="outside""#, [36, 54], [120, 120]),
        (r#"text-align="inside""#, [0, 0], [84, 66]),
        (
            r#"text-align="justify" text-align-last="center""#,
            [0, 27],
            [120, 93],
        ),
        (
            r#"text-align="end" text-align-last="start""#,
            [36, 0],
            [120, 66],
        ),
        (
            r#"text-align="center" text-align-last="justify""#,
            [18, 0],
            [102, 120],
        ),
    ] {
        let block = format!("<fo:block {attributes}>{text}</fo:block>");
        let expected = [
            line(first_line, left[0] * 1_000, right[0] * 1_000),
            line(last, left[1] * 1_000, right[1] * 1_000),
        ];
        let found = ends((120, 200), &block).into_iter();
        let found: Vec<_> = found
            .map(|(text, left, right)| (text.trim_end().to_owned(), left, right))
            .collect();
        assert_eq!(found, expected, "{attributes}");
    }
}

/// The first page is bound at the left, the second one at the right.
#[test]
fn inside_and_outside_depend_on_the_page() {
    let tree = document(
        (120, 200),
        r#"<fo:block text-align="inside">a</fo:block><fo:block text-align="outside">b</fo:block><fo:block break-before="page" text-align="inside">c</fo:block><fo:block text-align="outside">d</fo:block>"#,
    );
    let pages = Job::new().pages(&tree);
    let lefts = |page| -> Vec<i32> { lines(page).iter().map(|line| line.left).collect() };
    assert_eq!(lefts(&pages[0]), [0, 114_000]);
    assert_eq!(lefts(&pages[1]), [114_000, 0]);
}

/// 7.16.10: a line that ends at a line feed is a last line.
#[test]
fn a_line_before_a_line_feed_is_not_justified() {
    let found = ends(
        (120, 200),
        r#"<fo:block text-align="justify" linefeed-treatment="preserve">a b&#10;c d</fo:block>"#,
    );
    let rights: Vec<_> = found.iter().map(|line| line.2).collect();
    assert_eq!(rights, [18_000, 18_000]);
}

/// 7.16.11
#[test]
fn text_indent_is_for_the_first_line_of_a_block() {
    let found = ends(
        (120, 200),
        r#"<fo:block text-indent="30pt">aaaa bbbb cccc dddd eeee</fo:block>"#,
    );
    let texts: Vec<_> = found.iter().map(|l| (l.0.trim_end(), l.1)).collect();
    assert_eq!(texts, [("aaaa bbbb cccc", 30_000), ("dddd eeee", 0)]);

    // A hanging indent makes the first line longer: 24 characters.
    let found = ends(
        (120, 200),
        r#"<fo:block text-indent="-24pt" start-indent="24pt">aaaa bbbb cccc dddd eeee</fo:block>"#,
    );
    let texts: Vec<_> = found.iter().map(|l| (l.0.trim_end(), l.1)).collect();
    assert_eq!(texts, [("aaaa bbbb cccc dddd", 0), ("eeee", 24_000)]);

    // Percentages refer to the containing block.
    let found = ends((120, 200), r#"<fo:block text-indent="10%">a</fo:block>"#);
    assert_eq!(found, [line("a", 12_000, 18_000)]);

    // Text after another block is not at the start of its block.
    let found = ends(
        (120, 200),
        r#"<fo:block text-indent="30pt">a<fo:block text-indent="0pt">b</fo:block>c</fo:block><fo:block text-indent="30pt"><fo:block text-indent="0pt">d</fo:block>e</fo:block>"#,
    );
    let lefts: Vec<_> = found.iter().map(|line| line.1).collect();
    assert_eq!(lefts, [30_000, 0, 0, 0, 0]);
}

/// 7.16.3
#[test]
fn the_last_line_keeps_away_from_the_end() {
    let block = |align: &str, text: &str| {
        let block = format!(
            r#"<fo:block last-line-end-indent="30pt" text-align="{align}">{text}</fo:block>"#
        );
        ends((120, 200), &block)
    };
    assert_eq!(block("end", "aaaa"), [line("aaaa", 66_000, 90_000)]);
    assert_eq!(block("center", "aaaa"), [line("aaaa", 33_000, 57_000)]);
    // 19 characters fit a line of 20, but not the last one of 15.
    let found = block("start", "aaaa bbbb cccc dddd");
    assert_eq!(found.len(), 2);
    assert!(found[1].2 <= 90_000);
}

#[test]
fn indents_and_blocks_add_up() {
    let found = first(
        (120, 200),
        r#"<fo:block start-indent="12pt" end-indent="6pt" text-align="end" space-after="5pt">a<fo:block start-indent="24pt" padding-before="3pt" space-before="7pt">b</fo:block></fo:block><fo:block space-before="9pt">c</fo:block>"#,
    );
    let places: Vec<_> = found.iter().map(|l| (l.top, l.left, l.right)).collect();
    // 7 + 3 before the second line; of the spaces 5 and 9 the larger one stays.
    assert_eq!(
        places,
        [
            (0, 108_000, 114_000),
            (22_000, 108_000, 114_000),
            (43_000, 0, 6_000)
        ]
    );
}

pub(super) fn events(job: &Job) -> Vec<Event> {
    job.events.take().iter().map(Event::clone).collect()
}

#[test]
fn long_words_are_broken_and_reported_once() {
    let tree = document(
        (60, 200),
        r#"<fo:block>ab abcdefghijklmnopqrstuvwxyz0123 cd</fo:block><fo:block>exactlyten</fo:block>"#,
    );
    let job = Job::new();
    let pages = job.pages(&tree);
    let found = lines(&pages[0]);
    let texts: Vec<_> = found.iter().map(|line| line.text.trim_end()).collect();
    let expected = [
        "ab",
        "abcdefghij",
        "klmnopqrst",
        "uvwxyz0123",
        "cd",
        "exactlyten",
    ];
    assert_eq!(texts, expected);
    let events = events(&job);
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0].id, WORD_BROKEN);
    let word = "abcdefghijklmnopqrstuvwxyz0123";
    assert_eq!(events[0].param("word").map(str::trim_end), Some(word));
    let block = tree.iter().find(|(_, node)| node.data == FoNodeData::Block);
    let block = block.map(|(_, node)| node.location);
    assert_eq!(events[0].location, block);
}

/// `keep-together.within-line="always"` must hold (7.20.3), so the item number of a narrow
/// label stands out. `keep-together="always"` is meant for pages and leaves words breakable.
#[test]
fn a_word_with_a_keep_is_not_broken() {
    let keep = r#"keep-together.within-line="always""#;
    let within = |label: &str, block: &str| {
        document(
            (60, 200),
            &format!(
                r#"<fo:list-block provisional-distance-between-starts="15pt"
                 provisional-label-separation="3pt"><fo:list-item><fo:list-item-label
                 end-indent="label-end()" {label}><fo:block {block}>10.</fo:block>
                 </fo:list-item-label><fo:list-item-body start-indent="body-start()">
                 <fo:block>x</fo:block></fo:list-item-body></fo:list-item></fo:list-block>"#
            ),
        )
    };
    // The label is 12 wide, and three letters are 18.
    for (label, block) in [(keep, ""), ("", keep)] {
        let job = Job::new();
        let pages = job.pages(&within(label, block));
        let found = lines(&pages[0]);
        let texts: Vec<_> = found.iter().map(|line| line.text.trim()).collect();
        assert_eq!(texts, ["10.", "x"], "{label} {block}");
        assert_eq!((found[0].left, found[0].right), (0, 18_000));
        let events = events(&job);
        assert_eq!(events.len(), 1, "{events:?}");
        assert_eq!(events[0].id, CONTENT_OVERFLOW);
        assert!(events[0].message.contains("6pt"), "{}", events[0].message);
    }
    for label in ["", r#"keep-together="always""#] {
        let job = Job::new();
        job.pages(&within(label, ""));
        assert_eq!(events(&job)[0].id, WORD_BROKEN, "{label}");
    }
}

#[test]
fn a_line_that_cannot_be_broken_is_reported() {
    let tree = document(
        (60, 200),
        r#"<fo:block wrap-option="no-wrap" text-align="end">abcdefg hijkl</fo:block>"#,
    );
    let job = Job::new();
    let pages = job.pages(&tree);
    // It begins at the start edge, where it can be read, and sticks out by 18pt.
    let found = lines(&pages[0]);
    assert_eq!((found[0].left, found[0].right), (0, 78_000));
    let events = events(&job);
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0].id, CONTENT_OVERFLOW);
    assert!(events[0].message.contains("18pt"), "{}", events[0].message);
}

/// A keep that cannot hold is broken with an event, unless the block has it too.
#[test]
fn a_keep_broken_by_a_line_end_is_reported() {
    let keep = r#"keep-together.within-line="always""#;
    let long = "aaaa bbbb cccc";
    for (content, broken) in [
        (
            format!("<fo:block>x <fo:inline {keep}>aaaa bbb</fo:inline> y</fo:block>"),
            0,
        ),
        (
            format!("<fo:block>x <fo:inline {keep}>{long}</fo:inline> y</fo:block>"),
            1,
        ),
        (
            format!("<fo:block {keep}>x <fo:inline>{long}</fo:inline> y</fo:block>"),
            0,
        ),
    ] {
        let job = Job::new();
        let pages = job.pages(&document((60, 200), &content));
        assert_eq!(pages.len(), 1);
        let ids: Vec<_> = events(&job).iter().map(|event| event.id).collect();
        assert_eq!(ids, vec![KEEP_BROKEN; broken], "{content}");
    }
}

#[test]
fn indents_wider_than_the_page_leave_empty_areas() {
    let content = r#"<fo:block start-indent="50pt" end-indent="40pt">ab</fo:block>"#;
    let pages = Job::new().pages(&document((60, 200), content));
    let texts: Vec<_> = lines(&pages[0]).into_iter().map(|line| line.text).collect();
    assert_eq!(texts, ["a", "b"]);
    assert!(pages[0].nodes.iter().all(|node| node.rect[2] >= 0));
}

/// The Japanese font is much higher than Courier, and its line gap as well.
fn japanese() -> Arc<FontSet> {
    let font = FontBuilder::new("Japanese")
        .chars("日本語組版漢字のはを文書、。（）", 1000)
        .hhea_line([1500, -700, 300]);
    let ctx = Context::builder().build().expect("test: context");
    let set = FontSetBuilder::new().add_bytes(collection(&[font]).into());
    set.build(&ctx).expect("test: not stopped")
}

#[test]
fn japanese_and_latin_lines_are_justified_and_alike() {
    // Ideographs are 10pt wide and Latin letters 6pt, on lines of 100pt.
    let text = "日本語の組版はFOPは漢字を文書の版組、日本の文字 XSL 漢字語（組版）の文書を日本語";
    let tree = document(
        (100, 400),
        &format!(
            r#"<fo:block font-family="Courier, Japanese" line-height="16pt" text-align="justify" xml:lang="ja">{text}</fo:block><fo:block line-height="16pt">Latin only</fo:block>"#
        ),
    );
    let job = Job::with(japanese());
    let pages = job.pages(&tree);
    assert!(job.events.take().is_empty());
    let found = lines(&pages[0]);
    let (latin, rest) = found.split_last().expect("test: lines");
    let (last, full) = rest.split_last().expect("test: lines");
    assert!(full.len() >= 3, "{found:?}");
    for (number, line) in (0..).zip(full.iter().chain([last, latin])) {
        // (16 + 4.72) / 2 below the top, whatever fonts are in the line
        assert_eq!((line.top, line.height), (number * 16_000, 16_000));
        assert_eq!(line.baseline, line.top + 10_360);
        assert_eq!(line.left, 0);
        // Kinsoku: these do not begin or end a line.
        assert!(!line.text.starts_with(['、', '）']), "{}", line.text);
        assert!(!line.text.trim_end().ends_with('（'), "{}", line.text);
    }
    for line in full {
        assert_eq!(line.right, 100_000, "{}", line.text);
    }
    assert!(last.right <= 100_000);
    let all: String = rest.iter().map(|line| &*line.text).collect();
    assert_eq!(all.replace(' ', ""), text.replace(' ', ""));
}

/// U+FFFC stands for an image in the text of a paragraph. One that is typed has no
/// appearance, but is no less a part of the text; one of a leader is not.
#[test]
fn a_typed_object_character_is_part_of_its_text() {
    let content = "a\u{FFFC}b <fo:inline color=\"red\">\u{FFFC}</fo:inline><fo:leader leader-length=\"9pt\"/>c\u{FFFC}";
    let job = Job::new();
    let pages = job.pages(&document(
        (200, 200),
        &format!("<fo:block>{content}</fo:block>"),
    ));
    let mut found = Vec::new();
    for node in &pages[0].nodes {
        if let PageNodeKind::Text(run) = &node.kind {
            let runs = run.line.runs.iter();
            let text = runs.map(|r| &run.line.text[r.range.start as usize..r.range.end as usize]);
            found.push((text.collect::<String>(), node.rect[0] - EDGE, node.rect[2]));
        }
    }
    let expected = [
        ("a\u{FFFC}b ", 0, 18_000),
        ("\u{FFFC}", 18_000, 0),
        ("c\u{FFFC}", 27_000, 6_000),
    ];
    assert_eq!(
        found,
        expected.map(|(text, x, width)| (text.into(), x, width))
    );
}

/// What the breaker has judged is what is placed, with any inlines: a line that is
/// aligned with the end begins as much further to the right as it is shorter than the
/// room, and a justified one ends at the edge.
#[test]
fn lines_are_as_wide_as_they_were_judged() {
    let mut rng = Rng(5);
    let mut compared = 0;
    for _ in 0..150 {
        let mut content = String::new();
        let mut open = 0;
        for _ in 0..40 {
            match rng.below(9) {
                0 => {
                    let [border, padding, space] = [0; 3].map(|_| rng.below(4));
                    let style = ["solid", "none"][rng.below(2) as usize];
                    let keep = ["retain", "discard"][rng.below(2) as usize];
                    let family = ["Times", "Courier", "Helvetica"][rng.below(3) as usize];
                    content.push_str(&format!(
                        r#"<fo:inline font-family="{family}" border-start-style="{style}" border-start-width="{border}pt" padding-end="{padding}pt" padding-end.conditionality="{keep}" space-start="{space}pt" space-end.optimum="1pt" space-end.maximum="{}pt">"#,
                        1 + rng.below(4)
                    ));
                    open += 1;
                }
                1 if open > 0 => {
                    content.push_str("</fo:inline>");
                    open -= 1;
                }
                n => content.push_str(
                    [
                        "a ",
                        "bcd ",
                        "ef",
                        "\u{5D0}\u{5D1} ",
                        "g-",
                        "hi, ",
                        "\u{65E5}",
                    ][n as usize % 7],
                ),
            }
        }
        content.push_str(&"</fo:inline>".repeat(open));
        for align in ["start", "end", "justify"] {
            let tree = document(
                (120, 900),
                &format!(r#"<fo:block text-align="{align}">{content}</fo:block>"#),
            );
            compared += check_widths(&tree, align);
        }
    }
    assert!(compared > 1_500, "{compared}");
}

fn check_widths(tree: &FoTree, align: &str) -> usize {
    let job = Job::new();
    let list = job.boxes(tree, 120_000);
    let reference = Reference {
        size: LogicalSize {
            i: 120_000,
            b: 900_000,
        },
        ..Reference::default()
    };
    let mut count = 0;
    for number in 0..list.len() {
        let item = list.get(number).expect("test: a box");
        let BoxContent::Line { paragraph, line } = &item.payload.content else {
            continue;
        };
        let line = &paragraph.lines[*line as usize];
        let place = |line| {
            let at = LogicalPoint::default();
            let nodes = place_line(
                job.services(),
                paragraph,
                line,
                at,
                12_000,
                &reference,
                Numbers::default(),
            );
            let nodes = nodes.expect("test: placed").nodes;
            let texts = nodes[1..].iter().map(|node| node.rect);
            texts.fold((i32::MAX, i32::MIN), |(left, right), [x, _, width, _]| {
                (left.min(x), right.max(x + width))
            })
        };
        let (from, to) = (line.items.start as usize, line.items.end as usize);
        let extent = paragraph.items.extent(from, to);
        let (left, right) = place(line);
        if left > right || extent.opt > line.width {
            continue;
        }
        // The same line with exactly its own width begins at the edge.
        let mut tight = line.clone();
        tight.width = extent.opt;
        tight.last = false;
        let (natural_left, natural_right) = place(&tight);
        let slack = i32::try_from(line.width - extent.opt).expect("test: short");
        let (moved, wider) = (left - natural_left, right - natural_right);
        let near = |found: i32, expected: i32| {
            assert!((found - expected).abs() <= 5, "{align}: {found} {expected}");
        };
        match align {
            "start" => {
                near(moved, 0);
                // Nothing reaches beyond what was judged.
                assert!(i64::from(natural_right) <= extent.opt + 5);
                assert!(natural_left >= 0);
            }
            "end" => {
                near(moved, slack);
                near(wider, slack);
            }
            _ if line.last => near(moved, 0),
            // Room at the ends of the line can take a share.
            _ if extent.max > extent.opt => {
                assert!(wider - moved <= slack + 5);
                assert!(right <= 120_005 && left >= 0);
            }
            _ => near(moved, 0),
        }
        count += 1;
    }
    count
}

/// Every line of a text without inlines in it ends at the edge.
#[test]
fn justified_lines_end_exactly_at_the_edge() {
    let words = "one three fifteen a seventy of twelve ".repeat(20);
    let tree = document(
        (131, 900),
        &format!(
            r#"<fo:block font-family="Times" text-align="justify">{words}<fo:inline font-family="Courier">{words}</fo:inline></fo:block>"#
        ),
    );
    let pages = Job::new().pages(&tree);
    let found: Vec<_> = pages.iter().flat_map(lines).collect();
    assert!(found.len() > 50);
    for line in &found[..found.len() - 1] {
        assert_eq!((line.left, line.right), (0, 131_000), "{}", line.text);
    }
}

#[test]
fn breaks_and_pages() {
    let job = Job::new();
    // Three lines to a page
    let tree = document(
        (60, 36),
        r#"<fo:block>a<fo:block>b</fo:block></fo:block><fo:block break-before="odd-page">c</fo:block><fo:block break-before="page"/><fo:block break-before="page">d</fo:block>"#,
    );
    let pages = job.pages(&tree);
    let texts = pages.iter().map(|page| {
        let lines = lines(page).into_iter();
        (page.blank, lines.map(|line| line.text).collect::<String>())
    });
    // Page 2 is blank; page 4 has only the empty block.
    let expected = [
        (false, "ab"),
        (true, ""),
        (false, "c"),
        (false, ""),
        (false, "d"),
    ]
    .map(|(blank, text)| (blank, text.to_owned()));
    assert_eq!(texts.collect::<Vec<_>>(), expected);

    // Five lines, two of them have to stay together at either side.
    let tree = document(
        (60, 48),
        r#"<fo:block linefeed-treatment="preserve">1&#10;2&#10;3&#10;4&#10;5</fo:block>"#,
    );
    let counts = job
        .pages(&tree)
        .iter()
        .map(|p| lines(p).len())
        .collect::<Vec<_>>();
    assert_eq!(counts, [3, 2]);
    assert!(job.events.take().is_empty());

    let tree = document(
        (60, 24),
        r#"<fo:block keep-together.within-page="always" linefeed-treatment="preserve" font-size="9pt">1&#10;2&#10;3&#10;4</fo:block><fo:block font-size="40pt" line-height="48pt">x</fo:block>"#,
    );
    assert_eq!(job.pages(&tree).len(), 3);
    let ids: Vec<_> = events(&job).iter().map(|event| event.id).collect();
    assert_eq!(ids, [KEEP_BROKEN, CONTENT_OVERFLOW]);
}

#[test]
fn empty_blocks_and_ids_are_not_lost() {
    let job = Job::new();
    let tree = document(
        (60, 100),
        r#"<fo:block id="a"/><fo:block><fo:inline id="b"/></fo:block><fo:block id="c">x</fo:block><fo:block id="d"/>"#,
    );
    let list = job.boxes(&tree, 60_000);
    assert_eq!(list.len(), 1);
    let item = list.get(0).expect("test: a box");
    assert_eq!(
        (item.payload.empty.len(), item.payload.trailing.len()),
        (2, 1)
    );
    let ids = item
        .payload
        .anchors
        .iter()
        .filter_map(|bound| match &bound.anchor {
            Anchor::Id(node) => tree.get(*node).and_then(|node| node.id.as_deref()),
            _ => None,
        });
    assert_eq!(ids.collect::<Vec<_>>(), ["a", "b", "d"]);
    assert_eq!(list.extent(0, 1).opt, 12_000);

    // Nor are those of objects around empty ones, each of them once.
    let tree = document(
        (60, 100),
        r#"<fo:block id="a"><fo:block id="b"/></fo:block><fo:block><fo:inline id="c"><fo:inline id="d"/><fo:inline id="e"/></fo:inline></fo:block><fo:block>x</fo:block>"#,
    );
    let list = job.boxes(&tree, 60_000);
    let item = list.get(0).expect("test: a box");
    let mut ids: Vec<_> = item
        .payload
        .anchors
        .iter()
        .map(|bound| match &bound.anchor {
            Anchor::Id(node) => (tree.get(*node).and_then(|node| node.id.as_deref()), true),
            Anchor::IdEnd(node) => (tree.get(*node).and_then(|node| node.id.as_deref()), false),
            other => panic!("test: {other:?}"),
        })
        .collect();
    ids.sort_unstable();
    let all = ["a", "b", "c", "d", "e"].map(Some);
    let expected = all.into_iter().flat_map(|id| [(id, false), (id, true)]);
    assert_eq!(ids, expected.collect::<Vec<_>>());

    // Without any content there is one box, and so one page.
    let tree = document((60, 100), "<fo:block/>");
    let list = job.boxes(&tree, 60_000);
    assert_eq!(list.len(), 1);
    let joint = list.joint(0).expect("test: a joint");
    assert_eq!(joint.cost.forced, BreakTo::None);
    assert_eq!(job.pages(&tree).len(), 1);

    // A block with a border has a height even if it is empty.
    let tree = document(
        (60, 100),
        r#"<fo:block border="2pt solid black" padding="3pt"/><fo:block>x</fo:block>"#,
    );
    assert_eq!(lines(&job.pages(&tree)[0])[0].top, 10_000);
}

fn long_text(words: usize) -> FoTree {
    let mut text = String::new();
    for number in 0..words {
        text.push_str(["lorem ", "ipsum ", "dolor ", "a ", "consectetur "][number % 5]);
    }
    document(
        (400, 700),
        &format!(r#"<fo:block text-align="justify">{text}</fo:block>"#),
    )
}

/// Counts steps, among them the lines that the breaker looks at, so that it does not
/// depend on the machine.
#[test]
fn a_long_paragraph_takes_linear_work() {
    let work = |words| {
        let tree = long_text(words);
        WORK.with(|work| work.set(0));
        let pages = Job::new().pages(&tree);
        let lines: usize = pages.iter().map(|page| lines(page).len()).sum();
        (WORK.with(std::cell::Cell::get), lines)
    };
    let (one, few) = work(2_000);
    let (four, many) = work(8_000);
    assert!(
        few > 150 && many.abs_diff(4 * few) < few / 10,
        "{few} {many}"
    );
    assert!(four < 4 * one + one / 10, "{one} {four}");
}

/// For the time that it takes, in a release build
#[test]
#[ignore = "measures time"]
fn eighty_thousand_words() {
    let tree = long_text(80_000);
    let start = super::cpu_time::CpuTime::start();
    let pages = Job::new().pages(&tree);
    println!("{} pages in {:?}", pages.len(), start.elapsed());
    start.assert_below(2);
}

/// A document of 300,000 Japanese characters, in paragraphs of `each` characters
fn japanese_text(each: usize) -> FoTree {
    let text: String = "日本語の組版、漢字を文書のはを（日本）。"
        .chars()
        .cycle()
        .take(each)
        .collect();
    let block = format!(r#"<fo:block text-align="justify" xml:lang="ja">{text}</fo:block>"#);
    let blocks = block.repeat(300_000 / each);
    let content = format!(r#"<fo:block font-family="Japanese">{blocks}</fo:block>"#);
    document((400, 700), &content)
}

/// For the time that it takes, in a release build
#[test]
#[ignore = "measures time"]
fn three_hundred_thousand_ideographs() {
    for each in [300, 300_000] {
        let tree = japanese_text(each);
        let job = Job::with(japanese());
        let start = super::cpu_time::CpuTime::start();
        let pages = job.pages(&tree);
        println!("{each}: {} pages in {:?}", pages.len(), start.elapsed());
        start.assert_below(2);
    }
}
