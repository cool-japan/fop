//! The grid of a table: which cell is in which rows and columns
//!
//! Every row and column of the document has its place in it before anything is laid out,
//! because borders, widths and spans need the neighbours. Mistakes in the document are
//! reported here, and no cell is lost by them.

use crate::events::TABLE_STRUCTURE;
use crate::flow::block::Anchor;
use crate::flow::tree::{anchors, anchors_of_all, Origin, Visit, Walk};
use crate::flow::unsupported::is_reported;
use crate::flow::LayoutContext;
use fop_context::{Event, Severity};
use fop_core::style::{ColumnWidth, Visibility};
use fop_core::{ComputedStyle, FoNode, FoNodeData, FoTree, NodeId, Result};
use fop_types::DiagnosticCode;
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

/// A formatting object and its style in the place where the table is
#[derive(Clone, Debug)]
pub(super) struct Object {
    pub node: NodeId,
    pub style: Arc<ComputedStyle>,
}

/// What a group of rows is. The order is that on a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Part {
    Header,
    Body,
    Footer,
}

/// An `fo:table-header`, `fo:table-body` or `fo:table-footer`
#[derive(Clone, Debug)]
pub(super) struct Section {
    pub part: Part,
    /// `None` for rows directly in the table
    pub object: Option<Object>,
    pub rows: Range<usize>,
}

#[derive(Clone, Debug)]
pub(super) struct Row {
    /// `None` for a row that its cells imply
    pub object: Option<Object>,
    /// The number of its section
    pub section: usize,
    /// The numbers of all cells that are in it, also from rows above, by column
    pub cells: Vec<usize>,
}

#[derive(Clone, Debug)]
pub(super) struct Cell {
    pub object: Object,
    pub rows: Range<usize>,
    pub columns: Range<usize>,
    /// The marker that it comes from, if it is retrieved
    pub origin: Option<Origin>,
}

