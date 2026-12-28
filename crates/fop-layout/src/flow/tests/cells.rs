//! Rows whose cells have reference-areas of their own, as those of tables will have

use super::blocks::areas;
use super::text::{document, lines, Job, EDGE};
use crate::area::page::PageArea;
use crate::flow::axes::{Axes, LogicalSize};
use crate::flow::block::side_by_side::Cell;
use crate::flow::block::source::{CellSpace, FlowSource, RowLayout};
use crate::flow::block::{BlockItem, BlockSource, BoxContent, Measure, Progress};
use crate::flow::build::build_part;
use crate::flow::element::List;
use crate::flow::frame::FrameKind;
use crate::flow::inline::place::Reference;
use crate::flow::inline::slot::Numbers;
use crate::flow::page::breaker::{Chosen, Place};
use crate::flow::page::inserts::{InsertRange, Inserts};
use crate::flow::reference::References;
use crate::flow::tree::{FrameIds, Visit};
use crate::flow::{LayoutContext, Mpt};
use fop_core::{FoNode, FoNodeData, FoTree, NodeId, Result};
use std::collections::HashMap;
use std::sync::Arc;

const fn measure(width: Mpt) -> Measure {
    Measure {
        column: width,
        span: width,
    }
}

/// The first cell has a third of the width, and the second one the rest.
#[derive(Debug)]
struct Thirds;

impl RowLayout for Thirds {
    fn space(&self, cell: usize, _: Measure, containing: Mpt) -> CellSpace {
        let third = containing / 3;
        let (start, width) = [(0, third), (third, containing - third)][cell];
        CellSpace {
            shift: 0,
            start,
            measure: measure(width),
            containing: width,
            edge: None,
        }
    }

    fn arrange(&self, _: &mut [Cell]) {}
}

fn page(
    job: &Job,
    tree: &FoTree,
    list: &List<BlockItem>,
    (from, to): (usize, usize),
    width: Mpt,
) -> PageArea {
    let chosen = Chosen {
        from,
        to,
        place: Place::default(),
        columns: 1,
        ends_page: true,
        height: 0,
        ratio: 0.0,
        inserts: InsertRange::default(),
        floats: InsertRange::default(),
        repeat: true,
        last: false,
    };
    let reference = Reference {
        origin: [EDGE.into(); 2],
        size: LogicalSize {
            i: width,
            b: 500_000,
        },
        ..Reference::default()
    };
    let mut page = PageArea::default();
    let mut references = References::new(tree);
    references.begin_page(0, "1".into());
    build_part(
        &mut page.nodes,
        list,
        &chosen,
        &reference,
        &mut references,
        job.services(),
    )
    .expect("test: areas");
    page
}

fn places(page: &PageArea) -> Vec<(String, i32, i32)> {
    let found = lines(page).into_iter();
    let found = found.map(|l| (l.text.trim_end().into(), l.left / 1_000, l.top / 1_000));
    found.collect()
}

fn next_cell<'t>(
    source: &mut FlowSource<'t>,
    _: &mut LayoutContext<'_>,
) -> Result<Option<(NodeId, &'t FoNode)>> {
    let Some(Visit::Enter(id, node)) = source.walk.peek() else {
        return Ok(None);
    };
    source.walk.next();
    Ok(Some((id, node)))
}

/// The first block of a flow, with its blocks as cells, on a page of 120pt and with the
/// rest after `lines` lines on one of 240pt
fn on_two_pages(job: &Job, tree: &FoTree, lines: u32) -> [PageArea; 2] {
    let (mut inserts, mut ids) = (Inserts::default(), FrameIds::default());
    let markers = HashMap::new();
    let mut cx = LayoutContext {
        tree,
        services: job.services(),
        inserts: &mut inserts,
        ids: &mut ids,
        markers: &markers,
        numbers: Numbers::default(),
    };
    let is_flow = |data: &FoNodeData| matches!(data, FoNodeData::Flow { .. });
    let flow = tree.iter().find(|(_, node)| is_flow(&node.data));
    let flow = flow.expect("test: a flow").0;
    let mut source = FlowSource::new(tree, flow, measure(120_000), &mut cx);
    let Some(Visit::Enter(row, node)) = source.walk.next() else {
        panic!("test: a block");
    };
    source.enter(row, node, FrameKind::RowGroup, &mut cx);
    let mut list = List::new();
    let kind = FrameKind::Reference(Axes::default());
    source
        .row(
            Arc::new(Thirds),
            kind,
            next_cell,
            500_000,
            &mut list,
            &mut cx,
        )
        .expect("test: a row");
    while source
        .more(500_000, &mut list, &mut cx)
        .expect("test: boxes")
        != Progress::Finished
    {}
    let BoxContent::Cut { group, .. } = &list.get(0).expect("test: a box").payload.content else {
        panic!("test: a row");
    };
    let cut = (1..=group.last_cut())
        .find(|&cut| group.extent(0, cut).opt == 12_000 * lines as Mpt)
        .expect("test: a cut there") as usize;
    let first = page(job, tree, &list, (0, cut), 120_000);
    let resume = list.resume(cut).expect("test: a place");
    assert_eq!(resume.cells.len(), 2);
    source
        .resume(&resume, measure(240_000))
        .expect("test: goes on");
    let mut rest = List::new();
    while source
        .more(500_000, &mut rest, &mut cx)
        .expect("test: boxes")
        != Progress::Finished
    {}
    [first, page(job, tree, &rest, (0, rest.len()), 240_000)]
}

/// Indents and percentages count from the cell, at both widths.
#[test]
fn cells_have_reference_areas() {
    let cell =
        |attributes: &str, content: &str| format!(r#"<fo:block {attributes}>{content}</fo:block>"#);
    let text = |attributes: &str, text: &str| cell(attributes, text);
    let tree = document(
        (120, 400),
        &cell(
            "",
            &[
                cell(r#"id="a""#, &text("", "a01 a02 a03 a04 a05")),
                cell(
                    r#"id="b" background-color="red""#,
                    &[
                        text(
                            r#"start-indent="5pt""#,
                            "b01 b02 b03 b04 b05 b06 b07 b08 b09",
                        ),
                        text(r#"start-indent="50%""#, "end"),
                    ]
                    .concat(),
                ),
            ]
            .concat(),
        ),
    );
    let job = Job::new();
    let of = |text: &str, left: i32, top: i32| (text.to_string(), left, top);
    let [first, second] = on_two_pages(&job, &tree, 3);
    // Cells of 40pt and 80pt: one word in a line, and three of them
    assert_eq!(
        places(&first),
        [
            of("a01", 0, 0),
            of("a02", 0, 12),
            of("a03", 0, 24),
            of("b01 b02 b03", 45, 0),
            of("b04 b05 b06", 45, 12),
            of("b07 b08 b09", 45, 24),
        ]
    );
    // Cells of 80pt and 160pt
    assert_eq!(
        places(&second),
        [of("a04 a05", 0, 0), of("end", 80 + 80, 0)]
    );
    // The backgrounds are as wide as the cells.
    for (page, edges) in [(&first, [40, 0, 120, 36]), (&second, [80, 0, 240, 12])] {
        let found = areas(&tree, page);
        let cell = found.iter().find(|(id, _)| id == "b");
        assert_eq!(cell.expect("test: the cell").1 .0, edges.map(|e| e * 1_000));
    }
}
