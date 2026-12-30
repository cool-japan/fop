//! Ids, page number citations and markers
//!
//! The builder records what is bound to a place on a page: where the first and the last
//! area of every object with an id is, and which markers the page has. A line that cites a
//! page that is not known yet is kept until it is, and placed again then. Lines are never
//! broken again, so everything is known after one pass.

use super::block::viewport::Placed;
use super::block::Anchor;
use super::frame::FrameId;
use super::inline::items::{Paragraph, Slot};
use super::inline::place::Reference;
use super::inline::slot::Numbers;
use super::page::master::Region;
use super::table_markers::{TableRetriever, TableScopes};
use super::tree::FrameIds;
use super::{keeps_all, Mpt};
use crate::area::{PageNode, PagePoint};
use crate::events::UNRESOLVED_REFERENCE;
use crate::flow::axes::LogicalPoint;
use crate::Services;
use fop_context::{Context, Event, Severity};
use fop_core::style::PageCitationStrategy;
use fop_core::tree::{RetrieveBoundary, RetrievePosition};
use fop_core::{ComputedStyle, FoNodeData, FoTree, NodeId, Result};
use fop_types::{Length, Location, Resource};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

/// The text for the page of an object that is not there
const UNKNOWN: &str = "??";

/// Which page of an object is cited
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Cited {
    /// The page with its first area
    First,
    /// The page with its last area; for a page sequence its last page
    Last,
    /// The same without blank pages at the end of a page sequence
    LastFilled,
}

impl Cited {
    /// What a slot with a style asks for; `None` for `fo:page-number`
    fn of(slot: Slot, style: &ComputedStyle) -> Option<(NodeId, Self)> {
        match slot {
            Slot::PageNumber => None,
            Slot::Citation(node) => Some((node, Self::First)),
            Slot::CitationLast(node) => Some((
                node,
                match style.page.citation_strategy {
                    PageCitationStrategy::All => Self::Last,
                    // A blank page has no normal areas either.
                    PageCitationStrategy::Normal | PageCitationStrategy::NonBlank => {
                        Self::LastFilled
                    }
                },
            )),
        }
    }
}

/// The page of an object
#[derive(Clone, Debug)]
struct Place<T> {
    page: T,
    /// The number of the page sequence, from 1
    sequence: u32,
}

/// Where an object with an id is
#[derive(Clone, Debug, Default)]
struct IdPlace {
    first: Option<Place<PagePoint>>,
    last: Option<Place<Arc<str>>>,
    last_filled: Option<Place<Arc<str>>>,
}

/// The lines that wait for a page
#[derive(Debug)]
struct Waiting {
    /// The first citation
    citation: NodeId,
    lines: Vec<u32>,
}

/// A line whose page is finished, but not all numbers in it
#[derive(Clone, Debug)]
pub struct LateLine {
    /// The paragraph
    pub paragraph: Arc<Paragraph>,
    /// The number of the line in it
    pub line: u32,
    /// Where the content of the block and the line begin
    pub at: LogicalPoint,
    /// The height that the page has given to it
    pub height: Mpt,
    /// The column that it is in
    pub reference: Reference,
}

/// A [`LateLine`] with its page
#[derive(Debug)]
struct Late {
    line: LateLine,
    /// The index and the number of the page
    page: (u32, Arc<str>),
    /// For how many pages it waits
    missing: usize,
}

/// A marker that no later page has replaced
#[derive(Clone, Copy, Debug)]
struct Carried {
    marker: NodeId,
    sequence: u32,
}

