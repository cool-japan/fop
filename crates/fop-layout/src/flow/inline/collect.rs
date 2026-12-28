//! The text of a paragraph, collected from inline objects of any depth

use super::items::{InlineKind, ParagraphText, Piece, Slot};
use super::white_space::{is_line_end, linefeed, treat, Removed, RemovedCounts, Unit, UnitKind};
use crate::flow::block::Anchor;
use crate::flow::element::Elastic;
use crate::flow::frame::{Edge, Frame, FrameId, FrameKind, SpaceSpec};
use crate::flow::style::{base_direction, inline_edges, inline_spaces, FontStyles, TextStyles};
use crate::flow::tree::{anchors, is_block_level, page_sequence, FrameIds, Visit, Walk};
use crate::Services;
use fop_context::{Event, Severity};
use fop_core::style::{Direction, Keep, SuppressAtLineBreak, TextTransform, UnicodeBidi};
use fop_core::{ComputedStyle, FoNode, FoNodeData, FoTree, NodeId, Result};
use fop_fonts::{JustifyRule, LineBreakRule, ParagraphInput, TextSpan, TextStyle};
use fop_types::{DiagnosticCode, Length};
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

/// The end of an embedding or override of the bidi algorithm
const POP: char = '\u{202C}';

/// What stands for an object in the text
const OBJECT: char = '\u{FFFC}';

/// The text between two blocks
#[derive(Clone, Debug)]
pub struct Collected {
    /// The text and its pieces
    pub text: Arc<ParagraphText>,
    /// The frame of kind [`FrameKind::Inline`] that stands for the paragraph
    pub frame: Arc<Frame>,
}

/// An inline object that has begun
#[derive(Debug)]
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
}

/// Collects the paragraphs of one block
///
/// There are several if other blocks stand between them. An inline around such a
/// block goes on after it: its frame keeps the [`FrameId`], and it has its start
/// edge before the block and its end edge after it.
#[derive(Debug)]
pub struct Collector<'c> {
    services: Services<'c>,
    ids: &'c mut FrameIds,
    markers: &'c HashMap<NodeId, NodeId>,
    styles: TextStyles<'c>,
    /// What percentages refer to
    base: Length,
    /// The `fo:block` or other object that the text is in
    block: NodeId,
    block_style: Arc<ComputedStyle>,
    block_frame: Option<Arc<Frame>>,
    /// The frame that stands for the paragraph
    root: Arc<Frame>,
    open: Vec<Open>,
    drafts: Vec<Draft>,
    units: Vec<Unit>,
    removed: RemovedCounts,
    /// Whether the character before was part of a word, for `text-transform`
    in_word: bool,
}

impl<'c> Collector<'c> {
    /// A collector for the text in a block.
    ///
    /// `block` is the block with the style that it has where it is laid out, and
    /// its frame. Percentages of paddings and spaces refer to the width `base`.
    /// `markers` tells which `fo:marker` each `fo:retrieve-marker` shows; the others
    /// show nothing.
    #[must_use]
    pub fn new(
        services: Services<'c>,
        ids: &'c mut FrameIds,
        markers: &'c HashMap<NodeId, NodeId>,
        block: (NodeId, Arc<ComputedStyle>),
        frame: Option<&Arc<Frame>>,
        base: Length,
    ) -> Self {
        let (block, block_style) = block;
        let root = paragraph_frame(ids, block, &block_style, frame);
        Self {
            services,
            ids,
            markers,
            styles: TextStyles::new(services.fonts),
            base,
            block,
            block_style,
            block_frame: frame.cloned(),
            root,
            open: Vec::new(),
            drafts: Vec::new(),
            units: Vec::new(),
            removed: RemovedCounts::default(),
            in_word: false,
        }
    }

    /// The innermost frame around the place where the collector is. A block that
    /// ends a paragraph is inside of it.
    #[must_use]
    pub fn frame(&self) -> Option<&Arc<Frame>> {
        let inline = self.open.last().map(|open| &open.frame);
        inline.or(self.block_frame.as_ref())
    }

