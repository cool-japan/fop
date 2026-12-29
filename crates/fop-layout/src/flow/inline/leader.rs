//! `fo:leader` (6.6.9, 7.22)
//!
//! A leader has a length that is as elastic as the spaces of a justified line. Its
//! pattern is laid out when that is known: as often as it fits, from the start of the
//! leader or, with `leader-alignment`, in step with the leaders of other lines.

use super::items::{InlineKind, Object, Paragraph, Piece};
use super::place::{LineContent, Spot};
use crate::area::{append, open, LeaderRun, Origin, PageNode, PageNodeKind, TextRun};
use crate::flow::element::Elastic;
use crate::flow::style::text_style;
use crate::flow::Mpt;
use crate::Services;
use fop_core::style::{LeaderAlignment, LeaderPattern, RuleStyle};
use fop_core::{ComputedStyle, Result};
use fop_fonts::{FontFeature, ShapedLine};
use fop_types::{Length, Resource};
use std::sync::Arc;

/// No page has room for more patterns that can be seen.
const MOST: Mpt = 100_000;

/// `leader-length`, with percentages of `base`. A minimum above the others wins.
pub(super) fn length(style: &ComputedStyle, base: Length) -> Elastic {
    let length = &style.leader.length;
    let [min, opt, max] = [length.minimum, length.optimum, length.maximum].map(|length| {
        let given = length.given().unwrap_or_default();
        given.resolve(base).to_mpt()
    });
    let min = min.max(0);
    let max = max.max(min);
    Elastic {
        min,
        opt: opt.clamp(min, max),
        max,
    }
}

/// `leader-pattern-width`, if it is a length. A width of zero says nothing and is taken
/// as `use-font-metrics`.
fn pattern_width(style: &ComputedStyle, base: Length) -> Option<Mpt> {
    let width = style.leader.pattern_width.given()?;
    let width = width.resolve(base).to_mpt();
    (width > 0).then_some(width)
}

/// The place of a leader in its line
#[derive(Clone, Copy, Debug)]
pub(super) struct Room {
    /// Its left end
    pub x: Mpt,
    /// Its length
    pub width: Mpt,
    /// Whether it begins at its right end
    pub backwards: bool,
}

impl Room {
    /// Where patterns of this width begin, from left to right: how often they fit, and
    /// the left end of the first one
    ///
    /// `last` is the width that the last one needs. `anchor` is where the patterns of all
    /// leaders are counted from, if they are to be in step.
    fn patterns(self, pitch: Mpt, last: Mpt, anchor: Option<Mpt>) -> (Mpt, Mpt) {
        if pitch <= 0 || last > self.width {
            return (0, self.x);
        }
        // From the start of the leader to that of the first pattern
        let first = match (anchor, self.backwards) {
            (None, _) => 0,
            (Some(anchor), false) => (anchor - self.x).rem_euclid(pitch),
            (Some(anchor), true) => (self.x + self.width - anchor).rem_euclid(pitch),
        };
        let room = self.width - first - last;
        if room < 0 {
            return (0, self.x);
        }
        let count = (room / pitch + 1).min(MOST);
        let x = if self.backwards {
            self.x + self.width - first - (count - 1) * pitch - last
        } else {
            self.x + first
        };
        (count, x)
    }
}