/// The ids and markers of a document as far as its pages are finished
#[derive(Debug)]
pub struct References<'d> {
    tree: &'d FoTree,
    ids: HashMap<Arc<str>, IdPlace>,
    /// The last pages of objects that are on several pages, because their static content
    /// is. They are known when the document ends.
    repeated: HashMap<Arc<str>, Arc<str>>,
    waiting: HashMap<(Arc<str>, Cited), Waiting>,
    late: HashMap<u32, Late>,
    /// The lines for which everything is known
    ready: Vec<u32>,
    /// The number for the next late line
    next: u32,
    /// The last marker of every class
    carried: HashMap<&'d str, Carried>,
    /// The headers and footers that have been on a page, of tables that go on
    rows: HashSet<(FrameId, usize)>,
    /// The number of the present page sequence, from 1
    sequence: u32,
    /// Whether there are no more pages
    is_complete: bool,
    page: Page<'d>,
    /// The width and height of the present page
    sheet: [Mpt; 2],
    /// The tables whose headers or footers retrieve markers
    tables: TableScopes<'d>,
    /// The numbers of the frames in these headers and footers, which are made for every page
    frames: FrameIds,
}

/// What is known of the page that is being made
#[derive(Debug, Default)]
struct Page<'d> {
    index: u32,
    label: Arc<str>,
    /// Whether static content is laid out
    is_repeated: bool,
    /// Whether the rows of a header or footer are there that have been on a page before
    is_copy: bool,
    /// Whether these rows are not the same as before, so that some of their ids can be here
    /// for the first time
    is_changed: bool,
    transform: Option<[f32; 6]>,
    /// The containers whose place is on the page itself, with the corner that they have
    /// without a position
    fixed: Vec<(Arc<Placed>, [Mpt; 2])>,
    /// The ids that are here for the first time
    ids: Vec<(Arc<str>, PagePoint)>,
    /// The lines that wait
    late: Vec<u32>,
    markers: Markers<'d>,
    /// How many of its areas are counted against the limit, and how many there are in the
    /// present list, with those before the part that is made
    counted: usize,
    listed: usize,
}

/// An `fo:retrieve-marker`
#[derive(Clone, Copy, Debug)]
pub struct Retriever<'d> {
    /// The object
    pub node: NodeId,
    /// `retrieve-class-name`
    pub class: &'d str,
    /// `retrieve-position`
    pub position: RetrievePosition,
    /// `retrieve-boundary`
    pub boundary: RetrieveBoundary,
}

impl<'d> References<'d> {
    /// Nothing is known of the document yet.
    #[must_use]
    pub fn new(tree: &'d FoTree) -> Self {
        Self {
            tree,
            ids: HashMap::new(),
            repeated: HashMap::new(),
            waiting: HashMap::new(),
            late: HashMap::new(),
            ready: Vec::new(),
            next: 0,
            carried: HashMap::new(),
            rows: HashSet::new(),
            sequence: 0,
            is_complete: false,
            page: Page::default(),
            sheet: [0; 2],
            tables: TableScopes::default(),
            frames: FrameIds::apart(),
        }
    }

