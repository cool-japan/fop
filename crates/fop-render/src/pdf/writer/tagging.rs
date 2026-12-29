//! Which element of the structure of a tagged document each part of a page belongs to
//!
//! The elements follow the formatting objects, mostly as in Apache FOP. An element is made when
//! something of it is painted for the first time. What goes on in the next column or on the
//! next page comes from the same object, and so it is in the same element.

mod tables;

use super::extensions::EMBEDDED_FILE;
use crate::paint::{is_visible, language};
use crate::pdf::document::info::is_language_tag;
use crate::pdf::document::structure::{
    Details, ElementId, Mark, Order, Scope, LATER_TYPES, STANDARD_TYPES,
};
use crate::pdf::document::DocumentStream;
use fop_context::{Context, Event, EventId, Severity};
use fop_core::{FoNode, FoNodeData, FoTree, NodeId};
use fop_fonts::ShapedLine;
use fop_layout::area::{Origin, PageNode, PageNodeKind};
use fop_types::{Result, StopReason};
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::ops::Range;
use std::sync::Arc;

/// An image without a text for readers who do not see it
const MISSING_ALTERNATIVE_TEXT: EventId = EventId::new("render.missing-alternative-text");

/// A `role` that has no effect
const ROLE_IGNORED: EventId = EventId::new("render.role-ignored");

/// A language that is not in the structure
const LANGUAGE_IGNORED: EventId = EventId::new("render.language-ignored");

/// The role with which a document says that an object is no part of its content
const ARTIFACT: &str = "artifact";

/// What is no part of the content of the document (ISO 32000-1, 14.8.2.2)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Artifact {
    /// Rules, borders and backgrounds
    Layout,
    /// What comes again on other pages
    Pagination,
    Header,
    Footer,
}

impl Artifact {
    /// The operator that begins it
    pub fn operator(self) -> &'static str {
        match self {
            Self::Layout => "/Artifact <</Type /Layout>> BDC\n",
            Self::Pagination => "/Artifact <</Type /Pagination>> BDC\n",
            Self::Header => "/Artifact <</Type /Pagination /Subtype /Header>> BDC\n",
            Self::Footer => "/Artifact <</Type /Pagination /Subtype /Footer>> BDC\n",
        }
    }
}

/// What something on a page belongs to
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Tag {
    Artifact(Artifact),
    /// An element, and the place in the document that this part of it comes from
    Content(ElementId, Order),
}

impl Tag {
    /// What the structure has to know about marked content with this tag
    pub fn mark(self) -> Option<Mark> {
        match self {
            Self::Artifact(_) => None,
            Self::Content(element, order) => Some((element, order)),
        }
    }

    /// Whether something with this tag can be in the marked content of another one, which it
    /// follows
    fn continues(self, before: Self) -> bool {
        match (before, self) {
            (Self::Artifact(before), Self::Artifact(now)) => before == now,
            (Self::Content(before, first), Self::Content(now, then)) => {
                before == now && (first.0, first.1) == (then.0, then.1) && first.2 <= then.2
            }
            _ => false,
        }
    }
}

/// What is known of the areas around another one
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct Around {
    /// Whether everything in it is an artifact
    artifact: Option<Artifact>,
    /// The innermost object that is not in an `fo:marker`: the content of a marker belongs
    /// to where it is shown
    anchor: Option<NodeId>,
    /// Whether the innermost table goes on in a later part
    table_goes_on: bool,
    /// The last text or object before this one in its paragraph that is not from an `fo:marker`
    before: Option<NodeId>,
}

/// What is painted now
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Current {
    /// Something of the present object that is not known yet
    Unknown(IsContent),
    Known(Tag),
}

type IsContent = bool;

/// What some text belongs to
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Part {
    pub tag: Tag,
    /// The type of the element
    kind: &'static str,
}

impl Part {
    /// The operator that begins the marked content, which has this number if it is of an
    /// element
    pub fn operator(self, number: usize) -> String {
        match self.tag {
            Tag::Artifact(artifact) => artifact.operator().to_string(),
            Tag::Content(..) => format!("/{} <</MCID {number}>> BDC\n", self.kind),
        }
    }
}

/// How a text is written in a tagged document: in the order in which it is read, and so that a
/// reader finds the words
#[derive(Debug, Default)]
pub(super) struct Reading {
    /// If the text is of several elements, the byte of the text of the line at which each
    /// begins
    pub parts: Vec<(u32, Part)>,
    /// What all of it belongs to otherwise, if that is an element
    pub whole: Option<Part>,
    /// The number of the next marked content of the page or form
    pub next: usize,
    /// Whether a space follows that is not on the page
    pub space_after: bool,
}

/// The marked content of a page or of a late place while it is painted
#[derive(Debug)]
pub(super) struct Marking {
    around: Vec<Around>,
    /// The object of the last area
    node: Option<NodeId>,
    current: Current,
    /// What of the present line a space follows that is not on the page
    spaces: Vec<Origin>,
    /// Whether the present line has text from right to left, so that what comes next on the
    /// page can be somewhere else in the text
    has_directions: bool,
    /// The one that is open
    open: Option<Tag>,
    /// Whether something else can go on in it
    is_final: bool,
    /// The marks of each form that is open. Those outside of them are with the page.
    forms: Vec<Vec<Mark>>,
    /// The number of open SVG images
    pictures: usize,
}

impl Marking {
    /// `around` is what is around the place whose content is painted. `is_form` tells whether
    /// it is a form of its own.
    pub fn new(around: Around, is_form: bool) -> Self {
        Self {
            around: vec![around],
            node: None,
            current: Current::Known(Tag::Artifact(Artifact::Layout)),
            spaces: Vec::new(),
            has_directions: false,
            open: None,
            is_final: false,
            forms: if is_form {
                vec![Vec::new()]
            } else {
                Vec::new()
            },
            pictures: 0,
        }
    }