impl Cell {
    /// Whether it is empty and shows neither borders nor a background because of that
    pub fn is_hidden(&self, tree: &FoTree) -> bool {
        let object = &self.object;
        !object.style.stacking.show_empty_cells && super::is_empty(tree, object.node)
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct Column {
    /// The `fo:table-column`, if there is one
    pub object: Option<Object>,
    pub width: ColumnWidth,
    /// Whether the object is only for cells that span this column and others
    pub is_spanned: bool,
    /// Whether it is behind the last `fo:table-column` although there are some
    pub is_extra: bool,
}

/// How many columns objects can ask for that stand for more than one. Without a limit a few
/// characters could ask for all memory.
const MOST_COLUMNS: usize = 20_000;

/// Rows and columns, the header first and the footer last, wherever they are in the
/// document
#[derive(Clone, Debug, Default)]
pub(super) struct Grid {
    pub columns: Vec<Column>,
    pub sections: Vec<Section>,
    pub rows: Vec<Row>,
    /// In the order of the rows, and in one row in that of the document
    pub cells: Vec<Cell>,
    /// What is bound to objects without an area
    pub anchors: Vec<Anchor>,
}

/// Rows of one section while they are found
struct Draft {
    part: Part,
    object: Option<Object>,
    rows: Vec<Option<Object>>,
    /// The rows count from the first one of the section.
    cells: Vec<Cell>,
    /// For every column the first row in which it is free
    free: Vec<usize>,
}

struct Finder<'a, 'd> {
    cx: &'a mut LayoutContext<'d>,
    grid: Grid,
    drafts: Vec<Draft>,
    /// Whether the last draft goes on
    is_open: bool,
    /// Whether the next cell without a row belongs to the last row
    goes_on: bool,
    /// The number of columns that `fo:table-column` gives
    declared: usize,
    has_extra: bool,
    /// The number of columns if only the header and the footer are looked for, in a table
    /// that is known
    known: Option<usize>,
}

impl Grid {
    /// Finds rows and columns of a table. `walk` is over its content.
    ///
    /// # Errors
    ///
    /// If one of the events stops the job
    pub fn new(walk: Walk<'_>, cx: &mut LayoutContext<'_>) -> Result<Self> {
        Self::find(walk, None, cx)
    }

    /// Finds the header and the footer of a table with this number of columns.
    ///
    /// # Errors
    ///
    /// If one of the events stops the job
    pub fn ends(walk: Walk<'_>, columns: usize, cx: &mut LayoutContext<'_>) -> Result<Self> {
        Self::find(walk, Some(columns), cx)
    }

    fn find(mut walk: Walk<'_>, known: Option<usize>, cx: &mut LayoutContext<'_>) -> Result<Self> {
        let mut finder = Finder {
            cx,
            grid: Self::default(),
            drafts: Vec::new(),
            is_open: false,
            goes_on: false,
            declared: 0,
            has_extra: false,
            known,
        };
        let mut in_row = false;
        while let Some(step) = walk.next() {
            finder.cx.services.ctx.checkpoint()?;
            let (id, node) = match step {
                Visit::Enter(id, node) => (id, node),
                Visit::Leave(_, node) => {
                    match &node.data {
                        // A body that has been left out
                        _ if known.is_some() && !finder.is_open => {}
                        FoNodeData::TableRow => (in_row, finder.goes_on) = (false, false),
                        FoNodeData::TableHeader
                        | FoNodeData::TableBody
                        | FoNodeData::TableFooter => finder.is_open = false,
                        _ => {}
                    }
                    continue;
                }
            };
            let object = Object {
                node: id,
                style: Arc::clone(walk.style(id, node)),
            };
            match &node.data {
                FoNodeData::TableColumn
                | FoNodeData::TableBody
                | FoNodeData::TableRow
                | FoNodeData::TableCell
                    if known.is_some() && !finder.is_open =>
                {
                    skip(&mut walk);
                }
                FoNodeData::TableColumn => {
                    finder.column(object, id)?;
                    skip(&mut walk);
                }
                FoNodeData::TableHeader => finder.section(Part::Header, object),
                FoNodeData::TableBody => finder.section(Part::Body, object),
                FoNodeData::TableFooter => finder.section(Part::Footer, object),
                FoNodeData::TableRow => {
                    finder.draft().rows.push(Some(object));
                    in_row = true;
                }
                FoNodeData::TableCell => {
                    finder.cell(object, node, in_row, walk.origin())?;
                    skip(&mut walk);
                }
                // They have no areas, but rows and cells can be in them.
                FoNodeData::Wrapper
                | FoNodeData::MultiSwitch
                | FoNodeData::MultiCase { .. }
                | FoNodeData::MultiProperties
                | FoNodeData::RetrieveTableMarker { .. } => {
                    let anchors = anchors(walk.tree(), id);
                    finder.grid.anchors.extend(anchors);
                    if let Some(&marker) = finder.cx.markers.get(&id) {
                        walk.retrieve(marker);
                    }
                }
                // Those of the parts of a table are bound to their frames.
                FoNodeData::Marker { .. } | FoNodeData::MultiPropertySet => skip(&mut walk),
                FoNodeData::Text(text) if text.trim_ascii().is_empty() => skip(&mut walk),
                data => {
                    let name = data.element_name();
                    let message = format!(
                        "fo:{name} is left out: it is not allowed between the cells of a table"
                    );
                    let event_id = DiagnosticCode::UnsupportedElement.event_id();
                    let event = Event::new(event_id, Severity::Warning, message);
                    let event = event.with_param("element", name).at(node.location);
                    if !is_reported(data) {
                        finder.cx.services.ctx.report(event)?;
                    }
                    let anchors = anchors_of_all(walk.tree(), id);
                    finder.grid.anchors.extend(anchors);
                    skip(&mut walk);
                }
            }
        }
        finder.finish()
    }

    /// The rows from `row` on that have to be laid out together because of row spans
    pub fn tied_rows(&self, row: usize) -> Range<usize> {
        let mut end = row + 1;
        let mut next = row;
        while next < end {
            let cells = self.rows.get(next).into_iter().flat_map(|row| &row.cells);
            let ends = cells.map(|&cell| self.cells[cell].rows.end);
            end = ends.max().unwrap_or(0).max(end);
            next += 1;
        }
        row..end
    }

    /// The rows that are laid out together with some of these
    pub fn tied_around(&self, rows: Range<usize>) -> Range<usize> {
        let spans = |row: usize| {
            let cells = self.rows.get(row).into_iter().flat_map(|row| &row.cells);
            cells.map(|&cell| &self.cells[cell].rows)
        };
        let Range { mut start, mut end } = rows;
        loop {
            let first = spans(start).map(|rows| rows.start).fold(start, usize::min);
            if first == start {
                break;
            }
            start = first;
        }
        let mut next = start;
        while next < end {
            end = spans(next).map(|rows| rows.end).fold(end, usize::max);
            next += 1;
        }
        start..end
    }

    /// The table on one page: its header and footer are those of `ends`, and of its other
    /// rows it has only `rows`.
    pub fn on_page(&self, ends: &Self, rows: Range<usize>) -> Self {
        let mut grid = Self {
            columns: self.columns.clone(),
            ..Self::default()
        };
        let sections = |of: &Self, part: Part| -> Vec<Section> {
            let sections = of.sections.iter();
            sections.filter(|s| s.part == part).cloned().collect()
        };
        for section in sections(ends, Part::Header) {
            grid.add(ends, &section, section.rows.clone());
        }
        for section in sections(self, Part::Body) {
            let start = section.rows.start.max(rows.start);
            let end = section.rows.end.min(rows.end);
            if start < end {
                grid.add(self, &section, start..end);
            }
        }
        for section in sections(ends, Part::Footer) {
            grid.add(ends, &section, section.rows.clone());
        }
        grid
    }

    /// Adds these rows of a section of another table. No cell spans others as well.
    fn add(&mut self, other: &Self, section: &Section, rows: Range<usize>) {
        let first = self.rows.len();
        let cells = other.cells_of(&rows);
        let first_cell = self.cells.len();
        let number = self.sections.len();
        self.rows.extend(other.rows[rows.clone()].iter().map(|row| {
            Row {
                object: row.object.clone(),
                section: number,
                cells: (row.cells.iter())
                    .filter_map(|cell| Some(cell.checked_sub(cells.start)? + first_cell))
                    .collect(),
            }
        }));
        let moved = other.cells[cells].iter().map(|cell| Cell {
            rows: cell.rows.start - rows.start + first..cell.rows.end - rows.start + first,
            ..cell.clone()
        });
        self.cells.extend(moved);
        self.sections.push(Section {
            rows: first..self.rows.len(),
            ..section.clone()
        });
    }

    /// The numbers of the cells that begin in one of these rows
    pub fn cells_of(&self, rows: &Range<usize>) -> Range<usize> {
        let before = |row: usize| self.cells.partition_point(|cell| cell.rows.start < row);
        before(rows.start)..before(rows.end)
    }

    /// The cell in a row and a column
    pub fn cell_at(&self, row: usize, column: usize) -> Option<usize> {
        let cells = &self.rows.get(row)?.cells;
        let after = cells.partition_point(|&cell| self.cells[cell].columns.start <= column);
        let cell = *cells.get(after.checked_sub(1)?)?;
        let is_there = self.cells[cell].columns.contains(&column);
        is_there.then_some(cell)
    }

    /// Leaves out the rows in which every cell is empty and hides that (7.28.10). What is
    /// bound to them stays with the table.
    pub fn leave_out_hidden_rows(&mut self, tree: &FoTree) {
        let hidden: Vec<bool> = self.cells.iter().map(|cell| cell.is_hidden(tree)).collect();
        let is_shown = |row: &Row| row.cells.is_empty() || row.cells.iter().any(|&c| !hidden[c]);
        let shown = self.rows.iter().map(is_shown).collect();
        self.leave_out(shown, tree);
    }

    /// Leaves out the rows with `visibility="collapse"` (7.30.17). Cells that go on into
    /// such a row have one row less, and those that go on after it are hidden.
    pub fn leave_out_collapsed_rows(&mut self, tree: &FoTree) {
        let is_shown = |row: &Row| {
            let object = row.object.as_ref();
            object.is_none_or(|row| row.style.stacking.visibility != Visibility::Collapse)
        };
        let shown = self.rows.iter().map(is_shown).collect();
        self.leave_out(shown, tree);
    }

    /// Keeps only the rows for which `shown` is true.
    fn leave_out(&mut self, shown: Vec<bool>, tree: &FoTree) {
        if shown.iter().all(|&is| is) {
            return;
        }
        // The number that every row gets, and the end
        let mut count = 0;
        let mut numbers = Vec::with_capacity(shown.len() + 1);
        for &is in &shown {
            numbers.push(count);
            count += usize::from(is);
        }
        numbers.push(count);
        let renumber = |rows: &Range<usize>| numbers[rows.start]..numbers[rows.end];
        for row in self.rows.iter().zip(&shown).filter(|(_, is)| !**is) {
            let object = row.0.object.iter();
            let ids = object.flat_map(|object| anchors(tree, object.node));
            self.anchors.extend(ids);
        }
        self.retain_cells(tree, |cell| {
            cell.rows = renumber(&cell.rows);
            !cell.rows.is_empty()
        });
        let mut shown = shown.into_iter();
        self.rows.retain(|_| shown.next().unwrap_or(true));
        for section in &mut self.sections {
            section.rows = renumber(&section.rows);
        }
    }

    /// Which columns are shown, or `None` if that are all: those with
    /// `visibility="collapse"` are not (7.30.17). The property is inherited, and of a table
    /// that has it itself all rows are left out.
    pub fn shown_columns(&self, table: &ComputedStyle) -> Option<Arc<[bool]>> {
        let collapses = |style: &ComputedStyle| style.stacking.visibility == Visibility::Collapse;
        let is_shown = |column: &Column| {
            let object = column.object.as_ref();
            object.is_none_or(|object| !collapses(&object.style))
        };
        let shown: Arc<[bool]> = self.columns.iter().map(is_shown).collect();
        let are_all = collapses(table) || shown.iter().all(|&is| is);
        (!are_all).then_some(shown)
    }

    /// Keeps only the columns for which `shown` is true. Cells that span others as well are
    /// so much narrower.
    pub fn leave_out_columns(&mut self, shown: &[bool], tree: &FoTree) {
        let mut count = 0;
        let mut numbers = vec![0];
        numbers.extend(shown.iter().map(|&is| {
            count += usize::from(is);
            count
        }));
        self.retain_cells(tree, |cell| {
            cell.columns = numbers[cell.columns.start]..numbers[cell.columns.end];
            !cell.columns.is_empty()
        });
        let mut shown = shown.iter();
        self.columns
            .retain(|_| shown.next().copied().unwrap_or(true));
    }

    /// Changes cells, and leaves out those for which the result is false. What is bound to
    /// them stays with the table.
    fn retain_cells(&mut self, tree: &FoTree, mut change: impl FnMut(&mut Cell) -> bool) {
        let mut cells = Vec::with_capacity(self.cells.len());
        let mut kept = vec![None; self.cells.len()];
        for (number, mut cell) in std::mem::take(&mut self.cells).into_iter().enumerate() {
            if !change(&mut cell) {
                let mut open = vec![cell.object.node];
                while let Some(node) = open.pop() {
                    self.anchors.extend(anchors(tree, node));
                    // What is in a marker counts only where it is retrieved.
                    open.extend(tree.children(node).filter(|child| {
                        let child = tree.get(*child).map(|child| &child.data);
                        !matches!(child, Some(FoNodeData::Marker { .. }))
                    }));
                }
            } else {
                kept[number] = Some(cells.len());
                cells.push(cell);
            }
        }
        self.cells = cells;
        for row in &mut self.rows {
            row.cells = row.cells.iter().filter_map(|&cell| kept[cell]).collect();
        }
    }

    /// The first section of a kind
    pub fn section(&self, part: Part) -> Option<&Section> {
        self.sections.iter().find(|section| section.part == part)
    }
}

/// Leaves out the content of the object that has begun last, and its end.
fn skip(walk: &mut Walk<'_>) {
    walk.skip_content();
    walk.next();
}

impl Finder<'_, '_> {
    fn report(&self, message: String, node: NodeId) -> Result<()> {
        let mut event = Event::new(TABLE_STRUCTURE, Severity::Warning, message);
        if let Some(node) = self.cx.tree.get(node) {
            event = event.at(node.location);
        }
        Ok(self.cx.services.ctx.report(event)?)
    }

    /// Adds the columns of an `fo:table-column`.
    fn column(&mut self, object: Object, id: NodeId) -> Result<()> {
        let table = object.style.table.clone();
        let anchors = anchors(self.cx.tree, id);
        self.grid.anchors.extend(anchors);
        let first = table.column_number.max(1) as usize - 1;
        let span = table.number_columns_spanned.max(1);
        let asked = table.number_columns_repeated.max(1) as usize * span as usize;
        let count = asked.min(MOST_COLUMNS.saturating_sub(first).max(1));
        if count < asked {
            let message =
                format!("{asked} columns are too many; a table can have {MOST_COLUMNS} of them");
            self.report(message, id)?;
        }
        let columns = &mut self.grid.columns;
        if columns.len() < first + count {
            columns.resize(first + count, Column::default());
        }
        let columns = &mut columns[first..first + count];
        self.declared = self.declared.max(first + count);
        if span > 1 {
            // It is there for `from-table-column()`. Its width is ignored (7.28.4), and each
            // of its columns can have an object of its own as well.
            for column in columns.iter_mut().filter(|column| column.object.is_none()) {
                (column.object, column.is_spanned) = (Some(object.clone()), true);
            }
            return Ok(());
        }
        let is_double = columns
            .iter()
            .any(|column| column.object.is_some() && !column.is_spanned);
        columns.fill(Column {
            width: table.column_width,
            object: Some(object),
            is_spanned: false,
            is_extra: false,
        });
        if is_double {
            let message = format!(
                "column {} is declared twice; the last one counts",
                first + 1
            );
            self.report(message, id)?;
        }
        Ok(())
    }

    fn section(&mut self, part: Part, object: Object) {
        // A second header or footer is not allowed. Its rows stay where they are.
        let is_known = self.drafts.iter().any(|draft| draft.part == part);
        self.drafts.push(Draft {
            part: if is_known { Part::Body } else { part },
            object: Some(object),
            rows: Vec::new(),
            cells: Vec::new(),
            free: Vec::new(),
        });
        (self.is_open, self.goes_on) = (true, false);
    }

    /// The section that is open. Rows directly in a table have one of their own.
    fn draft(&mut self) -> &mut Draft {
        if !self.is_open || self.drafts.is_empty() {
            self.drafts.push(Draft {
                part: Part::Body,
                object: None,
                rows: Vec::new(),
                cells: Vec::new(),
                free: Vec::new(),
            });
            self.is_open = true;
        }
        let last = self.drafts.len() - 1;
        &mut self.drafts[last]
    }

    fn cell(
        &mut self,
        object: Object,
        node: &FoNode,
        in_row: bool,
        origin: Option<Origin>,
    ) -> Result<()> {
        let table = object.style.table.clone();
        let goes_on = in_row || self.goes_on && !table.starts_row;
        self.goes_on = !in_row && !table.ends_row;
        let id = object.node;
        let draft = self.draft();
        if !goes_on || draft.rows.is_empty() {
            draft.rows.push(None);
        }
        let row = draft.rows.len() - 1;
        let wanted = table.column_number.max(1) as usize - 1;
        let mut columns = table.number_columns_spanned.max(1) as usize;
        let rows = table.number_rows_spanned.max(1) as usize;
        let free = &mut draft.free;
        // The first place from there on that is wide enough
        let mut start = wanted;
        while let Some(taken) = free
            .iter()
            .take(start + columns)
            .skip(start)
            .rposition(|free| *free > row)
        {
            start += taken + 1;
        }
        let asked = columns;
        if let Some(count) = self.known.filter(|&count| start + columns > count) {
            columns = count.saturating_sub(start);
            let message = format!(
                "a cell that is retrieved reaches into column {}, but the table has {count} \
                 columns",
                start + asked
            );
            self.report(message, id)?;
            if columns == 0 {
                return Ok(());
            }
        }
        // Only cells that have a column of their own can make the table wider than that.
        if columns > 1 && start + columns > MOST_COLUMNS {
            columns = MOST_COLUMNS.saturating_sub(start).max(1);
        }
        let draft = self.draft();
        let free = &mut draft.free;
        let end = start + columns;
        if free.len() < end {
            free.resize(end, 0);
        }
        free[start..end].fill(row + rows);
        draft.cells.push(Cell {
            object,
            rows: row..row + rows,
            columns: start..end,
            origin,
        });
        if columns < asked && self.known.is_none() {
            let message = format!(
                "a cell spans {asked} columns, but {columns} are left; a table can have \
                 {MOST_COLUMNS} of them"
            );
            self.report(message, id)?;
        }
        if start != wanted {
            let message = format!(
                "a cell for column {} would overlap another one and is moved to column {}",
                wanted + 1,
                start + 1
            );
            let mut event = Event::new(TABLE_STRUCTURE, Severity::Warning, message);
            event = event.at(node.location);
            self.cx.services.ctx.report(event)?;
        }
        if self.declared > 0 && end > self.declared && !self.has_extra {
            self.has_extra = true;
            let message = format!(
                "a cell reaches into column {end}, but the table has {} columns; the others \
                 get room for it",
                self.declared
            );
            self.report(message, id)?;
        }
        Ok(())
    }

    fn finish(mut self) -> Result<Grid> {
        self.drafts.sort_by_key(|draft| draft.part);
        let mut grid = std::mem::take(&mut self.grid);
        let mut columns = self.declared;
        for draft in std::mem::take(&mut self.drafts) {
            let first = grid.rows.len();
            let count = draft.rows.len();
            for cell in draft.cells {
                let mut rows = cell.rows;
                if rows.end > count {
                    let message = format!(
                        "a cell spans {} rows, but {} are left in its part of the table",
                        rows.len(),
                        count - rows.start
                    );
                    self.report(message, cell.object.node)?;
                    rows.end = count;
                }
                columns = columns.max(cell.columns.end);
                grid.cells.push(Cell {
                    rows: rows.start + first..rows.end + first,
                    ..cell
                });
            }
            let section = grid.sections.len();
            let rows = draft.rows.into_iter().map(|object| Row {
                object,
                section,
                cells: Vec::new(),
            });
            grid.rows.extend(rows);
            grid.sections.push(Section {
                part: draft.part,
                object: draft.object,
                rows: first..first + count,
            });
        }
        // The cells of each row by column
        let mut open: BTreeMap<usize, usize> = BTreeMap::new();
        let mut next = 0;
        for (number, row) in grid.rows.iter_mut().enumerate() {
            open.retain(|_, cell| grid.cells[*cell].rows.end > number);
            while let Some(cell) = grid.cells.get(next).filter(|c| c.rows.start == number) {
                open.insert(cell.columns.start, next);
                next += 1;
            }
            row.cells = open.values().copied().collect();
        }
        let is_extra = self.declared > 0;
        grid.columns.resize(
            columns,
            Column {
                is_extra,
                ..Column::default()
            },
        );
        Ok(grid)
    }
}