    /// The document
    #[must_use]
    pub fn tree(&self) -> &'d FoTree {
        self.tree
    }

    /// Goes on to the next page sequence.
    pub fn begin_sequence(&mut self) {
        self.sequence += 1;
        // The numbers of the frames begin again.
        self.rows.clear();
        self.tables.clear();
    }

    /// The place of the first area of the object with an id, if its page is finished
    #[must_use]
    pub fn point(&self, id: &str) -> Option<&PagePoint> {
        Some(&self.ids.get(id)?.first.as_ref()?.page)
    }

    /// The id that a citation refers to
    fn target(&self, citation: NodeId) -> &'d str {
        target(self.tree, citation)
    }

    /// The text for a citation; `None` if it is not known yet. With `closed_only`, pages of
    /// the present page sequence count as unknown even if they are finished.
    #[must_use]
    pub fn number(&self, slot: Slot, style: &ComputedStyle, closed_only: bool) -> Option<Arc<str>> {
        let (citation, cited) = Cited::of(slot, style)?;
        let id = self.target(citation);
        if self.tree.id_registry().lookup_id(id).is_none() {
            return Some(UNKNOWN.into());
        }
        let is_known = |sequence: u32| !closed_only || sequence < self.sequence;
        let label = self.ids.get(id).and_then(|place| {
            let last = match cited {
                Cited::First => {
                    let first = place.first.as_ref()?;
                    return is_known(first.sequence).then(|| Arc::clone(&first.page.label));
                }
                Cited::Last => place.last.as_ref()?,
                Cited::LastFilled => place.last_filled.as_ref()?,
            };
            is_known(last.sequence).then(|| Arc::clone(&last.page))
        });
        label.or_else(|| self.is_complete.then(|| UNKNOWN.into()))
    }

    /// Tells the lines that wait for a page that it is known.
    fn resolve(&mut self, id: &Arc<str>, cited: Cited) {
        let Some(waiting) = self.waiting.remove(&(Arc::clone(id), cited)) else {
            return;
        };
        for number in waiting.lines {
            let Some(late) = self.late.get_mut(&number) else {
                continue;
            };
            late.missing = late.missing.saturating_sub(1);
            if late.missing == 0 {
                self.ready.push(number);
            }
        }
    }

    /// Notes the first area of an object. Only the first call for an id counts; it tells
    /// whether this was it.
    fn place(&mut self, id: &Arc<str>, point: PagePoint) -> bool {
        let place = self.ids.entry(Arc::clone(id)).or_default();
        if place.first.is_some() {
            return false;
        }
        place.first = Some(Place {
            page: point,
            sequence: self.sequence,
        });
        self.resolve(id, Cited::First);
        true
    }

    /// Notes the page with the last area of an object, and the one without blank pages.
    fn settle(&mut self, id: &Arc<str>, [last, filled]: [&Arc<str>; 2]) {
        let sequence = self.sequence;
        let of = |label: &Arc<str>| {
            Some(Place {
                page: Arc::clone(label),
                sequence,
            })
        };
        let place = self.ids.entry(Arc::clone(id)).or_default();
        (place.last, place.last_filled) = (of(last), of(filled));
        self.resolve(id, Cited::Last);
        self.resolve(id, Cited::LastFilled);
    }

    /// Notes the last pages of a page sequence, or of another object around pages.
    pub fn end_pages(&mut self, node: NodeId, last: &Arc<str>, filled: &Arc<str>) {
        if let Some(id) = self.id_of(node) {
            self.settle(&id, [last, filled]);
        }
    }

    fn id_of(&self, node: NodeId) -> Option<Arc<str>> {
        let id = self.tree.get(node)?.id.as_deref()?;
        // Every id is kept once.
        let known = self.ids.get_key_value(id);
        Some(known.map_or_else(|| id.into(), |(known, _)| Arc::clone(known)))
    }

    /// Keeps a line of this page until its `missing` numbers are known. The result is the
    /// number of its place.
    pub fn wait(&mut self, line: LateLine, missing: &[(Slot, Arc<ComputedStyle>)]) -> u32 {
        let number = self.next;
        self.next = self.next.saturating_add(1);
        let mut keys: Vec<(&str, Cited, NodeId)> = missing
            .iter()
            .filter_map(|(slot, style)| {
                let (citation, cited) = Cited::of(*slot, style)?;
                Some((self.target(citation), cited, citation))
            })
            .collect();
        keys.sort_unstable();
        keys.dedup_by_key(|(id, cited, _)| (*id, *cited));
        let late = Late {
            line,
            page: (self.page.index, Arc::clone(&self.page.label)),
            missing: keys.len(),
        };
        self.late.insert(number, late);
        for (id, cited, citation) in keys {
            let waiting = self.waiting.entry((id.into(), cited));
            let waiting = waiting.or_insert_with(|| Waiting {
                citation,
                lines: Vec::new(),
            });
            waiting.lines.push(number);
        }
        self.page.late.push(number);
        number
    }

    /// Places the lines for which everything has become known since the last call, and hands
    /// them to `take` with the index of their page and their number.
    ///
    /// # Errors
    ///
    /// If a line cannot be placed, and those of `take`
    pub fn deliver(
        &mut self,
        services: Services<'_>,
        mut take: impl FnMut(u32, u32, Vec<PageNode>) -> Result<()>,
    ) -> Result<()> {
        let mut ready = std::mem::take(&mut self.ready);
        ready.sort_unstable();
        for number in ready {
            services.ctx.checkpoint()?;
            let Some(Late { line, page, .. }) = self.late.remove(&number) else {
                continue;
            };
            let numbers = Numbers {
                page: Some(&page.1),
                references: Some(self),
                closed_only: false,
            };
            let nodes = line.place(services, numbers)?;
            services.ctx.charge(Resource::Areas, nodes.len() as u64)?;
            take(page.0, number, nodes)?;
        }
        Ok(())
    }

    /// Ends the document: the lines that still wait cite objects that are on no page.
    /// Reports them, and links and bookmarks to such objects.
    ///
    /// # Errors
    ///
    /// If one of the events stops the job
    pub fn complete(&mut self, services: Services<'_>) -> Result<()> {
        for (id, label) in std::mem::take(&mut self.repeated) {
            self.settle(&id, [&label; 2]);
        }
        self.is_complete = true;
        let mut waiting: Vec<_> = std::mem::take(&mut self.waiting).into_iter().collect();
        waiting.sort_unstable_by_key(|((_, cited), waiting)| (waiting.citation, *cited));
        for ((id, _), waiting) in waiting {
            let location = self.tree.get(waiting.citation).map(|node| node.location);
            unresolved(services.ctx, self.tree, location, &id)?;
        }
        self.ready = self.late.keys().copied().collect();
        for (location, id) in internal_destinations(self.tree) {
            services.ctx.checkpoint()?;
            if self.point(id).is_none() {
                unresolved(services.ctx, self.tree, Some(location), id)?;
            }
        }
        Ok(())
    }

    /// The marker for a retriever on this page (6.13.6)
    fn retrieve(&self, retriever: &Retriever<'_>) -> Option<NodeId> {
        let of_class = || self.page.markers.of_class(retriever.class);
        let starting = |marker: &Marked| marker.starts;
        let first = || of_class().next();
        let last = || of_class().next_back();
        // Any area of the page is better than all before it.
        let here = match retriever.position {
            RetrievePosition::FirstStartingWithinPage => of_class().find(starting).or_else(first),
            RetrievePosition::FirstIncludingCarryover => first(),
            RetrievePosition::LastStartingWithinPage => of_class().rfind(starting).or_else(last),
            RetrievePosition::LastEndingWithinPage => {
                of_class().rfind(|marker| marker.ends).or_else(last)
            }
        };
        let carried = || {
            let carried = self.carried.get(retriever.class)?;
            let is_inside = match retriever.boundary {
                RetrieveBoundary::Page => false,
                RetrieveBoundary::PageSequence => carried.sequence == self.sequence,
                RetrieveBoundary::Document => true,
            };
            is_inside.then_some(carried.marker)
        };
        here.map(|marker| marker.node).or_else(carried)
    }

    /// Begins a page with this index and number.
    pub fn begin_page(&mut self, index: u32, label: Arc<str>) {
        self.page = Page {
            index,
            label,
            ..Page::default()
        };
    }

    /// Ends the page: its last markers are carried on to those after it. The results are
    /// the ids that are there for the first time and the numbers of the lines that wait.
    pub fn end_page(&mut self) -> (Vec<(Arc<str>, PagePoint)>, Vec<u32>) {
        let page = std::mem::take(&mut self.page);
        let sequence = self.sequence;
        for (class, marked) in page.markers.classes {
            if let Some((marker, _)) = marked.last_key_value() {
                let marker = *marker;
                self.carried.insert(class, Carried { marker, sequence });
            }
        }
        (page.ids, page.late)
    }

    /// Goes over to static content, which other pages have as well: the last page of its
    /// objects is known when the document ends, and there are no markers in it. `transform`
    /// leads from the coordinates of the content to those of the page. `None` ends it.
    pub fn repeat(&mut self, content: Option<Option<[f32; 6]>>) {
        self.page.is_repeated = content.is_some();
        self.page.transform = content.flatten();
    }

    /// The content that follows is turned: the matrix leads from its coordinates to those of
    /// the page.
    pub fn turn(&mut self, transform: Option<[f32; 6]>) -> Option<[f32; 6]> {
        std::mem::replace(&mut self.page.transform, transform)
    }

    /// Goes over to content that is turned inside of what is already turned. `matrix` leads
    /// from its coordinates to those around it. The result is for [`Self::turn`], which ends
    /// it.
    pub fn turn_inside(&mut self, matrix: [f32; 6]) -> Option<[f32; 6]> {
        let before = self.page.transform;
        self.page.transform = Some(before.map_or(matrix, |outer| {
            let [a, b, c, d, e, f] = outer;
            let [x, y] = [0, 2].map(|at| {
                let (p, q) = (matrix[at], matrix[at + 1]);
                [a * p + c * q, b * p + d * q]
            });
            let (p, q) = (matrix[4], matrix[5]);
            [x[0], x[1], y[0], y[1], a * p + c * q + e, b * p + d * q + f]
        }));
        before
    }

    /// The width and height of the present page
    #[must_use]
    pub fn sheet(&self) -> [Mpt; 2] {
        self.sheet
    }

    /// Sets the width and height of the present page.
    pub fn set_sheet(&mut self, size: [Mpt; 2]) {
        self.sheet = size;
    }

    /// Notes a container that is to be placed on the page itself. `at` is the corner that
    /// it has without a position.
    pub fn fix(&mut self, placed: Arc<Placed>, at: [Mpt; 2]) {
        let at = at.map(|at| Length::from_mpt(at).millipoints());
        let at = self
            .on_page(at)
            .map(|at| Length::from_millipoints(at).to_mpt());
        self.page.fixed.push((placed, at));
    }

    /// Takes the containers that are to be placed on the page itself.
    pub fn take_fixed(&mut self) -> Vec<(Arc<Placed>, [Mpt; 2])> {
        std::mem::take(&mut self.page.fixed)
    }

    /// A place in the coordinates of the page
    fn on_page(&self, at: [i32; 2]) -> [i32; 2] {
        self.page.transform.map_or(at, |[a, b, c, d, e, f]| {
            let [x, y] = at.map(f64::from);
            let to = |p: f32, q: f32, r: f32| {
                let at = x * f64::from(p) + y * f64::from(q) + f64::from(r);
                Length::from_mpt(at.round() as Mpt).millipoints()
            };
            [to(a, c, e), to(b, d, f)]
        })
    }

    /// The upper left corner of an area as it is seen on the page. In turned content that is
    /// another corner than in the content itself. A reader that follows a link shows the page
    /// from its place on, downwards and to the right: from any other corner of the area it
    /// would show what is beside it.
    fn corner(&self, [x, y, width, height]: [i32; 4]) -> [i32; 2] {
        let [a, b] = self.on_page([x, y]);
        let [c, d] = self.on_page([x.saturating_add(width), y.saturating_add(height)]);
        [a.min(c), b.min(d)]
    }

    /// Notes that a region is on the page.
    pub fn region(&mut self, region: &Region) {
        if let Some(node) = region.node {
            let rect = region.rect.map(|at| Length::from_mpt(at).millipoints());
            self.repeat(Some(None));
            self.begin(node, rect);
            self.end(node);
            self.repeat(None);
        }
    }

    /// What lines on the page can show
    #[must_use]
    pub fn numbers(&self) -> Numbers<'_> {
        Numbers {
            page: Some(&self.page.label),
            references: Some(self),
            closed_only: false,
        }
    }

    /// Notes something that is bound to an area on the page.
    pub fn anchor(&mut self, anchor: Anchor, area: [i32; 4]) {
        match anchor {
            Anchor::Id(node) => self.begin(node, area),
            Anchor::IdEnd(node) => self.end(node),
            Anchor::Marker(node) => self.marker(node, [true, false]),
            Anchor::MarkerEnd(node) => self.marker(node, [false, true]),
            Anchor::MarkerWithin(node) => self.marker(node, [false; 2]),
            Anchor::Placed(_) => {}
        }
    }

    /// Notes what is bound to an object with an area on the page. `broken` tells whether it
    /// goes on from the page before, and on the next one.
    pub fn object(&mut self, anchors: &[Anchor], rect: [i32; 4], broken: [bool; 2]) {
        for &anchor in anchors {
            if broken[usize::from(!anchor.is_start())] {
                self.goes_on(anchor);
            } else {
                self.anchor(anchor, rect);
            }
        }
    }

    /// Goes over to the header (0) or footer (1) of a table, by the frame of the table. Ids
    /// and markers in it count only where it is for the first time; from then on it is a
    /// copy, in which nothing is noted. The result is for [`Self::end_rows`].
    pub fn begin_rows(&mut self, rows: (FrameId, usize)) -> bool {
        let is_copy = self.page.is_copy;
        // Every copy of static content has the same ids.
        let is_known = !self.page.is_repeated && !self.rows.insert(rows);
        self.page.is_copy |= is_known;
        is_copy
    }

    /// Ends a header or footer. `is_copy` tells whether the table around it is itself in a
    /// copy.
    pub fn end_rows(&mut self, is_copy: bool) {
        self.page.is_copy = is_copy;
    }

    /// Begins a part of a table whose header or footer retrieves markers. `goes_on` tells
    /// whether it began on an earlier page or in another column.
    pub fn begin_scope(&mut self, table: FrameId, goes_on: bool) {
        self.tables.begin(table, goes_on, self.page.is_copy);
    }

    /// What the header and footer of the innermost of these tables retrieve, when all of its
    /// rows on this page have been noted
    #[must_use]
    pub fn retrieved_in_table(&self, all: &[TableRetriever]) -> HashMap<NodeId, NodeId> {
        self.tables.retrieved(all, self.page.index)
    }

    /// Ends the part of the innermost of these tables. `goes_on` tells whether there is
    /// another one.
    pub fn end_scope(&mut self, goes_on: bool) {
        self.tables.end(goes_on, self.page.index);
    }

    /// Goes over to the header or footer of the innermost of these tables, which has another
    /// content on every page. The result is for [`Self::end_changed`], which ends it.
    pub fn begin_changed(&mut self) -> bool {
        self.tables.suspend(true);
        std::mem::replace(&mut self.page.is_changed, true)
    }

    /// Ends such a header or footer.
    pub fn end_changed(&mut self, was_changed: bool) {
        self.tables.suspend(false);
        self.page.is_changed = was_changed;
    }

    /// Takes the numbers for frames that are made while a page is painted, until they are
    /// [given back](Self::give_frames).
    pub fn take_frames(&mut self) -> FrameIds {
        std::mem::take(&mut self.frames)
    }

    /// Gives them back.
    pub fn give_frames(&mut self, frames: FrameIds) {
        self.frames = frames;
    }

    /// Notes that a table is complete: its header and footer do not come again.
    pub fn end_table(&mut self, table: FrameId) {
        if !keeps_all() {
            for side in 0..2 {
                self.rows.remove(&(table, side));
            }
        }
    }

    /// How many headers and footers it knows
    #[cfg(test)]
    pub(super) fn kept(&self) -> usize {
        self.rows.len()
    }

    /// Counts the areas of the page that is being made against their limit. `nodes` is how
    /// many there are in the list that a part is [begun](Self::begin_areas) in.
    ///
    /// # Errors
    ///
    /// If there are too many or the job has to stop
    pub fn count_areas(&mut self, nodes: usize, ctx: &Context) -> Result<()> {
        let new = nodes.saturating_sub(self.page.listed);
        self.page.listed += new;
        self.page.counted += new;
        Ok(ctx.charge(Resource::Areas, new as u64)?)
    }

    /// Goes over to a list with so many areas, which are counted when the page ends.
    pub fn begin_areas(&mut self, nodes: usize) {
        self.page.listed = nodes;
    }

    /// Counts the areas of the page that have not been counted, if it has `nodes` of them.
    ///
    /// # Errors
    ///
    /// Those of [`Self::count_areas`]
    pub fn count_others(&self, nodes: usize, ctx: &Context) -> Result<()> {
        let others = nodes.saturating_sub(self.page.counted);
        Ok(ctx.charge(Resource::Areas, others as u64)?)
    }

    /// Notes that an object that has begun on an earlier page goes on here.
    pub fn goes_on(&mut self, anchor: Anchor) {
        if let Some(node) = anchor.marker() {
            self.marker(node, [false; 2]);
        }
    }

    fn marker(&mut self, node: NodeId, ends: [bool; 2]) {
        let is_copy = self.page.is_copy;
        if !self.page.is_repeated && !is_copy {
            self.page.markers.add(self.tree, node, ends);
        }
        self.tables.add(self.tree, node, ends, is_copy);
    }

    /// Notes the first area of an object.
    pub fn begin(&mut self, node: NodeId, area: [i32; 4]) {
        if self.page.is_copy && !self.page.is_changed {
            return;
        }
        let Some(id) = self.id_of(node) else {
            return;
        };
        let [x, y] = self.corner(area);
        let point = PagePoint {
            page: self.page.index,
            label: Arc::clone(&self.page.label),
            at: (x, y),
        };
        if self.place(&id, point.clone()) {
            self.page.ids.push((id, point));
        }
    }

    /// Notes the last area of an object. That of static content that is on several pages
    /// is known when the document ends.
    pub fn end(&mut self, node: NodeId) {
        if self.page.is_copy && !self.page.is_changed {
            return;
        }
        let Some(id) = self.id_of(node) else {
            return;
        };
        let is_known = |place: &IdPlace| place.last.is_some();
        if self.page.is_changed && self.ids.get(&id).is_some_and(is_known) {
            return;
        }
        let label = Arc::clone(&self.page.label);
        if self.page.is_repeated {
            self.repeated.insert(id, label);
        } else {
            self.settle(&id, [&label; 2]);
        }
    }

    /// Notes that all objects of static content are on this page again.
    pub fn end_again(&mut self, nodes: &[NodeId]) {
        let is_known = |id: &Arc<str>| self.repeated.contains_key(id);
        let ids = nodes.iter().filter_map(|node| self.id_of(*node));
        for id in ids.filter(is_known).collect::<Vec<_>>() {
            self.repeated.insert(id, Arc::clone(&self.page.label));
        }
    }

    /// The markers that some objects retrieve on this page
    #[must_use]
    pub fn retrieved(&self, retrievers: &[Retriever<'_>]) -> HashMap<NodeId, NodeId> {
        let found = retrievers.iter().filter_map(|retriever| {
            let marker = self.retrieve(retriever)?;
            Some((retriever.node, marker))
        });
        found.collect()
    }
}

