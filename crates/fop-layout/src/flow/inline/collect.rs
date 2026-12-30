//! The text of a paragraph, collected from inline objects of any depth

use super::graphic::Graphic;
use super::items::{InlineKind, Object, Paragraph, ParagraphText, Piece, Slot};
use super::leader;
use super::metrics::{set_reach, BlockLines};
use super::slot::Numbers;
use super::white_space::{is_line_end, linefeed, treat, Removed, RemovedCounts, Unit, UnitKind};
use crate::area::{LinkTarget, Origins};
use crate::events::{CONTENT_OVERFLOW, MISPLACED_NOTE};
use crate::flow::block::source::window::{inline_container, Around, Surroundings};
use crate::flow::block::Anchor;
use crate::flow::element::Elastic;
use crate::flow::frame::{Edge, Frame, FrameId, FrameKind, SpaceSpec};
use crate::flow::page::inserts::{InsertKind, Note};
use crate::flow::page::number::NumberFormat;
use crate::flow::reference::check_citation;
use crate::flow::style::{base_direction, inline_edges, inline_spaces, FontStyles};
use crate::flow::tree::{
    anchors, anchors_within, is_block_level, page_sequence, FrameIds, Visit, Walk,
};
use crate::flow::unsupported::is_reported;
use crate::flow::Mpt;
use crate::Services;
use fop_context::{Event, EventId, Severity};
use fop_core::style::{
    Direction, Float, Keep, LinefeedTreatment, Overflow, SuppressAtLineBreak, TextTransform,
    UnicodeBidi,
};
use fop_core::{ComputedStyle, FoNode, FoNodeData, FoTree, NodeId, Result};
use fop_fonts::{JustifyRule, LineBreakRule, ParagraphInput, TextSpan, TextStyle};
use fop_resources::{uri_specification, ImageError, ImageFormat, ImageId};
use fop_types::{DiagnosticCode, Length};
use fop_types::{NumberMap, NumberSet};
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

/// The end of an embedding or override of the bidi algorithm
const POP: char = '\u{202C}';

/// What stands for an object in the text
const OBJECT: &str = "\u{FFFC}";

/// The text between two blocks
#[derive(Clone, Debug)]
pub struct Collected {
    /// The text and its pieces
    pub text: Arc<ParagraphText>,
    /// The frame of kind [`FrameKind::Inline`] that stands for the paragraph
    pub frame: Arc<Frame>,
    /// The side floats in it, in the order of the text
    pub floats: Vec<FloatAt>,
}

/// An `fo:float` in a paragraph
#[derive(Clone, Debug)]
pub struct FloatAt {
    /// The byte of the text that follows it
    pub offset: u32,
    /// The `fo:float`
    pub node: NodeId,
    /// Its style there
    pub style: Arc<ComputedStyle>,
    /// Where the link around it leads
    pub link: Option<LinkTarget>,
}

/// An inline object that has begun
#[derive(Clone, Debug)]
struct Open {
    node: NodeId,
    frame: Arc<Frame>,
    /// The control character that begins its embedding or override
    bidi: Option<char>,
    /// Whether a piece hangs on it
    used: bool,
}

/// A piece before the white space is treated
#[derive(Debug)]
struct Draft {
    frame: Arc<Frame>,
    kind: InlineKind,
    style: Arc<TextStyle>,
    len: Elastic,
    object: Option<Arc<Object>>,
    /// What is in front of it and has its place elsewhere
    away: Option<Away>,
}

/// Something in the text that has its place elsewhere
#[derive(Debug)]
enum Away {
    /// A side float
    Float(FloatAt),
    /// A footnote or before-float
    Note(Arc<Note>),
}

/// Collects the paragraphs of one block
///
/// There are several if other blocks stand between them. An inline around such a
/// block goes on after it: its frame keeps the [`FrameId`], and it has its start
/// edge before the block and its end edge after it.
///
/// A collector borrows nothing, so that a generator can keep one for each open
/// block while it lays out what is inside of them.
#[derive(Clone, Debug)]
pub struct Collector {
    /// What percentages refer to
    base: Length,
    /// The `fo:block` or other object that the text is in
    block: NodeId,
    block_style: Arc<ComputedStyle>,
    block_frame: Option<Arc<Frame>>,
    /// Where the link around the block leads
    link: Option<LinkTarget>,
    /// Whether the text is what a leader repeats
    in_leader: bool,
    /// What is known of the areas around
    surroundings: Surroundings,
    open: Vec<Open>,
    /// The `fo:initial-property-set` for the first line of the paragraph that comes next
    first_line: Option<NodeId>,
}

/// What a [`Collector`] needs from the page sequence
#[derive(Debug)]
pub struct Sources<'c> {
    /// Fonts, limits and events
    pub services: Services<'c>,
    /// The numbers of the frames, shared by the whole page sequence
    pub ids: &'c mut FrameIds,
    /// Which `fo:marker` each `fo:retrieve-marker` shows; the others show nothing
    pub markers: &'c HashMap<NodeId, NodeId>,
    /// The page numbers that are known. The others get reserved text.
    pub numbers: Numbers<'c>,
}

/// One paragraph of a [`Collector`] while its text is collected
#[derive(Debug)]
struct Gather<'g> {
    services: Services<'g>,
    ids: &'g mut FrameIds,
    markers: &'g HashMap<NodeId, NodeId>,
    numbers: Numbers<'g>,
    /// What stays from one paragraph to the next
    all: &'g mut Collector,
    /// The frame that stands for the paragraph
    root: Arc<Frame>,
    drafts: Vec<Draft>,
    units: Vec<Unit>,
    removed: RemovedCounts,
    /// Whether the character before was part of a word, for `text-transform`
    in_word: bool,
    /// Where the links lead that are open here
    links: NumberMap<NodeId, LinkTarget>,
    /// The starts of the objects around the next block that have had no content yet. The
    /// last piece has them as well.
    begun: Vec<Anchor>,
}

impl Collector {
    /// A collector for the text in a block.
    ///
    /// `block` is the block with the style that it has where it is laid out, and
    /// `frame` its frame. Percentages of paddings and spaces refer to the width
    /// `base`.
    #[must_use]
    pub fn new(
        block: (NodeId, Arc<ComputedStyle>),
        frame: Option<&Arc<Frame>>,
        base: Length,
    ) -> Self {
        let (block, block_style) = block;
        Self {
            base,
            block,
            block_style,
            block_frame: frame.cloned(),
            link: None,
            in_leader: false,
            surroundings: Surroundings::default(),
            open: Vec::new(),
            first_line: None,
        }
    }

    /// Goes on in the frame that the block has at another width. Percentages refer to
    /// `base` from here on.
    ///
    /// Inline objects that are open get their place in it with the next paragraph.
    pub fn resize(&mut self, frame: &Arc<Frame>, base: Length, surroundings: Surroundings) {
        self.surroundings = surroundings;
        self.block_frame = Some(Arc::clone(frame));
        self.base = base;
    }

