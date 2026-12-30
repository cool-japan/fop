//! The areas of tables on a page: backgrounds, cells and collapsed borders
//!
//! The backgrounds lie on each other in the order table, column, section, row, cell (CSS
//! 2.1, 17.5.1). Collapsed borders come after all of them, when it is known which rows are
//! on the page.

use super::border::{Beside, Line};
use super::grid::Part;
use super::rows::TableRows;
use super::{Settled, Table};
use crate::area::{close, open, Decoration, PageNode, PageNodeKind};
use crate::flow::axes::{LogicalPoint, LogicalRect, LogicalSize};
use crate::flow::block::side_by_side::{PartRows, Placed, SideBySide};
use crate::flow::frame::Frame;
use crate::flow::inline::place::Reference;
use crate::flow::Mpt;
use fop_core::style::{BorderSide, BorderStyle, LengthConditional, Sides};
use fop_core::{ComputedStyle, NodeId};
use fop_types::Length;
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

/// A row that is on the page
#[derive(Clone, Copy, Debug)]
struct Row {
    number: usize,
    top: Mpt,
    bottom: Mpt,
    /// Whether it goes on from the page before, and on the next one
    broken: [bool; 2],
}

/// The rows of a table that are on a page
#[derive(Debug, Default)]
pub(in crate::flow) struct OnPage {
    rows: Vec<Row>,
    /// The table, and where it and its columns begin
    table: Option<TableRows>,
}

/// The node for an object whose borders are not painted with it. Its size is set by `rect`.
fn background(node: NodeId, style: &Arc<ComputedStyle>, rect: [i32; 4]) -> PageNode {
    let decoration = Decoration {
        style: Arc::clone(style),
        open: [true; 4],
        goes_on: false,
    };
    PageNode::new(Some(node), rect, PageNodeKind::Block(decoration))
}

fn rect(reference: &Reference, inline: &Range<Mpt>, block: &Range<Mpt>) -> [i32; 4] {
    reference.rect(LogicalRect {
        at: LogicalPoint {
            i: inline.start,
            b: block.start,
        },
        size: LogicalSize {
            i: (inline.end - inline.start).max(0),
            b: (block.end - block.start).max(0),
        },
    })
}

/// What a side of some rows meets on their page
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::flow) enum Meets {
    /// The same as in the document
    Same,
    /// The end of the page
    Break,
    /// The other rows, or for these the header or footer that is repeated at a break
    Repeated,
}

/// Paints a part of a group of rows
pub(in crate::flow) struct Rows<'a> {
    pub reference: &'a Reference,
    /// Where the part begins in the reference-area
    pub at: Mpt,
    group: &'a SideBySide,
    rows: &'a TableRows,
    part: PartRows,
    /// How much further the first row begins above, and the last one ends below: the room
    /// for lines at a break, which the rows fill up to the middle of the line
    more: [Mpt; 2],
}

impl<'a> Rows<'a> {
    /// `None` if the group is not from a table
    pub fn new(
        group: &'a SideBySide,
        (from, to): (u32, u32),
        reference: &'a Reference,
        at: Mpt,
    ) -> Option<Self> {
        Some(Self {
            reference,
            at,
            group,
            rows: group.table.as_ref()?,
            part: group.part_rows(from, to),
            more: [0; 2],
        })
    }

    /// Fills the room that there is at a break above and below the rows.
    pub fn beside(mut self, meets: [Meets; 2]) -> Self {
        let table = self.table();
        let Settled { gaps, inner, .. } = table.settled();
        let first = self.rows.first + self.part.first as usize;
        let last = first + self.part.tops.len().saturating_sub(2);
        let is_footer = usize::from(table.is_in(Part::Footer, first));
        let is_body = usize::from(!table.is_in(Part::Header, last));
        let more = |side: usize, repeated: Mpt| match meets[side] {
            Meets::Same => 0,
            Meets::Break => inner[side],
            Meets::Repeated => repeated,
        };
        self.more = [more(0, gaps[is_footer][1]), more(1, gaps[is_body][0])];
        self
    }

