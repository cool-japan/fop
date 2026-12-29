//! Blocks and inlines around the boxes, and the joints that follow from them
//!
//! A box refers to the innermost [`Frame`] around it. [`between`] finds the
//! frames that close and open between two boxes; keeps, breaks, spaces and
//! borders at this joint follow from them.

use super::axes::Axes;
use super::block::source::Changing;
use super::block::viewport::Within;
use super::block::{Anchor, BlockItem};
use super::element::{BreakCost, BreakTo, Elastic, Joint, List, Tally};
use super::few::Few;
use super::Mpt;
use fop_core::style::{Keep, KeepStrength};
use fop_core::{ComputedStyle, NodeId};
use std::iter::successors;
use std::ops::Range;
use std::sync::Arc;

/// Which formatting object a frame stands for
///
/// It is given once for every formatting object, or once for every copy if its
/// content is laid out several times. A frame that is made again for another
/// width keeps it, so that the content before and after the break still belongs
/// together.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FrameId(pub u32);

/// What kind of area a frame generates
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FrameKind {
    /// `fo:flow`, `fo:static-content`
    Flow,
    /// A block-area
    Block,
    /// A reference-area: spaces do not meet across its edges, and those at its
    /// ends may be dropped (4.2.5, 4.3.1).
    Reference(Axes),
    /// `fo:table`
    Table,
    /// `fo:table-header`, `fo:table-body`, `fo:table-footer`, `fo:table-row`
    RowGroup,
    /// `fo:list-block`, `fo:list-item`
    List,
    /// `fo:list-item-label`, `fo:list-item-body`
    ///
    /// It generates no area. The spaces at its ends have no effect, even if they are
    /// retained or forced: each area of the item begins and ends with the
    /// allocation-rectangles of what is in its parts (6.8.3, 7.14.6). A list of boxes
    /// begins and ends with it.
    ListPart,
    /// An inline-area; its `within-line` keeps count, not the others.
    ///
    /// Every box of a paragraph hangs on a frame of this kind, text directly in
    /// a block on one that stands for the paragraph. With the frame of the block
    /// itself the block would seem to be broken with every line.
    Inline,
}

/// A space-specifier
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SpaceSpec {
    /// `.minimum`, `.optimum` and `.maximum`
    pub len: Elastic,
    /// `.precedence`; `None` is `force`
    pub precedence: Option<i32>,
    /// `.conditionality="retain"`
    pub retain: bool,
}

impl SpaceSpec {
    /// No space, with the initial values of the other components
    pub const NONE: Self = Self {
        len: Elastic::ZERO,
        precedence: Some(0),
        retain: false,
    };
}

impl Default for SpaceSpec {
    fn default() -> Self {
        Self::NONE
    }
}

/// Border and padding on one side
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Edge {
    /// The width of the border
    pub border: Mpt,
    /// The padding
    pub padding: Mpt,
    /// `.conditionality="retain"` of the border: it is there at a break too.
    pub retain_border: bool,
    /// `.conditionality="retain"` of the padding
    pub retain_padding: bool,
}

impl Edge {
    /// Border and padding where the frame begins or ends
    #[must_use]
    pub const fn len(self) -> Mpt {
        self.border + self.padding
    }

    /// Whether there is neither border nor padding
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.len() == 0
    }

    /// Border and padding where the frame is broken
    #[must_use]
    pub const fn retained(self) -> Mpt {
        (if self.retain_border { self.border } else { 0 })
            + (if self.retain_padding { self.padding } else { 0 })
    }
}

/// A table header or footer
///
/// It belongs to every joint where the table begins, ends or is broken, and is
/// no box. So it never stands alone at the end of a page.
#[derive(Clone, Debug)]
pub struct Repeat {
    /// Its rows
    pub content: List<BlockItem>,
    /// Its height
    pub len: Mpt,
    /// Whether it is repeated at breaks: `table-omit-header-at-break="false"`
    pub at_breaks: bool,
    /// What is different on every page, if it retrieves markers. `content` and `len` are then
    /// only what the breaks are chosen with.
    pub changes: Option<Arc<Changing>>,
    /// The room at a break between it and the rows that it does not stand beside in the
    /// document, for a collapsed line that is wider than what they have for it
    pub gap: Mpt,
}

impl Repeat {
    /// What it takes where the table is broken
    #[must_use]
    pub fn len_at_break(&self) -> Mpt {
        self.room(true) + self.gap
    }