fn target(tree: &FoTree, citation: NodeId) -> &str {
    match tree.get(citation).map(|node| &node.data) {
        Some(
            FoNodeData::PageNumberCitation { ref_id }
            | FoNodeData::PageNumberCitationLast { ref_id },
        ) => ref_id.trim(),
        _ => "",
    }
}

/// Reports a citation of an id that no object has. Its text is `??`.
///
/// # Errors
///
/// If the event stops the job
pub fn check_citation(ctx: &Context, tree: &FoTree, citation: NodeId) -> Result<()> {
    let id = target(tree, citation);
    if tree.id_registry().has_id(id) {
        return Ok(());
    }
    let location = tree.get(citation).map(|node| node.location);
    unresolved(ctx, tree, location, id)
}

/// The places and ids of links and bookmarks that lead to an object of the document, and of
/// `fox:destination`
pub fn internal_destinations(tree: &FoTree) -> impl Iterator<Item = (Location, &str)> {
    let links = tree.iter().filter_map(|(_, node)| {
        let (FoNodeData::BasicLink {
            internal_destination: Some(id),
            external_destination,
        }
        | FoNodeData::Bookmark {
            internal_destination: Some(id),
            external_destination,
            ..
        }) = &node.data
        else {
            return None;
        };
        let external = external_destination.as_deref().unwrap_or_default();
        let is_used = external.trim().is_empty() && !id.trim().is_empty();
        is_used.then(|| (node.location, id.trim()))
    });
    let named = tree.extensions.destinations.iter();
    links.chain(named.map(|destination| (destination.location, destination.id.as_str())))
}

