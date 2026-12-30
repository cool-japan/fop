//! How high lines are, and where their baselines are
//!
//! A line has the height of the block's own font, and room for everything in it
//! that is larger, as `line-stacking-strategy` says (4.5, 7.16.6). The heights of a
//! font are those of the first font of its style: a character that comes from
//! another font does not make its line higher than the others.

use super::baseline::{line_height, Baselines, Heights, LineEdge, Placed};
use super::items::{InlineKind, Object, Piece};
use crate::flow::element::Elastic;
use crate::flow::frame::{Frame, FrameId, SpaceSpec};
use crate::flow::style::TextStyles;
use crate::flow::Mpt;
use fop_core::style::{
    BackgroundImage, BorderSide, Conditionality, LengthConditional, LengthPercent, LineHeight,
    LineHeightShiftAdjustment, LineStackingStrategy, SpacePrecedence,
};
use fop_core::{ComputedStyle, FoNodeData, FoTree};
use fop_fonts::{FontSession, LineMetrics};
use fop_types::Length;
use fop_types::NumberMap;
use std::sync::Arc;

/// How far something reaches above and below a baseline, or an edge of its line
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reach {
    /// Upwards
    pub above: Mpt,
    /// Downwards
    pub below: Mpt,
}

impl Reach {
    /// Both together
    pub(super) fn enclose(self, other: Self) -> Self {
        Self {
            above: self.above.max(other.above),
            below: self.below.max(other.below),
        }
    }

    fn enclose_some(self, other: Option<Self>) -> Self {
        other.map_or(self, |other| self.enclose(other))
    }

    /// How far an edge is above the baseline
    pub(super) fn edge(self, edge: Option<LineEdge>) -> Mpt {
        match edge {
            None => 0,
            Some(LineEdge::Before) => self.above,
            Some(LineEdge::After) => -self.below,
        }
    }

    /// The same with its own baseline this much higher
    fn raised(self, shift: Mpt) -> Self {
        Self {
            above: self.above + shift,
            below: self.below - shift,
        }
    }
}

/// The font of an object, and the room that `line-height` adds to it
#[derive(Clone, Copy, Debug)]
pub(super) struct Nominal {
    /// `text-altitude` and `text-depth`
    font: Reach,
    /// The half-leading before and after
    leading: [Elastic; 2],
}

impl Nominal {
    pub fn new(metrics: LineMetrics, style: &ComputedStyle) -> Self {
        let given = &style.inline;
        let font = Reach {
            above: given.text_altitude.unwrap_or(metrics.ascent).to_mpt(),
            below: given.text_depth.unwrap_or(metrics.descent).to_mpt(),
        };
        let height = match style.text.line_height {
            LineHeight::Normal | LineHeight::Factor(_) => Elastic::rigid(line_height(style)),
            LineHeight::Space(space) => Elastic {
                min: space.minimum.length.to_mpt().max(0),
                opt: space.optimum.length.to_mpt().max(0),
                max: space.maximum.length.to_mpt().max(0),
            },
        };
        let leading = height - Elastic::rigid(font.above + font.below);
        let before = Elastic {
            min: leading.min / 2,
            opt: leading.opt / 2,
            max: leading.max / 2,
        };
        Self {
            font,
            leading: [before, leading - before],
        }
    }

    /// The font, with the half-leading around it if that is a part of it
    pub fn reach(self, expanded: bool) -> Reach {
        if expanded {
            self.expanded()
        } else {
            self.font
        }
    }

    /// The font with the half-leading around it
    fn expanded(self) -> Reach {
        Reach {
            above: self.font.above + self.leading[0].opt,
            below: self.font.below + self.leading[1].opt,
        }
    }
}

/// What all lines of a block have in common
#[derive(Clone, Copy, Debug)]
pub struct BlockLines {
    strategy: LineStackingStrategy,
    nominal: Nominal,
    /// The half-leading as spaces of their own, if they can merge or vanish
    spaces: Option<[SpaceSpec; 2]>,
}