    /// Its height: `len`, or where the table is broken what is kept free there for one that
    /// changes
    #[must_use]
    pub fn room(&self, is_break: bool) -> Mpt {
        let changes = self.changes.as_ref().filter(|_| is_break);
        changes.map_or(self.len, |changes| changes.room_at_break)
    }
}

/// A block, inline or table part around boxes
///
/// Two-sided values are those of the before and after edge, in lists of inline
/// content those of the start and end edge.
#[derive(Clone, Debug)]
pub struct Frame {
    /// Tells whether two frames are the same
    pub id: FrameId,
    /// The next frame outwards
    ///
    /// The frame of a table cell has none, because the list of a cell begins
    /// and ends with it.
    pub parent: Option<Arc<Frame>>,
    /// The number of ancestors that count, see [`Frame::around`]
    pub depth: u32,
    /// The formatting object
    pub node: NodeId,
    /// Its style
    pub style: Arc<ComputedStyle>,
    /// What kind of area it generates
    pub kind: FrameKind,
    /// The border rectangle in the inline-progression-direction, from the start
    /// edge of the reference area
    pub inline: Range<Mpt>,
    /// The reference area that this is measured from; `None` is the outermost one of its
    /// list
    pub within: Option<Within>,
    /// For a container, the border and padding at the start and the end of
    /// [`Frame::inline`]
    pub inner: [Mpt; 2],
    /// Whether it is a container that hides what is outside of its content-rectangle
    pub is_clipped: bool,
    /// How far a container reaches beyond the end of the area that it is in
    pub over: Mpt,
    /// `space-before` and `space-after`
    pub space: [SpaceSpec; 2],
    /// Border and padding
    pub edge: [Edge; 2],
    /// Table header and footer
    pub repeat: [Option<Arc<Repeat>>; 2],
    /// `keep-with-next`
    pub keep_next: Keep,
    /// `keep-with-previous`
    pub keep_previous: Keep,
    /// `keep-together` of this frame and its ancestors: what the end of a
    /// column and that of a page inside of it violate. [`Frame::seal`] sets it.
    pub keep_together: [Tally; 2],
    /// `break-before`
    pub break_before: BreakTo,
    /// `break-after`
    pub break_after: BreakTo,
    /// Whether it is in a block with `span="all"`. It has this from its parent.
    pub spans: bool,
    /// Ids and markers
    pub anchors: Vec<Anchor>,
    broken: [Broken; 2],
}

/// What this frame and its ancestors have on one side of a break inside of
/// them, so that a joint need not look at every ancestor
#[derive(Clone, Copy, Debug, Default)]
struct Broken {
    /// Retained edges
    edges: Mpt,
    /// Repeated headers or footers
    repeats: Mpt,
    /// Whether anything of this is inside of the innermost reference-area; then
    /// spaces next to it are not at the end of the area
    fenced: Fenced,
    /// Whether they are in a part of a list without a reference-area between
    in_part: bool,
}

#[derive(Clone, Copy, Debug, Default)]
struct Fenced {
    by_edge: bool,
    by_repeat: bool,
}

impl Broken {
    fn len(self, repeat: bool) -> Mpt {
        self.edges + if repeat { self.repeats } else { 0 }
    }

    /// What spaces next to it touch
    fn end(self, repeat: bool) -> End {
        if self.fenced.by_edge || repeat && self.fenced.by_repeat {
            End::Fence
        } else if self.in_part {
            End::ListPart
        } else {
            End::Reference
        }
    }
}

/// What the start or the end of a run of spaces touches
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    /// A box, a border, a padding or a header
    Fence,
    /// The edge of a reference-area, where spaces are dropped if they are not retained
    Reference,
    /// The end of a part of a list, where spaces have no effect
    ListPart,
}

impl End {
    /// Where a list of boxes or a part of it begins or ends, with `outermost` around it
    fn of(outermost: Option<&Frame>) -> Self {
        if outermost.is_some_and(|frame| frame.kind == FrameKind::ListPart) {
            Self::ListPart
        } else {
            Self::Reference
        }
    }
}

