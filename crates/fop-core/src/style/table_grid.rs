//! The position of table cells that do not name their column

/// The rows of one `fo:table-body`, `fo:table-header` or `fo:table-footer`
#[derive(Debug, Default)]
pub(super) struct TableGrid {
    /// For each column, how many rows a cell occupies, counting the current one
    occupied: Vec<u32>,
    /// The column after the previous cell of the row, counted from zero
    next: usize,
    /// Whether the next cell begins a row
    row_ended: bool,
}

impl TableGrid {
    /// Begins the row of an `fo:table-row`.
    pub(super) fn start_row(&mut self) {
        for rows in &mut self.occupied {
            *rows = rows.saturating_sub(1);
        }
        self.next = 0;
        self.row_ended = false;
    }

    /// Where a cell goes that has no `column-number`: into the first column
    /// after the previous cell that no cell from a row above extends into.
    ///
    /// XSL-FO 1.1 section 7.28.8 takes only the previous cell of the row into
    /// account. Every formatter also leaves out the columns that are taken, as
    /// the table model of CSS does, because the cells would overlap otherwise.
    pub(super) fn implied_column(&self, starts_row: bool) -> u32 {
        let starts_row = starts_row || self.row_ended;
        let next = if starts_row { 0 } else { self.next };
        // Cells that end with the current row are not in the way of the next.
        let rows_above = u32::from(starts_row);
        let taken = self.occupied.iter().skip(next);
        let skipped = taken.take_while(|rows| **rows > rows_above).count();
        u32::try_from(next + skipped + 1).unwrap_or(u32::MAX)
    }

    /// Places a cell. `starts_row` and `ends_row` are for cells without a row.
    pub(super) fn place(
        &mut self,
        column: u32,
        columns: u32,
        rows: u32,
        starts_row: bool,
        ends_row: bool,
    ) {
        if self.row_ended || starts_row {
            self.start_row();
        }
        let start = column.saturating_sub(1) as usize;
        self.next = start + columns as usize;
        if self.occupied.len() < self.next {
            self.occupied.resize(self.next, 0);
        }
        self.occupied[start..self.next].fill(rows);
        self.row_ended = ends_row;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(grid: &mut TableGrid, columns: u32, rows: u32) -> u32 {
        let column = grid.implied_column(false);
        grid.place(column, columns, rows, false, false);
        column
    }

    #[test]
    fn cells_go_around_cells_from_rows_above() {
        let mut grid = TableGrid::default();
        grid.start_row();
        assert_eq!(place(&mut grid, 1, 1), 1);
        assert_eq!(place(&mut grid, 2, 3), 2);
        assert_eq!(place(&mut grid, 1, 1), 4);
        for _ in 0..2 {
            grid.start_row();
            assert_eq!(place(&mut grid, 1, 1), 1);
            assert_eq!(place(&mut grid, 1, 1), 4);
        }
        grid.start_row();
        assert_eq!(place(&mut grid, 1, 1), 1);
        assert_eq!(place(&mut grid, 1, 1), 2);
    }

    #[test]
    fn rows_can_be_marked_on_the_cells() {
        let mut grid = TableGrid::default();
        grid.place(1, 1, 2, true, false);
        grid.place(2, 1, 1, false, true);
        assert_eq!(grid.implied_column(false), 2);
        grid.place(2, 1, 1, false, true);
        assert_eq!(grid.implied_column(false), 1);
    }
}
