//! What a table needs besides the elements of what is painted (ISO 14289-1, 7.5)
//!
//! A reader finds the headers of a cell by counting the cells before it. So every row gets all
//! of its cells, also those without content and those that the document leaves out, in the order
//! of the columns, and each cell says how many rows and columns it has. Rows with
//! `visibility="collapse"` are not on the pages and have no element, and columns with it do not
//! count.

use super::{ancestors, Around, Place, Tagger};
use crate::pdf::document::structure::{Details, ElementId, Scope};
use crate::pdf::document::DocumentStream;
use fop_core::style::Visibility;
use fop_core::{FoNode, FoNodeData, FoTree, NodeId};
use fop_types::Result;
use std::collections::HashMap;
use std::io::Write;
use std::ops::Range;

/// Columns of a table beyond which a cell that spans several ends, as in the layout
const MOST_COLUMNS: usize = 20_000;

/// A row of the document
struct Row {
    /// `None` if only its cells make it
    object: Option<NodeId>,
    cells: Vec<NodeId>,
}

/// A cell in the grid of its table
struct Cell {
    node: NodeId,
    columns: Range<usize>,
    rows: usize,
}

/// A row in that grid
#[derive(Default)]
struct Places {
    cells: Vec<Cell>,
    /// The columns, up to the last one that the section has had so far, in which no cell is
    gaps: Vec<Range<usize>>,
    /// The number of these columns
    width: usize,
    /// Whether the row is not on the pages
    is_left_out: bool,
}

/// The columns that are left if some collapse (XSL-FO 1.1, 7.30.17)
struct Shown {
    /// For every column up to the last one that is gone, and for the one behind it, the
    /// number that it gets
    numbers: Vec<usize>,
}

impl Shown {
    fn without(gone: &[Range<usize>]) -> Self {
        let end = gone.iter().map(|gone| gone.end).max().unwrap_or(0);
        let mut is_shown = vec![true; end.min(MOST_COLUMNS)];
        for gone in gone {
            let end = gone.end.min(is_shown.len());
            is_shown[gone.start.min(end)..end].fill(false);
        }
        let mut count = 0;
        let mut numbers = vec![0];
        numbers.extend(is_shown.into_iter().map(|is| {
            count += usize::from(is);
            count
        }));
        Self { numbers }
    }

    fn number(&self, column: usize) -> usize {
        let last = self.numbers.len() - 1;
        self.numbers[column.min(last)] + column.saturating_sub(last)
    }

    fn renumber(&self, columns: &Range<usize>) -> Range<usize> {
        self.number(columns.start)..self.number(columns.end)
    }
}

impl Places {
    fn leave_out_columns(&mut self, shown: &Shown) {
        self.cells.retain_mut(|cell| {
            cell.columns = shown.renumber(&cell.columns);
            !cell.columns.is_empty()
        });
        let gaps = std::mem::take(&mut self.gaps);
        for gap in gaps.iter().map(|gap| shown.renumber(gap)) {
            match self.gaps.last_mut() {
                Some(before) if before.end == gap.start => before.end = gap.end,
                _ if gap.start < gap.end => self.gaps.push(gap),
                _ => {}
            }
        }
        self.width = shown.number(self.width);
    }
}

impl Tagger {
    /// Completes the tables that have an element.
    pub fn finish<W: Write>(&mut self, stream: &mut DocumentStream<W>, fo: &FoTree) -> Result<()> {
        // A cell without content can have another table in it, which has none either.
        let mut next = 0;
        while let Some(table) = self.tables.get(next).copied() {
            next += 1;
            if !fo.is_in_marker(table) {
                self.complete(stream, fo, table)?;
            }
        }
        Ok(())
    }