    /// The same collector for a block in an `fo:basic-link`: all lines of it are links. For
    /// a block in another one the value comes from [`Collector::link`] of that.
    #[must_use]
    pub fn with_link(mut self, link: Option<LinkTarget>) -> Self {
        self.link = link;
        self
    }

    /// Where the innermost link leads that is around the place where the collector is
    #[must_use]
    pub fn link(&self, tree: &FoTree) -> Option<LinkTarget> {
        let mut nodes = self
            .open
            .iter()
            .rev()
            .filter_map(|open| tree.get(open.node));
        let inner = nodes.find_map(|node| link_target(&node.data));
        inner.or_else(|| self.link.clone())
    }

    /// The innermost frame around the place where the collector is. A block that
    /// ends a paragraph is inside of it.
    #[must_use]
    pub fn frame(&self) -> Option<&Arc<Frame>> {
        let inline = self.open.last().map(|open| &open.frame);
        inline.or(self.block_frame.as_ref())
    }

    /// The same as [`Self::paragraph`] for the first paragraph of a block with an
    /// `fo:initial-property-set`. The second result is that paragraph as its first line shows
    /// it: all of it is in an inline object with the properties of `set` (6.6.4).
    ///
    /// # Errors
    ///
    /// Those of [`Self::paragraph`]
    pub fn paragraph_with_first_line(
        &mut self,
        set: NodeId,
        walk: &mut Walk<'_>,
        sources: &mut Sources<'_>,
    ) -> Result<Option<(Collected, Option<Collected>)>> {
        let mut again = walk.in_first_line(set);
        let mut other = self.clone();
        self.first_line = Some(set);
        let collected = self.paragraph(walk, sources);
        self.first_line = None;
        let Some(collected) = collected? else {
            return Ok(None);
        };
        let first = if collected.text.is_empty() {
            None
        } else {
            other.first_line = Some(set);
            other.paragraph(&mut again, sources)?
        };
        Ok(Some((collected, first)))
    }

    /// Collects the text up to the next block or to the end of this one.
    ///
    /// The walk is inside of the block: its [`Visit::Enter`] has been taken, or the
    /// walk began [there](Walk::inside). It stops
    ///
    /// - before the [`Visit::Enter`] of a block, which the caller has to take with
    ///   all that is inside of that block before it goes on here. Another collector
    ///   can do so with the same walk, and has to if the block is in a marker,
    ///   because the walk knows the styles that it has there;
    /// - before the [`Visit::Leave`] of the block of this collector;
    /// - at the end of the walk.
    ///
    /// `None` means that there is nothing at all in between. The text can be
    /// [empty](ParagraphText::is_empty) if there are only ids and markers.
    ///
    /// # Errors
    ///
    /// If the job has to stop, or if there is no font for the text
    pub fn paragraph(
        &mut self,
        walk: &mut Walk<'_>,
        sources: &mut Sources<'_>,
    ) -> Result<Option<Collected>> {
        let frame = self.block_frame.as_ref();
        let root = paragraph_frame(sources.ids, self.block, &self.block_style, frame);
        Gather {
            services: sources.services,
            ids: sources.ids,
            markers: sources.markers,
            numbers: sources.numbers,
            all: self,
            root,
            drafts: Vec::new(),
            units: Vec::new(),
            removed: RemovedCounts::default(),
            in_word: false,
            links: NumberMap::default(),
            begun: Vec::new(),
        }
        .run(walk)
    }
}