    /// What is around what comes now
    pub fn around(&self) -> Around {
        self.around.last().copied().unwrap_or_default()
    }

    /// What the marked content that is open belongs to
    pub fn tag(&self) -> Option<Tag> {
        self.open
    }

    pub fn leave(&mut self) {
        self.around.pop();
    }

    pub fn begin_form(&mut self) {
        self.forms.push(Vec::new());
    }

    pub fn end_form(&mut self) -> Vec<Mark> {
        self.forms.pop().unwrap_or_default()
    }

    pub fn begin_picture(&mut self) {
        self.pictures += 1;
    }

    pub fn end_picture(&mut self) {
        self.pictures = self.pictures.saturating_sub(1);
    }

    pub fn is_in_picture(&self) -> bool {
        self.pictures > 0
    }

    /// Ends the marked content that is open.
    pub fn close(&mut self, content: &mut String) {
        if self.open.take().is_some() {
            content.push_str("EMC\n");
        }
    }

    /// Whether what follows can be in the marked content that is open
    pub fn goes_on(&mut self, tag: Tag) -> bool {
        let is_apart = self.is_final || self.has_directions;
        let is_same = |open: Tag| match open {
            Tag::Content(..) if is_apart => false,
            _ => tag.continues(open),
        };
        let goes_on = self.open.is_some_and(is_same);
        if goes_on {
            self.open = Some(tag);
        }
        goes_on
    }

    /// Notes what the next marked contents are of.
    pub fn note(&mut self, made: impl IntoIterator<Item = Mark>, of_page: &mut Vec<Mark>) {
        self.forms.last_mut().unwrap_or(of_page).extend(made);
    }
}

fn part<W: Write>(stream: &DocumentStream<W>, tag: Tag) -> Part {
    let kind = match (tag, &stream.structure) {
        (Tag::Content(element, _), Some(all)) => all.kind(element),
        _ => "Span",
    };
    Part { tag, kind }
}

/// What an object is in the structure
enum Class {
    /// Its content belongs to what is around it.
    Transparent,
    Element(&'static str, Option<Box<Details>>),
    Artifact(Artifact),
    /// An `fo:marker`
    Marker,
}

/// The objects of a document that have an element or are artifacts
#[derive(Debug)]
pub(super) struct Tagger {
    /// By the object, and by what retrieves it if it is in a marker
    known: HashMap<(Option<NodeId>, NodeId), Place>,
    /// The last one, because most lines come from the same object as the line before
    last: Option<((Option<NodeId>, NodeId), Place)>,
    root: Option<ElementId>,
    /// The elements for rows that no `fo:table-row` makes, by their first cells
    rows: HashMap<NodeId, ElementId>,
    /// The first cell of the row that a cell without `fo:table-row` is in
    first_cells: HashMap<NodeId, NodeId>,
    /// The headers and footers of tables that have been on a page, and whether the last ones
    /// were repetitions
    repeated: HashMap<NodeId, bool>,
    /// Whether these footers of tables retrieve markers
    changing: HashMap<NodeId, bool>,
    /// What can retrieve a marker in an object
    retrievers: HashMap<(NodeId, NodeId), Vec<NodeId>>,
    tables: Vec<NodeId>,
    /// `flow-name` and what a static content with it is
    regions: HashMap<String, Artifact>,
    reported: HashSet<NodeId>,
    /// The languages that have been reported
    languages: HashSet<String>,
    /// Whether the elements are only those of PDF 1.4
    is_old: bool,
    /// Counts the parts that come from markers.
    shown: u32,
    context: Context,
}

/// What an object belongs to
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Element(ElementId),
    Artifact(Artifact),
}

impl Tagger {
    /// `is_old` tells whether only PDF 1.4 can be used, as in PDF/A-1.
    pub fn new(fo: &FoTree, context: &Context, is_old: bool) -> Self {
        let mut regions = HashMap::new();
        for (_, node) in fo.iter() {
            let (name, artifact) = match &node.data {
                FoNodeData::RegionBefore { region_name } => (region_name, Artifact::Header),
                FoNodeData::RegionAfter { region_name } => (region_name, Artifact::Footer),
                // The masters come before all pages.
                FoNodeData::PageSequence { .. } => break,
                _ => continue,
            };
            regions.insert(name.clone(), artifact);
        }
        for separator in ["xsl-footnote-separator", "xsl-before-float-separator"] {
            regions.insert(separator.to_string(), Artifact::Layout);
        }
        Self {
            known: HashMap::new(),
            last: None,
            root: None,
            rows: HashMap::new(),
            first_cells: HashMap::new(),
            repeated: HashMap::new(),
            changing: HashMap::new(),
            retrievers: HashMap::new(),
            tables: Vec::new(),
            regions,
            reported: HashSet::new(),
            languages: HashSet::new(),
            is_old,
            shown: 0,
            context: context.clone(),
        }
    }

