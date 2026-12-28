//! How high lines are, and where their baselines are
//!
//! A line has the height of the block's own font, and room for everything in it
//! that is larger, as `line-stacking-strategy` says (4.5, 7.16.6). The heights of a
//! font are those of the first font of its style: a character that comes from
//! another font does not make its line higher than the others.

use super::items::{InlineKind, Piece};
use crate::flow::element::Elastic;
use crate::flow::frame::{resolve_spaces, Case, Frame, SpaceSpec};
use crate::flow::style::font_request;
use crate::flow::Mpt;
use fop_core::style::{Conditionality, LineHeight, LineStackingStrategy, SpacePrecedence};
use fop_core::{ComputedStyle, FoNodeData, FoTree};
use fop_fonts::FontSession;
use std::collections::HashMap;
use std::sync::Arc;

/// `line-height="normal"` in percent of the font size (7.16.4 recommends 100 to 120)
const NORMAL: Mpt = 120;

/// How far something reaches above and below a baseline
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Reach {
    above: Mpt,
    below: Mpt,
}

impl Reach {
    fn enclose(self, other: Self) -> Self {
        Self {
            above: self.above.max(other.above),
            below: self.below.max(other.below),
        }
    }
}

/// The font of an object, and the room that `line-height` adds to it
#[derive(Clone, Copy, Debug)]
struct Nominal {
    /// `text-altitude` and `text-depth`
    font: Reach,
    /// The half-leading before and after
    leading: [Elastic; 2],
}

impl Nominal {
    fn new(fonts: &FontSession, style: &ComputedStyle) -> Self {
        let size = style.font.size;
        let metrics = fonts.primary_metrics(&font_request(style), size);
        let given = &style.inline;
        let font = Reach {
            above: given.text_altitude.unwrap_or(metrics.ascent).to_mpt(),
            below: given.text_depth.unwrap_or(metrics.descent).to_mpt(),
        };
        let height = match style.text.line_height {
            LineHeight::Normal => Elastic::rigid(size.to_mpt() * NORMAL / 100),
            LineHeight::Factor(factor) => {
                Elastic::rigid((size.to_mpt() as f64 * f64::from(factor)).round() as Mpt)
            }
            // Percentages are lengths by now.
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
    /// The lines of a block with this style
    #[must_use]
    pub fn new(fonts: &FontSession, style: &ComputedStyle) -> Self {
        let nominal = Nominal::new(fonts, style);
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

    /// The size of a line with these pieces in it
    #[must_use]
    pub fn line<'p>(&self, pieces: impl IntoIterator<Item = &'p Piece>) -> LineSize {
        let by_line_height = self.strategy == LineStackingStrategy::LineHeight;
        let nominal = if by_line_height {
            self.nominal.expanded()
        } else {
            self.nominal.font
        };
        let reach = if self.strategy == LineStackingStrategy::FontHeight {
            nominal
        } else {
            pieces.into_iter().fold(nominal, |reach, piece| {
                reach.enclose(Reach {
                    above: piece.above,
                    below: piece.below,
                })
            })
        };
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
            leading: self.spaces.unwrap_or_default(),
        }
    }
}

/// The half-leading between two lines that is no part of them: right after the first
/// one, and right before the second one
///
/// It merges with that of other lines of the paragraph, but never with the spaces
/// of blocks. `together` tells whether both lines are neighbours in one paragraph;
/// then all of it counts as being after the first one.
#[must_use]
pub fn leading_between(
    previous: Option<&[SpaceSpec; 2]>,
    next: Option<&[SpaceSpec; 2]>,
    together: bool,
    case: Case,
) -> [Elastic; 2] {
    let after = previous.map_or(SpaceSpec::NONE, |leading| leading[1]);
    let before = next.map_or(SpaceSpec::NONE, |leading| leading[0]);
    match case {
        Case::None if together => [
            resolve_spaces(&[after, before], false, false),
            Elastic::ZERO,
        ],
        Case::None => [after.len, before.len],
        Case::Before => [resolve_spaces(&[after], false, true), Elastic::ZERO],
        Case::After => [Elastic::ZERO, resolve_spaces(&[before], true, false)],
    }
}

/// Finds out how far the pieces of a paragraph reach, with all inlines around them.
///
/// `block` is the style of the block. If its strategy is `line-height`, the values
/// include the half-leading of each object. A piece that has no height, such as an
/// empty inline with an id, reaches as far as the text of the block.
pub(super) fn set_reach(
    pieces: &mut [Piece],
    block: &Arc<ComputedStyle>,
    tree: &FoTree,
    fonts: &FontSession,
) {
    let mut reaches = Reaches {
        tree,
        fonts,
        expanded: block.text.line_stacking_strategy == LineStackingStrategy::LineHeight,
        styles: HashMap::new(),
        frames: HashMap::new(),
    };
    let nominal = reaches.style(block);
    for piece in pieces {
        let empty = piece.kind == InlineKind::Nothing;
        let around = reaches.around(&piece.frame, empty);
        let own = (!empty).then(|| reaches.style(&piece.frame.style));
        let reach = match (own, around) {
            (Some(own), Some(around)) => own.enclose(around),
            (own, around) => own.or(around).unwrap_or(nominal),
        };
        piece.above = reach.above + piece.shift;
        piece.below = reach.below - piece.shift;
    }
}

struct Reaches<'r> {
    tree: &'r FoTree,
    fonts: &'r FontSession,
    /// Whether each object has its own half-leading
    expanded: bool,
    /// By the address of the style
    styles: HashMap<*const ComputedStyle, Reach>,
    /// By the address of the frame, and for pieces without content separately
    frames: HashMap<(*const Frame, bool), Option<Reach>>,
}

impl Reaches<'_> {
    fn style(&mut self, style: &Arc<ComputedStyle>) -> Reach {
        *self.styles.entry(Arc::as_ptr(style)).or_insert_with(|| {
            let nominal = Nominal::new(self.fonts, style);
            if self.expanded {
                nominal.expanded()
            } else {
                nominal.font
            }
        })
    }

    /// How far the inline-areas around a piece reach. Each frame is looked at once.
    fn around(&mut self, frame: &Arc<Frame>, empty: bool) -> Option<Reach> {
        let mut inner = Vec::new();
        let mut reach = None;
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
            // An empty object is only there if something of it can be seen.
            let visible = !empty || frame.edge.iter().any(|edge| !edge.is_empty());
            if visible && self.has_area(frame) {
                let own = self.style(&frame.style);
                reach = Some(reach.map_or(own, |reach: Reach| reach.enclose(own)));
            }
            self.frames.insert((Arc::as_ptr(frame), empty), reach);
        }
        reach
    }

    /// Whether the object of a frame has an inline-area around others. An
    /// `fo:wrapper` has none, and the frame of the paragraph stands for the block.
    fn has_area(&self, frame: &Frame) -> bool {
        let node = self.tree.get(frame.node);
        node.is_some_and(|node| {
            matches!(node.data, FoNodeData::Inline | FoNodeData::BasicLink { .. })
        })
    }
}
