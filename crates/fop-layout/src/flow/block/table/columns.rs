//! The widths of the columns of a table
//!
//! They depend only on the width of the table and on what is found once in the document:
//! the given widths and, for columns without one in a table with `table-layout="auto"`,
//! the least and the best width of the content (CSS 2.1, 17.5.2.2).

use super::grid::Column;
use crate::flow::block::side_by_side::SideBySide;
use crate::flow::block::{BlockItem, BoxContent};
use crate::flow::element::{BreakCost, BreakTo, LineHyphen, List};
use crate::flow::frame::Frame;
use crate::flow::inline::items::Paragraph;
use crate::flow::Mpt;
use fop_core::style::{ColumnWidth, LengthPercent};
use fop_types::Length;
use std::sync::Arc;

/// What is known of the width of a column
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Width {
    /// A length, and a share of what the others leave over
    Given { fixed: LengthPercent, share: f64 },
    /// The width without breaks inside of words, and the one without breaks at all
    Content([Mpt; 2]),
    /// No more than that the column is there
    Extra,
}

impl Width {
    /// `is_auto` tells whether the content counts. `first` is the width of a cell in the
    /// first row.
    pub fn of(column: &Column, is_auto: bool, first: Option<LengthPercent>) -> Self {
        let given = |fixed, share| Self::Given { fixed, share };
        match column.width {
            ColumnWidth::Given { fixed, share } => given(fixed, f64::from(share.max(0.0))),
            ColumnWidth::Auto if is_auto => Self::Content([0; 2]),
            ColumnWidth::Auto => match first {
                Some(fixed) => given(fixed, 0.0),
                None if column.is_extra => Self::Extra,
                None => given(LengthPercent::ZERO, 1.0),
            },
        }
    }

    /// Whether it does not depend on the width of the table
    pub fn is_absolute(&self) -> bool {
        match self {
            Self::Given { fixed, share, .. } => fixed.percent == 0.0 && *share == 0.0,
            Self::Content(_) => true,
            Self::Extra => false,
        }
    }

    /// The width that is given in a table of this width
    fn fixed(&self, table: Mpt) -> Mpt {
        match self {
            Self::Given { fixed, .. } => {
                let width = fixed.resolve(Length::from_mpt(table));
                width.to_mpt().max(0)
            }
            _ => 0,
        }
    }

    fn share(&self) -> f64 {
        match self {
            Self::Given { share, .. } => *share,
            _ => 0.0,
        }
    }
}

/// The least and the best width of a table with these columns. It is as wide as `all` if
/// a column depends on that.
pub(super) fn natural(columns: &[Width], all: Mpt) -> [Mpt; 2] {
    let of = |side: usize| {
        let widths = columns.iter().map(|column| match column {
            Width::Content(widths) => widths[side],
            Width::Given { fixed, .. } if fixed.percent != 0.0 => 0,
            _ => column.fixed(0),
        });
        widths.sum::<Mpt>()
    };
    let [least, best] = [0, 1].map(of);
    if columns.iter().all(Width::is_absolute) {
        [least, best]
    } else {
        [least, best.max(all)]
    }
}

/// Divides a length by weights, so that the parts add up to it.
fn divide(len: Mpt, weights: impl Iterator<Item = f64> + Clone) -> Vec<Mpt> {
    let total: f64 = weights.clone().sum();
    if total <= 0.0 {
        return weights.map(|_| 0).collect();
    }
    let (mut sum, mut done) = (0.0, 0);
    let parts = weights.map(|weight| {
        sum += weight;
        // Widths are far below 2^53.
        let end = (len as f64 * (sum / total)).round() as Mpt;
        let part = end - done;
        done = end;
        part
    });
    parts.collect()
}

/// The same for a table with a width of its own, if its columns leave it at that
pub(super) fn natural_of(columns: &[Width], width: Mpt) -> [Mpt; 2] {
    let columns: Mpt = widths(columns, width).into_iter().sum();
    [columns.max(width); 2]
}

