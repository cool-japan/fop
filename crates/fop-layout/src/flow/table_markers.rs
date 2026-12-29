//! Which markers table headers and footers retrieve (6.13.7)
//!
//! A table has one area on every page, or in every column, that it is on: a fragment. What
//! markers it has is known when its rows are there, and only then are the header and the
//! footer of the fragment laid out.

use super::frame::FrameId;
use super::reference::{Marked, Markers};
use super::tree::{Visit, Walk};
use crate::Services;
use fop_core::tree::{RetrieveBoundaryWithinTable, RetrievePositionWithinTable};
use fop_core::{FoNodeData, FoTree, NodeId, Result};
use std::collections::HashMap;
use std::sync::Arc;

/// An `fo:retrieve-table-marker`
#[derive(Clone, Debug)]
pub struct TableRetriever {
    /// The object
    pub node: NodeId,
    class: Box<str>,
    position: RetrievePositionWithinTable,
    boundary: RetrieveBoundaryWithinTable,
}

/// The markers of a class that count where a header or footer needs one before the pages are
/// known
#[derive(Clone, Copy, Debug)]
struct Extremes {
    first: NodeId,
    last: NodeId,
    /// The one with the most rows, and of equal ones with the most text
    highest: (Weight, NodeId),
    /// The one with the most text
    longest: (Weight, NodeId),
}

type Weight = [usize; 3];

/// The objects in a table that retrieve markers from its rows, and what they can retrieve
#[derive(Clone, Debug)]
pub struct TableRetrievers {
    /// All of them, in document order
    pub all: Arc<[TableRetriever]>,
    /// Whether some of them retrieve whole rows
    pub by_rows: bool,
    markers: HashMap<Box<str>, Extremes>,
}

/// Which markers are taken before the pages are known
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Guess {
    /// Those with the most rows
    Highest,
    /// Those with the most text
    Longest,
    /// For the header (0) where the table begins and the footer (1) where it ends: the first
    /// marker for what retrieves a first one, the last marker for what retrieves a last one,
    /// and for the others the longest
    Outermost(usize),
}

fn is_marker_source(data: &FoNodeData) -> bool {
    matches!(
        data,
        FoNodeData::TableBody | FoNodeData::TableRow | FoNodeData::TableCell
    )
}

impl TableRetrievers {
    /// Looks for them in a table. `walk` is over its content. `None` if there are none.
    ///
    /// # Errors
    ///
    /// If the job has to stop
    pub fn find(walk: &Walk<'_>, services: Services<'_>) -> Result<Option<Self>> {
        let mut all = Vec::new();
        let mut by_rows = false;
        // Whether the place is in the header or footer, and how many tables and cells there
        // are around it in that
        let mut in_part = false;
        let (mut tables, mut cells) = (0_usize, 0_usize);
        let mut steps = walk.again();
        while let Some(step) = steps.next() {
            services.ctx.checkpoint()?;
            let (id, node) = match step {
                Visit::Enter(id, node) => (id, node),
                Visit::Leave(_, node) => {
                    match &node.data {
                        FoNodeData::TableHeader | FoNodeData::TableFooter if tables == 0 => {
                            in_part = false;
                        }
                        FoNodeData::Table => tables -= 1,
                        FoNodeData::TableCell if in_part => cells -= 1,
                        _ => {}
                    }
                    continue;
                }
            };
            match &node.data {
                FoNodeData::TableHeader | FoNodeData::TableFooter if tables == 0 => {
                    in_part = true;
                }
                // Those of another table retrieve from that.
                FoNodeData::TableHeader | FoNodeData::TableFooter | FoNodeData::Marker { .. } => {
                    steps.skip_content();
                }
                data if !in_part && is_marker_source(data) => steps.skip_content(),
                FoNodeData::Table => tables += 1,
                FoNodeData::TableCell => cells += 1,
                FoNodeData::RetrieveTableMarker {
                    retrieve_class_name,
                    retrieve_position,
                    retrieve_boundary,
                } => {
                    by_rows |= cells == 0;
                    all.push(TableRetriever {
                        node: id,
                        class: retrieve_class_name.trim().into(),
                        position: *retrieve_position,
                        boundary: *retrieve_boundary,
                    });
                }
                _ => {}
            }
        }
        if all.is_empty() {
            return Ok(None);
        }
        let mut found = Self {
            markers: HashMap::new(),
            all: all.into(),
            by_rows,
        };
        found.find_markers(walk.again(), services)?;
        Ok(Some(found))
    }