impl Gather<'_> {
    fn run(mut self, walk: &mut Walk<'_>) -> Result<Option<Collected>> {
        self.begin(walk.tree());
        self.begin_first_line(walk);
        while let Some(step) = walk.peek() {
            self.services.ctx.checkpoint()?;
            work(1);
            match step {
                Visit::Enter(_, node) if is_block_level(&node.data) => break,
                Visit::Enter(_, node)
                    if node.data == FoNodeData::FootnoteBody
                        && !self.all.in_leader
                        && !self.has_notes(walk) =>
                {
                    break;
                }
                Visit::Enter(id, node) => {
                    walk.next();
                    self.enter(walk, id, node)?;
                }
                Visit::Leave(id, _) if id == self.all.block => break,
                // What it stands for has begun before it and goes on.
                Visit::Leave(id, _) if Some(id) == self.all.first_line => {
                    walk.next();
                }
                Visit::Leave(id, _) => {
                    walk.next();
                    if self.all.open.last().is_some_and(|open| open.node == id) {
                        self.leave();
                    }
                }
            }
        }
        treat(&mut self.units, !self.all.in_leader, &mut self.removed);
        self.interrupt();
        self.finish(walk.tree())
    }

    /// Goes on with the objects that are open at the start of a paragraph.
    fn begin(&mut self, tree: &FoTree) {
        let mut parent = Arc::clone(&self.root);
        for open in &mut self.all.open {
            let start = open.used.then_some(0);
            open.frame = cut(&open.frame, start, &parent);
            open.used = false;
            parent = Arc::clone(&open.frame);
        }
        for open in &self.all.open {
            let data = tree.get(open.node).map(|node| &node.data);
            if let Some(target) = data.and_then(link_target) {
                self.links.insert(open.node, target);
            }
        }
        self.reopen_bidi();
    }

    /// Puts all of the paragraph into the object that an `fo:initial-property-set` stands for,
    /// if this is the first line. The object has both ends in that line (6.6.4).
    fn begin_first_line(&mut self, walk: &Walk<'_>) {
        let Some(set) = self.all.first_line else {
            return;
        };
        let Some(style) = walk.first_line_style(set).cloned() else {
            return;
        };
        self.open(walk.tree(), set, &style, true);
        if let Some(open) = self.all.open.last_mut() {
            let mut frame = Frame::clone(&open.frame);
            for edge in &mut frame.edge {
                (edge.retain_border, edge.retain_padding) = (true, true);
            }
            open.frame = Arc::new(frame);
        }
    }

    /// Whether footnotes and before-floats can go to the ends of the page. What the header or
    /// footer of a table retrieves is known when the breaks of the page have been chosen, and
    /// then it is too late.
    fn has_notes(&self, walk: &Walk<'_>) -> bool {
        self.all.surroundings.has_notes && !walk.is_in_table_marker()
    }

    fn style(&mut self, style: &Arc<ComputedStyle>) -> FontStyles {
        self.ids.styles.get(self.services.fonts, style)
    }

    fn enter<'t>(&mut self, walk: &mut Walk<'t>, id: NodeId, node: &'t FoNode) -> Result<()> {
        let style = Arc::clone(walk.style(id, node));
        match &node.data {
            FoNodeData::Text(text) => self.text(id, text, &style),
            FoNodeData::Character { character } => {
                self.open(walk.tree(), id, &style, true);
                self.character(id, *character, &style);
            }
            FoNodeData::PageNumber => {
                let sequence = walk.page_sequence(id);
                self.slot(walk.tree(), id, &style, Slot::PageNumber, sequence)?;
            }
            FoNodeData::PageNumberCitation { ref_id } => {
                let sequence = cited_sequence(walk, id, ref_id);
                self.slot(walk.tree(), id, &style, Slot::Citation(id), sequence)?;
            }
            FoNodeData::PageNumberCitationLast { ref_id } => {
                let sequence = cited_sequence(walk, id, ref_id);
                self.slot(walk.tree(), id, &style, Slot::CitationLast(id), sequence)?;
            }
            // It must not be inside of another one (6.6.9), where the patterns of both would
            // multiply.
            FoNodeData::Leader if self.all.in_leader => {
                self.report(node, "is left out inside of another fo:leader")?;
                walk.skip_content();
                self.open(walk.tree(), id, &style, false);
            }
            FoNodeData::Leader => {
                self.open_whole(walk.tree(), id, &style, true);
                self.leader(walk, id, &style)?;
            }
            FoNodeData::ExternalGraphic { src } => {
                self.open(walk.tree(), id, &style, true);
                self.external_graphic(walk.tree(), id, &style, src)?;
                walk.skip_content();
            }
            FoNodeData::InstreamForeignObject { foreign_xml } => {
                self.open(walk.tree(), id, &style, true);
                let image = self.services.foreign_image(walk.tree(), id, foreign_xml);
                let image = match image {
                    Some(image) => image,
                    None => {
                        self.unsupported(node)?;
                        Err(ImageError::UnsupportedFormat(ImageFormat::Unknown))
                    }
                };
                self.image(node, &style, image)?;
                walk.skip_content();
            }
            FoNodeData::Inline | FoNodeData::BasicLink { .. } => {
                if let Some(target) = link_target(&node.data) {
                    self.links.insert(id, target);
                }
                self.open(walk.tree(), id, &style, true);
                self.open_bidi(&style);
            }
            FoNodeData::BidiOverride => {
                self.open(walk.tree(), id, &style, false);
                self.open_bidi(&style);
            }
            FoNodeData::RetrieveMarker { .. } | FoNodeData::RetrieveTableMarker { .. } => {
                self.open(walk.tree(), id, &style, false);
                if let Some(&marker) = self.markers.get(&id) {
                    walk.retrieve(marker);
                }
            }
            FoNodeData::Footnote if self.all.in_leader => {
                self.report_as(node, " has no body: it is inside of an fo:leader")?;
                self.open(walk.tree(), id, &style, false);
            }
            FoNodeData::Footnote => {
                if !self.has_notes(walk) {
                    self.report_misplaced(node, "footnote")?;
                }
                self.open(walk.tree(), id, &style, false);
            }
            // The body is no part of the line. One that has no other place is laid out like
            // a block (6.12.3).
            FoNodeData::FootnoteBody => {
                if self.has_notes(walk) && !self.all.in_leader {
                    let link = self.all.link(walk.tree());
                    self.away(Away::Note(Arc::new(Note {
                        kind: InsertKind::Footnote,
                        node: id,
                        link,
                    })));
                }
                walk.skip_content();
            }
            // What a leader repeats has no reference-area (6.6.9).
            FoNodeData::InlineContainer if self.all.in_leader => {
                self.report(node, "is left out inside of an fo:leader")?;
                walk.skip_content();
                self.open(walk.tree(), id, &style, false);
            }
            FoNodeData::InlineContainer => {
                self.open(walk.tree(), id, &style, true);
                self.container(walk, id, node, &style)?;
                walk.skip_content();
            }
            FoNodeData::Float if self.all.in_leader => {
                self.report(node, "is left out inside of an fo:leader")?;
                walk.skip_content();
                self.open(walk.tree(), id, &style, false);
            }
            // Its content is in the flow then (7.19.2).
            FoNodeData::Float if style.position.float == Float::None => {
                self.open(walk.tree(), id, &style, false);
            }
            FoNodeData::Float if style.position.float != Float::Before => {
                let link = self.all.link(walk.tree());
                self.away(Away::Float(FloatAt {
                    offset: 0,
                    node: id,
                    style: Arc::clone(&style),
                    link,
                }));
                self.open(walk.tree(), id, &style, false);
                self.unbind();
                walk.skip_content();
            }
            FoNodeData::Float if self.has_notes(walk) => {
                let link = self.all.link(walk.tree());
                self.away(Away::Note(Arc::new(Note {
                    kind: InsertKind::BeforeFloat,
                    node: id,
                    link,
                })));
                self.open(walk.tree(), id, &style, false);
                self.unbind();
                walk.skip_content();
            }
            // Its content stays in the flow like that of one without a side.
            FoNodeData::Float => {
                self.report_misplaced(node, "before-float")?;
                self.open(walk.tree(), id, &style, false);
            }
            // It is in the styles of the first line.
            FoNodeData::InitialPropertySet if self.all.first_line == Some(id) => {
                walk.skip_content();
            }
            FoNodeData::ScalingValueCitation { .. } | FoNodeData::InitialPropertySet => {
                if !is_reported(&node.data) {
                    self.unsupported(node)?;
                }
                self.open_whole(walk.tree(), id, &style, false);
                walk.skip_content();
            }
            // Those without any effect are reported by the parser.
            FoNodeData::Marker { .. }
            | FoNodeData::MultiPropertySet
            | FoNodeData::ChangeBarBegin { .. }
            | FoNodeData::ChangeBarEnd { .. }
            | FoNodeData::UnsupportedElement { .. } => walk.skip_content(),
            // `fo:wrapper` and the like generate no areas, but have styles and ids.
            _ => self.open(walk.tree(), id, &style, false),
        }
        Ok(())
    }

    /// Reports an object that is left out.
    fn unsupported(&self, node: &FoNode) -> Result<()> {
        self.report(node, "has no effect on the output yet")
    }

    fn report(&self, node: &FoNode, what: &str) -> Result<()> {
        self.report_as(node, &format!(": this formatting object {what}"))
    }

    /// Reports a footnote or before-float that cannot be taken out of the flow.
    fn report_misplaced(&self, node: &FoNode, what: &str) -> Result<()> {
        let what = format!(" is laid out where it is: a {what} is not allowed there");
        self.report_event(MISPLACED_NOTE, node, &what)
    }

    fn report_as(&self, node: &FoNode, what: &str) -> Result<()> {
        self.report_event(DiagnosticCode::UnsupportedElement.event_id(), node, what)
    }

    fn report_event(&self, id: EventId, node: &FoNode, what: &str) -> Result<()> {
        let name = node.data.element_name();
        let event = Event::new(id, Severity::Warning, format!("fo:{name}{what}"));
        let event = event.with_param("element", name).at(node.location);
        Ok(self.services.ctx.report(event)?)
    }

    /// Makes the frame of an inline object. Borders, spaces and keeps count only for
    /// objects that generate areas of their own.
    fn open(&mut self, tree: &FoTree, node: NodeId, style: &Arc<ComputedStyle>, areas: bool) {
        let id = self.ids.assign();
        let parent = self.all.open.last().map_or(&self.root, |open| &open.frame);
        let (inline, style) = (FrameKind::Inline, Arc::clone(style));
        let mut frame = Frame::new(id, node, style, inline, Some(parent));
        frame.anchors = anchors(tree, node);
        let mut keep_together = Keep::default();
        if areas {
            frame.space = inline_spaces(&frame.style, self.all.base);
            frame.edge = inline_edges(&frame.style, self.all.base);
            frame.keep_next = frame.style.breaks.keep_with_next;
            frame.keep_previous = frame.style.breaks.keep_with_previous;
            keep_together = frame.style.stacking.keep_together;
        }
        self.all.open.push(Open {
            node,
            frame: frame.seal(keep_together),
            bidi: None,
            used: false,
        });
    }

    /// The same for an object whose content is left out or has no place of its own.
    /// References to what is in it lead to the object.
    fn open_whole(&mut self, tree: &FoTree, node: NodeId, style: &Arc<ComputedStyle>, areas: bool) {
        self.open(tree, node, style, areas);
        self.bind(anchors_within(tree, node));
    }

    /// Adds ids to those of the innermost object, which has no content yet.
    fn bind(&mut self, anchors: Vec<Anchor>) {
        if let Some(open) = self.all.open.last_mut().filter(|_| !anchors.is_empty()) {
            let mut frame = Frame::clone(&open.frame);
            frame.anchors.extend(anchors);
            open.frame = Arc::new(frame);
        }
    }

    /// Takes the ids from the innermost object, because it has a box of its own elsewhere.
    fn unbind(&mut self) {
        if let Some(open) = self.all.open.last_mut() {
            let mut frame = Frame::clone(&open.frame);
            frame.anchors.clear();
            open.frame = Arc::new(frame);
        }
    }

    /// Notes something that has its place elsewhere. It is no content of the object that it
    /// is in, so that this is as empty as before; see [`Self::control`].
    fn away(&mut self, away: Away) {
        let frame = self.inner();
        let style_of_text = self.style(&frame.style).normal;
        self.drafts.push(Draft {
            style: style_of_text,
            frame,
            kind: InlineKind::Text,
            len: Elastic::ZERO,
            object: None,
            away: Some(away),
        });
    }

    /// Ends the innermost object. If it is empty, a piece without text stands for
    /// what is bound to it.
    fn leave(&mut self) {
        let Some(open) = self.all.open.pop() else {
            return;
        };
        if let Some(control) = open.bidi {
            let last = self.units.last();
            if last.is_some_and(|unit| unit.kind == UnitKind::Control && unit.c == control) {
                self.units.pop();
            } else {
                self.control(&open.frame, POP);
            }
        }
        let mut used = open.used;
        if !used && has_marks(&open.frame) {
            // Only a control character has been there if there is a piece.
            let last = self.drafts.last();
            if !last.is_some_and(|draft| Arc::ptr_eq(&draft.frame, &open.frame)) {
                let style = self.style(&open.frame.style).normal;
                self.draft(&open.frame, InlineKind::Nothing, &style, Elastic::ZERO);
            }
            used = true;
        }
        if let Some(outer) = self.all.open.last_mut() {
            outer.used |= used;
        }
    }

    /// Ends a paragraph at a block inside of inline objects: the pieces before it
    /// have the start edges of these objects, but not their end edges.
    ///
    /// White space that has been removed is no content of an object.
    fn interrupt(&mut self) {
        let opens = self.all.open.iter().zip(1..);
        let opens: NumberMap<FrameId, usize> = opens.map(|(open, n)| (open.frame.id, n)).collect();
        if opens.is_empty() {
            return;
        }
        let mut seen = vec![false; self.drafts.len()];
        for unit in &self.units {
            seen[unit.piece as usize] |= unit.kind != UnitKind::Control;
        }
        // How many of the open objects are around a piece, and around any content
        let mut depths = Vec::with_capacity(self.drafts.len());
        let mut used = 0;
        for (draft, seen) in self.drafts.iter().zip(seen) {
            let mut content = seen || draft.kind != InlineKind::Text;
            let mut frame = Some(&draft.frame);
            let mut depth = 0;
            while let Some(around) = frame {
                work(1);
                if let Some(&number) = opens.get(&around.id) {
                    depth = number;
                    break;
                }
                content |= has_marks(around);
                frame = around.around();
            }
            if content {
                used = used.max(depth);
            }
            depths.push(depth);
        }
        for (open, number) in self.all.open.iter_mut().zip(1..) {
            open.used = number <= used;
        }
        let outer = used.checked_sub(1).and_then(|at| self.all.open.get(at));
        let outer = outer.map_or(&self.root, |open| &open.frame);
        for (draft, depth) in self.drafts.iter_mut().zip(depths) {
            if depth > used {
                draft.frame = Arc::clone(outer);
            }
        }
        self.begin_marks();
        if used == 0 {
            return;
        }
        let mut changed: NumberMap<FrameId, Arc<Frame>> = NumberMap::default();
        let mut parent = Arc::clone(&self.root);
        for open in self.all.open.iter().take_while(|open| open.used) {
            // That of a first line ends with it.
            let side = (Some(open.node) != self.all.first_line).then_some(1);
            parent = cut(&open.frame, side, &parent);
            changed.insert(open.frame.id, Arc::clone(&parent));
        }
        for draft in &mut self.drafts {
            // Out to a frame that is known, and back
            let mut inner = Vec::new();
            let mut frame = &draft.frame;
            let known = loop {
                work(1);
                if let Some(known) = changed.get(&frame.id) {
                    break Some(known);
                }
                let Some(around) = frame.around() else {
                    break None;
                };
                inner.push(frame);
                frame = around;
            };
            let Some(mut parent) = known.cloned() else {
                continue;
            };
            for frame in inner.into_iter().rev() {
                parent = cut(frame, None, &parent);
                changed.insert(frame.id, Arc::clone(&parent));
            }
            draft.frame = parent;
        }
    }

    /// Puts the ids and markers of objects that have had no content yet before the
    /// block that comes now; a reference to them leads to its start, not to what
    /// follows it. Their edges wait for content. If there is text before the block,
    /// [`Self::finish`] takes them out of it again.
    fn begin_marks(&mut self) {
        let mut parent = Arc::clone(&self.root);
        let mut style = None;
        for open in &mut self.all.open {
            if open.used {
                parent = Arc::clone(&open.frame);
                continue;
            }
            let (starts, others): (Vec<_>, Vec<_>) = open
                .frame
                .anchors
                .iter()
                .partition(|anchor| anchor.is_start());
            if starts.is_empty() {
                continue;
            }
            let frame = &open.frame;
            let (id, style_of) = (frame.id, Arc::clone(&frame.style));
            let mut mark = Frame::new(id, frame.node, style_of, frame.kind, Some(&parent));
            self.begun.extend(&starts);
            mark.anchors = starts;
            parent = mark.seal(Keep::default());
            style = Some(Arc::clone(&frame.style));
            let mut later = Frame::clone(frame);
            later.anchors = others;
            open.frame = Arc::new(later);
        }
        if let Some(style) = style {
            let style = self.style(&style).normal;
            self.drafts.push(Draft {
                frame: parent,
                kind: InlineKind::Nothing,
                style,
                len: Elastic::ZERO,
                object: None,
                away: None,
            });
        }
    }

    /// Adds a piece, and gives its number.
    fn draft(
        &mut self,
        frame: &Arc<Frame>,
        kind: InlineKind,
        style: &Arc<TextStyle>,
        len: Elastic,
    ) -> u32 {
        if let Some(open) = self.all.open.last_mut() {
            open.used = true;
        }
        self.drafts.push(Draft {
            frame: Arc::clone(frame),
            kind,
            style: Arc::clone(style),
            len,
            object: None,
            away: None,
        });
        // The fonts refuse a text of 4 GiB, and pieces need more than that.
        (self.drafts.len() - 1) as u32
    }

    /// The number of the piece for text in a frame: the last one if it fits
    fn text_piece(&mut self, frame: &Arc<Frame>, style: &Arc<TextStyle>) -> u32 {
        let fits = self.drafts.last().is_some_and(|draft| {
            matches!(draft.kind, InlineKind::Text)
                && Arc::ptr_eq(&draft.frame, frame)
                && Arc::ptr_eq(&draft.style, style)
        });
        if fits {
            return (self.drafts.len() - 1) as u32;
        }
        self.draft(frame, InlineKind::Text, style, Elastic::ZERO)
    }

    /// The frame for what comes next
    fn inner(&self) -> Arc<Frame> {
        Arc::clone(self.all.open.last().map_or(&self.root, |open| &open.frame))
    }

    fn text(&mut self, id: NodeId, text: &str, style: &Arc<ComputedStyle>) {
        let fonts = self.style(style);
        self.styled(id, text, style, &fonts, SuppressAtLineBreak::Auto);
    }

    fn character(&mut self, id: NodeId, character: char, style: &Arc<ComputedStyle>) {
        let inline = &style.inline;
        let treat = inline.treat_as_word_space;
        let mut fonts = self.style(style);
        fonts.normal = self.ids.styles.word_space(&fonts.normal, treat);
        fonts.small = fonts.small.map(|s| self.ids.styles.word_space(&s, treat));
        let text = character.encode_utf8(&mut [0; 4]).to_owned();
        self.styled(id, &text, style, &fonts, inline.suppress_at_line_break);
    }

    fn styled(
        &mut self,
        id: NodeId,
        text: &str,
        style: &Arc<ComputedStyle>,
        fonts: &FontStyles,
        suppress: SuppressAtLineBreak,
    ) {
        let frame = self.inner();
        let turkish = is_turkish(style.language.language.as_deref());
        // The letters on both sides of an ignored line feed are in one word.
        let mut text = Cow::from(text);
        if style.text.linefeed_treatment == LinefeedTreatment::Ignore && text.contains('\n') {
            let ignored = text.matches('\n').count() as u32;
            self.removed[Removed::Linefeed as usize] += ignored;
            text = text.replace('\n', "").into();
        }
        let is_paired = self.all.first_line.is_some();
        let continues = if is_paired {
            continuations(&text, style.text.transform, turkish, self.in_word)
        } else {
            Vec::new()
        };
        let text = transformed(&text, style.text.transform, turkish, &mut self.in_word);
        let embedded = self.all.open.iter().any(|open| open.bidi.is_some());
        // An accent has the size of its letter.
        let mut small_letter = false;
        for (number, c) in text.chars().enumerate() {
            work(1);
            let continues = continues.get(number).copied().unwrap_or_default();
            let Some(c) = linefeed(c, style.text.linefeed_treatment) else {
                continue;
            };
            small_letter = c.is_lowercase() || small_letter && is_accent(c);
            match &fonts.small {
                Some(small) if small_letter => {
                    let piece = self.text_piece(&frame, small);
                    for (number, c) in uppercase(c, turkish).enumerate() {
                        let mut unit = Unit::new(c, piece, &style.text, suppress).of(id);
                        unit.continues = continues || is_paired && number > 0;
                        self.units.push(unit);
                    }
                }
                _ => {
                    let piece = self.text_piece(&frame, &fonts.normal);
                    let mut unit = Unit::new(c, piece, &style.text, suppress).of(id);
                    unit.continues = continues;
                    self.units.push(unit);
                }
            }
            // The bidi algorithm ends all embeddings there (UAX #9, X8).
            if embedded && is_line_end(c) {
                self.reopen_bidi();
            }
        }
    }

    /// The number of a page, or text that stands for it as long as it is not known
    fn slot(
        &mut self,
        tree: &FoTree,
        id: NodeId,
        style: &Arc<ComputedStyle>,
        slot: Slot,
        sequence: Option<NodeId>,
    ) -> Result<()> {
        if let (Slot::Citation(id) | Slot::CitationLast(id), Some(_)) =
            (slot, self.numbers.references)
        {
            check_citation(self.services.ctx, tree, id)?;
        }
        self.open(tree, id, style, true);
        self.in_word = true;
        let known = self.numbers.text(slot, style);
        let text = known.unwrap_or_else(|| reserved(tree, sequence).into());
        let fonts = self.style(style);
        self.fixed(&text, InlineKind::Slot(slot), &fonts.normal, Elastic::ZERO);
        Ok(())
    }

    /// Adds a leader, and takes its content from the walk.
    fn leader(
        &mut self,
        walk: &mut Walk<'_>,
        id: NodeId,
        style: &Arc<ComputedStyle>,
    ) -> Result<()> {
        let mut content = None;
        if leader::has_content(style) {
            content = self.leader_content(walk, id, style)?;
            // A block inside of it has ended the content.
            while let Some(step) = walk.peek() {
                if matches!(step, Visit::Leave(at, _) if at == id) {
                    break;
                }
                walk.next();
            }
        } else {
            walk.skip_content();
        }
        let len = leader::length(style, self.all.base);
        let object = leader::object(style, self.all.base, content);
        self.object(InlineKind::Leader(id), style, len, object);
        Ok(())
    }

    /// The content of a leader as one line. It has no place on the page of its own, so
    /// it has no ids.
    fn leader_content(
        &mut self,
        walk: &mut Walk<'_>,
        id: NodeId,
        style: &Arc<ComputedStyle>,
    ) -> Result<Option<Paragraph>> {
        let mut sources = Sources {
            services: self.services,
            ids: &mut *self.ids,
            markers: self.markers,
            numbers: self.numbers,
        };
        let mut inner = Collector::new((id, Arc::clone(style)), None, self.all.base);
        inner.in_leader = true;
        let content = inner.paragraph(walk, &mut sources)?;
        // Spaces alone would be seen as little.
        let content = content.filter(|content| {
            let is_blank = content.text.shaped.text().trim().is_empty();
            !is_blank || !content.text.boxes.is_empty()
        });
        let content = content.map(|content| Paragraph::new(&content, self.services, Mpt::MAX));
        content.transpose()
    }

    fn external_graphic(
        &mut self,
        tree: &FoTree,
        id: NodeId,
        style: &Arc<ComputedStyle>,
        src: &str,
    ) -> Result<()> {
        let image = self.services.load_image(tree, id, src);
        match tree.get(id) {
            Some(node) => self.image(node, style, image),
            None => Ok(()),
        }
    }

    /// Adds a graphic with an image, whose problems have been reported.
    fn image(
        &mut self,
        node: &FoNode,
        style: &Arc<ComputedStyle>,
        image: std::result::Result<ImageId, ImageError>,
    ) -> Result<()> {
        let image = match image {
            Ok(image) => Some(image),
            Err(ImageError::Stopped(reason)) => return Err(reason.into()),
            Err(_) => None,
        };
        let info = image.and_then(|image| self.services.images.info(image));
        let size = info.map(|info| info.intrinsic_size(self.services.images.default_dpi()));
        self.graphic(node, style, image, size.unwrap_or_default())
    }

    /// Adds a graphic with this size of its own. One that cannot be shown keeps the room
    /// that the document gives it.
    fn graphic(
        &mut self,
        node: &FoNode,
        style: &Arc<ComputedStyle>,
        image: Option<ImageId>,
        size: (Length, Length),
    ) -> Result<()> {
        let graphic = Graphic::new(style, self.all.base, image, size);
        if graphic.width == 0 && graphic.inner == 0 {
            return Ok(());
        }
        let over = graphic.overflow();
        // `visible` asks for it, and `hidden` and `scroll` cut it off.
        let is_unexpected = match style.dimensions.overflow {
            Overflow::ErrorIfOverflow => over > 0,
            // Rounding can add something.
            Overflow::Auto => over > 1,
            _ => false,
        };
        if is_unexpected {
            let over = Length::from_mpt(over);
            let name = node.data.element_name();
            let message = format!("the image is {over} larger than the viewport of its fo:{name}");
            let event = Event::new(CONTENT_OVERFLOW, Severity::Warning, message);
            let event = event.with_param("element", name).at(node.location);
            self.services.ctx.report(event)?;
        }
        let kind = image.map_or(InlineKind::Blank, InlineKind::Image);
        let len = Elastic::rigid(graphic.width);
        self.object(kind, style, len, Some(Object::Graphic(graphic)));
        Ok(())
    }

    /// Adds an `fo:inline-container`, whose content is laid out here.
    fn container<'t>(
        &mut self,
        walk: &Walk<'t>,
        id: NodeId,
        node: &'t FoNode,
        style: &Arc<ComputedStyle>,
    ) -> Result<()> {
        let link = self.all.link(walk.tree());
        let (surroundings, base) = (self.all.surroundings, self.all.base.to_mpt());
        let around = self.all.block_style.language.writing_mode;
        let mut sources = Sources {
            services: self.services,
            ids: &mut *self.ids,
            markers: self.markers,
            numbers: self.numbers,
        };
        let object = (id, Arc::clone(style));
        let around = Around {
            surroundings,
            link,
            base,
            mode: around,
        };
        let container = inline_container(walk, object, node, around, &mut sources)?;
        let len = Elastic::rigid(container.viewport.size[0]);
        let viewport = Arc::clone(&container.viewport);
        let object = Some(Object::Container(container));
        self.object(InlineKind::Container, style, len, object);
        // What is cited in it is cited in its line.
        for note in viewport.list.notes_in(0..viewport.list.len()) {
            self.away(Away::Note(Arc::clone(note)));
        }
        Ok(())
    }

    /// Adds an object that is one character of the text.
    fn object(
        &mut self,
        kind: InlineKind,
        style: &Arc<ComputedStyle>,
        len: Elastic,
        object: Option<Object>,
    ) {
        self.in_word = false;
        let fonts = self.style(style);
        self.fixed(OBJECT, kind, &fonts.normal, len);
        if let Some(draft) = self.drafts.last_mut() {
            draft.object = object.map(Arc::new);
        }
    }

    fn fixed(&mut self, text: &str, kind: InlineKind, style: &Arc<TextStyle>, len: Elastic) {
        let frame = self.inner();
        let piece = self.draft(&frame, kind, style, len);
        let units = text.chars();
        let units = units.map(|c| Unit::kept(c, piece, UnitKind::Fixed).of(frame.node));
        self.units.extend(units);
    }

    /// Begins the embedding or override that `unicode-bidi` asks for (7.29.6).
    fn open_bidi(&mut self, style: &ComputedStyle) {
        let from_right = style.language.direction == Direction::Rtl;
        let control = match (style.inline.unicode_bidi, from_right) {
            (UnicodeBidi::Normal, _) => return,
            (UnicodeBidi::Embed, false) => '\u{202A}',
            (UnicodeBidi::Embed, true) => '\u{202B}',
            (UnicodeBidi::BidiOverride, false) => '\u{202D}',
            (UnicodeBidi::BidiOverride, true) => '\u{202E}',
        };
        if let Some(open) = self.all.open.last_mut() {
            open.bidi = Some(control);
        }
        let frame = self.inner();
        self.control(&frame, control);
    }

    fn reopen_bidi(&mut self) {
        let controls: Vec<char> = self.all.open.iter().filter_map(|open| open.bidi).collect();
        let frame = self.inner();
        for control in controls {
            self.control(&frame, control);
        }
    }

    /// Adds a control character. It is no content: an object with nothing else is
    /// empty.
    fn control(&mut self, frame: &Arc<Frame>, control: char) {
        let used = self.all.open.last().map(|open| open.used);
        let style = self.style(&frame.style).normal;
        let piece = self.text_piece(frame, &style);
        self.units
            .push(Unit::kept(control, piece, UnitKind::Control));
        if let (Some(open), Some(used)) = (self.all.open.last_mut(), used) {
            open.used = used;
        }
    }

    /// Gives the text that is left to the fonts.
    fn finish(&mut self, tree: &FoTree) -> Result<Option<Collected>> {
        let mut units = std::mem::take(&mut self.units);
        let drafts = std::mem::take(&mut self.drafts);
        let removed = std::mem::take(&mut self.removed);
        // Control characters alone are neither a paragraph nor a line of one.
        let content = units
            .iter()
            .rposition(|unit| unit.kind != UnitKind::Control);
        match content {
            Some(last) if is_line_end(units[last].c) => units.truncate(last + 1),
            Some(_) => {}
            None => units.clear(),
        }

        let mut text = String::with_capacity(units.len());
        let mut vanishing = [Vec::new(), Vec::new()];
        let mut continues = Vec::new();
        let mut origins: Vec<(u32, NodeId)> = Vec::new();
        let mut pieces = Vec::with_capacity(drafts.len());
        let mut spans = Vec::with_capacity(drafts.len());
        // An object is where its content is, not at white space that has been removed.
        let mut seen = vec![false; drafts.len()];
        for unit in &units {
            seen[unit.piece as usize] = true;
        }
        let mut known = NumberSet::default();
        for (draft, seen) in drafts.iter().zip(seen) {
            if seen || draft.kind != InlineKind::Text {
                adds_marks(&draft.frame, &mut known);
            }
        }
        let mut units = units.into_iter().peekable();
        let (mut floats, mut notes) = (Vec::new(), Vec::new());
        for (number, mut draft) in drafts.into_iter().enumerate() {
            let start = text.len() as u32;
            if let Some(away) = draft.away.take() {
                match away {
                    Away::Float(float) => floats.push(FloatAt {
                        offset: start,
                        ..float
                    }),
                    Away::Note(note) => notes.push((start, note)),
                }
                // Nothing else can stand for them without any text.
                if units.peek().is_none() && pieces.is_empty() {
                    draft.kind = InlineKind::Nothing;
                }
            }
            while let Some(unit) = units.next_if(|unit| unit.piece as usize == number) {
                let at = text.len() as u32;
                if let Some(source) = unit.source {
                    if origins.last().is_none_or(|(_, last)| *last != source) {
                        origins.push((at, source));
                    }
                }
                text.push(unit.c);
                let end = text.len() as u32;
                if unit.continues {
                    continues.push(at);
                }
                let vanishes = if self.all.in_leader {
                    [unit.is_empty(); 2]
                } else {
                    [unit.vanishes_at_start(), unit.vanishes_at_end()]
                };
                for (ranges, vanishes) in vanishing.iter_mut().zip(vanishes) {
                    extend(ranges, vanishes.then_some(at..end));
                }
            }
            let range = start..text.len() as u32;
            let mut kind = draft.kind;
            if range.is_empty() && kind == InlineKind::Text {
                // All of its text was white space. The edges and ids of objects without
                // anything else stay.
                if !adds_marks(&draft.frame, &mut known) {
                    continue;
                }
                kind = InlineKind::Nothing;
            }
            spans.push(TextSpan {
                range: range.clone(),
                style: draft.style,
            });
            pieces.push(Piece {
                frame: draft.frame,
                range,
                kind,
                len: draft.len,
                above: 0,
                below: 0,
                hung: [None; 2],
                edge: None,
                shift: 0,
                object: draft.object,
            });
        }
        if pieces.is_empty() {
            return Ok(None);
        }
        // Without a line there is no other place for what is bound to objects.
        let mut begun = Vec::new();
        let mut ended = NumberSet::default();
        let others = pieces.len() - usize::from(!self.begun.is_empty());
        if let Some(first) = pieces[..others].iter().position(is_visible) {
            if others < pieces.len() {
                // The block can be on another page than the line.
                begun = std::mem::take(&mut self.begun);
                pieces.pop();
                spans.pop();
            }
            ended = ended_before(&pieces[..=first]);
        }

        let services = self.services;
        let block = &self.all.block_style;
        let boxes = {
            let styles = (&mut self.ids.styles, services.fonts);
            set_reach(&mut pieces, block, self.all.base, tree, styles)
        };
        let edged = pieces.iter().any(|piece| piece.hung != [None; 2]);
        let edged = edged.then(|| {
            let metrics = self.ids.styles.metrics(services.fonts, block);
            BlockLines::new(metrics, block)
        });
        let has_elastic_leader = pieces.iter().any(|piece| {
            matches!(piece.kind, InlineKind::Leader(_)) && piece.len.min < piece.len.opt
        });
        let word_breaks = super::hyphenate::word_breaks(&text, &pieces, tree, services)?;
        let input = ParagraphInput {
            text: &text,
            spans: &spans,
            base_direction: base_direction(&self.all.block_style),
            line_break: LineBreakRule::default(),
            word_breaks: &word_breaks,
        };
        let shaped = services.fonts.shape_paragraph(services.ctx, &input)?;
        let [at_start, at_end] = vanishing;
        let origins = Arc::new(Origins {
            text: Arc::clone(shaped.text()),
            nodes: origins,
        });
        let text = Arc::new(ParagraphText {
            shaped,
            origins,
            pieces,
            rule: self.rule()?,
            removed,
            at_start,
            at_end,
            boxes,
            edged,
            links: std::mem::take(&mut self.links),
            has_elastic_leader,
            link: self.all.link.clone(),
            ended,
            begun,
            notes,
            continues,
        });
        Ok(Some(Collected {
            text,
            frame: Arc::clone(&self.root),
            floats,
        }))
    }

    /// The room that justification may add at each gap: half a space of the font
    /// of the block, and an eighth of an em between ideographs
    fn rule(&mut self) -> Result<JustifyRule> {
        let block = Arc::clone(&self.all.block_style);
        let space = self.ids.styles.space(self.services, &block)?;
        Ok(JustifyRule {
            space: Length::from_mpt(space.to_mpt() / 2),
            ideograph: Length::from_mpt(block.font.size.to_mpt() / 8),
        })
    }
}

