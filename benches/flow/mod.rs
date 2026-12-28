//! The new layout engine: how the time grows with the length of a page sequence

use criterion::{BenchmarkId, Criterion, Throughput};
use fop_context::Context;
use fop_core::{FoTree, FoTreeBuilder};
use fop_fonts::{FontPolicy, FontSession, FontSet, StandardFonts};
use fop_layout::area::page::{PageArea, PageNode, PageSink};
use fop_layout::flow::DocumentLayout;
use fop_layout::Services;
use fop_resources::{DenyAll, ImageStore, ImageStoreOptions};
use fop_types::Result;
use std::sync::Arc;

/// Counts the pages and forgets them, so that only the layout is measured.
#[derive(Default)]
struct Count(usize);

impl PageSink for Count {
    fn page(&mut self, _: PageArea) -> Result<()> {
        self.0 += 1;
        Ok(())
    }

    fn late(&mut self, _: u32, _: u32, _: Vec<PageNode>) -> Result<()> {
        Ok(())
    }
}

/// A page sequence whose odd and even pages are so many points wide
fn document(widths: [u32; 2], content: &str) -> FoTree {
    let [odd, even] = widths.map(|width| width + 40);
    let xml = format!(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"><fo:layout-master-set><fo:simple-page-master master-name="odd" page-width="{odd}pt" page-height="740pt" margin="20pt"><fo:region-body/></fo:simple-page-master><fo:simple-page-master master-name="even" page-width="{even}pt" page-height="740pt" margin="20pt"><fo:region-body/></fo:simple-page-master><fo:page-sequence-master master-name="m"><fo:repeatable-page-master-alternatives><fo:conditional-page-master-reference master-reference="odd" odd-or-even="odd"/><fo:conditional-page-master-reference master-reference="even" odd-or-even="even"/></fo:repeatable-page-master-alternatives></fo:page-sequence-master></fo:layout-master-set><fo:page-sequence master-reference="m"><fo:flow flow-name="xsl-region-body" font-family="Times" font-size="10pt">{content}</fo:flow></fo:page-sequence></fo:root>"#
    );
    let tree = FoTreeBuilder::new().parse_str(&xml);
    tree.expect("bench: a valid document")
}

fn layout(tree: &FoTree) -> usize {
    let ctx = Context::default();
    let policy = FontPolicy {
        need_embedding: false,
        standard_fonts: StandardFonts::ByName,
    };
    let services = Services {
        ctx: &ctx,
        fonts: &FontSession::new(FontSet::standard_only(), policy),
        images: &ImageStore::new(Arc::new(DenyAll), ImageStoreOptions::default()),
        base: None,
    };
    let mut pages = Count::default();
    let done = DocumentLayout::new(tree, services).run(&mut pages);
    done.expect("bench: laid out");
    pages.0
}

const TEXT: &str = "The quick brown fox jumps over the lazy dog and looks for another one. ";

fn cell(attributes: &str, text: &str) -> String {
    format!("<fo:table-cell {attributes}><fo:block>{text}</fo:block></fo:table-cell>")
}

fn table(columns: &str, rows: &str) -> String {
    format!("<fo:table>{columns}<fo:table-body>{rows}</fo:table-body></fo:table>")
}

fn row(cells: &str) -> String {
    format!("<fo:table-row>{cells}</fo:table-row>")
}

const COLUMNS: &str =
    r#"<fo:table-column column-width="100pt"/><fo:table-column column-width="200pt"/>"#;

/// Documents with `count` elements of one kind
fn documents(count: usize) -> Vec<(&'static str, FoTree)> {
    let one_width = |content: &str| document([400, 400], content);
    let paragraph = format!(
        r#"<fo:block space-after="6pt" text-align="justify">{}</fo:block>"#,
        TEXT.repeat(4)
    );
    let item = format!(
        r#"<fo:list-item><fo:list-item-label end-indent="label-end()"><fo:block>-</fo:block></fo:list-item-label><fo:list-item-body start-indent="body-start()"><fo:block>{TEXT}</fo:block></fo:list-item-body></fo:list-item>"#
    );
    let two = row(&(cell("", "one") + &cell("", TEXT)));
    let first = cell(&format!(r#"number-rows-spanned="{count}""#), "all") + &cell("", "one");
    let others = row(&cell(r#"column-number="2""#, "one")).repeat(count - 1);
    vec![
        (
            "blocks",
            one_width(&"<fo:block>one line</fo:block>".repeat(count)),
        ),
        ("paragraphs", one_width(&paragraph.repeat(count))),
        (
            "paragraphs_two_widths",
            document([400, 300], &paragraph.repeat(count)),
        ),
        (
            "list",
            one_width(&format!(
                "<fo:list-block>{}</fo:list-block>",
                item.repeat(count)
            )),
        ),
        ("table", one_width(&table(COLUMNS, &two.repeat(count)))),
        ("table_measured", one_width(&table("", &two.repeat(count)))),
        (
            "table_rows_under_one_cell",
            one_width(&table(COLUMNS, &(row(&first) + &others))),
        ),
    ]
}

/// The time for each element should not depend on their number.
pub fn bench_flow(criterion: &mut Criterion) {
    let mut group = criterion.benchmark_group("flow");
    for count in [500, 2_000] {
        group.throughput(Throughput::Elements(count as u64));
        for (name, tree) in documents(count) {
            group.bench_with_input(BenchmarkId::new(name, count), &tree, |bencher, tree| {
                bencher.iter(|| layout(tree));
            });
        }
    }
    group.finish();
}
