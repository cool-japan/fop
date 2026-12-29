//! The loop over page sequences

use super::support::FONT_POLICY;
use crate::area::{PageArea, PageNode, PageSink};
use crate::flow::DocumentLayout;
use crate::Services;
use fop_context::{CollectSink, Context, Limits};
use fop_core::{FoNode, FoTree, FoTreeBuilder};
use fop_fonts::{FontSession, FontSet};
use fop_resources::{DenyAll, ImageStore, ImageStoreOptions};
use fop_types::{FopError, Resource, Result, StopReason};
use std::sync::Arc;

pub(super) fn document(masters: &str, sequences: &str) -> FoTree {
    let document = format!(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"><fo:layout-master-set>{masters}</fo:layout-master-set>{sequences}</fo:root>"#
    );
    let tree = FoTreeBuilder::new().parse_str(&document);
    tree.expect("test: a valid document")
}

fn sequence(master: &str, content: &str) -> String {
    format!(
        r#"<fo:page-sequence master-reference="{master}"><fo:flow flow-name="xsl-region-body">{content}</fo:flow></fo:page-sequence>"#
    )
}

/// A document with this content on pages of some size
fn flow(content: &str) -> FoTree {
    document(
        r#"<fo:simple-page-master master-name="m"><fo:region-body/></fo:simple-page-master>"#,
        &sequence("m", content),
    )
}

/// The services of a job, with its events
struct Job {
    events: Arc<CollectSink>,
    ctx: Context,
    fonts: FontSession,
    images: ImageStore,
}

impl Job {
    fn new(limits: Limits) -> Self {
        let events = Arc::new(CollectSink::default());
        let ctx = Context::builder().sink(events.clone()).limits(limits);
        Self {
            events,
            ctx: ctx.build().expect("test: context"),
            fonts: FontSession::new(FontSet::standard_only(), FONT_POLICY),
            images: ImageStore::new(Arc::new(DenyAll), ImageStoreOptions::default()),
        }
    }

    fn services(&self) -> Services<'_> {
        Services {
            ctx: &self.ctx,
            fonts: &self.fonts,
            images: &self.images,
            base: None,
        }
    }
}

/// Keeps what it gets
#[derive(Default)]
struct Pages(Vec<PageArea>);

impl PageSink for Pages {
    fn page(&mut self, page: PageArea) -> Result<()> {
        self.0.push(page);
        Ok(())
    }

    fn late(&mut self, _: u32, _: u32, _: Vec<PageNode>) -> Result<()> {
        panic!("test: there are no citations");
    }
}

/// Two page sequences, the second one in a wrapper and with an unknown size
fn two_sequences() -> FoTree {
    document(
        r#"<fo:simple-page-master master-name="a" page-width="300pt" page-height="200pt"><fo:region-body/></fo:simple-page-master><fo:simple-page-master master-name="b" page-height="100pt"><fo:region-body/></fo:simple-page-master>"#,
        &format!(
            "{}<fo:page-sequence-wrapper>{}</fo:page-sequence-wrapper>",
            sequence("a", "<fo:block>text</fo:block>"),
            sequence("b", "<fo:block>text</fo:block>")
        ),
    )
}

#[test]
fn every_page_sequence_begins_a_page() {
    let fo = two_sequences();
    let job = Job::new(Limits::default());
    let mut pages = Pages::default();
    let layout = DocumentLayout::new(&fo, job.services());
    layout.run(&mut pages).expect("test: laid out");
    let found: Vec<_> = pages
        .0
        .iter()
        .map(|p| (p.index, &*p.label, p.size, p.nodes.len()))
        .collect();
    // A4 is 210mm wide, that is 595.276pt. On each page is a block, in it a line, and in
    // that a text.
    let expected = [
        (0, "1", (300_000, 200_000), 3),
        (1, "2", (595_276, 100_000), 3),
    ];
    assert_eq!(found, expected);

    assert!(job.events.take().is_empty());
}