    /// Collects the text up to the next block or to the end of the walk.
    ///
    /// The walk is [inside](Walk::inside) of the block. If [`Walk::peek`] gives a
    /// step after this, it is the beginning of a block; the caller has to take it
    /// with all that is inside of that block before it goes on here. `None` means
    /// that there is nothing at all before the block.
    ///
    /// # Errors
    ///
    /// If the job has to stop, or if there is no font for the text
    pub fn paragraph(&mut self, walk: &mut Walk<'_>) -> Result<Option<Collected>> {
        self.begin();
        while let Some(step) = walk.peek() {
            self.services.ctx.checkpoint()?;
            work(1);
            match step {
                Visit::Enter(_, node) if is_block_level(&node.data) => break,
                Visit::Enter(id, node) => {
                    walk.next();
                    self.enter(walk, id, node)?;
                }
                Visit::Leave(id, _) => {
                    walk.next();
                    if self.open.last().is_some_and(|open| open.node == id) {
                        self.leave();
                    }
                }
            }
        }
        self.interrupt();
        self.finish()
    }

    /// Goes on with the objects that are open at the start of a paragraph.
    fn begin(&mut self) {
        self.in_word = false;
        let block = &self.block_style;
        self.root = paragraph_frame(self.ids, self.block, block, self.block_frame.as_ref());
        let mut parent = Arc::clone(&self.root);
        for open in &mut self.open {
            let start = open.used.then_some(0);
            open.frame = cut(&open.frame, start, &parent);
            open.used = false;
            parent = Arc::clone(&open.frame);
        }
        self.reopen_bidi();
    }

    fn enter<'t>(&mut self, walk: &mut Walk<'t>, id: NodeId, node: &'t FoNode) -> Result<()> {
        let style = Arc::clone(walk.style(id, node));
        match &node.data {
            FoNodeData::Text(text) => self.text(text, &style, SuppressAtLineBreak::Auto),
            FoNodeData::Character { character } => {
                self.open(walk.tree(), id, &style, true);
                self.character(*character, &style);
            }
            FoNodeData::PageNumber => {
                let sequence = walk.page_sequence(id);
                self.slot(walk.tree(), id, &style, Slot::PageNumber, sequence);
            }
            FoNodeData::PageNumberCitation { ref_id } => {
                let sequence = cited_sequence(walk, id, ref_id);
                self.slot(walk.tree(), id, &style, Slot::Citation(id), sequence);
            }
            FoNodeData::PageNumberCitationLast { ref_id } => {
                let sequence = cited_sequence(walk, id, ref_id);
                self.slot(walk.tree(), id, &style, Slot::CitationLast(id), sequence);
            }
            FoNodeData::Leader => {
                self.open(walk.tree(), id, &style, true);
                self.leader(id, &style);
                walk.skip_content();
            }
            FoNodeData::Inline | FoNodeData::BasicLink { .. } => {
                self.open(walk.tree(), id, &style, true);
                self.open_bidi(&style);
            }
            FoNodeData::BidiOverride => {
                self.open(walk.tree(), id, &style, false);
                self.open_bidi(&style);
            }
            FoNodeData::RetrieveMarker { .. } => {
                self.open(walk.tree(), id, &style, false);
                if let Some(&marker) = self.markers.get(&id) {
                    walk.retrieve(marker);
                }
            }
            // The body is no part of the line.
            FoNodeData::Footnote => {
                self.unsupported(node)?;
                self.open(walk.tree(), id, &style, false);
            }
            FoNodeData::ExternalGraphic { .. }
            | FoNodeData::InstreamForeignObject { .. }
            | FoNodeData::InlineContainer
            | FoNodeData::ScalingValueCitation { .. }
            | FoNodeData::Float
            | FoNodeData::InitialPropertySet => {
                self.unsupported(node)?;
                self.open(walk.tree(), id, &style, false);
                walk.skip_content();
            }
            // Those without any effect are reported by the parser.
            FoNodeData::Marker { .. }
            | FoNodeData::FootnoteBody
            | FoNodeData::MultiPropertySet
            | FoNodeData::RetrieveTableMarker { .. }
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
        let name = node.data.element_name();
        let message = format!("fo:{name}: this formatting object has no effect on the output yet");
        let event = Event::new(
            DiagnosticCode::UnsupportedElement.event_id(),
            Severity::Warning,
            message,
        );
        let event = event.with_param("element", name).at(node.location);
        Ok(self.services.ctx.report(event)?)
    }