    fn complete<W: Write>(
        &mut self,
        stream: &mut DocumentStream<W>,
        fo: &FoTree,
        table: NodeId,
    ) -> Result<()> {
        // The columns whose cells are headers of their rows
        let mut headers = Vec::new();
        let mut gone = Vec::new();
        let mut sections = Vec::new();
        for id in parts(fo, table) {
            let Some(node) = fo.get(id) else {
                continue;
            };
            match node.data {
                FoNodeData::TableColumn => {
                    let is_header = node.accessibility.as_ref().is_some_and(|a| a.is_header);
                    let of = &node.style.table;
                    let spanned = of.number_columns_spanned.max(1);
                    let count = of.number_columns_repeated.max(1).saturating_mul(spanned);
                    let first = of.column_number.max(1) as usize - 1;
                    let columns = first..first.saturating_add(count as usize);
                    if collapses(fo, id) && !collapses(fo, table) {
                        gone.push(columns);
                    } else if is_header {
                        headers.push(columns);
                    }
                }
                FoNodeData::TableHeader | FoNodeData::TableBody | FoNodeData::TableFooter => {
                    sections.push(self.rows_of(fo, id));
                }
                _ => {}
            }
        }
        // Rows directly in the table, which XSL-FO does not allow
        sections.push(self.rows_of(fo, table));
        let mut width = 0;
        let mut grid = Vec::new();
        let shown = Shown::without(&gone);
        for header in &mut headers {
            *header = shown.renumber(header);
        }
        for rows in sections {
            for (row, mut places) in rows.iter().zip(places(fo, &rows)) {
                if !gone.is_empty() {
                    places.leave_out_columns(&shown);
                }
                width = width.max(places.width);
                if places.is_left_out {
                    continue;
                }
                grid.push((row.object, places));
            }
        }
        for (row, mut places) in grid {
            match places.gaps.last_mut() {
                Some(gap) if gap.end == places.width => gap.end = width,
                _ if places.width < width => places.gaps.push(places.width..width),
                _ => {}
            }
            self.complete_row(stream, fo, row, &places, &headers)?;
        }
        Ok(())
    }

    /// The rows of a section
    fn rows_of(&mut self, fo: &FoTree, section: NodeId) -> Vec<Row> {
        let is_cell = |id: &NodeId| {
            let node = fo.get(*id);
            node.is_some_and(|node| matches!(node.data, FoNodeData::TableCell))
        };
        let mut rows: Vec<Row> = Vec::new();
        let mut last = None;
        for id in parts(fo, section) {
            let Some(node) = fo.get(id) else {
                continue;
            };
            match node.data {
                FoNodeData::TableRow => {
                    rows.push(Row {
                        object: Some(id),
                        cells: parts(fo, id).into_iter().filter(is_cell).collect(),
                    });
                    last = None;
                }
                FoNodeData::TableCell => {
                    let first = self.first_cell(fo, id, node);
                    match rows.last_mut() {
                        Some(row) if last == Some(first) => row.cells.push(id),
                        _ => rows.push(Row {
                            object: None,
                            cells: vec![id],
                        }),
                    }
                    last = Some(first);
                }
                _ => {}
            }
        }
        rows
    }

    fn complete_row<W: Write>(
        &mut self,
        stream: &mut DocumentStream<W>,
        fo: &FoTree,
        row: Option<NodeId>,
        places: &Places,
        headers: &[Range<usize>],
    ) -> Result<()> {
        let mut columns: HashMap<ElementId, u32> = HashMap::new();
        let mut element = None;
        for cell in &places.cells {
            let place = self.place(stream, fo, cell.node, Around::default())?;
            let (Place::Element(own), Some(structure)) = (place, &mut stream.structure) else {
                continue;
            };
            element = element.or(structure.parent(own));
            columns.insert(own, number(cell.columns.start));
            let kind = structure.kind(own);
            if !matches!(kind, "TD" | "TH") {
                continue;
            }
            let is_header = |columns: &Range<usize>| columns.contains(&cell.columns.start);
            if kind == "TD" && headers.iter().any(is_header) {
                structure.set_kind(own, "TH");
                if let Some(details) = structure.details_mut(own) {
                    details.scope = Some(Scope::Row);
                }
            }
            let spans = [number(cell.rows), number(cell.columns.len())];
            if spans.iter().any(|count| *count > 1) {
                if let Some(details) = structure.details_mut(own) {
                    details.spans = Some(spans);
                }
            }
        }
        if let (None, Some(row)) = (element, row) {
            // Cells of the rows above can take all of its columns.
            if let Place::Element(own) = self.place(stream, fo, row, Around::default())? {
                element = Some(own);
            }
        }
        let (Some(element), Some(structure)) = (element, &mut stream.structure) else {
            return Ok(());
        };
        // An author can give a row another role.
        if structure.kind(element) != "TR" {
            return Ok(());
        }
        structure.order_cells(element, &columns);
        for gap in &places.gaps {
            let details = Details {
                spans: Some([1, number(gap.len())]),
                ..Details::default()
            };
            let details = (gap.len() > 1).then(|| Box::new(details));
            stream.element(Some((element, (0, number(gap.start), 0))), "TD", details);
        }
        Ok(())
    }
}

fn number(count: usize) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}

