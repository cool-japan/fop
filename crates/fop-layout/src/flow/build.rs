//! From the boxes of a finished part to the areas of its page

use super::axes::LogicalPoint;
use super::block::{BlockItem, BoxContent};
use super::element::{Elastic, List};
use super::inline::place::{place_line, Reference};
use super::page::breaker::Chosen;
use crate::area::page::{append, PageNode};
use crate::Services;
use fop_core::Result;
use fop_types::Length;

/// Adds the areas of a part to a page. `reference` is the column that it fills.
///
/// So far these are only lines. Borders and backgrounds of blocks have their room,
/// but are not painted.
///
/// # Errors
///
/// If a line cannot be shaped or the job has to stop
pub fn build_part(
    nodes: &mut Vec<PageNode>,
    list: &List<BlockItem>,
    chosen: &Chosen,
    reference: &Reference,
    services: Services<'_>,
) -> Result<()> {
    let ratio = f64::from(chosen.ratio);
    let mut top = list.joint(chosen.from).map_or(0, |joint| {
        let repeated = if chosen.repeat {
            Elastic::ZERO
        } else {
            joint.repeated[1]
        };
        (joint.after - repeated).at(ratio)
    });
    for number in chosen.from..chosen.to {
        services.ctx.checkpoint()?;
        let Some(item) = list.get(number) else {
            continue;
        };
        let height = item.len.at(ratio);
        if let BoxContent::Line { paragraph, line } = &item.payload.content {
            if let Some(line) = paragraph.lines.get(*line as usize) {
                let style = &item.payload.frame.style;
                let width = Length::from_mpt(reference.size.i);
                let at = LogicalPoint {
                    i: style.stacking.start_indent.resolve(width).to_mpt(),
                    b: top,
                };
                let line = place_line(services, paragraph, line, at, height, reference)?;
                append(nodes, line);
            }
        }
        let gap = list.joint(number + 1).map(|joint| joint.none.at(ratio));
        top += height + gap.unwrap_or(0);
    }
    Ok(())
}
