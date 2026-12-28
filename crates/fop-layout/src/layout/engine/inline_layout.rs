//! Inline and leader layout methods.
//!
//! Handles `fo:inline`, `fo:basic-link` and `fo:leader`.

use crate::area::{Area, AreaTree, AreaType, TraitSet};
use crate::layout::properties::{
    baseline_shift, fixed, line_height, measure_text_metrics, shape_dots, traits,
};
use crate::layout::view::FoView;
use crate::layout::TextAlign;
use fop_core::style::{Keyword, LeaderPattern};
use fop_core::{FoNodeData, NodeId};
use fop_types::{Length, Result};

use super::block_layout::{append, BlockContent};
use super::LayoutEngine;

/// What text takes from the objects around it other than by inheritance
///
/// Inline-level objects have no area of their own, so the area of the text has
/// their traits.
pub(super) struct InlineContext {
    text_align: TextAlign,
    /// The traits of the innermost inline-level object around the text
    outer: TraitSet,
    /// The line height of the object around the text
    line_height: Length,
}

impl InlineContext {
    pub(super) fn of_block(block: &BlockContent<'_>) -> Self {
        Self {
            text_align: block.text_align,
            outer: TraitSet::default(),
            line_height: block.line_height,
        }
    }

    /// Completes the traits of an object, or of text, in this context.
    fn complete(&self, own: TraitSet) -> TraitSet {
        let outer = self.outer.clone();
        let mut traits = own;
        // Lines are aligned by the block.
        traits.text_align = Some(self.text_align);
        traits.link_destination = traits.link_destination.or(outer.link_destination);
        // These are not inherited, but show on all that an object contains.
        if traits.background_color.is_none_or(|color| color.a == 0) {
            traits.background_color = outer.background_color.or(traits.background_color);
        }
        let has_border = |widths: [Length; 4]| widths.iter().any(|width| *width > Length::ZERO);
        if !traits.border_width.is_some_and(has_border) {
            traits.border_width = outer.border_width.or(traits.border_width);
            traits.border_color = outer.border_color.or(traits.border_color);
            traits.border_style = outer.border_style.or(traits.border_style);
            traits.border_radius = traits.border_radius.or(outer.border_radius);
        }
        traits.opacity = traits.opacity.or(outer.opacity);
        traits.baseline_shift = traits.baseline_shift.or(outer.baseline_shift);
        traits
    }
}

impl LayoutEngine<'_> {
    /// Lay out an inline-level object, or text in one, on the current line of a
    /// block. Returns whether there is anything on the line.
    ///
    /// White space between the objects would not show, and takes no line.
    pub(super) fn layout_inline(
        &self,
        fo_tree: FoView<'_>,
        node_id: NodeId,
        area_tree: &mut AreaTree,
        block: &BlockContent<'_>,
        context: &InlineContext,
    ) -> Result<bool> {
        let style = fo_tree.style(node_id);
        let own = || {
            context.complete(TraitSet {
                baseline_shift: baseline_shift(style, context.line_height),
                ..traits(style)
            })
        };
        let outer = match fo_tree.data(node_id) {
            Some(FoNodeData::Text(text)) => {
                // White space is collapsed as in the text of a block, which the
                // line breaker splits into words.
                let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
                if text.is_empty() {
                    return Ok(false);
                }
                // The style is that of the parent, whose shift is known.
                let traits = context.complete(TraitSet {
                    baseline_shift: None,
                    ..traits(style)
                });
                let area = Area::text(block.line(), text).with_traits(traits);
                append(area_tree, block.area, area)?;
                return Ok(true);
            }
            Some(FoNodeData::Inline) => own(),
            Some(FoNodeData::BasicLink {
                external_destination,
                internal_destination,
            }) => TraitSet {
                link_destination: external_destination
                    .clone()
                    .or_else(|| internal_destination.clone()),
                ..own()
            },
            Some(data) => {
                log::warn!(
                    "fo:{} is not laid out inside of an inline or a link; its content is lost",
                    data.element_name()
                );
                return Ok(true);
            }
            None => return Ok(false),
        };
        let context = InlineContext {
            text_align: context.text_align,
            outer,
            line_height: line_height(style),
        };
        let mut has_content = false;
        for child_id in fo_tree.children(node_id) {
            has_content |= self.layout_inline(fo_tree, child_id, area_tree, block, &context)?;
        }
        Ok(has_content)
    }

    /// Lay out a leader (dots, rule, space, etc.), which takes a whole line.
    pub(super) fn layout_leader(
        &self,
        fo_tree: FoView<'_>,
        node_id: NodeId,
        area_tree: &mut AreaTree,
        block: &BlockContent<'_>,
    ) -> Result<()> {
        let style = fo_tree.style(node_id);
        let leader = &style.leader;
        let mut leader_traits = traits(style).for_text();
        leader_traits.text_align = Some(block.text_align);
        // The renderers draw the pattern.
        leader_traits.is_leader = Some(leader.pattern.as_str().to_string());
        if leader.pattern == LeaderPattern::Rule {
            leader_traits.rule_thickness = Some(leader.rule_thickness);
            leader_traits.rule_style = Some(leader.rule_style.as_str().to_string());
        }

        let mut rect = block.line();
        rect.x = Length::ZERO;
        rect.width = block.frame.width();
        let area = if leader.pattern == LeaderPattern::Dots {
            // A pattern cannot be narrower than its content (XSL-FO 1.1 section
            // 7.22.4).
            let dot = measure_text_metrics(".", &leader_traits, self.services())?;
            let pattern_width = fixed(leader.pattern_width).unwrap_or(dot).max(dot);
            let dots = if pattern_width > Length::ZERO {
                rect.width.millipoints() / pattern_width.millipoints()
            } else {
                0
            };
            let dots = usize::try_from(dots).unwrap_or(0).clamp(1, MAX_DOTS);
            let line = shape_dots(dots, rect.width, &leader_traits, self.services())?;
            Area::line(rect, line)
        } else {
            Area::new(AreaType::Inline, rect)
        };
        append(area_tree, block.area, area.with_traits(leader_traits))?;
        Ok(())
    }
}

/// More dots than any page has room for, in case the font is microscopic
const MAX_DOTS: usize = 100_000;