fn collapses(fo: &FoTree, id: NodeId) -> bool {
    let node = fo.get(id);
    node.is_some_and(|node| node.style.stacking.visibility == Visibility::Collapse)
}

/// Whether this is a header or footer of a table that has one before it. The layout takes
/// its rows for those of a body.
pub(super) fn is_second(fo: &FoTree, id: NodeId) -> bool {
    let kind = |id: NodeId| {
        let kind = fo.get(id).map(|node| std::mem::discriminant(&node.data));
        kind.filter(|kind| {
            let ends = [FoNodeData::TableHeader, FoNodeData::TableFooter];
            ends.iter().any(|end| std::mem::discriminant(end) == *kind)
        })
    };
    let Some(own) = kind(id) else { return false };
    let mut around = ancestors(fo, fo.get(id).and_then(FoNode::parent));
    let table = around.find(|(_, node)| matches!(node.data, FoNodeData::Table));
    let Some((table, _)) = table else {
        return false;
    };
    let first = parts(fo, table)
        .into_iter()
        .find(|part| kind(*part) == Some(own));
    first.is_some_and(|first| first != id)
}

/// The children of a part of a table, also those in wrappers, which are no part of it
fn parts(fo: &FoTree, id: NodeId) -> Vec<NodeId> {
    let mut found = Vec::new();
    let mut open = vec![fo.children(id)];
    while let Some(children) = open.last_mut() {
        let Some(id) = children.next() else {
            open.pop();
            continue;
        };
        match fo.get(id).map(|node| &node.data) {
            Some(FoNodeData::Wrapper | FoNodeData::MultiProperties) => open.push(fo.children(id)),
            _ => found.push(id),
        }
    }
    found
}

/// Finds the columns of the cells of a section in the way of the layout: a cell whose place
/// is taken gets the next one that is wide enough.
fn places(fo: &FoTree, rows: &[Row]) -> Vec<Places> {
    // For every column the first row in which it is free
    let mut free: Vec<usize> = Vec::new();
    let mut found = Vec::with_capacity(rows.len());
    for (at, row) in rows.iter().enumerate() {
        let mut places = Places::default();
        for &node in &row.cells {
            let Some(of) = fo.get(node).map(|node| &node.style.table) else {
                continue;
            };
            let mut start = of.column_number.max(1) as usize - 1;
            let mut count = of.number_columns_spanned.max(1) as usize;
            let is_taken = |free: &usize| *free > at;
            while let Some(taken) = free
                .iter()
                .take(start + count)
                .skip(start)
                .rposition(is_taken)
            {
                start += taken + 1;
            }
            if count > 1 && start + count > MOST_COLUMNS {
                count = MOST_COLUMNS.saturating_sub(start).max(1);
            }
            // A cell ends with its section.
            let rows = (of.number_rows_spanned.max(1) as usize).min(rows.len() - at);
            let columns = start..start + count;
            if free.len() < columns.end {
                free.resize(columns.end, 0);
            }
            free[columns.clone()].fill(at + rows);
            places.cells.push(Cell {
                node,
                columns,
                rows,
            });
        }
        let mut start = 0;
        for part in free.chunk_by(|a, b| (*a > at) == (*b > at)) {
            let end = start + part.len();
            if part.first().is_some_and(|free| *free <= at) {
                places.gaps.push(start..end);
            }
            start = end;
        }
        places.width = free.len();
        found.push(places);
    }
    leave_out(fo, rows, &mut found);
    found
}

/// Leaves out the rows with `visibility="collapse"` (XSL-FO 1.1, 7.30.17). Cells that go on
/// into one have a row less. One that has a cell which is seen in a later row stays, because
/// the element of that cell is in it.
fn leave_out(fo: &FoTree, rows: &[Row], places: &mut [Places]) {
    let is_collapsed = |row: &Row| {
        let object = row.object;
        object.is_some_and(|row| collapses(fo, row))
    };
    if !rows.iter().any(is_collapsed) {
        return;
    }
    // For every row the number of rows from it on that stay
    let mut left = vec![0; rows.len() + 1];
    for (at, row) in rows.iter().enumerate().rev() {
        let next = left[at + 1];
        let goes_on = |cell: &Cell| left[at + cell.rows] < next;
        places[at].is_left_out = is_collapsed(row) && !places[at].cells.iter().any(goes_on);
        left[at] = next + usize::from(!places[at].is_left_out);
    }
    for (at, places) in places.iter_mut().enumerate() {
        for cell in &mut places.cells {
            cell.rows = left[at] - left[at + cell.rows];
        }
    }
}
