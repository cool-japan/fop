//! The events for what is wrong in boxes, when their place is final

use super::super::viewport::report_reach;
use super::super::{BlockItem, BoxContent};
use crate::flow::element::List;
use crate::flow::frame::Case;
use crate::flow::inline::items::Paragraph;
use crate::Services;
use fop_core::{FoTree, Result};
use std::ops::Range;
use std::sync::Arc;

/// Reports what is wrong in the lines between two joints, when it is known that they
/// stay as they are.
///
/// # Errors
///
/// If one of the events stops the job
pub fn report_lines(
    list: &List<BlockItem>,
    joints: Range<usize>,
    tree: &FoTree,
    services: Services<'_>,
) -> Result<()> {
    let mut found: Option<(&Arc<Paragraph>, Range<usize>)> = None;
    let mut next = joints.start;
    while next < joints.end {
        let number = next;
        next += 1;
        // It is known only now beside which floats a container is.
        let case = if number == joints.start {
            Case::After
        } else {
            Case::None
        };
        report_begun(list, number, case, tree, services)?;
        if let Some(row) = list.row(number, joints.end) {
            for share in row.group.shares(row.from, row.to) {
                report_lines(&share.cell.list, share.from..share.to, tree, services)?;
            }
            report_placed(list, number..row.end, tree, services)?;
            next = row.end;
            continue;
        }
        report_placed(list, number..next, tree, services)?;
        let (paragraph, line) = match list.get(number).map(|item| &item.payload.content) {
            Some(BoxContent::Line { paragraph, line }) => (paragraph, line),
            Some(BoxContent::Viewport(viewport)) => {
                viewport.report(viewport.size, tree, services)?;
                continue;
            }
            _ => continue,
        };
        let line = *line as usize;
        match &mut found {
            Some((same, lines)) if Arc::ptr_eq(same, paragraph) => lines.end = line + 1,
            _ => {
                if let Some((paragraph, lines)) = found.replace((paragraph, line..line + 1)) {
                    paragraph.report_lines(lines, tree, services)?;
                }
            }
        }
    }
    if joints.start < joints.end {
        report_begun(list, joints.end, Case::Before, tree, services)?;
    }
    match found {
        Some((paragraph, lines)) => paragraph.report_lines(lines, tree, services),
        None => Ok(()),
    }
}

/// Reports the containers that begin at a joint and are too wide.
fn report_begun(
    list: &List<BlockItem>,
    joint: usize,
    case: Case,
    tree: &FoTree,
    services: Services<'_>,
) -> Result<()> {
    let around = list.between(joint);
    for frame in around.iter().flat_map(|around| around.begun(case)) {
        report_reach(frame, tree, services)?;
    }
    Ok(())
}

/// Reports what is wrong in the containers with an absolute position at these boxes.
pub(super) fn report_placed(
    list: &List<BlockItem>,
    boxes: Range<usize>,
    tree: &FoTree,
    services: Services<'_>,
) -> Result<()> {
    let items = boxes.filter_map(|number| list.get(number));
    for item in items {
        for placed in &item.payload.placed {
            placed.report(tree, services)?;
        }
        for float in item.payload.beside.iter().flat_map(|beside| &beside.floats) {
            float.viewport.report(float.viewport.size, tree, services)?;
        }
    }
    Ok(())
}