    /// Goes to the next area. `inside` are those in it.
    pub fn enter(
        &mut self,
        marking: &mut Marking,
        fo: &FoTree,
        node: &PageNode,
        inside: &[PageNode],
    ) {
        let mut around = marking.around();
        if let Some(id) = node.node {
            if !fo.is_in_marker(id) {
                around.anchor = Some(id);
            }
            let data = fo.get(id).map(|node| &node.data);
            let is_repeatable = matches!(
                data,
                Some(FoNodeData::TableHeader | FoNodeData::TableFooter)
            );
            if let (Some(FoNodeData::Table), PageNodeKind::Block(box_)) = (data, &node.kind) {
                around.table_goes_on = box_.goes_on;
            }
            // Its first instance is the content of the document. A background alone is none.
            if is_repeatable && !inside.is_empty() {
                // One that is too high for a page goes on on the next one instead.
                let (has_begun, goes_on) = match &node.kind {
                    PageNodeKind::Block(box_) => (box_.open[0], box_.goes_on),
                    _ => (false, false),
                };
                let again = if self.is_changing_footer(fo, id) {
                    // The total is at the end of the table, after the sums carried forward.
                    around.table_goes_on && !has_begun && !goes_on
                } else {
                    let again = match self.repeated.get(&id) {
                        Some(again) if has_begun => *again,
                        known => known.is_some(),
                    };
                    self.repeated.insert(id, again);
                    again
                };
                if again {
                    around.artifact.get_or_insert(Artifact::Pagination);
                }
            }
        }
        marking.around.push(around);
        let is_content = matches!(node.kind, PageNodeKind::Image(_));
        marking.node = node.node;
        marking.current = Current::Unknown(is_content);
        if let PageNodeKind::Line { .. } = node.kind {
            marking.spaces = spaces(fo, inside);
            marking.has_directions = inside.iter().any(|node| match &node.kind {
                PageNodeKind::Text(run) => run.line.runs.iter().any(|run| run.level > 0),
                _ => false,
            });
        }
    }

    /// Whether something is a footer that is not the same everywhere, because it retrieves
    /// markers from the rows of its table
    fn is_changing_footer(&mut self, fo: &FoTree, id: NodeId) -> bool {
        let data = |id: NodeId| fo.get(id).map(|node| &node.data);
        if !matches!(data(id), Some(FoNodeData::TableFooter)) {
            return false;
        }
        *self.changing.entry(id).or_insert_with(|| {
            let mut open = vec![id];
            while let Some(id) = open.pop() {
                if matches!(data(id), Some(FoNodeData::RetrieveTableMarker { .. })) {
                    return true;
                }
                open.extend(fo.children(id));
            }
            false
        })
    }

    /// What is painted now belongs to.
    pub fn current<W: Write>(
        &mut self,
        marking: &mut Marking,
        stream: &mut DocumentStream<W>,
        fo: &FoTree,
    ) -> Result<Tag> {
        let (node, is_content) = match marking.current {
            Current::Known(tag) => return Ok(tag),
            Current::Unknown(is_content) => (marking.node, is_content),
        };
        let around = marking.around();
        let tag = match node.filter(|_| is_content) {
            Some(node) => self.tag(stream, fo, node, 0, around)?,
            None => Tag::Artifact(self.artifact(fo, node, around)),
        };
        marking.current = Current::Known(tag);
        Ok(tag)
    }

    /// Which artifact the box or the rule of an object is
    fn artifact(&self, fo: &FoTree, node: Option<NodeId>, around: Around) -> Artifact {
        if let Some(artifact) = around.artifact {
            return artifact;
        }
        let place = node
            .filter(|node| !fo.is_in_marker(*node))
            .or(around.anchor);
        for (_, node) in ancestors(fo, place) {
            if let FoNodeData::StaticContent { flow_name } = &node.data {
                return self.of_static_content(flow_name);
            }
        }
        Artifact::Layout
    }

    fn of_static_content(&self, flow_name: &str) -> Artifact {
        let known = self.regions.get(flow_name).copied();
        known.unwrap_or(match flow_name {
            "xsl-region-before" => Artifact::Header,
            "xsl-region-after" => Artifact::Footer,
            _ => Artifact::Pagination,
        })
    }

    /// The tag of something at a byte of an object
    fn tag<W: Write>(
        &mut self,
        stream: &mut DocumentStream<W>,
        fo: &FoTree,
        node: NodeId,
        offset: u32,
        around: Around,
    ) -> Result<Tag> {
        Ok(match self.place(stream, fo, node, around)? {
            Place::Artifact(artifact) => Tag::Artifact(artifact),
            Place::Element(element) => {
                let order = match self.retriever(fo, node, around) {
                    Some(retriever) => self.shown_order(retriever),
                    None => (0, index(node), offset),
                };
                Tag::Content(element, order)
            }
        })
    }

    /// Where the next content of a marker is: after what the same object has retrieved before
    fn shown_order(&mut self, retriever: NodeId) -> Order {
        self.shown += 1;
        (0, index(retriever), self.shown)
    }

    /// The object that retrieves the marker around a node; `None` if it is in no marker
    ///
    /// The areas say only which object that is not in a marker is around them. If several
    /// objects in that one can retrieve the marker, it is the next one in the paragraph.
    fn retriever(&mut self, fo: &FoTree, node: NodeId, around: Around) -> Option<NodeId> {
        let anchor = around.anchor.filter(|_| fo.is_in_marker(node))?;
        let mut outwards = ancestors(fo, Some(node));
        let (marker, class) = outwards.find_map(|(id, node)| match &node.data {
            FoNodeData::Marker { marker_class_name } => Some((id, marker_class_name.trim())),
            _ => None,
        })?;
        let find = || retrievers(fo, anchor, class);
        let found = self.retrievers.entry((anchor, marker)).or_insert_with(find);
        let is_next = |id: &&NodeId| {
            around
                .before
                .is_none_or(|before| index(before) < index(**id))
        };
        let next = found.iter().find(is_next).or(found.last());
        Some(next.copied().unwrap_or(anchor))
    }