/// The frame for text directly in a block. Its keep is that of the block, which
/// may ask for a single line.
fn paragraph_frame(
    ids: &mut FrameIds,
    block: NodeId,
    style: &Arc<ComputedStyle>,
    parent: Option<&Arc<Frame>>,
) -> Arc<Frame> {
    let keep = style.stacking.keep_together;
    Frame::new(
        ids.assign(),
        block,
        Arc::clone(style),
        FrameKind::Inline,
        parent,
    )
    .seal(keep)
}

/// Where an `fo:basic-link` leads: to the external destination if it has both, which is an
/// error of the document (6.9.2)
fn link_target(data: &FoNodeData) -> Option<LinkTarget> {
    let FoNodeData::BasicLink {
        internal_destination,
        external_destination,
    } = data
    else {
        return None;
    };
    let given = |value: &Option<String>| {
        let value = value.as_deref().map(str::trim);
        value.filter(|value| !value.is_empty()).map(str::to_owned)
    };
    if let Some(uri) = given(external_destination) {
        return Some(LinkTarget::Uri(uri_specification(&uri).into()));
    }
    given(internal_destination).map(|id| LinkTarget::Id(id.into()))
}

/// The same frame around another one, and broken by a block at one side
///
/// What it has at a line end there is only what is retained.
fn cut(frame: &Frame, side: Option<usize>, parent: &Arc<Frame>) -> Arc<Frame> {
    let mut part = frame.clone();
    part.parent = Some(Arc::clone(parent));
    let before = part.keep_together;
    if let Some(side) = side {
        let edge = &mut part.edge[side];
        *edge = Edge {
            border: if edge.retain_border { edge.border } else { 0 },
            padding: if edge.retain_padding { edge.padding } else { 0 },
            ..*edge
        };
        part.space[side] = SpaceSpec::NONE;
        if side == 0 {
            part.keep_previous = Keep::default();
        } else {
            part.keep_next = Keep::default();
        }
        let is_away = |anchor: &Anchor| anchor.is_start() == (side == 0);
        let away = part.anchors.iter().copied().filter(is_away);
        let away: Vec<NodeId> = away.filter_map(|anchor| anchor.marker()).collect();
        part.anchors.retain(|anchor| !is_away(anchor));
        for marker in away {
            if !part.anchors.iter().any(|a| a.marker() == Some(marker)) {
                part.anchors.push(Anchor::MarkerWithin(marker));
            }
        }
    }
    // Only a frame that adds a condition of its own gets it again.
    let outer = frame.around().map(|around| around.keep_together);
    let own = outer.is_none_or(|outer| outer != before);
    let keep = frame.style.stacking.keep_together;
    part.seal(if own { keep } else { Keep::default() })
}