/// The width of every column in a table that is `table` wide. If the given widths do not
/// fit, they are kept, and the table is wider.
pub(super) fn widths(columns: &[Width], table: Mpt) -> Vec<Mpt> {
    let table = table.max(0);
    let mut widths: Vec<Mpt> = columns.iter().map(|column| column.fixed(table)).collect();
    let fixed: Mpt = widths.iter().sum();
    let content = |side: usize| {
        columns.iter().map(move |column| match column {
            Width::Content(widths) => widths[side],
            _ => 0,
        })
    };
    let [least, best] = [0, 1].map(|side| content(side).sum::<Mpt>());
    let shares: f64 = columns.iter().map(Width::share).sum();
    let rest = table - fixed;
    let add = |widths: &mut Vec<Mpt>, parts: Vec<Mpt>| {
        for (width, part) in widths.iter_mut().zip(parts) {
            *width += part;
        }
    };

    if best > 0 {
        let parts = if rest >= best {
            // What is left over goes to columns with a share, or to all with content.
            let content = content(1).map(|width| width as f64);
            divide(if shares > 0.0 { best } else { rest }, content)
        } else if rest >= least {
            // Those that can shrink more do so.
            let room = content(1).zip(content(0)).map(|(b, l)| (b - l) as f64);
            let mut parts = divide(rest - least, room);
            parts.iter_mut().zip(content(0)).for_each(|(p, l)| *p += l);
            parts
        } else if rest > 0 {
            fill(&content(0).collect::<Vec<_>>(), rest)
        } else {
            content(0).collect()
        };
        add(&mut widths, parts);
    } else if rest > 0 && shares == 0.0 {
        // Without any content, too, somebody has to fill a table with a width.
        let is_content = |column: &Width| matches!(column, Width::Content(_));
        let equal = columns.iter().map(|c| f64::from(u8::from(is_content(c))));
        add(&mut widths, divide(rest, equal));
    }

    let rest = table - widths.iter().sum::<Mpt>();
    let is_open = |column: &Width| *column == Width::Extra || column.share() > 0.0;
    let extra = columns.contains(&Width::Extra);
    if rest > 0 && !extra {
        add(&mut widths, divide(rest, columns.iter().map(Width::share)));
    } else if columns.iter().any(is_open) {
        // Nothing is left for these columns, or nobody knows how wide they are. They get
        // the width of the others, and all together shrink to that of the table.
        let known = columns.iter().zip(&widths).filter(|(c, _)| !is_open(c));
        let (count, sum) = known.fold((0, 0), |(count, sum), (_, width)| (count + 1, sum + width));
        let mean = if count > 0 { sum / count } else { table.max(1) };
        for (width, _) in widths.iter_mut().zip(columns).filter(|(_, c)| is_open(c)) {
            *width = (*width).max(mean);
        }
        let sum: Mpt = widths.iter().sum();
        if sum > table && table > 0 {
            return divide(table, widths.iter().map(|&width| width as f64));
        }
    }
    widths
}

/// By how much the first column is narrower that has a width of its own and has to give room to
/// columns that would have none, and its number
pub(super) fn narrowed(columns: &[Width], table: Mpt) -> Option<(usize, Mpt)> {
    let widths = widths(columns, table);
    let less = columns.iter().zip(widths).map(|(column, width)| {
        if column.share() > 0.0 {
            return 0;
        }
        column.fixed(table.max(0)) - width
    });
    // Rounding can take something.
    less.enumerate().find(|(_, less)| *less > 1)
}

/// Gives every column as much as it needs, up to a width that is the same for all, so
/// that nothing is left of `room`.
fn fill(needed: &[Mpt], room: Mpt) -> Vec<Mpt> {
    let mut order: Vec<usize> = (0..needed.len()).collect();
    order.sort_by_key(|&column| needed[column]);
    let mut widths = vec![0; needed.len()];
    let mut room = room;
    for (done, &column) in order.iter().enumerate() {
        let columns = (order.len() - done) as Mpt;
        widths[column] = needed[column].min(room / columns);
        room -= widths[column];
    }
    widths
}

/// Makes the columns that a cell spans so wide that it has room. `known` has their widths,
/// and only those with content can grow.
pub(super) fn widen(columns: &mut [Width], needed: [Mpt; 2]) {
    let is_content = |column: &Width| matches!(column, Width::Content(_));
    if !columns.iter().any(is_content) {
        return;
    }
    let is_open = |column: &Width| !is_content(column) && !column.is_absolute();
    if columns.iter().any(is_open) {
        // A column that takes what is left over is among them.
        return;
    }
    let given: Mpt = columns.iter().map(|column| column.fixed(0)).sum();
    for side in 0..2 {
        let of = |column: &Width| match column {
            Width::Content(widths) => Some(widths[side]),
            _ => None,
        };
        let known: Mpt = columns.iter().filter_map(of).sum();
        let missing = needed[side] - given - known;
        if missing <= 0 {
            continue;
        }
        // In the ratio of the best widths, if there are any
        let best = |column: &Width| match column {
            Width::Content(widths) => widths[1] as f64,
            _ => 0.0,
        };
        let is_empty = columns.iter().all(|column| best(column) == 0.0);
        let weights: Vec<f64> = columns
            .iter()
            .map(|column| {
                if is_empty {
                    f64::from(u8::from(is_content(column)))
                } else {
                    best(column)
                }
            })
            .collect();
        let parts = divide(missing, weights.into_iter());
        for (column, part) in columns.iter_mut().zip(parts) {
            if let Width::Content(widths) = column {
                widths[side] += part;
                widths[1] = widths[1].max(widths[0]);
            }
        }
    }
}