/// Half-leading that is a part of its line. The space beside it is empty, but as it
/// is forced, the half-leading of another line that is not gives way to it (4.3.1).
const INSIDE: SpaceSpec = SpaceSpec {
    len: Elastic::ZERO,
    precedence: None,
    retain: true,
};

/// The size of one line
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineSize {
    /// Its height without [`LineSize::leading`]
    pub height: Elastic,
    /// From its top to the baseline if it has its best height
    pub baseline: Mpt,
    /// The space before and after it
    pub leading: [SpaceSpec; 2],
}

impl BlockLines {
    /// The lines of a block with this style, whose first font has these heights
    #[must_use]
    pub fn new(metrics: LineMetrics, style: &ComputedStyle) -> Self {
        let nominal = Nominal::new(metrics, style);
        let strategy = style.text.line_stacking_strategy;
        // A height that is given as a length is forced and retained (7.16.4), so
        // that its leading is simply a part of the line. With `line-height` as the
        // strategy that is always so (4.5).
        let spaces = match style.text.line_height {
            LineHeight::Space(space) if strategy != LineStackingStrategy::LineHeight => {
                let retain = space.conditionality == Conditionality::Retain;
                let precedence = match space.precedence {
                    SpacePrecedence::Force => None,
                    SpacePrecedence::Value(value) => Some(value),
                };
                (precedence.is_some() || !retain).then(|| {
                    nominal.leading.map(|len| SpaceSpec {
                        len,
                        precedence,
                        retain,
                    })
                })
            }
            _ => None,
        };
        Self {
            strategy,
            nominal,
            spaces,
        }
    }

    /// How far a line with these pieces in it reaches: without those that are aligned
    /// with its edges, and with them
    pub(super) fn reach<'p>(&self, pieces: impl IntoIterator<Item = &'p Piece>) -> [Reach; 2] {
        let by_line_height = self.strategy == LineStackingStrategy::LineHeight;
        let nominal = self.nominal.reach(by_line_height);
        if self.strategy == LineStackingStrategy::FontHeight {
            return [nominal; 2];
        }
        enclosing(nominal, pieces)
    }

    /// The size of a line with these pieces in it
    #[must_use]
    pub fn line<'p>(&self, pieces: impl IntoIterator<Item = &'p Piece>) -> LineSize {
        let by_line_height = self.strategy == LineStackingStrategy::LineHeight;
        let [_, reach] = self.reach(pieces);
        let inner = Elastic::rigid(reach.above + reach.below);
        let [before, after] = self.nominal.leading;
        let (height, baseline) = if by_line_height || self.spaces.is_some() {
            (inner, reach.above)
        } else {
            (before + inner + after, before.opt + reach.above)
        };
        LineSize {
            height,
            baseline,
            leading: match self.spaces {
                Some(spaces) => spaces,
                // The spaces of these lines are zero (4.5).
                None if by_line_height => [SpaceSpec::NONE; 2],
                None => [INSIDE; 2],
            },
        }
    }
}

/// What pieces make of the reach that a line has without them. The edges of the line are
/// those of the first result, which does not have the pieces that are aligned with them.
fn enclosing<'p>(own: Reach, pieces: impl IntoIterator<Item = &'p Piece>) -> [Reach; 2] {
    let mut hung = [None::<Reach>; 2];
    let inner = pieces.into_iter().fold(own, |reach, piece| {
        for (all, own) in hung.iter_mut().zip(piece.hung) {
            *all = all.map_or(own, |all| Some(all.enclose_some(own)));
        }
        reach.enclose(Reach {
            above: piece.above,
            below: piece.below,
        })
    });
    let [before, after] = hung;
    let hung = [(before, LineEdge::Before), (after, LineEdge::After)];
    let all = hung.into_iter().fold(inner, |reach, (hung, edge)| {
        reach.enclose_some(hung.map(|hung| hung.raised(inner.edge(Some(edge)))))
    });
    [inner, all]
}

/// The border rectangles of the inline objects of a paragraph that can be seen or
/// clicked, as distances above and below the baseline of the line or one of its edges
pub(super) type Boxes = NumberMap<FrameId, (Option<LineEdge>, Reach)>;