/// Whether an empty inline with this frame leaves something on its line
fn has_marks(frame: &Frame) -> bool {
    let is_end = |anchor: &Anchor| !matches!(anchor, Anchor::MarkerWithin(_));
    frame.anchors.iter().any(is_end)
        || frame.edge.iter().any(|edge| !edge.is_empty())
        || frame.space.iter().any(|space| space.len != Elastic::ZERO)
}

/// Whether a piece has text or an edge of an object around it, so that it makes a line
fn is_visible(piece: &Piece) -> bool {
    let mut frames = std::iter::successors(Some(&piece.frame), |frame| frame.around());
    !piece.range.is_empty()
        || frames.any(|frame| {
            work(1);
            frame.edge.iter().any(|edge| !edge.is_empty())
        })
}

/// The ends of the objects that have begun before the paragraph and end before the last of
/// these pieces, which is the first that can be seen: a block was the last content of them.
fn ended_before(pieces: &[Piece]) -> NumberSet<Anchor> {
    let Some((first, before)) = pieces.split_last() else {
        return NumberSet::default();
    };
    if before.is_empty() {
        return NumberSet::default();
    }
    let around = std::iter::successors(Some(&first.frame), |frame| frame.around());
    let mut known: NumberSet<FrameId> = around.map(|frame| frame.id).collect();
    let mut ended = NumberSet::default();
    for piece in before {
        let mut next = Some(&piece.frame);
        while let Some(frame) = next.filter(|frame| known.insert(frame.id)) {
            work(1);
            // Objects that begin here as well are empty and stay in the line.
            if !frame.anchors.iter().any(Anchor::is_start) {
                ended.extend(&frame.anchors);
            }
            next = frame.around();
        }
    }
    ended
}

