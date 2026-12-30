#![no_main]
//! The layout engine, with limits that every document can reach
//!
//! An input that begins with `<` is an FO document. The bytes of any other one choose the
//! objects and properties of a document that is always valid, so that the fuzzer gets behind
//! the parser.

use fop_context::{CollectSink, Context, Limits};
use fop_core::{FoTree, FoTreeBuilder};
use fop_fonts::{FontPolicy, FontSession, FontSet, StandardFonts};
use fop_layout::area::{PageArea, PageNode, PageSink};
use fop_layout::hyphenation::Hyphenator;
use fop_layout::{DocumentLayout, Services};
use fop_resources::{DenyAll, ImageStore, ImageStoreOptions};
use fop_types::{FopError, Result};
use libfuzzer_sys::fuzz_target;
use std::fmt::Write as _;
use std::sync::Arc;

const PAGES: u64 = 60;
const AREAS: u64 = 5_000;
/// How long a document gets from the bytes of an input. Many small ones find more.
const LONGEST: usize = 2_000;

/// What the layout may do with its pages, whatever the document is
#[derive(Default)]
struct Checked {
    pages: u64,
    areas: u64,
    /// The places on the pages for lines that come later
    late: Vec<(u32, u32)>,
}

fn check_nodes(nodes: &[PageNode]) {
    // The nodes in a node follow it and end within it.
    let mut open = vec![nodes.len()];
    for (number, node) in nodes.iter().enumerate() {
        while open.last().is_some_and(|end| *end <= number) {
            open.pop();
        }
        let end = node.end as usize;
        assert!(end > number && open.last().is_some_and(|around| end <= *around));
        open.push(end);
    }
}

impl PageSink for Checked {
    fn page(&mut self, page: PageArea) -> Result<()> {
        assert_eq!(u64::from(page.index), self.pages);
        self.pages += 1;
        self.areas += page.nodes.len() as u64;
        assert!(self.pages <= PAGES && self.areas <= AREAS);
        check_nodes(&page.nodes);
        self.late
            .extend(page.late.iter().map(|late| (page.index, *late)));
        Ok(())
    }

    fn late(&mut self, page: u32, number: u32, nodes: Vec<PageNode>) -> Result<()> {
        check_nodes(&nodes);
        let place = self.late.iter().position(|late| *late == (page, number));
        self.late.swap_remove(place.expect("a place for the line"));
        Ok(())
    }
}

fn layout(tree: &FoTree) -> (Result<()>, Checked) {
    let limits = Limits::default()
        .with_max_pages(Some(PAGES))
        .with_max_areas(Some(AREAS));
    let ctx = Context::builder()
        .limits(limits)
        .sink(Arc::new(CollectSink::default()))
        .build()
        .expect("a context");
    let policy = FontPolicy {
        need_embedding: false,
        standard_fonts: StandardFonts::ByName,
    };
    let services = Services {
        ctx: &ctx,
        fonts: &FontSession::new(FontSet::standard_only(), policy),
        images: &ImageStore::new(Arc::new(DenyAll), ImageStoreOptions::default()),
        base: None,
        hyphenation: Hyphenator::built_in(),
    };
    let mut pages = Checked::default();
    let result = DocumentLayout::new(tree, services).run(&mut pages);
    (result, pages)
}

/// Chooses with one byte after the other. After the last one everything is the first choice.
struct Choices<'a> {
    bytes: std::slice::Iter<'a, u8>,
    ids: usize,
    fo: String,
}