/// Reports a reference to an object that is not in the document or not on a page.
///
/// # Errors
///
/// If the event stops the job
pub fn unresolved(
    ctx: &Context,
    tree: &FoTree,
    location: Option<Location>,
    id: &str,
) -> Result<()> {
    let message = if tree.id_registry().has_id(id) {
        format!("the object with the id \"{id}\" is not on any page, so nothing can refer to it")
    } else {
        format!("there is no object with the id \"{id}\"")
    };
    let mut event = Event::new(UNRESOLVED_REFERENCE, Severity::Warning, message);
    event = event.with_param("ref-id", id);
    if let Some(location) = location {
        event = event.at(location);
    }
    Ok(ctx.report(event)?)
}

impl LateLine {
    /// The areas of the line, when everything in it is known
    fn place(&self, services: Services<'_>, numbers: Numbers<'_>) -> Result<Vec<PageNode>> {
        let Some(line) = self.paragraph.lines.get(self.line as usize) else {
            return Ok(Vec::new());
        };
        let placed = super::inline::place::place_line(
            services,
            &self.paragraph,
            line,
            self.at,
            self.height,
            &self.reference,
            numbers,
        )?;
        Ok(placed.nodes)
    }
}

/// A marker on a page
#[derive(Clone, Copy, Debug)]
pub struct Marked {
    /// The `fo:marker`
    pub node: NodeId,
    /// Whether the parent of the marker begins on the page
    pub starts: bool,
    /// Whether it ends there
    pub ends: bool,
}