/// Adds a frame and those around it to the ones that have a piece. Tells whether one of
/// those that had none leaves something on its line.
fn adds_marks(frame: &Arc<Frame>, known: &mut NumberSet<FrameId>) -> bool {
    let mut found = false;
    let mut next = Some(frame);
    while let Some(frame) = next.filter(|frame| known.insert(frame.id)) {
        work(1);
        found |= has_marks(frame);
        next = frame.around();
    }
    found
}

/// Adds a range to others, as one with the last if they touch.
fn extend(ranges: &mut Vec<std::ops::Range<u32>>, range: Option<std::ops::Range<u32>>) {
    let Some(range) = range else {
        return;
    };
    match ranges.last_mut() {
        Some(last) if last.end == range.start => last.end = range.end,
        _ => ranges.push(range),
    }
}

/// The page sequence that formats the number of a cited page (6.6.11): that of the
/// object with the id, or, while no such object is known, that of the citation
fn cited_sequence(walk: &Walk<'_>, citation: NodeId, id: &str) -> Option<NodeId> {
    let tree = walk.tree();
    let cited = tree.id_registry().lookup_id(id.trim());
    cited
        .and_then(|cited| page_sequence(tree, cited))
        .or_else(|| walk.page_sequence(citation))
}

/// The text that is measured in the place of a page number: the widest one that is
/// likely, as the page sequence writes it
#[must_use]
pub fn reserved(tree: &FoTree, sequence: Option<NodeId>) -> String {
    let format = sequence.map(|sequence| NumberFormat::new(tree, sequence));
    format.unwrap_or_default().widest()
}