    /// The text of a line or of a part of it, with the elements that it is of. The first tag
    /// is for all of it, unless there are several.
    pub fn text<W: Write>(
        &mut self,
        marking: &mut Marking,
        stream: &mut DocumentStream<W>,
        fo: &FoTree,
        (line, origin): (&ShapedLine, &Origin),
        of_page: &[Mark],
    ) -> Result<(Tag, Reading)> {
        let mut around = marking.around();
        let mut reading = Reading {
            space_after: marking.spaces.contains(origin),
            ..Reading::default()
        };
        let nodes = &origin.paragraph.nodes;
        let mut tags: Vec<(u32, Tag)> = Vec::new();
        for range in ranges(line, origin) {
            let first = nodes.partition_point(|(start, _)| *start <= range.start);
            let last = nodes.partition_point(|(start, _)| *start < range.end);
            let first = first.saturating_sub(1);
            let is_own = |(_, node): &&(u32, NodeId)| !fo.is_in_marker(*node);
            let before = nodes.get(..first).unwrap_or_default();
            around.before = before.iter().rfind(is_own).map(|(_, node)| *node);
            let mut is_apart = true;
            for &(start, node) in nodes.get(first..last.max(first + 1)).unwrap_or_default() {
                let start = start.max(range.start);
                let tag = self.tag(stream, fo, node, start, around)?;
                if !fo.is_in_marker(node) {
                    around.before = Some(node);
                }
                let is_new = std::mem::take(&mut is_apart);
                if is_new || tags.last().is_none_or(|(_, last)| !is_same(*last, tag)) {
                    tags.push((start, tag));
                }
            }
        }
        let known = tags.first().map(|(_, tag)| *tag);
        let tag = known.unwrap_or(Tag::Artifact(self.artifact(fo, None, around)));
        marking.current = Current::Known(tag);
        reading.next = marking.forms.last().map_or(of_page.len(), Vec::len);
        if tags.len() > 1 {
            let part = |(start, tag)| (start, part(stream, tag));
            reading.parts = tags.into_iter().map(part).collect();
            marking.current = Current::Known(Tag::Artifact(Artifact::Layout));
        } else if let Tag::Content(..) = tag {
            reading.whole = Some(part(stream, tag));
        }
        Ok((tag, reading))
    }

    /// Opens the marked content for what follows.
    pub fn open<W: Write>(
        &self,
        marking: &mut Marking,
        stream: &DocumentStream<W>,
        tag: Tag,
        of_page: &mut Vec<Mark>,
        content: &mut String,
    ) {
        if marking.goes_on(tag) {
            return;
        }
        marking.close(content);
        let number = marking.forms.last().unwrap_or(of_page).len();
        content.push_str(&part(stream, tag).operator(number));
        marking.note(tag.mark(), of_page);
        marking.open = Some(tag);
        marking.is_final = marking.has_directions;
    }

    /// The element that an object belongs to. It is made if there is none yet.
    fn place<W: Write>(
        &mut self,
        stream: &mut DocumentStream<W>,
        fo: &FoTree,
        node: NodeId,
        around: Around,
    ) -> Result<Place> {
        if let Some(artifact) = around.artifact {
            return Ok(Place::Artifact(artifact));
        }
        let retriever = self.retriever(fo, node, around);
        let wanted = (retriever, node);
        if let Some((known, place)) = self.last {
            if known == wanted {
                return Ok(place);
            }
        }
        // The objects between this one and the next that is known, from the inside
        let mut inner = Vec::new();
        let mut base = None;
        for (id, object) in ancestors(fo, Some(node)) {
            if let Some(known) = self.known.get(&(retriever, id)) {
                base = Some(*known);
                break;
            }
            match self.class(fo, id, object)? {
                Class::Transparent => {}
                Class::Element(kind, details) if matches!(object.data, FoNodeData::Root) => {
                    base = Some(self.root(stream, kind, details));
                }
                Class::Element(kind, details) => inner.push((id, object, kind, details)),
                Class::Artifact(artifact) => {
                    let place = Place::Artifact(artifact);
                    self.known.insert((retriever, id), place);
                    base = Some(place);
                    inner.clear();
                    break;
                }
                Class::Marker => {
                    base = Some(match retriever {
                        Some(retriever) => {
                            let around = Around::default();
                            self.place(stream, fo, retriever, around)?
                        }
                        None => Place::Artifact(Artifact::Pagination),
                    });
                    if matches!(base, Some(Place::Artifact(_))) {
                        inner.clear();
                    }
                    break;
                }
            }
        }
        let mut place = match base {
            Some(place) => place,
            None => self.root(stream, "Document", None),
        };
        for (id, object, kind, details) in inner.into_iter().rev() {
            let Place::Element(parent) = place else {
                break;
            };
            let made = self.element(stream, fo, (id, object), (kind, details), parent, around)?;
            if let Some(element) = made {
                place = Place::Element(element);
                self.known.insert((retriever, id), place);
            }
        }
        self.last = Some((wanted, place));
        Ok(place)
    }

    fn root<W: Write>(
        &mut self,
        stream: &mut DocumentStream<W>,
        kind: &'static str,
        details: Option<Box<Details>>,
    ) -> Place {
        if self.root.is_none() {
            self.root = stream.element(None, kind, details);
        }
        // Without a structure nothing belongs to it.
        let artifact = Place::Artifact(Artifact::Layout);
        self.root.map_or(artifact, Place::Element)
    }