    /// Looks for the markers in the rows that are no header or footer.
    fn find_markers(&mut self, mut walk: Walk<'_>, services: Services<'_>) -> Result<()> {
        let tree = walk.tree();
        let mut inside = 0_usize;
        while let Some(step) = walk.next() {
            services.ctx.checkpoint()?;
            match step {
                Visit::Enter(id, node) => match &node.data {
                    FoNodeData::TableHeader | FoNodeData::TableFooter if inside == 0 => {
                        walk.skip_content();
                    }
                    FoNodeData::Marker { marker_class_name } => {
                        let class = marker_class_name.trim();
                        if inside > 0 && self.all.iter().any(|one| *one.class == *class) {
                            self.add(class, id, weight(tree, id));
                        }
                        walk.skip_content();
                    }
                    data => inside += usize::from(is_marker_source(data)),
                },
                Visit::Leave(_, node) => inside -= usize::from(is_marker_source(&node.data)),
            }
        }
        Ok(())
    }

    fn add(&mut self, class: &str, marker: NodeId, weight: Weight) {
        let [rows, text, blocks] = weight;
        let by_text = [text, blocks, rows];
        let known = self.markers.entry(class.into()).or_insert(Extremes {
            first: marker,
            last: marker,
            highest: (weight, marker),
            longest: (by_text, marker),
        });
        known.last = marker;
        if weight > known.highest.0 {
            known.highest = (weight, marker);
        }
        if by_text > known.longest.0 {
            known.longest = (by_text, marker);
        }
    }

    /// The markers that are retrieved by a guess, added to `known`
    #[must_use]
    pub fn guess(&self, guess: Guess, known: &HashMap<NodeId, NodeId>) -> HashMap<NodeId, NodeId> {
        use RetrievePositionWithinTable as Position;
        let markers = self.all.iter().filter_map(|one| {
            let markers = self.markers.get(&one.class)?;
            let is_first = matches!(
                one.position,
                Position::FirstStarting | Position::FirstIncludingCarryover
            );
            let marker = match guess {
                Guess::Highest => markers.highest.1,
                Guess::Outermost(0) if is_first => markers.first,
                Guess::Outermost(1) if !is_first => markers.last,
                Guess::Longest | Guess::Outermost(_) => markers.longest.1,
            };
            Some((one.node, marker))
        });
        known
            .iter()
            .map(|(&retriever, &marker)| (retriever, marker))
            .chain(markers)
            .collect()
    }
}

/// How many rows a marker has, how much text, and how many blocks
fn weight(tree: &FoTree, marker: NodeId) -> Weight {
    let [mut rows, mut text, mut blocks] = [0; 3];
    for step in Walk::inside(tree, marker) {
        let Visit::Enter(_, node) = step else {
            continue;
        };
        match &node.data {
            FoNodeData::TableRow => rows += 1,
            FoNodeData::Block => blocks += 1,
            FoNodeData::Text(content) => {
                let words = content.split_ascii_whitespace();
                text += words.map(|word| word.chars().count() + 1).sum::<usize>();
            }
            FoNodeData::ExternalGraphic { .. }
            | FoNodeData::InstreamForeignObject { .. }
            | FoNodeData::InlineContainer
            | FoNodeData::BlockContainer => blocks += 1,
            _ => {}
        }
    }
    [rows, text, blocks]
}

/// The last markers of a class in some fragments of a table
#[derive(Clone, Copy, Debug, Default)]
struct Latest {
    any: Option<NodeId>,
    /// Of those whose parents begin there
    started: Option<NodeId>,
    /// Of those whose parents end there
    ended: Option<NodeId>,
}

impl Latest {
    /// Adds the markers of a fragment that follows.
    fn add(&mut self, markers: impl DoubleEndedIterator<Item = Marked>) {
        for marker in markers {
            let node = Some(marker.node);
            self.any = node;
            if marker.starts {
                self.started = node;
            }
            if marker.ends {
                self.ended = node;
            }
        }
    }
}

type ByClass<'d> = HashMap<&'d str, Latest>;

/// The fragments of a table before the present one
#[derive(Debug, Default)]
struct Earlier<'d> {
    /// All of them
    table: ByClass<'d>,
    /// The page of the last one, and those that are on that page
    page: (u32, ByClass<'d>),
}