/// Whether small and capital letters are those of Turkish, with and without a dot
fn is_turkish(language: Option<&str>) -> bool {
    language.is_some_and(|language| {
        let language = language.split('-').next().unwrap_or_default();
        let mut tags = ["tr", "az"].iter();
        tags.any(|tag| language.eq_ignore_ascii_case(tag))
    })
}

fn uppercase(c: char, turkish: bool) -> impl Iterator<Item = char> {
    let dotted = (turkish && c == 'i').then_some('İ');
    let others = dotted.is_none().then(|| c.to_uppercase());
    dotted.into_iter().chain(others.into_iter().flatten())
}

/// `text-transform` (7.17.6)
///
/// `in_word` tells whether the text begins inside of a word, and then whether the
/// next one does.
fn transformed<'t>(
    text: &'t str,
    transform: TextTransform,
    turkish: bool,
    in_word: &mut bool,
) -> Cow<'t, str> {
    let mut inside = *in_word;
    let last = text.chars().rev().find(|&c| !is_inside(c));
    *in_word = last.map_or(inside, char::is_alphanumeric);
    match transform {
        TextTransform::None => text.into(),
        TextTransform::Uppercase => {
            let upper = text.chars().flat_map(|c| uppercase(c, turkish));
            upper.collect::<String>().into()
        }
        // This knows the sigma at the end of a word.
        TextTransform::Lowercase if turkish => text
            .replace('I', "ı")
            .replace('İ', "i")
            .to_lowercase()
            .into(),
        TextTransform::Lowercase => text.to_lowercase().into(),
        TextTransform::Capitalize => {
            let mut out = String::with_capacity(text.len());
            for c in text.chars() {
                if inside {
                    out.push(c);
                } else {
                    out.extend(uppercase(c, turkish));
                }
                if !is_inside(c) {
                    inside = c.is_alphanumeric();
                }
            }
            out.into()
        }
    }
}