/// Finds out where the baselines of the pieces of a paragraph are, and how far these
/// reach with all inlines around them.
///
/// `block` is the style of the block. If its strategy is `line-height`, the values
/// include the half-leading of each object. A piece that has no height, such as an
/// empty inline with an id, reaches as far as the text of the block. So does one that is
/// aligned with an edge of the line. Percentages of
/// paddings refer to `base`.
pub(super) fn set_reach(
    pieces: &mut [Piece],
    block: &Arc<ComputedStyle>,
    base: Length,
    tree: &FoTree,
    (styles, fonts): (&mut TextStyles, &FontSession),
) -> Boxes {
    let graphics = pieces.iter().filter_map(|piece| {
        let [above, below] = match piece.object.as_deref()? {
            Object::Graphic(graphic) => [graphic.height, 0],
            Object::Rule(thickness) => [*thickness, 0],
            Object::Container(container) => container.reach,
            Object::Dots(_) | Object::Content(..) => return None,
        };
        let heights = Heights {
            above,
            below,
            is_container: piece.kind == InlineKind::Container,
        };
        Some((piece.frame.id, heights))
    });
    let expanded = block.text.line_stacking_strategy == LineStackingStrategy::LineHeight;
    let mut reaches = Reaches {
        baselines: Baselines::new(tree, (styles, fonts), graphics.collect(), expanded),
        base,
        expanded,
        unshifted: block.text.line_height_shift_adjustment
            == LineHeightShiftAdjustment::DisregardShifts,
        styles: NumberMap::default(),
        frames: NumberMap::default(),
        boxes: NumberMap::default(),
    };
    let nominal = reaches.style(block);
    for piece in pieces {
        let empty = piece.kind == InlineKind::Nothing;
        let mut found = reaches.around(&piece.frame, empty);
        let placed = reaches.baselines.place(&piece.frame);
        (piece.edge, piece.shift) = (placed.edge, placed.shift);
        if !empty {
            let own = reaches.frame(&piece.frame);
            found.add(placed.edge, own);
        }
        // What it repeats has its own baseline as that of its line.
        if let Some(Object::Content(content, _)) = piece.object.as_deref() {
            let shift = reaches.counted_shift(&piece.frame);
            if let Some(reach) = content.text.reach(&content.text.pieces) {
                found.add(placed.edge, reach[1].raised(shift));
            }
        }
        let reach = found.line.unwrap_or(nominal);
        piece.above = reach.above;
        piece.below = reach.below;
        piece.hung = found.hung;
    }
    reaches.boxes
}

/// How far some objects reach
#[derive(Clone, Copy, Debug, Default)]
struct Found {
    /// From the baseline of the line
    line: Option<Reach>,
    /// From its before-edge and from its after-edge
    hung: [Option<Reach>; 2],
}

impl Found {
    fn add(&mut self, edge: Option<LineEdge>, reach: Reach) {
        let all = match edge {
            None => &mut self.line,
            Some(LineEdge::Before) => &mut self.hung[0],
            Some(LineEdge::After) => &mut self.hung[1],
        };
        *all = Some(reach.enclose_some(*all));
    }
}

struct Reaches<'r> {
    baselines: Baselines<'r>,
    /// What percentages of paddings refer to
    base: Length,
    /// Whether each object has its own half-leading
    expanded: bool,
    /// Whether `baseline-shift` does not count
    unshifted: bool,
    /// By the address of the style
    styles: NumberMap<*const ComputedStyle, Reach>,
    /// By the address of the frame, and for pieces without content separately
    frames: NumberMap<(*const Frame, bool), Found>,
    boxes: Boxes,
}