    fn table(&self) -> &'a Table {
        &self.rows.table
    }

    /// Every row with its number in the table and its place
    fn places(&self) -> impl Iterator<Item = Row> + '_ {
        let tops = self.part.tops.windows(2).enumerate();
        let last = self.part.tops.len().saturating_sub(2);
        tops.filter_map(move |(at, tops)| {
            let &[top, bottom] = tops else { return None };
            Some(Row {
                number: self.rows.first + self.part.first as usize + at,
                top: self.at + top - if at == 0 { self.more[0] } else { 0 },
                bottom: self.at + bottom + if at == last { self.more[1] } else { 0 },
                broken: [
                    self.part.broken[0] && at == 0,
                    self.part.broken[1] && at == last,
                ],
            })
        })
    }

    fn width(&self, columns: &Range<usize>) -> Range<Mpt> {
        let offsets = &self.rows.offsets;
        self.rows.start + offsets[columns.start]..self.rows.start + offsets[columns.end]
    }

    /// How much further the rows reach above and below
    pub fn more(&self) -> [Mpt; 2] {
        self.more
    }

    /// Adds the backgrounds behind the cells, and remembers the rows. Tells whether the
    /// last node is a row in which the cells are to be.
    pub fn backgrounds(&self, nodes: &mut Vec<PageNode>, on_page: &mut OnPage) -> Option<usize> {
        let table = self.table();
        let grid = &table.grid;
        let all = self.width(&(0..grid.columns.len()));
        let is_whole = table.separation == [0; 2];
        let mut last = None;
        let mut count = 0;
        for row in self.places() {
            count += 1;
            on_page.rows.push(row);
            let block = row.top..row.bottom;
            if is_whole && !table.has_whole_sections() {
                for (column, object) in table.painted_columns() {
                    let inline = self.width(&(column..column + 1));
                    let rect = rect(self.reference, &inline, &block);
                    nodes.push(background(object.node, &object.style, rect).at(nodes.len()));
                }
                let section = &grid.sections[grid.rows[row.number].section];
                if let Some(object) = &section.object {
                    if super::has_background(&object.style) {
                        let rect = rect(self.reference, &all, &block);
                        nodes.push(background(object.node, &object.style, rect).at(nodes.len()));
                    }
                }
            }
            if let Some(object) = &grid.rows[row.number].object {
                let rect = rect(self.reference, &all, &block);
                let style = if is_whole {
                    &object.style
                } else {
                    // Only the cells have it then.
                    ComputedStyle::initial()
                };
                last = Some(open(nodes, background(object.node, style, rect)));
            }
        }
        if on_page.table.is_none() {
            on_page.table = Some(self.rows.clone());
        }
        last.filter(|_| count == 1)
    }

    /// The frame of every `fo:table-row` with its place on the page, and whether it goes on
    /// from the page before and on the next one
    pub fn frames(&self) -> impl Iterator<Item = (&'a Frame, [i32; 4], [bool; 2])> + '_ {
        let all = self.width(&(0..self.table().grid.columns.len()));
        self.places().filter_map(move |row| {
            let number = row.number - self.rows.first;
            let frame = self.group.rows().get(number)?.frame.as_ref()?;
            let rect = rect(self.reference, &all, &(row.top..row.bottom));
            Some((&**frame, rect, row.broken))
        })
    }

    /// The cells that have a box in the part
    pub fn cells(&self, from: u32, to: u32) -> Vec<Placed<'a>> {
        self.group.placed(from, to)
    }

    /// Begins the box of a cell. What is added until it is closed is in it.
    pub fn open_cell(&self, nodes: &mut Vec<PageNode>, placed: &Placed<'_>) -> usize {
        let table = self.table();
        let number = self.rows.first_cell + placed.number;
        let cell = &table.grid.cells[number];
        let frame = &placed.cell.frame;
        let start = placed.cell.at.i;
        let inline = start + frame.inline.start..start + frame.inline.end;
        let [mut top, mut bottom] = placed.edges;
        if top == 0 {
            top -= self.more[0];
        }
        if Some(&bottom) == self.part.tops.last() {
            bottom += self.more[1];
        }
        let [top, bottom] = [top, bottom].map(|edge| self.at + edge);
        let rect = rect(self.reference, &inline, &(top..bottom));
        if table.is_hidden(number) {
            let style = ComputedStyle::initial();
            return open(nodes, background(cell.object.node, style, rect));
        }
        if table.separation != [0; 2] {
            let row = &table.grid.rows[cell.rows.start];
            let section = table.grid.sections[row.section].object.as_ref();
            let columns = table.grid.columns[cell.columns.clone()].iter();
            let column = columns.take(1).filter_map(|column| column.object.as_ref());
            let behind = column.chain(section).chain(&row.object);
            for object in behind.filter(|object| super::has_background(&object.style)) {
                nodes.push(background(object.node, &object.style, rect).at(nodes.len()));
            }
        }
        let mut node = background(cell.object.node, &cell.object.style, rect);
        if table.insets.is_none() {
            let sides = &cell.object.style.border.sides;
            let is_retained = |side: &BorderSide| {
                side.width.conditionality == fop_core::style::Conditionality::Retain
            };
            if let PageNodeKind::Block(decoration) = &mut node.kind {
                let mode = cell.object.style.language.writing_mode;
                decoration.open = Sides {
                    before: placed.broken[0] && !is_retained(&sides.before),
                    after: placed.broken[1] && !is_retained(&sides.after),
                    start: false,
                    end: false,
                }
                .physical(mode);
            }
        }
        open(nodes, node)
    }
}

