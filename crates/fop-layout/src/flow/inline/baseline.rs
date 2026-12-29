//! Where the baselines of inline objects are (7.14)
//!
//! Every object has a table of baselines. A child has a point on its start edge that
//! it aligns with one of the baselines of its parent, and `baseline-shift` moves it from
//! there. The alphabetic baseline of the block is that of the line, from which all
//! heights count here; upwards is positive.
//!
//! The fonts tell the ascender, the descender and the height of the letter x. The other
//! baselines are derived from these, as 7.14.1 allows for fonts without a table.

use super::metrics::Nominal;
use crate::flow::frame::{Frame, FrameId};
use crate::flow::style::TextStyles;
use crate::flow::Mpt;
use fop_core::style::{
    AlignmentAdjust, AlignmentBaseline, BaselineShift, DominantBaseline, LineHeight,
};
use fop_core::{ComputedStyle, FoNodeData, FoTree};
use fop_fonts::{FontSession, LineMetrics};
use fop_types::Length;
use fop_types::NumberMap;
use std::sync::Arc;

/// `line-height="normal"` in percent of the font size (7.16.4 recommends 100 to 120)
pub(super) const NORMAL: Mpt = 120;

/// How far `super` raises an object, and `sub` lowers it, in parts of the font size of
/// its parent. No font table of these is read yet, and the choice is left to the
/// formatter (7.14.3).
const SUPER: Mpt = 3;
const SUB: Mpt = 5;

/// `line-height` as one length
pub(super) fn line_height(style: &ComputedStyle) -> Mpt {
    let size = style.font.size.to_mpt();
    match style.text.line_height {
        LineHeight::Normal => size * NORMAL / 100,
        LineHeight::Factor(factor) => (size as f64 * f64::from(factor)).round() as Mpt,
        // Percentages are lengths by now.
        LineHeight::Space(space) => space.optimum.length.to_mpt().max(0),
    }
}

/// The baselines of a font at a size, or of an object without text
#[derive(Clone, Copy, Debug)]
enum Table {
    Font {
        ascent: Mpt,
        descent: Mpt,
        x_height: Mpt,
    },
    /// A graphic or a rule stands on its after edge.
    Graphic { height: Mpt },
    /// An `fo:inline-container` stands on the baseline of its first line.
    Container(Heights),
}

/// How far an object without text of its own reaches above and below its baseline
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Heights {
    pub above: Mpt,
    pub below: Mpt,
    pub is_container: bool,
}

impl Heights {
    fn table(self) -> Table {
        if self.is_container {
            Table::Container(self)
        } else {
            Table::Graphic { height: self.above }
        }
    }
}

impl Table {
    fn of(metrics: LineMetrics) -> Self {
        Self::Font {
            ascent: metrics.ascent.to_mpt(),
            descent: metrics.descent.to_mpt(),
            x_height: metrics.x_height.to_mpt(),
        }
    }

    /// How far a baseline is above the alphabetic one. The edges of a line are not here:
    /// see [`LineEdge`].
    fn height(self, baseline: AlignmentBaseline) -> Mpt {
        use AlignmentBaseline as B;
        match self {
            Self::Font {
                ascent,
                descent,
                x_height,
            } => match baseline {
                B::Auto | B::Baseline | B::Alphabetic => 0,
                B::BeforeEdge | B::TextBeforeEdge => ascent,
                B::AfterEdge | B::TextAfterEdge | B::Ideographic => -descent,
                B::Middle => x_height / 2,
                B::Central => (ascent - descent) / 2,
                B::Hanging => ascent * 4 / 5,
                B::Mathematical => ascent / 2,
            },
            Self::Graphic { height } => match baseline {
                B::BeforeEdge | B::TextBeforeEdge | B::Hanging => height,
                B::Middle | B::Central | B::Mathematical => height / 2,
                _ => 0,
            },
            // The parts of its height, from the before-edge on, are those of 6.6.8.
            Self::Container(Heights { above, below, .. }) => {
                let down = |tenths: Mpt| above - (above + below) * tenths / 10;
                match baseline {
                    B::Auto | B::Baseline => 0,
                    B::BeforeEdge | B::TextBeforeEdge => above,
                    B::AfterEdge | B::TextAfterEdge => -below,
                    B::Middle | B::Central | B::Mathematical => down(5),
                    B::Alphabetic => down(6),
                    B::Ideographic => down(7),
                    B::Hanging => down(2),
                }
            }
        }
    }
}