impl Reaches<'_> {
    fn style(&mut self, style: &Arc<ComputedStyle>) -> Reach {
        *self.styles.entry(Arc::as_ptr(style)).or_insert_with(|| {
            Nominal::new(self.baselines.metrics(style), style).reach(self.expanded)
        })
    }

    /// How far the baseline of an object is above that of the line, as far as that counts
    /// for the height of the line
    fn counted_shift(&mut self, frame: &Arc<Frame>) -> Mpt {
        let placed = self.baselines.place(frame);
        if self.unshifted {
            placed.shift - placed.raised
        } else {
            placed.shift
        }
    }

    /// How far the object of a frame reaches from the baseline of the line
    fn frame(&mut self, frame: &Arc<Frame>) -> Reach {
        let shift = self.counted_shift(frame);
        let graphic = self.baselines.graphics.get(&frame.id);
        let own = match graphic {
            Some(&Heights { above, below, .. }) => Reach { above, below },
            None => self.style(&frame.style),
        };
        own.raised(shift)
    }

    /// Remembers the border rectangle of an object if something of it can be seen.
    fn add_box(&mut self, frame: &Arc<Frame>) {
        let style = &frame.style;
        let tree = self.baselines.tree;
        let data = tree.get(frame.node).map(|node| &node.data);
        // The frame of the paragraph stands for the block, or for the leader around it.
        if frame.around().is_none() || !self.baselines.is_aligned(frame) {
            return;
        }
        let is_link = matches!(data, Some(FoNodeData::BasicLink { .. }));
        if !is_link && !is_decorated(style) {
            return;
        }
        let length = |given: &LengthConditional| given.length.resolve(self.base).to_mpt();
        let (border, padding) = (&style.border.sides, &style.border.padding);
        let edges = [
            length(&border.before.width) + length(&padding.before),
            length(&border.after.width) + length(&padding.after),
        ];
        let Placed { edge, shift, .. } = self.baselines.place(frame);
        let content = match self.baselines.graphics.get(&frame.id) {
            // The height of a graphic is that of its border rectangle.
            Some(heights) if !matches!(data, Some(FoNodeData::Leader)) => Reach {
                above: heights.above - edges[0],
                below: heights.below - edges[1],
            },
            Some(heights) => Reach {
                above: heights.above,
                below: 0,
            },
            None => Nominal::new(self.baselines.metrics(style), style).font,
        };
        let content = content.raised(shift);
        let area = Reach {
            above: content.above + edges[0],
            below: content.below + edges[1],
        };
        self.boxes.insert(frame.id, (edge, area));
    }

    /// How far the inline-areas around a piece reach. Each frame is looked at once.
    fn around(&mut self, frame: &Arc<Frame>, empty: bool) -> Found {
        let mut inner = Vec::new();
        let mut reach = Found::default();
        let mut next = Some(frame);
        while let Some(frame) = next {
            if let Some(known) = self.frames.get(&(Arc::as_ptr(frame), empty)) {
                reach = *known;
                break;
            }
            inner.push(frame);
            next = frame.around();
        }
        for frame in inner.into_iter().rev() {
            super::collect::work(1);
            if !self.boxes.contains_key(&frame.id) {
                self.add_box(frame);
            }
            // An empty object is only there if something of it can be seen.
            let visible = !empty || frame.edge.iter().any(|edge| !edge.is_empty());
            if visible && self.has_area(frame) {
                let own = self.frame(frame);
                reach.add(self.baselines.place(frame).edge, own);
            }
            self.frames.insert((Arc::as_ptr(frame), empty), reach);
        }
        reach
    }

    /// Whether the object of a frame has an inline-area around others. An
    /// `fo:wrapper` has none, and the frame of the paragraph stands for the block. An
    /// `fo:initial-property-set` stands for an `fo:inline`.
    fn has_area(&self, frame: &Frame) -> bool {
        let node = self.baselines.tree.get(frame.node);
        node.is_some_and(|node| {
            matches!(
                node.data,
                FoNodeData::Inline | FoNodeData::BasicLink { .. } | FoNodeData::InitialPropertySet
            )
        })
    }
}

/// Whether an object has a background or a border
pub(super) fn is_decorated(style: &ComputedStyle) -> bool {
    let sides = &style.border.sides;
    let sides = [&sides.before, &sides.after, &sides.start, &sides.end];
    let has_width = |side: &BorderSide| side.width.length != LengthPercent::ZERO;
    style.background.color.a != 0
        || style.background.image != BackgroundImage::None
        || sides.into_iter().any(has_width)
}