fn marked((&node, &[starts, ends]): (&NodeId, &[bool; 2])) -> Marked {
    Marked { node, starts, ends }
}

/// The markers whose parents have an area on a page, by class and in document order
#[derive(Debug, Default)]
pub struct Markers<'d> {
    /// Nodes are numbered in the order of the document.
    classes: HashMap<&'d str, BTreeMap<NodeId, [bool; 2]>>,
}

impl<'d> Markers<'d> {
    /// Notes that the parent of a marker is on the page, and whether it begins or ends
    /// there.
    pub fn add(&mut self, tree: &'d FoTree, marker: NodeId, [starts, ends]: [bool; 2]) {
        let Some(FoNodeData::Marker { marker_class_name }) =
            tree.get(marker).map(|node| &node.data)
        else {
            return;
        };
        let class = self.classes.entry(marker_class_name.trim()).or_default();
        let known = class.entry(marker).or_default();
        known[0] |= starts;
        known[1] |= ends;
    }

    /// The markers of a class
    pub fn of_class(&self, class: &str) -> impl DoubleEndedIterator<Item = Marked> + '_ {
        let markers = self.classes.get(class).into_iter().flatten();
        markers.map(marked)
    }

    /// Every class with its markers
    pub fn all(
        &self,
    ) -> impl Iterator<
        Item = (
            &'d str,
            impl DoubleEndedIterator<Item = Marked> + Clone + '_,
        ),
    > + '_ {
        let classes = self.classes.iter();
        classes.map(|(&class, markers)| (class, markers.iter().map(marked)))
    }
}