impl Frame {
    /// A frame with the initial value of every property, as part of `parent`
    #[must_use]
    pub fn new(
        id: FrameId,
        node: NodeId,
        style: Arc<ComputedStyle>,
        kind: FrameKind,
        parent: Option<&Arc<Frame>>,
    ) -> Self {
        let mut frame = Self {
            id,
            parent: parent.cloned(),
            depth: 0,
            node,
            style,
            kind,
            inline: 0..0,
            within: None,
            inner: [0; 2],
            is_clipped: false,
            over: 0,
            space: [SpaceSpec::NONE; 2],
            edge: [Edge::default(); 2],
            repeat: [None, None],
            keep_next: Keep::default(),
            keep_previous: Keep::default(),
            keep_together: [Tally::FREE; 2],
            break_before: BreakTo::None,
            break_after: BreakTo::None,
            spans: parent.is_some_and(|parent| parent.spans),
            anchors: Vec::new(),
            broken: [Broken::default(); 2],
        };
        frame.depth = frame.around().map_or(0, |a| a.depth + 1);
        frame
    }

    /// The next frame outwards that belongs to lists of the same direction
    ///
    /// A line knows nothing of the borders, spaces and keeps of the block around
    /// it, and an inline around a block has none in the
    /// block-progression-direction.
    #[must_use]
    pub fn around(&self) -> Option<&Arc<Frame>> {
        let mut around = self.parent.as_ref();
        if self.is_inline() {
            return around.filter(|p| p.is_inline());
        }
        while let Some(inline) = around.filter(|p| p.is_inline()) {
            around = inline.parent.as_ref();
        }
        around
    }

    /// Finishes the frame: adds up what it shares with its ancestors.
    ///
    /// All other fields have to be set before.
    #[must_use]
    pub fn seal(mut self, keep_together: Keep) -> Arc<Self> {
        self.keep_together = violated(self.kind, keep_together);
        let around = self.around().map(|a| (a.keep_together, a.broken));
        let (together, outer) = around.unwrap_or_default();
        for side in 0..2 {
            self.keep_together[side] += together[side];
            let mut broken = outer[side];
            let edge = self.edge[side].retained();
            broken.edges += edge;
            if self.is_reference() {
                broken.fenced = Fenced::default();
                broken.in_part = false;
            } else {
                broken.fenced.by_edge |= edge != 0;
                broken.in_part |= self.kind == FrameKind::ListPart;
            }
            if let Some(repeat) = self.repeated(side) {
                broken.repeats += repeat.len_at_break();
                broken.fenced.by_repeat = true;
            }
            self.broken[side] = broken;
        }
        Arc::new(self)
    }

    /// Whether spaces do not meet across its edges, although they may be zero
    #[must_use]
    pub fn is_reference(&self) -> bool {
        matches!(self.kind, FrameKind::Reference(_))
    }

    fn is_inline(&self) -> bool {
        self.kind == FrameKind::Inline
    }

    /// The header (0) or footer (1), if it is repeated at breaks
    fn repeated(&self, side: usize) -> Option<&Arc<Repeat>> {
        self.repeat[side].as_ref().filter(|r| r.at_breaks)
    }

    /// The height of everything that this frame and its ancestors have at the
    /// start (0) or the end (1) of a part if they are broken there: retained
    /// borders and padding, table headers or footers.
    #[must_use]
    pub fn broken_len(&self, side: usize) -> Mpt {
        self.broken[side].len(true)
    }
}

/// Frees the frames around it one after the other, because blocks can be nested deeper
/// than the stack is.
impl Drop for Frame {
    fn drop(&mut self) {
        let mut next = self.parent.take();
        while let Some(mut frame) = next.and_then(Arc::into_inner) {
            next = frame.parent.take();
        }
    }
}

/// The conditions of a keep that are violated at the end of a column (in lists
/// of inline content, of a line) and at that of a page
pub(super) fn violated(kind: FrameKind, keep: Keep) -> [Tally; 2] {
    if kind == FrameKind::Inline {
        return [Tally::of(keep.within_line); 2];
    }
    let column: KeepStrength = keep.within_column;
    [column, column.max(keep.within_page)].map(Tally::of)
}

/// Which of the three lengths of a [`Joint`]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Case {
    /// [`Joint::none`]: the part goes on
    None,
    /// [`Joint::before`]: the part ends
    Before,
    /// [`Joint::after`]: the part begins
    After,
}