impl PageNode {
    /// The same area as the one with the number `at`, without descendants
    fn at(mut self, at: usize) -> Self {
        self.end = u32::try_from(at + 1).unwrap_or(u32::MAX);
        self
    }
}

/// Lines of one table with the same style have one style of their own.
#[derive(Default)]
struct Styles(Vec<(Line, bool, Arc<ComputedStyle>)>);

impl Styles {
    /// The style of a box that is filled by a line
    fn get(&mut self, line: Line, is_vertical: bool) -> Arc<ComputedStyle> {
        let known = self.0.iter().find(|(known, vertical, _)| {
            // A solid line has the same style in both directions and any width.
            line.style == BorderStyle::Solid
                && (known.style, known.color) == (line.style, line.color)
                || (*known, *vertical) == (line, is_vertical)
        });
        if let Some((_, _, style)) = known {
            return Arc::clone(style);
        }
        let mut style = ComputedStyle::clone(ComputedStyle::initial());
        if line.style == BorderStyle::Solid {
            Arc::make_mut(&mut style.background).color = line.color;
        } else {
            let side = BorderSide {
                style: line.style,
                width: LengthConditional {
                    length: Length::from_mpt(line.width).into(),
                    ..LengthConditional::default()
                },
                color: line.color,
                ..BorderSide::default()
            };
            let sides = &mut Arc::make_mut(&mut style.border).sides;
            if is_vertical {
                sides.start = side;
            } else {
                sides.before = side;
            }
        }
        let style = Arc::new(style);
        self.0.push((line, is_vertical, Arc::clone(&style)));
        style
    }
}

impl OnPage {
    /// Adds the rows of a header or footer, which has been painted by itself.
    pub fn extend(&mut self, other: Self) {
        self.rows.extend(other.rows);
        if self.table.is_none() {
            self.table = other.table;
        }
    }

    /// The numbers of the first and of the last row
    pub(in crate::flow) fn range(&self) -> Range<usize> {
        let numbers = || self.rows.iter().map(|row| row.number);
        let end = numbers().max().map_or(0, |last| last + 1);
        numbers().min().unwrap_or(0)..end
    }

    /// The same rows in a table that has only the rows `rows` of that which they are in
    /// between header and footer
    pub(in crate::flow) fn in_table(mut self, table: &Arc<Table>, rows: &Range<usize>) -> Self {
        if let Some(before) = &mut self.table {
            for row in &mut self.rows {
                row.number = table.number_on_page(&before.table, rows, row.number);
            }
            before.table = Arc::clone(table);
        }
        self
    }

