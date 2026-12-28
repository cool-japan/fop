//! Borders of tables in the collapsing models
//!
//! Between two cells there is one line, whose middle is on the grid. Which of the borders
//! that meet there is painted follows from CSS 2.1, 17.6.2.1, and in the model
//! `collapse-with-precedence` first from the precedence of the borders (7.28.1).
//!
//! What meets at the edge of a page is another thing than what meets at the same place
//! without a break: a border is there if the object has its edge there, or if it is
//! retained at breaks.

use super::grid::{Grid, Object};
use crate::flow::Mpt;
use fop_core::style::{BorderPrecedence, BorderSide, BorderStyle, Conditionality};
use fop_types::{Color, Length};
use std::ops::Range;

/// A line on the grid
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Line {
    pub width: Mpt,
    pub style: BorderStyle,
    pub color: Color,
}

impl Line {
    /// What is above its middle, or on the start-side. The rest is on the other side.
    pub const fn half(self) -> [Mpt; 2] {
        [self.width / 2, self.width - self.width / 2]
    }
}

/// A line and the columns, or rows, along which it goes
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Segment {
    pub along: Range<usize>,
    pub line: Line,
}

/// A row beside a line. Whether it is broken there
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Beside {
    pub row: usize,
    pub is_broken: bool,
}

impl Beside {
    pub const fn whole(row: usize) -> Self {
        Self {
            row,
            is_broken: false,
        }
    }
}

/// Which side of an object
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Before,
    After,
    Start,
    End,
}

/// The borders that meet at one place, and the one that wins
struct Meeting {
    by_precedence: bool,
    best: Option<(Rank, Line)>,
}

/// Precedence, width, style and object. Greater ones win, and of equal ones the first.
type Rank = (Option<i64>, Mpt, u8, u8);

/// Which object wins if all else is equal
const CELL: u8 = 4;
const ROW: u8 = 3;
const SECTION: u8 = 2;
const COLUMN: u8 = 1;
const TABLE: u8 = 0;

const fn style_rank(style: BorderStyle) -> u8 {
    match style {
        BorderStyle::None | BorderStyle::Hidden => 0,
        BorderStyle::Inset => 1,
        BorderStyle::Groove => 2,
        BorderStyle::Outset => 3,
        BorderStyle::Ridge => 4,
        BorderStyle::Dotted => 5,
        BorderStyle::Dashed => 6,
        BorderStyle::Solid => 7,
        BorderStyle::Double => 8,
    }
}

impl Meeting {
    /// Adds a border of an object. If the object is broken there, it counts only if it is
    /// retained.
    fn add(&mut self, object: Option<&Object>, side: Side, kind: u8, is_broken: bool) {
        let Some(object) = object else {
            return;
        };
        let sides = &object.style.border.sides;
        let border: &BorderSide = match side {
            Side::Before => &sides.before,
            Side::After => &sides.after,
            Side::Start => &sides.start,
            Side::End => &sides.end,
        };
        if is_broken && border.width.conditionality == Conditionality::Discard {
            return;
        }
        let precedence = self.by_precedence.then(|| match border.precedence {
            BorderPrecedence::Force => i64::MAX,
            BorderPrecedence::Value(value) => i64::from(value),
        });
        if border.style == BorderStyle::None {
            return;
        }
        let width = border.width.length.resolve(Length::ZERO).to_mpt().max(0);
        // A hidden border wins over all others of the same precedence.
        let is_hidden = border.style == BorderStyle::Hidden;
        let ranked = if is_hidden { Mpt::MAX } else { width };
        let rank = (precedence, ranked, style_rank(border.style), kind);
        let line = Line {
            width: if is_hidden { 0 } else { width },
            style: border.style,
            color: border.color,
        };
        if self.best.as_ref().is_none_or(|(best, _)| rank > *best) {
            self.best = Some((rank, line));
        }
    }

    fn line(self) -> Option<Line> {
        let line = self.best.map(|(_, line)| line);
        line.filter(|line| line.width > 0)
    }
}

/// The collapsed borders of a table
#[derive(Clone, Copy, Debug)]
pub(super) struct Borders<'g> {
    pub grid: &'g Grid,
    pub table: &'g Object,
    pub by_precedence: bool,
}