/// Something between two boxes that has a place
#[derive(Clone, Copy, Debug)]
pub struct Mark<'f> {
    /// The frame it belongs to
    pub frame: &'f Frame,
    /// 0 for the before edge or a header, 1 for the after edge or a footer
    pub side: usize,
    /// What it is
    pub kind: MarkKind,
    /// How far it is from the box before the joint, or from the start of the
    /// part
    pub at: Mpt,
}

/// What a [`Mark`] stands for
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MarkKind {
    /// The outer side of the border
    Edge,
    /// The top of the table header or footer
    Repeat,
}

/// The frames between two places in the content
#[derive(Clone, Debug)]
struct Step<'f> {
    closing: Few<&'f Frame, 4>,
    opening: Few<&'f Frame, 4>,
    common: Option<&'f Frame>,
    /// Whether the two places differ in `span`
    is_section: bool,
}

impl<'f> Step<'f> {
    /// One step for each frame that closes or opens
    fn new(previous: Option<&'f Frame>, next: Option<&'f Frame>) -> Self {
        let (mut p, mut n) = (previous, next);
        let is_section = p.zip(n).is_some_and(|(p, n)| p.spans != n.spans);
        let (mut closing, mut opening) = (Few::default(), Few::default());
        let depth = |f: Option<&Frame>| f.map_or(0, |f| f.depth + 1);
        while p.map(|f| f.id) != n.map(|f| f.id) {
            let (dp, dn) = (depth(p), depth(n));
            if dp >= dn {
                closing.extend(p);
                p = p.and_then(Frame::around).map(|f| &**f);
            }
            if dn >= dp {
                opening.extend(n);
                n = n.and_then(Frame::around).map(|f| &**f);
            }
        }
        opening.reverse();
        // After a change of width both sides have a frame of their own for the
        // common ancestor; that of the content that follows is the current one.
        Self {
            closing,
            opening,
            common: n,
            is_section,
        }
    }

    fn keeps(&self) -> [Tally; 2] {
        let mut sum = self.common.map_or([Tally::FREE; 2], |f| f.keep_together);
        let closing = self.closing.iter().map(|f| (f.kind, f.keep_next));
        let opening = self.opening.iter().map(|f| (f.kind, f.keep_previous));
        for (kind, keep) in closing.chain(opening) {
            let [column, page] = violated(kind, keep);
            sum[0] += column;
            sum[1] += page;
        }
        sum
    }

    fn forced(&self) -> BreakTo {
        let before = self.opening.iter().map(|f| f.break_before);
        let after = self.closing.iter().map(|f| f.break_after);
        before.chain(after).fold(BreakTo::None, BreakTo::or)
    }
}

/// The frames that end and begin between two boxes
#[derive(Clone, Debug)]
pub struct Between<'f> {
    /// From one box to the other, whatever is between them
    whole: Step<'f>,
    /// The way through the empty blocks, one step for each and one more, or nothing if there
    /// are none
    steps: Vec<Step<'f>>,
    /// The step in which a break is made
    place: usize,
    /// Whether the list ends here
    last: bool,
}

/// Finds the frames that end and begin between two boxes.
///
/// `empty` are the innermost blocks between them that have no content, border
/// or padding, in document order. They generate no box, so that all spaces
/// around them meet (4.2.5, rule 3d).
///
/// `None` stands for the start and the end of the list.
#[must_use]
pub fn between<'f>(
    previous: Option<&'f Frame>,
    empty: &'f [Arc<Frame>],
    next: Option<&'f Frame>,
) -> Between<'f> {
    let whole = Step::new(previous, next);
    let mut steps = Vec::new();
    if !empty.is_empty() {
        steps.reserve_exact(empty.len() + 1);
        let mut from = previous;
        for to in empty.iter().map(|f| Some(&**f)).chain([next]) {
            steps.push(Step::new(from, to));
            from = to;
        }
    }
    // At the ends of the list there is nothing on the other side that the empty
    // blocks could stay with.
    let place = if next.is_none() {
        empty.len()
    } else if previous.is_none() {
        0
    } else {
        let cost = |step: &Step<'_>| {
            let [column, page] = step.keeps();
            let is_free = step.forced() == BreakTo::None;
            // What is on the two sides of a change of `span` is not in one column anyway.
            (!step.is_section, is_free, page, column)
        };
        // The first one if there are several
        let cheapest = steps.iter().enumerate().min_by_key(|(_, s)| cost(s));
        cheapest.map_or(0, |(at, _)| at)
    };
    Between {
        whole,
        steps,
        place,
        last: next.is_none(),
    }
}