/// The least and the best width for the boxes of a cell, from edge to edge of the
/// reference-area
pub(super) fn content(list: &List<BlockItem>) -> [Mpt; 2] {
    let mut widths = [0; 2];
    let mut paragraph_before = None;
    let mut paragraph_width = 0;
    let mut next = 0;
    while next < list.len() {
        let number = next;
        next += 1;
        let Some(item) = list.get(number) else {
            continue;
        };
        let floats = item.payload.beside.iter().flat_map(|beside| &beside.floats);
        let floats = floats.map(|float| float.viewport.widths());
        let [widest, beside] = floats.fold([0; 2], |[widest, sum], [least, best]| {
            [widest.max(least), sum + best]
        });
        let stacking = &item.payload.frame.style.stacking;
        // Percentages are left out, as there is nothing yet that they could refer to.
        let indents = stacking.start_indent.length + stacking.end_indent.length;
        let mut indents = indents.to_mpt();
        let found = match &item.payload.content {
            BoxContent::Line { paragraph, .. } => {
                let known = Arc::as_ptr(paragraph);
                if paragraph_before.replace(known) == Some(known) {
                    // It is the same for all lines, and only floats can add something.
                    if widest > 0 || beside > 0 {
                        let found = [widest, paragraph_width + beside];
                        let found = in_containers(&item.payload.frame, found);
                        for (width, found) in widths.iter_mut().zip(found) {
                            *width = (*width).max(found);
                        }
                    }
                    continue;
                }
                let text = &item.payload.frame.style.text;
                indents += text.last_line_end_indent.length.to_mpt().max(0);
                let [least, best] = of_paragraph(paragraph);
                let indent = text.indent.length.to_mpt().max(0);
                [least + indent, best + indent]
            }
            BoxContent::Cut { group, .. } => {
                let group = Arc::clone(group);
                if let Some(row) = list.row(number, list.len()) {
                    next = row.end;
                }
                if group.table.is_none() {
                    // The parts of a list have indents of their own.
                    indents = 0;
                }
                of_group(&group)
            }
            BoxContent::Viewport(viewport) => viewport.widths(),
            BoxContent::Empty => [0; 2],
        };
        let found = found.map(|found| found + indents);
        paragraph_width = found[1];
        // Text is wide enough if it has room beside its floats.
        let found = [found[0].max(widest), found[1] + beside];
        let found = in_containers(&item.payload.frame, found);
        for (width, found) in widths.iter_mut().zip(found) {
            *width = (*width).max(found);
        }
    }
    widths
}

/// What the containers around a block make of the widths that it needs from edge to edge
fn in_containers(frame: &Arc<Frame>, mut widths: [Mpt; 2]) -> [Mpt; 2] {
    let mut within = frame.within;
    let mut around = frame.parent.as_ref();
    while let Some(frame) = around.filter(|_| within.is_some()) {
        around = frame.parent.as_ref();
        if !frame.is_reference() || frame.within == within {
            continue;
        }
        within = frame.within;
        let style = &frame.style;
        let width = style.dimensions.inline_progression.optimum.given();
        if let Some(width) = width.and_then(LengthPercent::as_length) {
            widths = [width.to_mpt(); 2];
        }
        let stacking = &style.stacking;
        let indents = stacking.start_indent.length + stacking.end_indent.length;
        widths = widths.map(|width| width + indents.to_mpt());
    }
    widths
}

fn of_group(group: &SideBySide) -> [Mpt; 2] {
    if let Some(rows) = &group.table {
        return rows.table.natural;
    }
    let mut widths = [0; 2];
    for cell in &group.cells {
        for (width, found) in widths.iter_mut().zip(content(&cell.list)) {
            *width = (*width).max(found);
        }
    }
    widths
}