/// Properties of blocks. Most of them are not set, so that the first ones are empty.
const BLOCK: [&str; 37] = [
    "",
    "",
    "",
    "",
    r#"space-before="7pt""#,
    r#"space-after.minimum="1pt" space-after.optimum="5pt" space-after.maximum="9pt""#,
    r#"space-before="3pt" space-before.conditionality="retain""#,
    r#"space-after="-4pt""#,
    r#"border="1pt solid black" padding="2pt""#,
    r#"border-after="3pt solid black" border-after-width.conditionality="retain""#,
    r#"break-before="page""#,
    r#"break-after="page""#,
    r#"break-before="odd-page""#,
    r#"break-after="even-page""#,
    r#"keep-with-next.within-page="always""#,
    r#"keep-with-previous.within-page="always""#,
    r#"keep-together.within-page="always""#,
    r#"keep-together.within-page="3""#,
    r#"keep-with-next.within-page="2""#,
    r#"orphans="1" widows="1""#,
    r#"orphans="3" widows="4""#,
    r#"orphans="50" widows="50""#,
    r#"start-indent="13pt""#,
    r#"end-indent="-9pt""#,
    r#"text-indent="20pt""#,
    r#"text-align="justify""#,
    r#"line-height="40pt""#,
    r#"font-size="3pt""#,
    r#"font-size="90pt""#,
    r#"margin-left="200pt""#,
    r#"keep-together.within-line="always""#,
    r#"line-height="0pt""#,
    r#"hyphenate="true" language="en""#,
    r#"hyphenate="true" language="de" hyphenation-ladder-count="1" hyphenation-keep="page""#,
    r#"span="all""#,
    r#"clear="both""#,
    r#"keep-together.within-column="always""#,
];

const CONTAINER: [&str; 9] = [
    "",
    r#"height="40pt""#,
    r#"height="500pt" overflow="hidden""#,
    r#"reference-orientation="90" inline-progression-dimension="50pt""#,
    r#"reference-orientation="180""#,
    r#"absolute-position="absolute" top="5pt" left="10pt" width="60pt" height="20pt""#,
    r#"absolute-position="fixed" top="5pt" left="10pt" width="60pt""#,
    r#"width="70pt" keep-together.within-page="always""#,
    r#"writing-mode="rl-tb" space-after="6pt""#,
];

const FLOAT: [&str; 5] = [
    r#"float="before""#,
    r#"float="start" clear="none""#,
    r#"float="end""#,
    r#"float="start" clear="both""#,
    r#"float="none""#,
];

const TABLE: [&str; 10] = [
    "",
    r#"width="100%""#,
    r#"width="60pt""#,
    r#"border-collapse="separate" border-separation="4pt""#,
    r#"table-omit-header-at-break="true""#,
    r#"border="2pt solid black""#,
    r#"table-layout="fixed" width="100%""#,
    r#"height="150pt""#,
    r#"table-omit-footer-at-break="true""#,
    r#"keep-together.within-page="always""#,
];

const ROW: [&str; 9] = [
    "",
    "",
    r#"height="30pt""#,
    r#"height="200pt""#,
    r#"keep-with-next.within-page="always""#,
    r#"keep-together.within-page="always""#,
    r#"break-before="page""#,
    r#"keep-with-previous.within-page="1""#,
    r#"visibility="collapse""#,
];

const COLUMN: [&str; 5] = [
    "",
    r#"column-width="40pt""#,
    r#"column-width="proportional-column-width(2)""#,
    r#"column-width="30%""#,
    r#"visibility="collapse""#,
];