enum Piece<'f> {
    Space(SpaceSpec),
    Edge {
        frame: &'f Frame,
        side: usize,
        len: Mpt,
        /// Whether the frame is broken and has nothing to show here
        hidden: bool,
    },
    Repeat {
        frame: &'f Frame,
        side: usize,
        len: Mpt,
    },
    /// All frames that are broken, taken together
    Broken {
        side: usize,
        len: Mpt,
        end: End,
    },
}

/// Adds up pieces and resolves the spaces between them.
struct Sum<'f, S, M> {
    set: S,
    mark: M,
    total: Elastic,
    at: Mpt,
    run: Few<SpaceSpec, 4>,
    /// What the start of the run touches
    leading: End,
    /// Edges without length, which stand after the spaces of the run
    waiting: Few<(&'f Frame, usize), 4>,
    /// Whether the places of the edges are asked for
    is_marked: bool,
}

impl<'f, S: Fn(Elastic) -> Mpt, M: FnMut(Mark<'f>)> Sum<'f, S, M> {
    fn end_run(&mut self, trailing: End) {
        let ends = [self.leading, trailing];
        let space = if ends.contains(&End::ListPart) {
            Elastic::ZERO
        } else {
            let [leading, trailing] = ends.map(|end| end == End::Reference);
            resolve_spaces(&self.run, leading, trailing)
        };
        self.run.clear();
        self.leading = End::Fence;
        self.total += space;
        self.at += (self.set)(space);
        if !self.waiting.is_empty() {
            for &(frame, side) in &*std::mem::take(&mut self.waiting) {
                self.mark(frame, side, MarkKind::Edge);
            }
        }
    }

    fn mark(&mut self, frame: &'f Frame, side: usize, kind: MarkKind) {
        let at = self.at;
        (self.mark)(Mark {
            frame,
            side,
            kind,
            at,
        });
    }

    fn advance(&mut self, len: Mpt) {
        self.total += Elastic::rigid(len);
        self.at += len;
    }

    fn piece(&mut self, piece: &Piece<'f>) {
        match *piece {
            Piece::Space(space) => self.run.push(space),
            // Spaces meet across an edge without length. It is on the side of
            // the content of its frame.
            Piece::Edge {
                frame,
                side,
                len: 0,
                ..
            } if !frame.is_reference() => {
                if side == 1 {
                    self.mark(frame, side, MarkKind::Edge);
                } else if self.is_marked {
                    self.waiting.push((frame, side));
                }
            }
            Piece::Edge {
                frame,
                side,
                len,
                hidden,
            } => {
                let at_edge = |of: usize| {
                    if side == of && frame.is_reference() {
                        End::Reference
                    } else {
                        End::Fence
                    }
                };
                self.end_run(at_edge(1));
                if side == 0 && !hidden {
                    self.mark(frame, side, MarkKind::Edge);
                }
                self.advance(len);
                if side == 1 && !hidden {
                    self.mark(frame, side, MarkKind::Edge);
                }
                self.leading = at_edge(0);
            }
            Piece::Repeat { frame, side, len } => {
                self.end_run(End::Fence);
                self.mark(frame, side, MarkKind::Repeat);
                self.advance(len);
            }
            Piece::Broken { side, len, end } => {
                if side == 1 {
                    self.end_run(end);
                }
                self.advance(len);
                self.leading = if side == 0 { end } else { End::Fence };
            }
        }
    }
}

impl<'f> Between<'f> {
    /// The frames of the box before that end, from the innermost outwards
    #[must_use]
    pub fn closing(&self) -> &[&'f Frame] {
        &self.whole.closing
    }

    /// The frames of the box after that begin, from the outermost inwards
    #[must_use]
    pub fn opening(&self) -> &[&'f Frame] {
        &self.whole.opening
    }