/// Adds the pattern of a leader to a page.
pub(super) fn paint(
    nodes: &mut Vec<PageNode>,
    services: Services<'_>,
    piece: &Piece,
    room: Room,
    spot: &Spot<'_>,
) -> Result<()> {
    let style = &piece.frame.style;
    let node = piece.frame.node;
    if !matches!(piece.kind, InlineKind::Leader(_)) || room.width <= 0 {
        return Ok(());
    }
    // The start edges of the page and of the column are at the right in text from right
    // to left. The width of the page is not known here, so that of the column is taken.
    let area = &spot.reference;
    let start = area.origin[0];
    let anchor = match (style.leader.alignment, room.backwards) {
        (LeaderAlignment::None, _) => None,
        (LeaderAlignment::Page, false) => Some(0),
        (LeaderAlignment::ReferenceArea, false) => Some(start),
        (_, true) => Some(start + area.size.i),
    };
    match (style.leader.pattern, piece.object.as_deref()) {
        (LeaderPattern::Rule, Some(&Object::Rule(thickness)))
            if thickness > 0 && style.leader.rule_style != RuleStyle::None =>
        {
            let top = Mpt::from(spot.baseline) - thickness;
            let rect = [room.x, top, room.width, thickness];
            let run = LeaderRun {
                style: Arc::clone(style),
            };
            let rect = rect.map(super::place::points);
            open(
                nodes,
                PageNode::new(Some(node), rect, PageNodeKind::Leader(run)),
            );
        }
        (LeaderPattern::Dots, Some(&Object::Dots(width))) => {
            let dot = dots(services, style, 1, 0)?.width().to_mpt();
            // Dots do not overlap (7.22.5).
            let pitch = width.unwrap_or(dot).max(dot);
            let (count, x) = room.patterns(pitch, dot, anchor);
            if count > 0 {
                let line = dots(services, style, count, pitch - dot)?;
                super::place::add_glyphs(
                    nodes,
                    node,
                    TextRun {
                        line: Arc::new(line),
                        baseline: spot.baseline,
                        style: Arc::clone(style),
                        origin: Origin::of(node, "."),
                    },
                    super::place::points(x),
                );
            }
        }
        (LeaderPattern::UseContent, Some(Object::Content(content, width))) => {
            let count = content.items.len();
            let line = LineContent::new(services, content, 0..count, spot)?;
            let own = line.width();
            let spot = &Spot {
                reach: content.edges(0, count),
                ..*spot
            };
            if own <= 0 {
                return Ok(());
            }
            let pitch = width.unwrap_or(own).max(own);
            // Content that is wider than the leader is not shown (7.22.1).
            let (count, x) = room.patterns(pitch, own, anchor);
            for number in 0..count {
                services.ctx.checkpoint()?;
                let mut pattern = Vec::new();
                line.paint(&mut pattern, services, x + number * pitch, spot)?;
                append(nodes, pattern);
                limit_areas(services, nodes)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// A row of dots with this space between two of them
fn dots(
    services: Services<'_>,
    style: &ComputedStyle,
    count: Mpt,
    space: Mpt,
) -> Result<ShapedLine> {
    let mut style = text_style(style);
    style.letter_spacing = Length::from_mpt(space);
    style.word_spacing = Length::ZERO;
    // Kerning between two of them would make the row shorter.
    style.features.push(FontFeature {
        tag: *b"kern",
        value: 0,
    });
    let text = ".".repeat(usize::try_from(count).unwrap_or_default());
    let line = services.fonts.shape_line(services.ctx, &text, &style)?;
    Ok(ShapedLine::clone(&line))
}

/// Whether a leader shows what is in it
pub(super) fn has_content(style: &ComputedStyle) -> bool {
    style.leader.pattern == LeaderPattern::UseContent
}

/// Stops a job that makes more areas than it may. They are counted when their line is
/// ready, and a leader of a few bytes can fill the memory before.
fn limit_areas(services: Services<'_>, nodes: &[PageNode]) -> Result<()> {
    let count = nodes.len() as u64;
    let maximum = services.ctx.limits().maximum(Resource::Areas);
    if maximum.is_some_and(|maximum| count > maximum) {
        services.ctx.charge(Resource::Areas, count)?;
    }
    Ok(())
}

/// What a leader needs besides its style. Percentages refer to `base`, as for its length.
pub(super) fn object(
    style: &ComputedStyle,
    base: Length,
    content: Option<Paragraph>,
) -> Option<Object> {
    let width = pattern_width(style, base);
    match style.leader.pattern {
        LeaderPattern::Rule => Some(Object::Rule(style.leader.rule_thickness.to_mpt().max(0))),
        LeaderPattern::UseContent => content.map(|content| Object::Content(content, width)),
        LeaderPattern::Dots => Some(Object::Dots(width)),
        LeaderPattern::Space => None,
    }
}

#[cfg(test)]
mod tests;