    /// Makes the element of an object in another one. `None` if such an object has no meaning
    /// there, so that its content belongs to what is around it.
    fn element<W: Write>(
        &mut self,
        stream: &mut DocumentStream<W>,
        fo: &FoTree,
        (id, object): (NodeId, &FoNode),
        (kind, mut details): (&'static str, Option<Box<Details>>),
        mut parent: ElementId,
        around: Around,
    ) -> Result<Option<ElementId>> {
        let Some(structure) = stream.structure.as_ref() else {
            return Ok(None);
        };
        let kind_around = structure.kind(parent);
        let is_in_table = matches!(kind_around, "Table" | "THead" | "TBody" | "TFoot");
        let mut order = match self.retriever(fo, id, around) {
            Some(retriever) => self.shown_order(retriever),
            None => (rank(fo, id, object, self.is_old), index(id), 0),
        };
        let has_role = role(object).is_some();
        let mut kind = kind;
        // An author can give the objects around another role, such as that of a list to a block.
        match (&object.data, kind) {
            _ if has_role => {}
            (_, "THead" | "TBody" | "TFoot") if kind_around != "Table" => return Ok(None),
            (_, "TR") if !is_in_table => return Ok(None),
            (_, "LI") if kind_around != "L" => return Ok(None),
            (_, "Lbl" | "LBody") if kind_around != "LI" => kind = "Div",
            _ => {}
        }
        if matches!(object.data, FoNodeData::TableCell) && is_in_table {
            // Cells without a row
            let first = self.first_cell(fo, id, object);
            let row = match self.rows.get(&first) {
                Some(row) => *row,
                None => {
                    let of_row = (order.0, index(first), 0);
                    let row = stream.element(Some((parent, of_row)), "TR", None);
                    let Some(row) = row else {
                        return Ok(None);
                    };
                    self.rows.insert(first, row);
                    row
                }
            };
            parent = row;
            order.0 = 0;
        } else if matches!(kind, "TD" | "TH") && !has_role && kind_around != "TR" {
            kind = "Div";
            if let Some(details) = &mut details {
                details.scope = None;
                details.spans = None;
            }
        }
        // What is written has to be a tag, and only what is another one than around it.
        let language = language(&object.style);
        if let Some(tag) = language.as_ref().filter(|tag| !is_language_tag(tag)) {
            // That of the document is reported by itself.
            if fo.document_lang.as_ref().map(|lang| lang.trim()) != Some(tag) {
                self.report_language(object, tag)?;
            }
        }
        let known = stream.structure.as_ref();
        let known = known.and_then(|structure| structure.language(parent));
        let known = known.as_deref().or(stream.language());
        let language = language.filter(|tag| is_language_tag(tag));
        if let Some(language) = language.filter(|language| Some(&**language) != known) {
            details.get_or_insert_with(Box::default).language = Some(language.into());
        }
        if kind == "Table" {
            self.tables.push(id);
        }
        Ok(stream.element(Some((parent, order)), kind, details))
    }

    /// The first cell of the row that a cell is in which is directly in a section (XSL-FO 1.1,
    /// 6.7.10)
    fn first_cell(&mut self, fo: &FoTree, cell: NodeId, object: &FoNode) -> NodeId {
        if let Some(first) = self.first_cells.get(&cell) {
            return *first;
        }
        let mut first = None;
        for id in object
            .parent()
            .into_iter()
            .flat_map(|parent| fo.children(parent))
        {
            let Some(node) = fo.get(id) else {
                continue;
            };
            if !matches!(node.data, FoNodeData::TableCell) {
                first = first.filter(|_| !matches!(node.data, FoNodeData::TableRow));
                continue;
            }
            if node.style.table.starts_row {
                first = None;
            }
            let of_row = *first.get_or_insert(id);
            self.first_cells.insert(id, of_row);
            if node.style.table.ends_row {
                first = None;
            }
        }
        self.first_cells.get(&cell).copied().unwrap_or(cell)
    }

    /// What an object is by itself
    fn class(&mut self, fo: &FoTree, id: NodeId, node: &FoNode) -> Result<Class> {
        let kind = match &node.data {
            FoNodeData::Marker { .. } => return Ok(Class::Marker),
            FoNodeData::StaticContent { flow_name } => {
                return Ok(Class::Artifact(self.of_static_content(flow_name)));
            }
            FoNodeData::Text(_) => return Ok(Class::Transparent),
            FoNodeData::Leader | FoNodeData::Title => {
                return Ok(Class::Artifact(Artifact::Layout));
            }
            FoNodeData::Root => Some("Document"),
            FoNodeData::PageSequence { .. } => Some("Part"),
            FoNodeData::Flow { .. } => Some("Sect"),
            FoNodeData::Block => Some("P"),
            FoNodeData::BlockContainer
            | FoNodeData::InlineContainer
            | FoNodeData::Float
            | FoNodeData::TableAndCaption => Some("Div"),
            FoNodeData::TableCaption => Some("Caption"),
            FoNodeData::Table => Some("Table"),
            FoNodeData::TableHeader | FoNodeData::TableBody | FoNodeData::TableFooter => {
                let kind = match node.data {
                    // A table has one of them at most (ISO 32000-1, 14.8.4.3.4).
                    _ if tables::is_second(fo, id) => "TBody",
                    FoNodeData::TableHeader => "THead",
                    FoNodeData::TableFooter => "TFoot",
                    _ => "TBody",
                };
                (!self.is_old).then_some(kind)
            }
            FoNodeData::TableRow => Some("TR"),
            FoNodeData::TableCell => Some("TD"),
            FoNodeData::ListBlock => Some("L"),
            FoNodeData::ListItem => Some("LI"),
            FoNodeData::ListItemLabel => Some("Lbl"),
            FoNodeData::ListItemBody => Some("LBody"),
            FoNodeData::BasicLink {
                external_destination,
                internal_destination,
            } => {
                let target = external_destination.as_deref().unwrap_or_default();
                let is_file = target.contains(EMBEDDED_FILE) && !self.is_old;
                let leads = |id: &String| fo.id_registry().has_id(id.trim());
                let is_lost =
                    target.is_empty() && !internal_destination.as_ref().is_some_and(leads);
                match (is_file, is_lost) {
                    (true, _) => Some("Annot"),
                    // There is no annotation for a link to nowhere.
                    (_, true) => Some("Span"),
                    _ => Some("Link"),
                }
            }
            FoNodeData::ExternalGraphic { .. } | FoNodeData::InstreamForeignObject { .. } => {
                Some("Figure")
            }
            FoNodeData::Inline if is_citation(fo, node) => Some("Reference"),
            FoNodeData::Inline
            | FoNodeData::BidiOverride
            | FoNodeData::Character { .. }
            | FoNodeData::PageNumber
            | FoNodeData::PageNumberCitation { .. }
            | FoNodeData::PageNumberCitationLast { .. } => Some("Span"),
            FoNodeData::FootnoteBody => Some("Note"),
            _ => None,
        };
        let role = role(node);
        if role == Some(ARTIFACT) {
            return Ok(Class::Artifact(Artifact::Layout));
        }
        let role = match role {
            // A URI leads to RDF, for which there is no place in the structure.
            Some(role) if role.contains("://") || role.contains("url(") => {
                self.report_role(id, node, role)?;
                None
            }
            role => role,
        };
        let access = node.accessibility.as_deref();
        let around = node.parent().and_then(|parent| fo.get(parent));
        // Most objects without an area of their own are of no interest.
        let is_foreign = || {
            let around = around.and_then(|around| language(&around.style));
            language(&node.style) != around && !has_blocks(fo, id)
        };
        let has_words = access
            .is_some_and(|access| access.alternative_text.is_some() || access.expansion.is_some());
        let kind = match kind {
            Some(kind) => kind,
            None if role.is_some() || has_words => {
                if has_blocks(fo, id) {
                    "Div"
                } else {
                    "Span"
                }
            }
            None if is_foreign() => "Span",
            None => return Ok(Class::Transparent),
        };
        let mut details = Details::default();
        let mut kind = kind;
        if let Some(role) = role {
            let known = STANDARD_TYPES.iter().find(|known| **known == role);
            let known = known.filter(|known| !(self.is_old && LATER_TYPES.contains(known)));
            match known {
                Some(known) => kind = known,
                None => details.role = Some(role.into()),
            }
        }
        if let Some(access) = access {
            details
                .alternative_text
                .clone_from(&access.alternative_text);
            details.expansion.clone_from(&access.expansion);
        }
        match (&node.data, kind) {
            (FoNodeData::TableCell, "TD") => {
                let is_in_header = section(fo, node)
                    .is_some_and(|around| matches!(around.data, FoNodeData::TableHeader));
                if role == Some("TD") {
                    // The author says so, for example of the empty corner of a header.
                } else if is_in_header {
                    kind = "TH";
                    details.scope = Some(Scope::Column);
                } else if access.is_some_and(|access| access.is_header) {
                    kind = "TH";
                    details.scope = Some(Scope::Row);
                }
            }
            (FoNodeData::TableCell, "TH") => {
                // Outside of the header, such a cell is the head of its row.
                let is_in_header = section(fo, node)
                    .is_some_and(|around| matches!(around.data, FoNodeData::TableHeader));
                details.scope = Some(if is_in_header {
                    Scope::Column
                } else {
                    Scope::Row
                });
            }
            (FoNodeData::ListBlock, "L") => details.list_numbering = numbering(fo, id),
            (_, "Note") => details.has_id = true,
            (_, "Figure" | "Formula") if details.alternative_text.is_none() => {
                self.report_image(id, node)?;
            }
            _ => {}
        }
        let is_plain = details.role.is_none()
            && !has_words
            && details.scope.is_none()
            && details.list_numbering.is_none()
            && !details.has_id;
        Ok(Class::Element(kind, (!is_plain).then(|| Box::new(details))))
    }

    fn report_image(&mut self, id: NodeId, node: &FoNode) -> std::result::Result<(), StopReason> {
        if !self.reported.insert(id) {
            return Ok(());
        }
        let name = node.data.element_name();
        let message = format!(
            "fo:{name} has no alternative text for readers who do not see it; give it one with \
             fox:alt-text, or role=\"artifact\" if it is only a decoration"
        );
        let event = Event::new(MISSING_ALTERNATIVE_TEXT, Severity::Warning, message);
        let event = event.with_param("element", name).at(node.location);
        self.context.report(event)
    }

    fn report_language(&mut self, node: &FoNode, tag: &str) -> std::result::Result<(), StopReason> {
        if !self.languages.insert(tag.to_string()) {
            return Ok(());
        }
        let message = format!(
            "the language of this object is not in the PDF file, and a reader takes it for that \
             around it: \"{tag}\" is not a language tag such as en or pt-BR"
        );
        let event = Event::new(LANGUAGE_IGNORED, Severity::Warning, message);
        self.context
            .report(event.with_param("language", tag).at(node.location))
    }

    fn report_role(
        &mut self,
        id: NodeId,
        node: &FoNode,
        role: &str,
    ) -> std::result::Result<(), StopReason> {
        if !self.reported.insert(id) {
            return Ok(());
        }
        let message = format!(
            "role=\"{role}\" has no effect: only names of structure types and names of your own \
             can be in a PDF file"
        );
        let event = Event::new(ROLE_IGNORED, Severity::Warning, message);
        self.context
            .report(event.with_param("role", role).at(node.location))
    }

    /// The element of a link, and what a reader says about the link; `None` if the link is in
    /// an artifact.
    pub fn link<W: Write>(
        &mut self,
        marking: &Marking,
        stream: &mut DocumentStream<W>,
        fo: &FoTree,
    ) -> Result<Option<(Mark, Option<String>)>> {
        let node = marking.node;
        // The area can be that of a block in the link.
        let link = ancestors(fo, node)
            .find(|(_, node)| matches!(node.data, FoNodeData::BasicLink { .. }))
            .or_else(|| ancestors(fo, node).next());
        let Some((id, object)) = link else {
            return Ok(None);
        };
        let Place::Element(element) = self.place(stream, fo, id, marking.around())? else {
            return Ok(None);
        };
        let access = object.accessibility.as_deref();
        let text = access.and_then(|access| access.alternative_text.clone());
        let text = text.unwrap_or_else(|| text_of(fo, id));
        // After the content, in the order of the pages
        self.shown += 1;
        let mark = (element, (u8::MAX, self.shown, 0));
        Ok(Some((mark, Some(text).filter(|text| !text.is_empty()))))
    }

    /// Notes where an image is on its page.
    pub fn image<W: Write>(&self, stream: &mut DocumentStream<W>, tag: Tag, bounds: [f64; 4]) {
        let (Tag::Content(element, _), Some(structure)) = (tag, &mut stream.structure) else {
            return;
        };
        if structure.kind(element) == "Figure" {
            if let Some(details) = structure.details_mut(element) {
                details.bounds = Some(bounds);
            }
        }
    }
}

/// The parts of a paragraph that a text has, in the order of reading
///
/// What is side by side on the page can have something in another style between its parts, if
/// not everything has the same direction.
fn ranges(line: &ShapedLine, origin: &Origin) -> Vec<Range<u32>> {
    let has_directions = line.runs.len() > 1 && line.runs.iter().any(|run| run.level > 0);
    // A page number is in the paragraph as the text that room was left for.
    if !has_directions || *line.text != *origin.paragraph.text {
        return vec![origin.range.clone()];
    }
    let mut runs: Vec<Range<u32>> = line.runs.iter().map(|run| run.range.clone()).collect();
    runs.sort_by_key(|range| (range.start, range.end));
    let mut found: Vec<Range<u32>> = Vec::new();
    for range in runs {
        match found.last_mut().filter(|last| range.start <= last.end) {
            Some(last) => last.end = last.end.max(range.end),
            None => found.push(range),
        }
    }
    found
}

/// Whether two parts of a line can be in one marked content
fn is_same(a: Tag, b: Tag) -> bool {
    match (a, b) {
        (Tag::Artifact(a), Tag::Artifact(b)) => a == b,
        // Between two texts of one element can be something that is on another page, such as
        // a footnote.
        (Tag::Content(a, first), Tag::Content(b, second)) => {
            a == b && (first.0, first.1) == (second.0, second.1)
        }
        _ => false,
    }
}

/// The objects in another one that can retrieve markers of a class from the rows of a table,
/// in the order of the document
fn retrievers(fo: &FoTree, inside: NodeId, class: &str) -> Vec<NodeId> {
    let mut found = Vec::new();
    let mut open = vec![inside];
    while let Some(id) = open.pop() {
        match fo.get(id).map(|node| &node.data) {
            Some(
                FoNodeData::RetrieveTableMarker {
                    retrieve_class_name,
                    ..
                }
                | FoNodeData::RetrieveMarker {
                    retrieve_class_name,
                    ..
                },
            ) if retrieve_class_name.trim() == class => found.push(id),
            // They are only in headers and footers (6.13.7).
            Some(FoNodeData::Marker { .. } | FoNodeData::TableBody) => {}
            _ => {
                let from = open.len();
                open.extend(fo.children(id));
                open[from..].reverse();
            }
        }
    }
    found
}

fn index(node: NodeId) -> u32 {
    u32::try_from(node.index()).unwrap_or(u32::MAX)
}

/// The rank among the parts of a table: the footer follows the bodies, although it comes
/// before them in the document (ISO 32000-1, 14.8.4.3.4).
fn rank(fo: &FoTree, id: NodeId, object: &FoNode, is_old: bool) -> u8 {
    let is_footer = |id: Option<NodeId>| {
        let node = id.and_then(|id| fo.get(id));
        node.is_some_and(|node| matches!(node.data, FoNodeData::TableFooter))
            && !id.is_some_and(|id| tables::is_second(fo, id))
    };
    // PDF 1.4 has no element for it.
    u8::from(is_footer(Some(id)) || is_old && is_footer(object.parent()))
}

/// An object and those around it, from the inside
fn ancestors(fo: &FoTree, node: Option<NodeId>) -> impl Iterator<Item = (NodeId, &FoNode)> + '_ {
    let find = |id: NodeId| Some((id, fo.get(id)?));
    std::iter::successors(node.and_then(find), move |(_, node)| {
        node.parent().and_then(find)
    })
}