    /// The innermost frame around both
    #[must_use]
    pub const fn common(&self) -> Option<&'f Frame> {
        self.whole.common
    }

    /// The way from one box to the other through the empty blocks, at least one step
    fn steps(&self) -> &[Step<'f>] {
        if self.steps.is_empty() {
            std::slice::from_ref(&self.whole)
        } else {
            &self.steps
        }
    }

    /// The joint between the two boxes
    ///
    /// `lines` tells whether a break leaves fewer lines than `orphans` or
    /// `widows`; see [`too_few_lines`].
    #[must_use]
    pub fn joint(&self, lines: bool) -> Joint {
        let len = |case, repeat| self.sum(case, repeat, None, |e| e.opt, |_| {}).0;
        let (before, after) = (len(Case::Before, true), len(Case::After, true));
        let common = self.breaking().common;
        let repeated = [(1, Case::Before, before), (0, Case::After, after)].map(
            |(side, case, with): (usize, Case, Elastic)| match common {
                Some(f) if f.broken[side].repeats != 0 => with - len(case, false),
                _ => Elastic::ZERO,
            },
        );
        let forced = if self.last {
            BreakTo::None
        } else {
            self.forced()
        };
        let [column, page] = self.breaking().keeps();
        Joint {
            none: len(Case::None, true),
            before,
            after,
            repeated,
            cost: BreakCost {
                column,
                page,
                lines,
                forced,
                ..BreakCost::default()
            },
        }
    }

    /// Finds the places of edges, headers and footers in one of the three
    /// cases, and returns the whole length.
    ///
    /// These are the lengths of [`Between::joint`]. `repeat` tells whether
    /// headers and footers are repeated in this part, `set` how long a space
    /// has become. A frame that is broken has a mark only if some of its edge is
    /// retained. Empty blocks have none.
    pub fn place(
        &self,
        case: Case,
        repeat: bool,
        set: impl Fn(Elastic) -> Mpt,
        mark: impl FnMut(Mark<'f>),
    ) -> Mpt {
        let mut broken: Few<&'f Frame, 4> = Few::default();
        let mut frame = self.breaking().common.filter(|_| case != Case::None);
        while let Some(f) = frame {
            broken.push(f);
            frame = f.around().map(|a| &**a);
        }
        self.sum(case, repeat, Some(&broken), set, mark).1
    }

    /// The break that is asked for between the two boxes. At the end of a list it has no
    /// effect in the list itself.
    #[must_use]
    pub fn forced(&self) -> BreakTo {
        let steps = self.steps().iter().map(Step::forced);
        steps.fold(BreakTo::None, BreakTo::or)
    }

    /// Whether the two boxes differ in `span`
    #[must_use]
    pub fn is_section(&self) -> bool {
        self.breaking().is_section
    }

    /// The number of places between the two boxes that ask for a break
    ///
    /// If there are several, content has to come between them: an empty block
    /// there becomes a box of its own.
    #[must_use]
    pub fn forced_breaks(&self) -> usize {
        let forced = |step: &&Step<'_>| step.forced() != BreakTo::None;
        self.steps().iter().filter(forced).count()
    }

    /// The half-leading of two lines that is no part of them: right after the line
    /// before, and right before the line after
    ///
    /// `after` and `before` are these spaces, `None` where the box is no line. They
    /// meet those of other lines, across blocks as well, but not those of blocks
    /// (4.3.1). A border, a padding or a header between them keeps them apart, also
    /// from the end of a reference-area.
    #[must_use]
    pub fn leading(
        &self,
        case: Case,
        after: Option<SpaceSpec>,
        before: Option<SpaceSpec>,
    ) -> [Elastic; 2] {
        // Whether the spaces touch the start or end of a reference-area, before the
        // first of the edges between them and after the last one
        let mut edges: Option<[bool; 2]> = None;
        self.pieces(case, true, None, &mut |piece| {
            let (ends, begins) = match piece {
                Piece::Space(_) => return,
                Piece::Edge {
                    frame, side, len, ..
                } => {
                    if len == 0 && !frame.is_reference() {
                        return;
                    }
                    let is_reference = frame.is_reference();
                    (is_reference && side == 1, is_reference && side == 0)
                }
                Piece::Repeat { .. } => (false, false),
                Piece::Broken {
                    end: End::Fence, ..
                } => (false, false),
                Piece::Broken { .. } => return,
            };
            edges = Some([edges.map_or(ends, |[first, _]| first), begins]);
        });
        let resolved = |spaces: [Option<SpaceSpec>; 2], leading, trailing| {
            let mut few: Few<SpaceSpec, 2> = Few::default();
            few.extend(spaces.into_iter().flatten());
            resolve_spaces(&few, leading, trailing)
        };
        let (after, before) = match case {
            Case::None => (after, before),
            Case::Before => (after, None),
            Case::After => (None, before),
        };
        let Some([ends, begins]) = edges else {
            let space = resolved([after, before], case == Case::After, case == Case::Before);
            return match case {
                Case::After => [Elastic::ZERO, space],
                _ => [space, Elastic::ZERO],
            };
        };
        [
            resolved([after, None], false, ends),
            resolved([None, before], begins, false),
        ]
    }

    /// The frames that are broken if the break is made here, from the innermost outwards
    ///
    /// The first one is [`Between::common`], unless the break is before or after an
    /// empty block that is deeper or less deep than the boxes. A frame without any box
    /// has no area that could be broken, so it is left out.
    pub fn broken_frames(&self) -> impl Iterator<Item = &'f Frame> + '_ {
        let around = |frame: &&'f Frame| frame.around().map(|f| &**f);
        let is_bare = |frame: &&'f Frame| {
            let is_inside = self
                .common()
                .is_none_or(|common| frame.depth > common.depth);
            is_inside && !self.has_box(frame, 0) && !self.has_box(frame, 1)
        };
        successors(self.breaking().common, around).skip_while(is_bare)
    }

    /// The frames that begin here, those of the empty blocks as well: after a break, before
    /// one, or all of them without a break
    pub fn begun(&self, case: Case) -> impl Iterator<Item = &'f Frame> + '_ {
        let steps = match case {
            Case::None => 0..self.steps().len(),
            Case::Before => 0..self.place,
            Case::After => self.place..self.steps().len(),
        };
        self.steps()[steps]
            .iter()
            .flat_map(|step| &*step.opening)
            .copied()
    }

    /// How many of the empty blocks stay with the box before if the break is made here
    #[must_use]
    pub const fn empty_before(&self) -> usize {
        self.place
    }

    /// The step in which a break is made
    fn breaking(&self) -> &Step<'f> {
        &self.steps()[self.place]
    }

    /// Whether a frame is around one of the two boxes, not only around empty
    /// blocks
    fn has_box(&self, frame: &Frame, side: usize) -> bool {
        let of = [self.opening(), self.closing()][side];
        let Some(outer) = (if side == 0 { of.first() } else { of.last() }) else {
            return false;
        };
        let Some(at) = frame.depth.checked_sub(outer.depth).map(|d| d as usize) else {
            return false;
        };
        let at = if side == 0 {
            Some(at)
        } else {
            (of.len() - 1).checked_sub(at)
        };
        at.and_then(|at| of.get(at))
            .is_some_and(|f| f.id == frame.id)
    }

    fn close(&self, out: &mut impl FnMut(Piece<'f>), step: &Step<'f>) {
        for &frame in &*step.closing {
            if let Some(footer) = &frame.repeat[1] {
                out(Piece::Repeat {
                    frame,
                    side: 1,
                    len: footer.len,
                });
            }
            self.edge(out, frame, 1);
            out(Piece::Space(frame.space[1]));
        }
    }

    fn open(&self, out: &mut impl FnMut(Piece<'f>), step: &Step<'f>) {
        for &frame in &*step.opening {
            out(Piece::Space(frame.space[0]));
            self.edge(out, frame, 0);
            if let Some(header) = &frame.repeat[0] {
                out(Piece::Repeat {
                    frame,
                    side: 0,
                    len: header.len,
                });
            }
        }
    }

    fn edge(&self, out: &mut impl FnMut(Piece<'f>), frame: &'f Frame, side: usize) {
        let len = frame.edge[side].len();
        let hidden = self.steps().len() > 1 && !self.has_box(frame, side);
        if len != 0 || !hidden || frame.is_reference() {
            out(Piece::Edge {
                frame,
                side,
                len,
                hidden,
            });
        }
    }

    /// What the frames that are broken have on one side
    fn broken(
        &self,
        out: &mut impl FnMut(Piece<'f>),
        side: usize,
        repeat: bool,
        inwards: Option<&[&'f Frame]>,
    ) {
        let Some(frames) = inwards else {
            if let Some(frame) = self.breaking().common {
                out(Piece::Broken {
                    side,
                    len: frame.broken[side].len(repeat),
                    end: frame.broken[side].end(repeat),
                });
            }
            return;
        };
        let mut one = |frame: &'f Frame| {
            let len = frame.edge[side].retained();
            let edge = (len != 0 || frame.is_reference()).then_some(Piece::Edge {
                frame,
                side,
                len,
                hidden: len == 0,
            });
            let again = frame.repeated(side).filter(|_| repeat);
            let again = again.map(|r| Piece::Repeat {
                frame,
                side,
                len: r.len_at_break(),
            });
            if side == 0 {
                edge.into_iter().chain(again).for_each(&mut *out);
            } else {
                again.into_iter().chain(edge).for_each(&mut *out);
            }
        };
        if side == 0 {
            frames.iter().rev().for_each(|f| one(f));
        } else {
            frames.iter().for_each(|f| one(f));
        }
    }

    /// Hands over what is between the two boxes, in its order.
    fn pieces(
        &self,
        case: Case,
        repeat: bool,
        walk: Option<&[&'f Frame]>,
        out: &mut impl FnMut(Piece<'f>),
    ) {
        let steps = self.steps();
        // The empty blocks before the break belong to the old part, the others
        // to the new one.
        match case {
            Case::None => self.whole_steps(out, steps),
            Case::Before => {
                self.whole_steps(out, &steps[..self.place]);
                self.close(out, self.breaking());
                self.broken(out, 1, repeat, walk);
            }
            Case::After => {
                self.broken(out, 0, repeat, walk);
                self.open(out, self.breaking());
                self.whole_steps(out, &steps[self.place + 1..]);
            }
        }
    }

    fn whole_steps(&self, out: &mut impl FnMut(Piece<'f>), steps: &[Step<'f>]) {
        for step in steps {
            self.close(out, step);
            self.open(out, step);
        }
    }

    /// `walk` are the frames that are broken, from the innermost outwards;
    /// without them their sum is used.
    fn sum(
        &self,
        case: Case,
        repeat: bool,
        walk: Option<&[&'f Frame]>,
        set: impl Fn(Elastic) -> Mpt,
        mark: impl FnMut(Mark<'f>),
    ) -> (Elastic, Mpt) {
        // At a break without `walk`, the piece for the frames that are broken knows it.
        let outermost = match walk {
            Some(frames) if !frames.is_empty() => frames.last(),
            _ => self.opening().first().or(self.closing().last()),
        };
        let end = End::of(outermost.copied());
        let mut sum = Sum {
            set,
            mark,
            total: Elastic::ZERO,
            at: 0,
            run: Few::default(),
            leading: if case == Case::After { end } else { End::Fence },
            waiting: Few::default(),
            is_marked: walk.is_some(),
        };
        self.pieces(case, repeat, walk, &mut |piece| sum.piece(&piece));
        sum.end_run(if case == Case::Before {
            end
        } else {
            End::Fence
        });
        (sum.total, sum.at)
    }
}

/// Resolves adjoining spaces by 4.3.1.
///
/// `leading` and `trailing` tell whether they are at the start or at the end of
/// a reference-area. Spaces that are not retained are dropped there, up to the
/// first one that is retained and not empty.
#[must_use]
pub fn resolve_spaces(run: &[SpaceSpec], leading: bool, trailing: bool) -> Elastic {
    let stays = |s: &SpaceSpec| s.retain && s.len != Elastic::ZERO;
    let mut run = run;
    if leading {
        let first = run.iter().position(stays).unwrap_or(run.len());
        run = &run[first..];
    }
    if trailing {
        let end = run.iter().rposition(stays).map_or(0, |last| last + 1);
        run = &run[..end];
    }
    let forced = || run.iter().filter(|s| s.precedence.is_none());
    if forced().next().is_some() {
        return forced().fold(Elastic::ZERO, |sum, s| sum + s.len);
    }
    let Some(best) = run.iter().map(|s| (s.precedence, s.len.opt)).max() else {
        return Elastic::ZERO;
    };
    let mut equal = run
        .iter()
        .filter(|s| (s.precedence, s.len.opt) == best)
        .map(|s| s.len);
    let first = equal.next().unwrap_or(Elastic::ZERO);
    equal.fold(first, |a, b| Elastic {
        min: a.min.max(b.min),
        opt: a.opt,
        max: a.max.min(b.max),
    })
}

/// Whether a break inside of a block leaves too few lines on one side
///
/// `before` and `after` count the consecutive lines of the block on the two
/// sides; nested blocks between lines end the count.
#[must_use]
pub const fn too_few_lines(before: u32, after: u32, orphans: u32, widows: u32) -> bool {
    before > 0 && after > 0 && (before < orphans || after < widows)
}