/// An edge of a line: that of everything in it that is not aligned with an edge itself
/// (7.14.1)
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LineEdge {
    /// `before-edge`, at the top of a line of `lr-tb`
    Before,
    /// `after-edge`
    After,
}

impl LineEdge {
    fn of(baseline: AlignmentBaseline) -> Option<Self> {
        match baseline {
            AlignmentBaseline::BeforeEdge => Some(Self::Before),
            AlignmentBaseline::AfterEdge => Some(Self::After),
            _ => None,
        }
    }
}

/// Where an object is in its line
#[derive(Clone, Copy, Debug)]
pub(super) struct Placed {
    /// The edge of the line that it or an object around it is aligned with. Heights count
    /// from there then, and else from the baseline of the line.
    pub edge: Option<LineEdge>,
    /// How far its alphabetic baseline is above that of the line
    pub shift: Mpt,
    /// How much of that comes from `baseline-shift`, its own and that of the objects
    /// around it
    pub raised: Mpt,
    /// The baselines that its children align with, and their own alphabetic one
    table: Table,
    origin: Mpt,
    /// The one of them that children align with if they do not say
    dominant: AlignmentBaseline,
}

/// The places of all objects of a paragraph
pub(super) struct Baselines<'b> {
    pub tree: &'b FoTree,
    styles: (&'b mut TextStyles, &'b FontSession),
    /// The heights of graphics, rules and containers, by their frames
    pub graphics: NumberMap<FrameId, Heights>,
    /// Whether the half-leading of an object is a part of it
    expanded: bool,
    /// By the address of the frame
    known: NumberMap<*const Frame, Placed>,
}

impl<'b> Baselines<'b> {
    pub fn new(
        tree: &'b FoTree,
        styles: (&'b mut TextStyles, &'b FontSession),
        graphics: NumberMap<FrameId, Heights>,
        expanded: bool,
    ) -> Self {
        Self {
            tree,
            styles,
            graphics,
            expanded,
            known: NumberMap::default(),
        }
    }

    /// The heights of the first font of a style
    pub fn metrics(&mut self, style: &Arc<ComputedStyle>) -> LineMetrics {
        let (styles, fonts) = &mut self.styles;
        styles.metrics(fonts, style)
    }

    /// The place of the object of a frame. Each frame is looked at once.
    pub fn place(&mut self, frame: &Arc<Frame>) -> Placed {
        let mut inner = Vec::new();
        let mut next = Some(frame);
        let mut placed = None;
        while let Some(frame) = next {
            if let Some(known) = self.known.get(&Arc::as_ptr(frame)) {
                placed = Some(*known);
                break;
            }
            inner.push(frame);
            next = frame.around();
        }
        // The outermost frame is that of the paragraph, with the style of the block.
        let mut parent: Option<(Placed, &Arc<Frame>)> =
            placed.zip(inner.last().map_or(Some(frame), |frame| frame.around()));
        for frame in inner.into_iter().rev() {
            super::collect::work(1);
            let own = match &parent {
                Some((parent, around)) => self.child(frame, parent, &around.style),
                None => self.root(&frame.style),
            };
            self.known.insert(Arc::as_ptr(frame), own);
            parent = Some((own, frame));
        }
        match parent {
            Some((placed, _)) => placed,
            None => self.root(&frame.style),
        }
    }

    fn root(&mut self, style: &Arc<ComputedStyle>) -> Placed {
        Placed {
            edge: None,
            shift: 0,
            raised: 0,
            table: Table::of(self.metrics(style)),
            origin: 0,
            dominant: named(style.inline.dominant_baseline)
                .unwrap_or(AlignmentBaseline::Alphabetic),
        }
    }