/// A table that is being painted
#[derive(Debug)]
struct Scope<'d> {
    table: FrameId,
    /// Whether it is in a header or footer that has been on a page before
    is_copy: bool,
    /// Whether its own header or footer is painted, whose markers do not count
    is_suspended: bool,
    here: Markers<'d>,
}

/// The tables whose headers or footers retrieve markers
#[derive(Debug, Default)]
pub struct TableScopes<'d> {
    /// Those that are being painted, the innermost one last
    open: Vec<Scope<'d>>,
    /// Those that go on
    earlier: HashMap<FrameId, Earlier<'d>>,
}

impl<'d> TableScopes<'d> {
    /// Begins a fragment of a table.
    pub fn begin(&mut self, table: FrameId, goes_on: bool, is_copy: bool) {
        if !goes_on {
            self.earlier.remove(&table);
        }
        self.open.push(Scope {
            table,
            is_copy,
            is_suspended: false,
            here: Markers::default(),
        });
    }

    /// Notes that the parent of a marker is on the page, and whether it begins or ends there.
    pub fn add(&mut self, tree: &'d FoTree, marker: NodeId, ends: [bool; 2], is_copy: bool) {
        for scope in &mut self.open {
            if !scope.is_suspended && scope.is_copy == is_copy {
                scope.here.add(tree, marker, ends);
            }
        }
    }

    /// Whether what follows is the header or footer of the innermost table
    pub fn suspend(&mut self, is_suspended: bool) {
        if let Some(scope) = self.open.last_mut() {
            scope.is_suspended = is_suspended;
        }
    }

    /// What the header and the footer of the innermost table retrieve on this page, when its
    /// rows are there
    #[must_use]
    pub fn retrieved(&self, all: &[TableRetriever], page: u32) -> HashMap<NodeId, NodeId> {
        let Some(scope) = self.open.last() else {
            return HashMap::new();
        };
        let earlier = self.earlier.get(&scope.table);
        let found = all.iter().filter_map(|one| {
            let earlier = earlier.and_then(|earlier| {
                let areas = match one.boundary {
                    RetrieveBoundaryWithinTable::Table => &earlier.table,
                    RetrieveBoundaryWithinTable::Page if earlier.page.0 == page => &earlier.page.1,
                    RetrieveBoundaryWithinTable::Page
                    | RetrieveBoundaryWithinTable::TableFragment => return None,
                };
                areas.get(&*one.class).copied()
            });
            let marker = scope.retrieve(one, earlier.unwrap_or_default())?;
            Some((one.node, marker))
        });
        found.collect()
    }

    /// Ends the fragment of the innermost table, which goes on in another one or not.
    pub fn end(&mut self, goes_on: bool, page: u32) {
        let Some(scope) = self.open.pop() else {
            return;
        };
        if !goes_on {
            self.earlier.remove(&scope.table);
            return;
        }
        let earlier = self.earlier.entry(scope.table).or_default();
        if earlier.page.0 != page {
            earlier.page = (page, HashMap::new());
        }
        for (class, markers) in scope.here.all() {
            for areas in [&mut earlier.table, &mut earlier.page.1] {
                areas.entry(class).or_default().add(markers.clone());
            }
        }
    }

    /// Forgets the tables of a page sequence.
    pub fn clear(&mut self) {
        self.earlier.clear();
        self.open.clear();
    }
}

impl Scope<'_> {
    /// The marker for a retriever. `earlier` is what there is in the fragments before.
    fn retrieve(&self, one: &TableRetriever, earlier: Latest) -> Option<NodeId> {
        let markers = || self.here.of_class(&one.class);
        let node = |marker: Marked| marker.node;
        let starts = |marker: &Marked| marker.starts;
        let last = || markers().next_back().map(node).or(earlier.any);
        match one.position {
            RetrievePositionWithinTable::FirstStarting => {
                let first = markers().find(starts).or_else(|| markers().next());
                first.map(node).or(earlier.any)
            }
            RetrievePositionWithinTable::FirstIncludingCarryover => {
                markers().next().map(node).or(earlier.any)
            }
            // One that has started before is better than one that only goes on here.
            RetrievePositionWithinTable::LastStarting => {
                let here = markers().rfind(starts).map(node);
                here.or(earlier.started).or_else(last)
            }
            RetrievePositionWithinTable::LastEnding => {
                let here = markers().rfind(|marker| marker.ends).map(node);
                here.or(earlier.ended).or_else(last)
            }
        }
    }
}