/// `role`, unless it says nothing
fn role(node: &FoNode) -> Option<&str> {
    let role = node.style.semantics.role.as_deref().map(str::trim);
    role.filter(|role| !role.is_empty())
}

/// Whether an `fo:inline` is what stands in the text for a footnote
fn is_citation(fo: &FoTree, node: &FoNode) -> bool {
    let around = node.parent().and_then(|parent| fo.get(parent));
    around.is_some_and(|around| matches!(around.data, FoNodeData::Footnote))
}

/// Whether an object is a table or a group of rows
fn is_section(data: &FoNodeData) -> bool {
    matches!(
        data,
        FoNodeData::Table
            | FoNodeData::TableHeader
            | FoNodeData::TableBody
            | FoNodeData::TableFooter
    )
}

/// Whether an object without an area of its own has blocks in it
///
/// It is asked for every object in it, so it must not look at all of them each time.
fn has_blocks(fo: &FoTree, id: NodeId) -> bool {
    let mut open = vec![fo.children(id)];
    while let Some(children) = open.last_mut() {
        let Some(id) = children.next() else {
            open.pop();
            continue;
        };
        match fo.get(id).map(|node| &node.data) {
            Some(
                FoNodeData::Block
                | FoNodeData::BlockContainer
                | FoNodeData::Table
                | FoNodeData::TableAndCaption
                | FoNodeData::ListBlock,
            ) => return true,
            Some(FoNodeData::Wrapper | FoNodeData::MultiSwitch | FoNodeData::MultiCase { .. }) => {
                open.push(fo.children(id));
            }
            _ => {}
        }
    }
    false
}