impl Borders<'_> {
    const fn meeting(&self) -> Meeting {
        Meeting {
            by_precedence: self.by_precedence,
            best: None,
        }
    }

    /// Where the cells of these rows begin and end, and all columns if one has a border
    fn places(&self, rows: [Option<usize>; 2]) -> Vec<usize> {
        let grid = self.grid;
        let count = grid.columns.len();
        let mut places = vec![0, count];
        for row in rows
            .into_iter()
            .flatten()
            .filter_map(|row| grid.rows.get(row))
        {
            for &cell in &row.cells {
                let columns = &grid.cells[cell].columns;
                places.extend([columns.start, columns.end]);
            }
        }
        let has_border = |object: &Object| {
            let sides = &object.style.border.sides;
            let sides = [sides.before, sides.after, sides.start, sides.end];
            sides.iter().any(|side| side.style != BorderStyle::None)
        };
        let mut objects = grid
            .columns
            .iter()
            .filter_map(|column| column.object.as_ref());
        if objects.any(has_border) {
            places.extend(0..count);
        }
        places.sort_unstable();
        places.dedup();
        places
    }

    /// The lines between two rows that follow each other on a page. `None` is the edge of
    /// the table on this page, which is its real edge if `is_end` is set.
    pub fn horizontal(
        &self,
        above: Option<Beside>,
        below: Option<Beside>,
        is_end: bool,
    ) -> Vec<Segment> {
        let grid = self.grid;
        let places = self.places([above.map(|a| a.row), below.map(|b| b.row)]);
        let mut segments: Vec<Segment> = Vec::new();
        let is_edge = above.is_none() || below.is_none();
        for columns in places.windows(2) {
            let &[from, to] = columns else { continue };
            let cell = |beside: Option<Beside>| {
                let cell = grid.cell_at(beside?.row, from)?;
                Some((cell, &grid.cells[cell]))
            };
            let cells = [cell(above), cell(below)];
            if let [Some((a, _)), Some((b, _))] = cells {
                // Nothing is between the rows of one cell.
                if a == b {
                    continue;
                }
            }
            let mut meeting = self.meeting();
            // The nearer objects first, and what is above before what is below
            let beside = [(above, Side::After), (below, Side::Before)];
            for ((beside, side), cell) in beside.into_iter().zip(cells) {
                let (Some(beside), Some((_, cell))) = (beside, cell) else {
                    continue;
                };
                let edge = match side {
                    Side::After => cell.rows.end == beside.row + 1,
                    _ => cell.rows.start == beside.row,
                };
                let is_broken = beside.is_broken || !edge;
                meeting.add(Some(&cell.object), side, CELL, is_broken);
            }
            for (beside, side) in beside {
                let Some(beside) = beside else { continue };
                let object = grid.rows[beside.row].object.as_ref();
                meeting.add(object, side, ROW, beside.is_broken);
            }
            for (at, (beside, side)) in beside.into_iter().enumerate() {
                let Some(beside) = beside else { continue };
                let section = grid.rows[beside.row].section;
                let other = [below, above][at];
                if other.is_some_and(|other| grid.rows[other.row].section == section) {
                    continue;
                }
                let section = &grid.sections[section];
                let edge = match side {
                    Side::After => section.rows.end == beside.row + 1,
                    _ => section.rows.start == beside.row,
                };
                let is_broken = beside.is_broken || !edge;
                meeting.add(section.object.as_ref(), side, SECTION, is_broken);
            }
            if is_edge {
                let side = if above.is_none() {
                    Side::Before
                } else {
                    Side::After
                };
                let column = grid.columns.get(from);
                let column = column.and_then(|column| column.object.as_ref());
                meeting.add(column, side, COLUMN, !is_end);
                meeting.add(Some(self.table), side, TABLE, !is_end);
            }
            if let Some(line) = meeting.line() {
                add(&mut segments, from..to, line);
            }
        }
        segments
    }

    /// The lines on both sides of the cells in a row, each at the column before which it is
    pub fn vertical(&self, row: usize) -> Vec<(usize, Line)> {
        let grid = self.grid;
        let count = grid.columns.len();
        let mut lines = Vec::new();
        for place in self.places([Some(row), None]) {
            let before = place.checked_sub(1);
            let cell = |column: Option<usize>| {
                let cell = grid.cell_at(row, column?)?;
                Some((cell, &grid.cells[cell].object))
            };
            let after = (place < count).then_some(place);
            let cells = [cell(before), cell(after)];
            if let [Some((a, _)), Some((b, _))] = cells {
                if a == b {
                    continue;
                }
            }
            let mut meeting = self.meeting();
            let sides = [Side::End, Side::Start];
            for (side, cell) in sides.into_iter().zip(cells) {
                meeting.add(cell.map(|(_, cell)| cell), side, CELL, false);
            }
            let is_edge = before.is_none() || after.is_none();
            let side = if before.is_none() {
                Side::Start
            } else {
                Side::End
            };
            let place = &grid.rows[row];
            if is_edge {
                meeting.add(place.object.as_ref(), side, ROW, false);
                let section = grid.sections[place.section].object.as_ref();
                meeting.add(section, side, SECTION, false);
            }
            for (side, column) in sides.into_iter().zip([before, after]) {
                let column = column.and_then(|column| grid.columns.get(column));
                let object = column.and_then(|column| column.object.as_ref());
                meeting.add(object, side, COLUMN, false);
            }
            if is_edge {
                meeting.add(Some(self.table), side, TABLE, false);
            }
            if let Some(line) = meeting.line() {
                lines.push((before.map_or(0, |before| before + 1), line));
            }
        }
        lines
    }

    /// What each cell has of the lines around it: at its before-, after-, start- and
    /// end-edge if nothing is broken
    pub fn insets(&self) -> Vec<[Mpt; 4]> {
        let grid = self.grid;
        let mut insets = vec![[0; 4]; grid.cells.len()];
        let count = grid.rows.len();
        for row in 0..=count {
            let above = row.checked_sub(1).map(Beside::whole);
            let below = (row < count).then(|| Beside::whole(row));
            if count == 0 {
                break;
            }
            for Segment { along, line } in self.horizontal(above, below, true) {
                let [half_above, half_below] = line.half();
                let sides = [(above, 1, half_above), (below, 0, half_below)];
                for (beside, side, half) in sides {
                    let Some(beside) = beside else { continue };
                    for cell in cells_in(grid, beside.row, &along) {
                        insets[cell][side] = insets[cell][side].max(half);
                    }
                }
            }
            if row == count {
                break;
            }
            for (column, line) in self.vertical(row) {
                let [before, after] = line.half();
                let last = column.checked_sub(1);
                if let Some(cell) = last.and_then(|last| grid.cell_at(row, last)) {
                    insets[cell][3] = insets[cell][3].max(before);
                }
                if let Some(cell) = grid.cell_at(row, column) {
                    insets[cell][2] = insets[cell][2].max(after);
                }
            }
        }
        insets
    }

    /// The most that a cell of a row lacks for the half of these lines that is in it: the
    /// upper half (`at` 0) or the lower one (1). `insets` is what the cells have for the
    /// lines beside their neighbours in the document.
    fn missing(
        &self,
        segments: &[Segment],
        at: usize,
        Beside { row, is_broken }: Beside,
        insets: &[[Mpt; 4]],
    ) -> Mpt {
        let grid = self.grid;
        let of = |Segment { along, line }: &Segment| {
            let half = line.half()[at];
            let missing = cells_in(grid, row, along).map(|number| {
                let cell = &grid.cells[number];
                // Above the line is the after-edge of a cell.
                let sides = &cell.object.style.border.sides;
                let (is_edge, side, inset) = if at == 0 {
                    (cell.rows.end == row + 1, sides.after, 1)
                } else {
                    (cell.rows.start == row, sides.before, 0)
                };
                let is_retained = side.width.conditionality == Conditionality::Retain;
                if is_edge && !is_broken || is_retained {
                    half - insets[number][inset]
                } else {
                    half
                }
            });
            missing.fold(0, Mpt::max)
        };
        segments.iter().map(of).fold(0, Mpt::max)
    }

    /// The room for the lines at the before-edge (0) or the after-edge (1) of the table: for
    /// the outer half at the end of the table, and the most that is needed where a page
    /// begins or ends in it, for the outer half and for what the cells have no room for.
    /// `rows` are those that can be next to a break. `insets` is as in [`Self::gaps`].
    pub fn room(
        &self,
        side: usize,
        rows: Range<usize>,
        retained: bool,
        insets: &[[Mpt; 4]],
    ) -> (Mpt, [Mpt; 2]) {
        let needed = |row: usize, is_broken: bool, is_end: bool| {
            let beside = Beside { row, is_broken };
            let lines = if side == 0 {
                self.horizontal(None, Some(beside), is_end)
            } else {
                self.horizontal(Some(beside), None, is_end)
            };
            let halves = lines.iter().map(|segment| segment.line.half()[side]);
            let inside = self.missing(&lines, 1 - side, beside, insets);
            [halves.max().unwrap_or(0), inside]
        };
        let count = self.grid.rows.len();
        if count == 0 {
            return (0, [0; 2]);
        }
        let outermost = if side == 0 { 0 } else { count - 1 };
        let mut at_breaks = [0; 2];
        for row in rows {
            // A row that is broken has a line there only if something is retained.
            for is_broken in [false, true].into_iter().take(1 + usize::from(retained)) {
                let needed = needed(row, is_broken, false);
                at_breaks = [0, 1].map(|part| at_breaks[part].max(needed[part]));
            }
        }
        (needed(outermost, false, true)[0], at_breaks)
    }

    /// The room that is missing where a page ends between the row `beside`, the last one of
    /// the header (`side` 0) or the first one of the footer (1), and each of `rows`: for the
    /// upper half of the line, and for the lower one. `insets` is what the cells have for
    /// the lines beside their neighbours in the document.
    pub fn gaps(
        &self,
        side: usize,
        beside: usize,
        rows: Range<usize>,
        insets: &[[Mpt; 4]],
    ) -> [Mpt; 2] {
        let mut gaps = [0; 2];
        for (row, is_broken) in rows.flat_map(|row| [(row, false), (row, true)]) {
            let row = Beside { row, is_broken };
            let around = if side == 0 {
                [Beside::whole(beside), row]
            } else {
                [row, Beside::whole(beside)]
            };
            let lines = self.horizontal(Some(around[0]), Some(around[1]), false);
            gaps = [0, 1].map(|at| gaps[at].max(self.missing(&lines, at, around[at], insets)));
        }
        gaps
    }

    /// Whether some border is there at a break inside of a row as well
    pub fn has_retained(&self) -> bool {
        let is_retained = |object: &Object| {
            let sides = &object.style.border.sides;
            let retain = |side: &BorderSide| {
                side.style != BorderStyle::None
                    && side.width.conditionality == Conditionality::Retain
            };
            retain(&sides.before) || retain(&sides.after)
        };
        let grid = self.grid;
        let rows = grid.rows.iter().filter_map(|row| row.object.as_ref());
        let sections = grid.sections.iter().filter_map(|s| s.object.as_ref());
        let cells = grid.cells.iter().map(|cell| &cell.object);
        let columns = grid.columns.iter().filter_map(|c| c.object.as_ref());
        let mut all = rows.chain(sections).chain(cells).chain(columns);
        is_retained(self.table) || all.any(is_retained)
    }
}

/// The cells of a row that are in some of these columns
fn cells_in<'g>(
    grid: &'g Grid,
    row: usize,
    columns: &Range<usize>,
) -> impl Iterator<Item = usize> + 'g {
    let cells = &grid.rows[row].cells;
    let start = cells.partition_point(|&cell| grid.cells[cell].columns.end <= columns.start);
    let end = columns.end;
    let cells = cells[start..].iter().copied();
    cells.take_while(move |&cell| grid.cells[cell].columns.start < end)
}

/// Adds a segment, or makes the last one longer.
fn add(segments: &mut Vec<Segment>, along: Range<usize>, line: Line) {
    if let Some(last) = segments.last_mut() {
        if last.along.end == along.start && last.line == line {
            last.along.end = along.end;
            return;
        }
    }
    segments.push(Segment { along, line });
}