impl Choices<'_> {
    fn below(&mut self, count: usize) -> usize {
        usize::from(self.bytes.next().copied().unwrap_or_default()) % count
    }

    fn one<'c>(&mut self, choices: &[&'c str]) -> &'c str {
        choices[self.below(choices.len())]
    }

    fn is_long(&self) -> bool {
        self.fo.len() > LONGEST
    }

    fn id(&mut self) -> usize {
        self.ids += 1;
        self.ids
    }

    fn text(&mut self) {
        match self.below(14) {
            13 => self.footnote(),
            0..=3 => self.fo.push_str("word "),
            4 => self.fo.push_str("some words more than one "),
            5 => self.fo.push_str(&"many words ".repeat(20)),
            6 => self.fo.push_str("onewordthatislongerthanalineofmostpages"),
            7 => {
                let number = self.below(40);
                let _ = write!(self.fo, r#"<fo:page-number-citation ref-id="i{number}"/>"#);
            }
            8 => {
                let number = self.below(40);
                let _ = write!(
                    self.fo,
                    r#"<fo:page-number-citation-last ref-id="i{number}"/>"#
                );
            }
            9 => {
                let _ = write!(
                    self.fo,
                    r#"<fo:inline border="1pt solid black" id="i{}">inline </fo:inline>"#,
                    self.ids + 1
                );
                self.id();
            }
            11 => self
                .fo
                .push_str("documentation of Donaudampfschiffe in hyphen\u{AD}ation "),
            10 => self.fo.push_str(r#"<fo:leader leader-pattern="dots"/>"#),
            _ => self
                .fo
                .push_str(r#"<fo:basic-link internal-destination="i1">a link </fo:basic-link>"#),
        }
    }

    fn footnote(&mut self) {
        let words = self.one(&["a note", "a note of more than one line on most pages"]);
        let _ = write!(
            self.fo,
            "<fo:footnote><fo:inline>*</fo:inline><fo:footnote-body><fo:block>{words}</fo:block></fo:footnote-body></fo:footnote>"
        );
    }

    fn container(&mut self, depth: usize) {
        let attributes = self.one(&CONTAINER);
        let _ = write!(self.fo, "<fo:block-container {attributes}>");
        self.blocks(depth);
        self.fo.push_str("</fo:block-container>");
    }

    fn float(&mut self) {
        let attributes = self.one(&FLOAT);
        let _ = write!(self.fo, "<fo:float {attributes}>");
        self.block(0);
        self.fo.push_str("</fo:float>");
    }

    fn block(&mut self, depth: usize) {
        let (first, second) = (self.below(BLOCK.len()), self.below(BLOCK.len()));
        let id = self.id();
        let _ = write!(self.fo, r#"<fo:block id="i{id}" {}"#, BLOCK[first]);
        let name = |attributes: &str| attributes.split('=').next().map(str::to_owned);
        // An attribute can be there only once.
        if name(BLOCK[first]) != name(BLOCK[second]) && first < second {
            let _ = write!(self.fo, " {}", BLOCK[second]);
        }
        self.fo.push('>');
        if self.below(4) == 3 {
            let _ = write!(
                self.fo,
                r#"<fo:marker marker-class-name="m">m{id}</fo:marker>"#
            );
        }
        if self.below(8) == 7 {
            self.fo
                .push_str(r#"<fo:initial-property-set font-size="17pt" font-weight="bold"/>"#);
        }
        for _ in 0..self.below(4) {
            self.text();
        }
        if depth > 0 {
            for _ in 0..self.below(3) {
                self.content(depth - 1);
            }
        }
        self.fo.push_str("</fo:block>");
    }

    /// Blocks in a cell or in a part of a list item
    fn blocks(&mut self, depth: usize) {
        self.block(depth);
        for _ in 0..self.below(3) {
            self.content(depth);
        }
    }

    fn list(&mut self, depth: usize) {
        self.fo.push_str("<fo:list-block>");
        for _ in 0..=self.below(5) {
            let keep = self.one(&ROW[4..8]);
            let _ = write!(
                self.fo,
                r#"<fo:list-item {keep}><fo:list-item-label end-indent="label-end()">"#
            );
            self.block(0);
            self.fo.push_str(
                r#"</fo:list-item-label><fo:list-item-body start-indent="body-start()">"#,
            );
            self.blocks(depth);
            self.fo.push_str("</fo:list-item-body></fo:list-item>");
        }
        self.fo.push_str("</fo:list-block>");
    }

    fn rows(&mut self, columns: usize, depth: usize) {
        let many = [1, 2, 3, 5, 9, 40];
        let count = many[self.below(many.len())];
        for number in 0..count {
            if number > 0 && self.is_long() {
                return;
            }
            let attributes = self.one(&ROW);
            let _ = write!(self.fo, "<fo:table-row {attributes}>");
            if self.below(3) == 1 {
                let id = self.id();
                let _ = write!(
                    self.fo,
                    r#"<fo:marker marker-class-name="t">sum {id}</fo:marker>"#
                );
            }
            for _ in 0..=self.below(columns) {
                let spans = [1, 1, 1, 2, 3, count - number];
                let rows = spans[self.below(spans.len())];
                let wide = 1 + self.below(8) / 6;
                let id = self.id();
                let _ = write!(
                    self.fo,
                    r#"<fo:table-cell id="i{id}" number-rows-spanned="{rows}" number-columns-spanned="{wide}">"#
                );
                self.blocks(depth);
                self.fo.push_str("</fo:table-cell>");
            }
            self.fo.push_str("</fo:table-row>");
        }
    }

    fn table(&mut self, depth: usize) {
        let attributes = self.one(&TABLE);
        let _ = write!(self.fo, "<fo:table {attributes}>");
        let columns = 1 + self.below(4);
        for _ in 0..columns {
            let width = self.one(&COLUMN);
            let _ = write!(self.fo, "<fo:table-column {width}/>");
        }
        for part in ["header", "footer"] {
            if self.below(3) == 1 {
                let _ = write!(self.fo, "<fo:table-{part}><fo:table-row><fo:table-cell>");
                self.block(0);
                if self.below(2) == 1 {
                    let position = self.one(&[
                        "first-starting",
                        "first-including-carryover",
                        "last-starting",
                        "last-ending",
                    ]);
                    let _ = write!(
                        self.fo,
                        r#"<fo:block>so far <fo:retrieve-table-marker retrieve-class-name="t" retrieve-position-within-table="{position}"/></fo:block>"#
                    );
                }
                let _ = write!(self.fo, "</fo:table-cell></fo:table-row></fo:table-{part}>");
            }
        }
        for _ in 0..=self.below(8) / 6 {
            self.fo.push_str("<fo:table-body>");
            self.rows(columns, depth);
            self.fo.push_str("</fo:table-body>");
        }
        self.fo.push_str("</fo:table>");
    }

    fn content(&mut self, depth: usize) {
        // A few bytes may not ask for a document of any size.
        if self.is_long() {
            return;
        }
        match self.below(11) {
            0..=3 => self.block(depth),
            8 | 9 if depth > 0 => self.container(depth - 1),
            10 if depth == 3 => self.float(),
            4 | 5 if depth > 0 => self.list(depth - 1),
            _ if depth > 0 => self.table(depth - 1),
            _ => self.block(0),
        }
    }
}

fn document(bytes: &[u8]) -> String {
    let mut choices = Choices {
        bytes: bytes.iter(),
        ids: 0,
        fo: String::new(),
    };
    let widths = [150, 90, 300, 20];
    let heights = [120, 60, 400, 25];
    let sizes = [0, 1].map(|_| {
        let width = widths[choices.below(4)];
        (width, heights[choices.below(4)])
    });
    let columns = [1, 1, 1, 2, 3][choices.below(5)];
    let head = [
        "",
        r#"<fo:static-content flow-name="xsl-region-before"><fo:block><fo:retrieve-marker retrieve-class-name="m"/></fo:block></fo:static-content>"#,
    ][choices.below(2)];
    while choices.bytes.len() > 0 && !choices.is_long() {
        choices.content(3);
    }
    if choices.fo.is_empty() {
        choices.block(0);
    }
    let masters = ["odd", "even"].into_iter().zip(sizes).map(|(name, (width, height))| {
        format!(r#"<fo:simple-page-master master-name="{name}" page-width="{width}pt" page-height="{height}pt"><fo:region-body margin-top="12pt" column-count="{columns}" column-gap="6pt"/><fo:region-before extent="12pt"/></fo:simple-page-master>"#)
    });
    format!(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"><fo:layout-master-set>{}<fo:page-sequence-master master-name="m"><fo:repeatable-page-master-alternatives><fo:conditional-page-master-reference master-reference="odd" odd-or-even="odd"/><fo:conditional-page-master-reference master-reference="even" odd-or-even="even"/></fo:repeatable-page-master-alternatives></fo:page-sequence-master></fo:layout-master-set><fo:page-sequence master-reference="m">{head}<fo:flow flow-name="xsl-region-body" font-family="Courier" font-size="10pt">{}</fo:flow></fo:page-sequence></fo:root>"#,
        masters.collect::<String>(),
        choices.fo
    )
}

fuzz_target!(|data: &[u8]| {
    let is_document = data.first() == Some(&b'<');
    let tree = if is_document {
        FoTreeBuilder::new().parse(std::io::Cursor::new(data))
    } else {
        let document = document(data);
        let tree = FoTreeBuilder::new().parse_str(&document);
        assert!(tree.is_ok(), "{:?}: {document}", tree.err());
        tree
    };
    let Ok(tree) = tree else {
        return;
    };
    let (result, pages) = layout(&tree);
    match result {
        Ok(()) => assert!(pages.late.is_empty(), "lines without their numbers"),
        Err(FopError::Stopped(_)) => {}
        Err(error) => assert!(is_document, "{error}"),
    }
});