    /// Makes the frame of an inline object. Borders, spaces and keeps count only for
    /// objects that generate areas of their own.
    fn open(&mut self, tree: &FoTree, node: NodeId, style: &Arc<ComputedStyle>, areas: bool) {
        let id = self.ids.assign();
        let parent = self.open.last().map_or(&self.root, |open| &open.frame);
        let (inline, style) = (FrameKind::Inline, Arc::clone(style));
        let mut frame = Frame::new(id, node, style, inline, Some(parent));
        frame.anchors = anchors(tree, node);
        let mut keep_together = Keep::default();
        if areas {
            frame.space = inline_spaces(&frame.style, self.base);
            frame.edge = inline_edges(&frame.style, self.base);
            frame.keep_next = frame.style.breaks.keep_with_next;
            frame.keep_previous = frame.style.breaks.keep_with_previous;
            keep_together = frame.style.stacking.keep_together;
        }
        self.open.push(Open {
            node,
            frame: frame.seal(keep_together),
            bidi: None,
            used: false,
        });
    }

    /// Ends the innermost object. If it is empty, a piece without text stands for
    /// what is bound to it.
    fn leave(&mut self) {
        let Some(open) = self.open.pop() else {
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
                let style = self.styles.get(&open.frame.style).normal;
                self.draft(&open.frame, InlineKind::Nothing, &style, Elastic::ZERO);
            }
            used = true;
        }
        if let Some(outer) = self.open.last_mut() {
            outer.used |= used;
        }
    }

    /// Ends a paragraph at a block inside of inline objects: the pieces before it
    /// have the start edges of these objects, but not their end edges.
    fn interrupt(&mut self) {
        let mut used = false;
        for open in self.open.iter_mut().rev() {
            used |= open.used;
            open.used = used;
        }
        if !used {
            return;
        }
        let mut changed: HashMap<FrameId, Arc<Frame>> = HashMap::new();
        let mut parent = Arc::clone(&self.root);
        for open in self.open.iter().take_while(|open| open.used) {
            parent = cut(&open.frame, Some(1), &parent);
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

    /// Adds a piece, and gives its number.
    fn draft(
        &mut self,
        frame: &Arc<Frame>,
        kind: InlineKind,
        style: &Arc<TextStyle>,
        len: Elastic,
    ) -> u32 {
        if let Some(open) = self.open.last_mut() {
            open.used = true;
        }
        self.drafts.push(Draft {
            frame: Arc::clone(frame),
            kind,
            style: Arc::clone(style),
            len,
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
        Arc::clone(self.open.last().map_or(&self.root, |open| &open.frame))
    }

    fn text(&mut self, text: &str, style: &Arc<ComputedStyle>, suppress: SuppressAtLineBreak) {
        let fonts = self.styles.get(style);
        self.styled(text, style, &fonts, suppress);
    }

    fn character(&mut self, character: char, style: &Arc<ComputedStyle>) {
        let inline = &style.inline;
        let treat = inline.treat_as_word_space;
        let mut fonts = self.styles.get(style);
        fonts.normal = self.styles.word_space(&fonts.normal, treat);
        fonts.small = fonts.small.map(|s| self.styles.word_space(&s, treat));
        let text = character.encode_utf8(&mut [0; 4]).to_owned();
        self.styled(&text, style, &fonts, inline.suppress_at_line_break);
    }

    fn styled(
        &mut self,
        text: &str,
        style: &Arc<ComputedStyle>,
        fonts: &FontStyles,
        suppress: SuppressAtLineBreak,
    ) {
        let frame = self.inner();
        let language = style.language.language.as_deref();
        let text = transformed(text, style.text.transform, language, &mut self.in_word);
        let embedded = self.open.iter().any(|open| open.bidi.is_some());
        for c in text.chars() {
            work(1);
            let Some(c) = linefeed(c, style.text.linefeed_treatment) else {
                self.removed[Removed::Linefeed as usize] += 1;
                continue;
            };
            match &fonts.small {
                Some(small) if c.is_lowercase() => {
                    let piece = self.text_piece(&frame, small);
                    for c in c.to_uppercase() {
                        self.units.push(Unit::new(c, piece, &style.text, suppress));
                    }
                }
                _ => {
                    let piece = self.text_piece(&frame, &fonts.normal);
                    self.units.push(Unit::new(c, piece, &style.text, suppress));
                }
            }
            // The bidi algorithm ends all embeddings there (UAX #9, X8).
            if embedded && is_line_end(c) {
                self.reopen_bidi();
            }
        }
    }

    /// Text that stands for a number that is not known yet
    fn slot(
        &mut self,
        tree: &FoTree,
        id: NodeId,
        style: &Arc<ComputedStyle>,
        slot: Slot,
        sequence: Option<NodeId>,
    ) {
        self.open(tree, id, style, true);
        self.in_word = true;
        let text = reserved(tree, sequence);
        let fonts = self.styles.get(style);
        self.fixed(&text, InlineKind::Slot(slot), &fonts.normal, Elastic::ZERO);
    }

    fn leader(&mut self, id: NodeId, style: &Arc<ComputedStyle>) {
        let length = &style.leader.length;
        let [min, opt, max] = [length.minimum, length.optimum, length.maximum].map(|length| {
            let given = length.given().unwrap_or_default();
            given.resolve(self.base).to_mpt()
        });
        // A minimum above the others wins.
        let max = max.max(min);
        let opt = opt.clamp(min, max);
        self.in_word = false;
        let fonts = self.styles.get(style);
        let text = OBJECT.encode_utf8(&mut [0; 4]).to_owned();
        self.fixed(
            &text,
            InlineKind::Leader(id),
            &fonts.normal,
            Elastic { min, opt, max },
        );
    }

    fn fixed(&mut self, text: &str, kind: InlineKind, style: &Arc<TextStyle>, len: Elastic) {
        let frame = self.inner();
        let piece = self.draft(&frame, kind, style, len);
        let units = text.chars().map(|c| Unit::kept(c, piece, UnitKind::Fixed));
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
        if let Some(open) = self.open.last_mut() {
            open.bidi = Some(control);
        }
        let frame = self.inner();
        self.control(&frame, control);
    }

    fn reopen_bidi(&mut self) {
        let controls: Vec<char> = self.open.iter().filter_map(|open| open.bidi).collect();
        let frame = self.inner();
        for control in controls {
            self.control(&frame, control);
        }
    }

    /// Adds a control character. It is no content: an object with nothing else is
    /// empty.
    fn control(&mut self, frame: &Arc<Frame>, control: char) {
        let used = self.open.last().map(|open| open.used);
        let style = self.styles.get(&frame.style).normal;
        let piece = self.text_piece(frame, &style);
        self.units
            .push(Unit::kept(control, piece, UnitKind::Control));
        if let (Some(open), Some(used)) = (self.open.last_mut(), used) {
            open.used = used;
        }
    }

    /// Treats the white space, and gives the rest to the fonts.
    fn finish(&mut self) -> Result<Option<Collected>> {
        let mut units = std::mem::take(&mut self.units);
        let drafts = std::mem::take(&mut self.drafts);
        let mut removed = std::mem::take(&mut self.removed);
        treat(&mut units, &mut removed);
        if units.iter().all(|unit| unit.kind == UnitKind::Control) {
            units.clear();
        }

        let mut text = String::with_capacity(units.len());
        let mut vanishing = [Vec::new(), Vec::new()];
        let mut pieces = Vec::with_capacity(drafts.len());
        let mut spans = Vec::with_capacity(drafts.len());
        let mut units = units.into_iter().peekable();
        for (number, draft) in drafts.into_iter().enumerate() {
            let start = text.len() as u32;
            while let Some(unit) = units.next_if(|unit| unit.piece as usize == number) {
                let at = text.len() as u32;
                text.push(unit.c);
                let end = text.len() as u32;
                let vanishes = [unit.vanishes_at_start(), unit.vanishes_at_end()];
                for (ranges, vanishes) in vanishing.iter_mut().zip(vanishes) {
                    extend(ranges, vanishes.then_some(at..end));
                }
            }
            let range = start..text.len() as u32;
            let mut kind = draft.kind;
            if range.is_empty() {
                // All of its text was white space. The edges and ids stay.
                if !has_marks_around(&draft.frame) {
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
                shift: 0,
            });
        }
        if pieces.is_empty() {
            return Ok(None);
        }

        let services = self.services;
        let input = ParagraphInput {
            text: &text,
            spans: &spans,
            base_direction: base_direction(&self.block_style),
            line_break: LineBreakRule::default(),
        };
        let shaped = services.fonts.shape_paragraph(services.ctx, &input)?;
        let [at_start, at_end] = vanishing;
        let text = Arc::new(ParagraphText {
            shaped,
            pieces,
            rule: self.rule()?,
            removed,
            at_start,
            at_end,
        });
        Ok(Some(Collected {
            text,
            frame: Arc::clone(&self.root),
        }))
    }

    /// The room that justification may add at each gap: half a space of the font
    /// of the block, and an eighth of an em between ideographs
    fn rule(&mut self) -> Result<JustifyRule> {
        let style = self.styles.get(&self.block_style).normal;
        let plain = TextStyle::new(style.font.clone(), style.size);
        let space = self
            .services
            .fonts
            .shape_line(self.services.ctx, " ", &plain)?;
        Ok(JustifyRule {
            space: Length::from_mpt(space.width().to_mpt() / 2),
            ideograph: Length::from_mpt(style.size.to_mpt() / 8),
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
        part.anchors.retain(|anchor| !match anchor {
            Anchor::Id(_) | Anchor::Marker(_) => side == 0,
            Anchor::IdEnd(_) | Anchor::MarkerEnd(_) => side == 1,
            Anchor::Insert(_) | Anchor::Placed(_) => false,
        });
    }
    // Only a frame that adds a condition of its own gets it again.
    let outer = frame.around().map(|around| around.keep_together);
    let own = outer.is_none_or(|outer| outer != before);
    let keep = frame.style.stacking.keep_together;
    part.seal(if own { keep } else { Keep::default() })
}

/// Whether an empty inline with this frame leaves something on its line
fn has_marks(frame: &Frame) -> bool {
    !frame.anchors.is_empty()
        || frame.edge.iter().any(|edge| !edge.is_empty())
        || frame.space.iter().any(|space| space.len != Elastic::ZERO)
}

/// The same for the frame and those around it, up to the paragraph
fn has_marks_around(frame: &Arc<Frame>) -> bool {
    let mut frames = std::iter::successors(Some(frame), |frame| frame.around());
    frames.any(|frame| {
        work(1);
        has_marks(frame)
    })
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
    let cited = tree.id_registry().lookup_id(id);
    cited
        .and_then(|cited| page_sequence(tree, cited))
        .or_else(|| walk.page_sequence(citation))
}

/// The text that is measured in the place of a page number: three digits, or as
/// much of another kind, with the prefix and suffix of the page sequence
#[must_use]
pub fn reserved(tree: &FoTree, sequence: Option<NodeId>) -> String {
    let format = sequence
        .and_then(|id| tree.get(id))
        .map(|node| &node.style.page.format);
    let format = format.map_or("1", |format| &**format);
    let around = |prefix: bool| -> String {
        let is_it = |data: &FoNodeData| match data {
            FoNodeData::FolioPrefix => prefix,
            FoNodeData::FolioSuffix => !prefix,
            _ => false,
        };
        let children = sequence.into_iter().flat_map(|id| tree.children(id));
        let found = children.filter(|id| tree.get(*id).is_some_and(|node| is_it(&node.data)));
        let texts = found.flat_map(|id| Walk::inside(tree, id));
        texts
            .filter_map(|step| match step {
                Visit::Enter(_, node) => match &node.data {
                    FoNodeData::Text(text) => Some(text.as_str()),
                    _ => None,
                },
                Visit::Leave(..) => None,
            })
            .collect()
    };
    // Line feeds in it are spaces, and runs of spaces are one.
    let folded = |text: String| -> String {
        let mut last = '\0';
        let spaces = text
            .chars()
            .map(|c| if c.is_ascii_whitespace() { ' ' } else { c });
        spaces
            .filter(|&c| std::mem::replace(&mut last, c) != ' ' || c != ' ')
            .collect()
    };
    let (prefix, suffix) = (folded(around(true)), folded(around(false)));
    format!("{prefix}{}{suffix}", widest_number(format))
}

/// The widest number that is likely in a `format` of XSLT
fn widest_number(format: &str) -> Cow<'static, str> {
    let digits = |zero: char, width: usize| zero.to_string().repeat(width.clamp(3, 20)).into();
    match format {
        "i" => "xxxviii".into(),
        "I" => "XXXVIII".into(),
        "a" => "mm".into(),
        "A" => "WW".into(),
        _ => match format.chars().find(|c| c.is_alphanumeric()) {
            // `01` asks for at least two digits.
            Some('\0'..='\u{7F}') | None => digits('0', format.chars().count()),
            Some('\u{FF10}'..='\u{FF19}') => digits('\u{FF10}', format.chars().count()),
            Some(other) => digits(other, 3),
        },
    }
}

/// `text-transform` (7.17.6), with the special letters of Turkish
///
/// `in_word` tells whether the text begins inside of a word, and then whether the
/// next one does.
fn transformed<'t>(
    text: &'t str,
    transform: TextTransform,
    language: Option<&str>,
    in_word: &mut bool,
) -> Cow<'t, str> {
    let turkish = language.is_some_and(|language| {
        let language = language.split('-').next().unwrap_or_default();
        ["tr", "az"]
            .iter()
            .any(|tag| language.eq_ignore_ascii_case(tag))
    });
    let upper = |c: char, out: &mut String| match c {
        'i' if turkish => out.push('İ'),
        c => out.extend(c.to_uppercase()),
    };
    let started = *in_word;
    if let Some(last) = text.chars().next_back() {
        *in_word = is_word_part(last);
    }
    match transform {
        TextTransform::None => text.into(),
        TextTransform::Uppercase => {
            let mut out = String::with_capacity(text.len());
            text.chars().for_each(|c| upper(c, &mut out));
            out.into()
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
            let mut inside = started;
            for c in text.chars() {
                if inside {
                    out.push(c);
                } else {
                    upper(c, &mut out);
                }
                inside = is_word_part(c);
            }
            out.into()
        }
    }
}

/// Whether the next letter is not the first of its word
fn is_word_part(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '\'' | '’' | '\u{AD}' | '\u{300}'..='\u{36F}')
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
    pub(super) static WORK: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(super) mod tests;