/// The width of the widest word, and that of the widest line if it ends only where it has
/// to
fn of_paragraph(paragraph: &Paragraph) -> [Mpt; 2] {
    let items = &paragraph.items;
    let (mut word, mut line) = (paragraph.first, paragraph.first);
    let mut widths = [0; 2];
    for joint in paragraph.first + 1..=items.len() {
        let cost = items.joint(joint).map(|joint| joint.cost);
        let is_last = joint == items.len();
        let is_inside = |cost: BreakCost| cost.emergency || cost.hyphen == LineHyphen::Costly;
        let is_word = !cost.is_some_and(is_inside);
        let is_line = cost.is_none_or(|cost| cost.forced != BreakTo::None);
        if is_last || is_word {
            widths[0] = widths[0].max(items.extent(word, joint).opt);
            word = joint;
        }
        if is_last || is_line {
            widths[1] = widths[1].max(items.extent(line, joint).opt);
            line = joint;
        }
    }
    widths[1] = widths[1].max(widths[0]);
    widths
}

#[cfg(test)]
mod tests {
    use super::*;

    fn given(length: Mpt, percent: f32, share: f64) -> Width {
        let mut fixed = LengthPercent::fixed(Length::from_mpt(length));
        fixed.percent = percent;
        Width::Given { fixed, share }
    }

    #[test]
    fn given_widths_and_shares() {
        let columns = [given(60, 0.0, 0.0), given(0, 0.0, 1.0), given(0, 0.0, 3.0)];
        assert_eq!(widths(&columns, 260), [60, 50, 150]);
        // `10pt + proportional-column-width(1)`
        let columns = [given(10, 0.0, 1.0), given(0, 0.0, 1.0)];
        assert_eq!(widths(&columns, 110), [60, 50]);
        let columns = [given(0, 25.0, 0.0), given(0, 75.0, 0.0)];
        assert_eq!(widths(&columns, 260_000), [65_000, 195_000]);
        // Given widths stay, whatever the table has room for.
        assert_eq!(widths(&[given(60, 0.0, 0.0); 2], 100), [60, 60]);
        // Nothing is lost by rounding.
        assert_eq!(widths(&[given(0, 0.0, 1.0); 3], 100), [33, 34, 33]);
    }

    /// The other column would have no width at all. It gets that of the first one, 120, and
    /// both shrink to the half of 100.
    #[test]
    fn a_share_of_nothing_is_no_empty_column() {
        assert_eq!(
            widths(&[given(120, 0.0, 0.0), given(0, 0.0, 1.0)], 100),
            [50, 50]
        );
        let columns = [given(60, 0.0, 0.0), given(40, 0.0, 0.0), Width::Extra];
        // Widths of 60, 40 and 50 in a table of 100
        assert_eq!(widths(&columns, 100), [40, 27, 33]);
        assert_eq!(narrowed(&columns, 100), Some((0, 20)));
        assert_eq!(narrowed(&columns, 200), None);
        // Without such a column, the table is too wide instead.
        assert_eq!(narrowed(&columns[..2], 50), None);
        // With more room they stay as they are.
        assert_eq!(widths(&columns, 200), [60, 40, 50]);
    }

    #[test]
    fn widths_from_the_content() {
        let columns = [Width::Content([20, 40]), Width::Content([30, 160])];
        assert_eq!(widths(&columns, 200), [40, 160]);
        // 100 more in the ratio of 1 to 4
        assert_eq!(widths(&columns, 300), [60, 240]);
        // 75 more than the least width, in the ratio 20 to 130
        assert_eq!(widths(&columns, 125), [30, 95]);
        // Words have to be broken in the wide column only.
        assert_eq!(widths(&columns, 44), [20, 24]);
        assert_eq!(widths(&columns, 30), [15, 15]);
        let columns = [columns[0], given(50, 0.0, 0.0), given(0, 0.0, 1.0)];
        assert_eq!(widths(&columns, 200), [40, 50, 110]);
        assert_eq!(widths(&[Width::Content([0; 2]); 2], 100), [50, 50]);
        assert_eq!(natural(&columns, 200), [70, 200]);
        assert_eq!(natural(&columns[..2], 200), [70, 90]);
    }

    #[test]
    fn spans_widen_columns_with_content() {
        let mut columns = [
            Width::Content([10, 30]),
            given(50, 0.0, 0.0),
            Width::Content([10, 10]),
        ];
        widen(&mut columns, [90, 130]);
        // 20 more in the ratio of 3 to 1. The best width of the last one is 15 then, so that
        // 35 are missing in the ratio of 2 to 1.
        assert_eq!(columns[0], Width::Content([25, 53]));
        assert_eq!(columns[2], Width::Content([15, 27]));
        let mut columns = [Width::Content([0; 2]); 2];
        widen(&mut columns, [10, 20]);
        assert_eq!(columns, [Width::Content([5, 10]); 2]);
        let mut columns = [Width::Content([0; 2]), given(0, 0.0, 1.0)];
        widen(&mut columns, [10, 20]);
        assert_eq!(columns[0], Width::Content([0; 2]));
    }
}
