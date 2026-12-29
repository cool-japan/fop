//! Table headers and footers that retrieve markers
//!
//! What they retrieve is known when the rows of a page have been painted. Then they are laid
//! out for that page, in the room that they have had when the breaks were chosen. That is
//! the room for the markers with the most rows or the most text, and at the ends of the table
//! for those that are the first or the last in it.

use super::{BlockItem, FlowSource, Surroundings};
use crate::area::LinkTarget;
use crate::flow::block::table::Table;
use crate::flow::block::Measure;
use crate::flow::element::List;
use crate::flow::frame::Repeat;
use crate::flow::table_markers::{Guess, TableRetriever, TableRetrievers};
use crate::flow::tree::Walk;
use crate::flow::{LayoutContext, Mpt};
use fop_core::{NodeId, Result};
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

type Markers = HashMap<NodeId, NodeId>;

/// What is around a table: the markers that are retrieved there, the link, and the areas
pub(super) type Around = (Arc<Markers>, Option<LinkTarget>, Surroundings);

/// Where a table is: the widths of the area around it, its own width, and how far floats
/// push it
pub(super) type At = (Measure, Mpt, Mpt);

/// A header or footer that is made for every page
#[derive(Clone, Debug)]
pub struct Changing {
    retrievers: TableRetrievers,
    table: Arc<Table>,
    side: usize,
    /// The room for which the cells of the table have been measured
    measured: Measure,
    around: Around,
    at: At,
    /// How high it is at most where the table is broken
    pub room_at_break: Mpt,
}

/// A table with the header and the footer of one page
#[derive(Clone, Debug)]
pub struct OnePage {
    /// The rows of the table that is laid out which are in this one
    pub rows: Range<usize>,
    /// The table
    pub table: Arc<Table>,
}

impl Changing {
    pub(super) fn new(
        retrievers: &TableRetrievers,
        table: &Arc<Table>,
        side: usize,
        measured: Measure,
        around: &Around,
    ) -> Self {
        Self {
            retrievers: retrievers.clone(),
            table: Arc::clone(table),
            side,
            measured,
            around: around.clone(),
            at: (measured, 0, 0),
            room_at_break: 0,
        }
    }

    /// What it retrieves, together with the other end of the table
    #[must_use]
    pub fn retrievers(&self) -> &[TableRetriever] {
        &self.retrievers.all
    }

    /// The table for a page with these rows, if whole rows are retrieved. Otherwise it is the
    /// same on every page. The markers are those of [`Self::retrievers`].
    ///
    /// # Errors
    ///
    /// If the job has to stop
    pub fn one_page(
        &self,
        rows: Range<usize>,
        markers: &Markers,
        cx: &mut LayoutContext<'_>,
    ) -> Result<Option<OnePage>> {
        if !self.retrievers.by_rows {
            return Ok(None);
        }
        let markers = self.with_others(markers);
        let mut cx = cx.with_markers(&markers);
        let walk = Walk::inside(cx.tree, self.table.object().0);
        let (table, rows) = self.table.on_page(walk, rows, &mut cx)?;
        let table = Arc::new(table);
        Ok(Some(OnePage { rows, table }))
    }

    /// The markers around the table as well
    fn with_others(&self, markers: &Markers) -> Markers {
        let mut all = Markers::clone(&self.around.0);
        all.extend(markers);
        all
    }

    /// Its rows with some markers. They fill `room`, if it is given and they are not higher.
    ///
    /// # Errors
    ///
    /// If the content cannot be laid out or the job has to stop
    pub fn content(
        &self,
        page: Option<&OnePage>,
        room: Option<Mpt>,
        markers: &Markers,
        cx: &mut LayoutContext<'_>,
    ) -> Result<List<BlockItem>> {
        let table = page.map_or(&self.table, |page| &page.table);
        let Some(section) = table.end_section(self.side) else {
            return Ok(List::new());
        };
        let markers = self.with_others(markers);
        let mut cx = cx.with_markers(&markers);
        let mut rows = |more: Mpt| {
            let walk = Walk::inside(cx.tree, table.object().0);
            let around = (self.around.1.clone(), self.around.2);
            let measured = (self.measured, HashMap::new());
            let part = (table, &section);
            FlowSource::section_rows(part, walk, measured, self.at, around, more, &mut cx)
        };
        let (_, _, list) = rows(0)?;
        let more = room.map_or(0, |room| room - height(&list));
        if more <= 0 {
            return Ok(list);
        }
        let (_, _, list) = rows(more)?;
        Ok(list)
    }

    fn guess(&self, guess: Guess) -> Markers {
        self.retrievers.guess(guess, &HashMap::new())
    }

    /// Its height with markers that are not those of a certain page
    fn height(&self, markers: &Markers, cx: &mut LayoutContext<'_>) -> Result<Mpt> {
        let page = self.one_page(self.table.beside(self.side), markers, cx)?;
        let list = self.content(page.as_ref(), None, markers, cx)?;
        Ok(height(&list))
    }
}

/// How high the rows of a header or footer are
#[must_use]
pub fn height(list: &List<BlockItem>) -> Mpt {
    if list.is_empty() {
        0
    } else {
        list.extent(0, list.len()).opt
    }
}

impl Repeat {
    /// Sets how high it is where the table begins or ends, and where it is broken. What is in
    /// it is what the [highest](Guess::Highest) markers have.
    pub(super) fn change(
        &mut self,
        mut changing: Changing,
        at: At,
        cx: &mut LayoutContext<'_>,
    ) -> Result<()> {
        changing.at = at;
        let highest = changing.guess(Guess::Highest);
        let mut known = vec![(highest, self.len)];
        for guess in [Guess::Longest, Guess::Outermost(changing.side)] {
            let markers = changing.guess(guess);
            let len = known.iter().find(|(known, _)| *known == markers);
            let len = match len {
                Some((_, len)) => *len,
                None => changing.height(&markers, cx)?,
            };
            known.push((markers, len));
        }
        if let [(_, highest), (_, longest), (_, outermost)] = known[..] {
            changing.room_at_break = highest.max(longest);
            self.len = outermost;
        }
        self.changes = Some(Arc::new(changing));
        Ok(())
    }
}