/// The language of a style, which should be a tag (BCP 47)
/// The header, body or footer that a cell is in. Wrappers can be between the parts of a table.
fn section<'t>(fo: &'t FoTree, cell: &FoNode) -> Option<&'t FoNode> {
    let mut around = ancestors(fo, cell.parent());
    let found = around.find(|(_, around)| is_section(&around.data));
    found.map(|(_, section)| section)
}

/// The kind of the labels of a list, if the first one shows it (ISO 32000-1, table 347)
fn numbering(fo: &FoTree, list: NodeId) -> Option<&'static str> {
    let find = |parent: NodeId, wanted: fn(&FoNodeData) -> bool| {
        fo.children(parent)
            .find(|id| fo.get(*id).is_some_and(|node| wanted(&node.data)))
    };
    let item = find(list, |data| matches!(data, FoNodeData::ListItem))?;
    let label = find(item, |data| matches!(data, FoNodeData::ListItemLabel))?;
    let text = text_of(fo, label);
    let label = text.trim_matches(|c: char| c.is_whitespace() || "()[].,:".contains(c));
    let mut letters = label.chars();
    let first = letters.next()?;
    let is_single = letters.next().is_none();
    let is_all = |set: &str| label.chars().all(|c| set.contains(c));
    Some(match first {
        '•' | '●' | '∙' | '⚫' if is_single => "Disc",
        '◦' | '○' | '⚪' if is_single => "Circle",
        '▪' | '■' | '▫' | '□' if is_single => "Square",
        _ if label.chars().all(|c| c.is_ascii_digit() || c == '.') => "Decimal",
        // The first one of a list with roman numerals is most often this.
        _ if is_all("ivxlcdm") && first != 'c' && first != 'd' => "LowerRoman",
        _ if is_all("IVXLCDM") && first != 'C' && first != 'D' => "UpperRoman",
        'a'..='z' if is_single => "LowerAlpha",
        'A'..='Z' if is_single => "UpperAlpha",
        _ => return None,
    })
}