/// What is missing on the pages is not lost in silence.
#[test]
fn what_is_not_laid_out_is_reported() {
    let fo = flow(
        "<fo:block>a</fo:block><fo:block-container/><fo:table-and-caption><fo:list-block/></fo:table-and-caption>",
    );
    let job = Job::new(Limits::default());
    let mut pages = Pages::default();
    let layout = DocumentLayout::new(&fo, job.services());
    layout.run(&mut pages).expect("test: laid out");
    assert_eq!(pages.0.len(), 1);
    let events = job.events.take();
    let found = events.iter().map(|e| (e.id.as_str(), e.param("element")));
    let id = "fo.unsupported-element";
    let expected = [(id, Some("list-block"))];
    assert_eq!(found.collect::<Vec<_>>(), expected);
    let is_list = |node: &FoNode| node.data.element_name() == "list-block";
    let list = fo.iter().find(|(_, node)| is_list(node));
    assert_eq!(events[0].location, list.map(|(_, node)| node.location));
}

/// Nor are masters and properties that have no effect yet
#[test]
fn page_masters_without_effect_are_reported() {
    let region = |attributes: &str| {
        format!(
            r#"<fo:simple-page-master master-name="a" page-width="300pt" page-height="200pt"><fo:region-body {attributes}/></fo:simple-page-master><fo:page-sequence-master master-name="s"><fo:single-page-master-reference master-reference="a"/></fo:page-sequence-master>"#
        )
    };
    for (attributes, master, expected) in [
        ("", "a", None),
        // 6.4.5: the flow has the writing mode of the page sequence.
        (
            r#"writing-mode="rl-tb""#,
            "a",
            Some(("property", "writing-mode")),
        ),
        (
            r#"writing-mode="tb-rl""#,
            "a",
            Some(("property", "writing-mode")),
        ),
        // 7.21.3: the content is turned.
        (r#"reference-orientation="90""#, "a", None),
        (
            // 6.4.14: this is an error, and the region has one column.
            r#"column-count="2" overflow="scroll""#,
            "a",
            Some(("property", "column-count")),
        ),
        (r#"column-count="2""#, "a", None),
        // No width is left for a column.
        (
            r#"column-count="3" column-gap="50%""#,
            "a",
            Some(("property", "column-count")),
        ),
        // The renderers paint it.
        (r#"background-image="url(a.png)""#, "a", None),
        (
            r#"overflow="hidden" clip="rect(1pt 1pt 1pt 1pt)""#,
            "a",
            Some(("property", "clip")),
        ),
        // Without a clip there is nothing that is missing.
        (r#"clip="rect(1pt 1pt 1pt 1pt)""#, "a", None),
        // 6.4.14: the values must be 0.
        (r#"padding="1pt""#, "a", Some(("property", "padding"))),
        (
            r#"border="1pt solid black""#,
            "a",
            Some(("property", "border-width")),
        ),
        // 6.4.9: the page masters of the sequence are used.
        ("", "s", None),
        ("", "t", Some(("element", "page-sequence-master"))),
    ] {
        let fo = document(
            &region(attributes),
            &sequence(master, "<fo:block>text</fo:block>"),
        );
        let job = Job::new(Limits::default());
        let layout = DocumentLayout::new(&fo, job.services());
        layout.run(&mut Pages::default()).expect("test: laid out");
        let events = job.events.take();
        let found: Vec<_> = events
            .iter()
            .map(|event| expected.and_then(|(name, _)| event.param(name)))
            .collect();
        let expected: Vec<_> = expected.iter().map(|(_, value)| Some(*value)).collect();
        assert_eq!(found, expected, "{attributes} {master}");
    }
}

#[test]
fn pages_are_counted_against_the_limit() {
    let fo = two_sequences();
    let job = Job::new(Limits::default().with_max_pages(Some(1)));
    let mut pages = Pages::default();
    let result = DocumentLayout::new(&fo, job.services()).run(&mut pages);
    let expected = StopReason::LimitExceeded {
        resource: Resource::Pages,
        maximum: 1,
    };
    assert!(matches!(result, Err(FopError::Stopped(reason)) if reason == expected));
    assert_eq!(pages.0.len(), 1);
}