/// Which characters of a [`transformed`] text belong to the same character of the document
/// as the one before them
fn continuations(
    text: &str,
    transform: TextTransform,
    turkish: bool,
    mut in_word: bool,
) -> Vec<bool> {
    let mut continues = Vec::with_capacity(text.len());
    for c in text.chars() {
        let letter = c.to_string();
        let letters = transformed(&letter, transform, turkish, &mut in_word);
        continues.extend(letters.chars().enumerate().map(|(number, _)| number > 0));
    }
    continues
}

/// Whether a character neither begins nor ends a word: an apostrophe, which can also
/// be a quotation mark before the first letter, a soft hyphen or an accent
fn is_inside(c: char) -> bool {
    matches!(c, '\'' | '’' | '\u{AD}') || is_accent(c)
}

/// The blocks of combining marks
fn is_accent(c: char) -> bool {
    matches!(c,
        '\u{300}'..='\u{36F}' | '\u{1AB0}'..='\u{1AFF}' | '\u{1DC0}'..='\u{1DFF}'
        | '\u{20D0}'..='\u{20FF}' | '\u{FE20}'..='\u{FE2F}')
}

#[cfg(not(test))]
pub(super) const fn work(_: u64) {}

/// Counts the work of a test, which has to grow no faster than the text.
#[cfg(test)]
pub(super) fn work(steps: u64) {
    WORK.with(|work| work.set(work.get() + steps));
}

#[cfg(test)]
thread_local! {
    pub(in crate::flow) static WORK: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(super) mod tests;