/// Longest text that stands for a link or the like, in characters
const LONGEST_TEXT: usize = 1000;

/// The text in an object, with the texts for its images and without footnotes
fn text_of(fo: &FoTree, id: NodeId) -> String {
    let mut text = String::new();
    let mut open = vec![id];
    while let Some(id) = open.pop() {
        let Some(node) = fo.get(id) else {
            continue;
        };
        match &node.data {
            FoNodeData::Text(part) => text.push_str(part),
            FoNodeData::Character { character } => text.push(*character),
            FoNodeData::FootnoteBody | FoNodeData::Marker { .. } => {}
            _ => {
                let access = node.accessibility.as_deref();
                if let Some(words) = access.and_then(|access| access.alternative_text.as_ref()) {
                    text.push(' ');
                    text.push_str(words);
                    text.push(' ');
                    continue;
                }
                let children: Vec<NodeId> = fo.children(id).collect();
                open.extend(children.into_iter().rev());
                if matches!(node.data, FoNodeData::Block) {
                    text.push(' ');
                }
            }
        }
        if text.len() > 4 * LONGEST_TEXT {
            break;
        }
    }
    let words: Vec<&str> = text.split_whitespace().collect();
    let words = words.join(" ");
    match words.char_indices().nth(LONGEST_TEXT) {
        Some((end, _)) => format!("{}\u{2026}", &words[..end]),
        None => words,
    }
}

/// The texts of a line that a space follows which is not on the page: white space vanishes at
/// the end of a line, and a leader keeps two texts apart
fn spaces(fo: &FoTree, inside: &[PageNode]) -> Vec<Origin> {
    let mut texts: Vec<&Origin> = Vec::new();
    for node in inside {
        if let PageNodeKind::Text(run) = &node.kind {
            if is_visible(&run.style) && !is_decoration(fo, node.node) {
                texts.push(&run.origin);
            }
        }
    }
    let key = |origin: &Origin| (Arc::as_ptr(&origin.paragraph), origin.range.start);
    texts.sort_by_key(|origin| key(origin));
    let mut found = Vec::new();
    for origin in &texts {
        // With both directions, another text can be between the parts of this one.
        let end = (Arc::as_ptr(&origin.paragraph), origin.range.end);
        let next = texts.get(texts.partition_point(|text| key(text) < end));
        let next = next.filter(|next| Arc::ptr_eq(&next.paragraph, &origin.paragraph));
        let text = &origin.paragraph.text;
        let from = origin.range.end;
        let to = next.map_or(text.len(), |next| next.range.start as usize);
        let own = text.get(origin.range.start as usize..from as usize);
        if own.is_some_and(|own| own.ends_with(char::is_whitespace)) {
            continue;
        }
        let rest = text.get(from as usize..to).unwrap_or_default();
        // The last object in it, and whether nobody sees that one
        let mut last = (None, false);
        for (at, c) in rest.char_indices() {
            let id = origin.paragraph.node_at(from + at as u32);
            let is_leader = || {
                let node = id.and_then(|id| fo.get(id));
                node.is_some_and(|node| matches!(node.data, FoNodeData::Leader))
            };
            if c.is_whitespace() || c == '\u{FFFC}' && is_leader() {
                found.push((*origin).clone());
                break;
            }
            // Images have no text, and control characters are not seen.
            if !(c == '\u{FFFC}' || c == '\u{AD}' || is_control(c)) {
                if last.0 != id {
                    last = (id, is_hidden(fo, id) || is_decoration(fo, id));
                }
                if !last.1 {
                    break;
                }
            }
        }
    }
    found
}

/// Whether `visibility` hides a text
fn is_hidden(fo: &FoTree, id: Option<NodeId>) -> bool {
    let (_, node) = ancestors(fo, id).next().unzip();
    let around = node.and_then(FoNode::parent).and_then(|id| fo.get(id));
    let styled = match node.map(|node| &node.data) {
        Some(FoNodeData::Text(_)) => around,
        _ => node,
    };
    styled.is_some_and(|node| !is_visible(&node.style))
}

/// Whether an object is no part of the content because the document says so
fn is_decoration(fo: &FoTree, id: Option<NodeId>) -> bool {
    ancestors(fo, id).any(|(_, node)| role(node) == Some(ARTIFACT))
}

/// Whether a character only directs the bidi algorithm or the ends of lines
fn is_control(c: char) -> bool {
    matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}')
}