    /// Adds the collapsed borders of the table. `goes_on` tells whether it began on an
    /// earlier page, and whether it ends on a later one.
    pub fn lines(&self, nodes: &mut Vec<PageNode>, reference: &Reference, goes_on: [bool; 2]) {
        let Some(TableRows {
            table,
            start,
            offsets,
            ..
        }) = &self.table
        else {
            return;
        };
        if table.insets.is_none() {
            return;
        }
        let borders = table.borders();
        let rows = &self.rows;
        // In the order of the places, those between columns before those between rows
        let mut lines: Vec<(Line, Range<Mpt>, Range<Mpt>, bool)> = Vec::new();
        let mut before: BTreeMap<usize, Line> = BTreeMap::new();
        // Vertical lines that can go on in the next row, and where they begin
        let mut verticals: BTreeMap<usize, (Line, Range<Mpt>)> = BTreeMap::new();
        let mut horizontals = Vec::new();
        for number in 0..=rows.len() {
            let above = number.checked_sub(1).and_then(|above| rows.get(above));
            let below = rows.get(number);
            let Some(at) = below.map(|row| row.top).or(above.map(|row| row.bottom)) else {
                break;
            };
            let after = below.map(|row| borders.vertical(row.number));
            let after: BTreeMap<usize, Line> = after.into_iter().flatten().collect();

            let beside = |row: Option<&Row>, side: usize| {
                let row = row?;
                Some(Beside {
                    row: row.number,
                    is_broken: row.broken[side],
                })
            };
            let is_end = match (above, below) {
                (None, _) => !goes_on[0],
                (_, None) => !goes_on[1],
                _ => false,
            };
            let segments = borders.horizontal(beside(above, 1), beside(below, 0), is_end);
            // Every line covers the whole corner at its ends. Which of them is seen there
            // follows from the order in which they are painted.
            let along = |place: usize| {
                let lines = before.get(&place).into_iter().chain(after.get(&place));
                widest(lines.copied())
            };
            let across: BTreeMap<usize, [Mpt; 2]> = {
                let mut across = BTreeMap::new();
                for segment in &segments {
                    for place in segment.along.start..=segment.along.end {
                        let most = across.entry(place).or_insert([0; 2]);
                        let half = segment.line.half();
                        *most = [most[0].max(half[0]), most[1].max(half[1])];
                    }
                }
                across
            };
            let across = |place: usize| across.get(&place).copied().unwrap_or_default();
            for segment in segments {
                let (from, to) = (segment.along.start, segment.along.end);
                let left = start + offsets[from] - along(from)[0];
                let right = start + offsets[to] + along(to)[1];
                let [half_above, half_below] = segment.line.half();
                let block = at - half_above..at + half_below;
                horizontals.push((segment.line, left..right, block, false));
            }

            let mut ended = std::mem::take(&mut verticals);
            if let Some(row) = below {
                for (&place, &line) in &after {
                    let goes_on = ended
                        .get(&place)
                        .is_some_and(|(known, block)| *known == line && block.end == row.top);
                    let known = if goes_on { ended.remove(&place) } else { None };
                    let top = known.map_or(row.top - across(place)[0], |(_, block)| block.start);
                    verticals.insert(place, (line, top..row.bottom));
                }
            }
            for (place, (line, block)) in ended {
                let middle = start + offsets[place];
                let [half_before, half_after] = line.half();
                let block = block.start..block.end + across(place)[1];
                lines.push((line, middle - half_before..middle + half_after, block, true));
            }
            before = after;
        }
        lines.append(&mut horizontals);
        // The wider line is on top where two of them meet.
        lines.sort_by_key(|(line, ..)| line.width);
        let mut styles = Styles::default();
        for (line, inline, block, is_vertical) in lines {
            let decoration = Decoration {
                style: styles.get(line, is_vertical),
                open: [false; 4],
                goes_on: false,
            };
            let kind = PageNodeKind::Block(decoration);
            let rect = rect(reference, &inline, &block);
            open(nodes, PageNode::new(Some(table.object.node), rect, kind));
        }
    }
}

/// The widest halves of some lines
fn widest(lines: impl Iterator<Item = Line>) -> [Mpt; 2] {
    let halves = lines.map(Line::half);
    halves.fold([0; 2], |most, half| {
        [most[0].max(half[0]), most[1].max(half[1])]
    })
}

/// Ends the node with the number `at`, if there is one.
pub(in crate::flow) fn close_row(nodes: &mut [PageNode], at: Option<usize>) {
    if let Some(at) = at {
        close(nodes, at);
    }
}

/// The style for the area of a table whose borders collapse, or of a section, which never
/// has borders of its own. The background of a section is left out if it is painted with the
/// rows.
pub(in crate::flow) fn borderless(
    style: &Arc<ComputedStyle>,
    has_background: bool,
) -> Arc<ComputedStyle> {
    let mut style = ComputedStyle::clone(style);
    style.border = Arc::clone(&ComputedStyle::initial().border);
    if !has_background {
        style.background = Arc::clone(&ComputedStyle::initial().background);
    }
    Arc::new(style)
}