    fn child(&mut self, frame: &Frame, parent: &Placed, around: &ComputedStyle) -> Placed {
        if !self.is_aligned(frame) {
            return *parent;
        }
        let style = &frame.style;
        let given = &style.inline;
        let graphic = self.graphics.get(&frame.id).copied();
        let edge = LineEdge::of(given.alignment_baseline);
        let table = match graphic {
            Some(heights) => heights.table(),
            None => Table::of(self.metrics(style)),
        };
        let of_parent = match given.alignment_baseline {
            AlignmentBaseline::Auto | AlignmentBaseline::Baseline => parent.dominant,
            other => other,
        };
        let point = match given.alignment_adjust {
            AlignmentAdjust::Length(length) => {
                let height = |heights: Heights| heights.above + heights.below;
                let base = graphic.map_or_else(|| line_height(style), height);
                let own = named(given.dominant_baseline).unwrap_or(parent.dominant);
                table.height(own) + length.resolve(Length::from_mpt(base)).to_mpt()
            }
            // `auto` is the baseline of the same name.
            AlignmentAdjust::Baseline(AlignmentBaseline::Auto) => match given.alignment_baseline {
                // Its own baseline stands on the one of the parent.
                AlignmentBaseline::Auto | AlignmentBaseline::Baseline
                    if matches!(table, Table::Container(_)) =>
                {
                    0
                }
                _ => match (edge, graphic) {
                    (Some(edge), None) => self.edge_of(style, edge),
                    _ => table.height(of_parent),
                },
            },
            AlignmentAdjust::Baseline(AlignmentBaseline::Baseline) => {
                table.height(named(given.dominant_baseline).unwrap_or(parent.dominant))
            }
            AlignmentAdjust::Baseline(other) => table.height(other),
        };
        let size = around.font.size.to_mpt();
        let raise = match given.baseline_shift {
            BaselineShift::Baseline => 0,
            BaselineShift::Super => size / SUPER,
            BaselineShift::Sub => -size / SUB,
            BaselineShift::Length(shift) => shift
                .resolve(Length::from_mpt(line_height(around)))
                .to_mpt(),
        };
        let (stands_on, raised) = match edge {
            Some(_) => (0, raise),
            None => (
                parent.origin + parent.table.height(of_parent),
                parent.raised + raise,
            ),
        };
        let shift = stands_on - point + raise;
        // The table of the parent goes on as long as the object stands in it (7.14.5).
        let stays = given.baseline_shift == BaselineShift::Baseline
            && of_parent == parent.dominant
            && given.alignment_adjust == AlignmentAdjust::default()
            && matches!(
                given.dominant_baseline,
                DominantBaseline::Auto | DominantBaseline::NoChange | DominantBaseline::UseScript
            );
        let dominant = named(given.dominant_baseline).unwrap_or(parent.dominant);
        let (table, origin) = if stays {
            (parent.table, parent.origin)
        } else {
            (table, shift)
        };
        Placed {
            edge: edge.or(parent.edge),
            shift,
            raised,
            table,
            origin,
            dominant,
        }
    }

    /// How far an edge of text in a style is above its baseline
    fn edge_of(&mut self, style: &Arc<ComputedStyle>, edge: LineEdge) -> Mpt {
        let nominal = Nominal::new(self.metrics(style), style);
        let reach = nominal.reach(self.expanded);
        match edge {
            LineEdge::Before => reach.above,
            LineEdge::After => -reach.below,
        }
    }

    /// Whether the alignment properties apply to the object of a frame. An `fo:wrapper`
    /// generates no area.
    pub fn is_aligned(&self, frame: &Frame) -> bool {
        let node = self.tree.get(frame.node);
        node.is_some_and(|node| {
            matches!(
                node.data,
                FoNodeData::Inline
                    | FoNodeData::InitialPropertySet
                    | FoNodeData::BasicLink { .. }
                    | FoNodeData::Character { .. }
                    | FoNodeData::PageNumber
                    | FoNodeData::PageNumberCitation { .. }
                    | FoNodeData::PageNumberCitationLast { .. }
                    | FoNodeData::Leader
                    | FoNodeData::ExternalGraphic { .. }
                    | FoNodeData::InstreamForeignObject { .. }
                    | FoNodeData::InlineContainer
            )
        })
    }
}

/// The baseline that a value of `dominant-baseline` names, `None` for that of the parent
fn named(dominant: DominantBaseline) -> Option<AlignmentBaseline> {
    use {AlignmentBaseline as A, DominantBaseline as D};
    Some(match dominant {
        D::Auto | D::UseScript | D::NoChange | D::ResetSize => return None,
        D::Ideographic => A::Ideographic,
        D::Alphabetic => A::Alphabetic,
        D::Hanging => A::Hanging,
        D::Mathematical => A::Mathematical,
        D::Central => A::Central,
        D::Middle => A::Middle,
        D::TextAfterEdge => A::TextAfterEdge,
        D::TextBeforeEdge => A::TextBeforeEdge,
    })
}

#[cfg(test)]
mod tests;
