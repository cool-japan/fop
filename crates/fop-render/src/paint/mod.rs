//! What the SVG, PostScript and image backends have in common: walking over the areas
//! of a page and working out what has to be painted where.
//!
//! All positions are in points from the top left corner of the page. A backend
//! implements [`Painter`] and never looks at the area tree itself, so that the
//! two formats cannot drift apart.

mod glyphs;
mod outline;
mod shape;
mod text;

pub(crate) use glyphs::{items, readable, win_ansi_char, FontProblems, Item};
pub(crate) use outline::{outline_of, Drawing};
pub(crate) use shape::{Dash, Segment, Shape};
pub(crate) use text::{compatible_families, decoration_bars, other_fonts, Lines, TextRun};

use crate::visible_background;
use fop_layout::area::TraitSet;
use fop_layout::{Area, AreaId, AreaTree, AreaType};
use fop_types::Color;

/// A rectangle in points; `x` and `y` are its top left corner.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Frame {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Frame {
    pub fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
}

/// The operations an output format has to offer. `begin_*` and `end_*` calls
/// are always properly nested.
pub(crate) trait Painter {
    fn begin_clip(&mut self, frame: Frame);
    fn end_clip(&mut self);
    /// Everything up to `end_opacity` is painted as one group.
    fn begin_opacity(&mut self, opacity: f64);
    fn end_opacity(&mut self);
    fn begin_link(&mut self, destination: &str);
    fn end_link(&mut self);
    fn shape(&mut self, shape: &Shape);
    fn text(&mut self, run: &TextRun<'_>);
    /// Paint the image of a viewport area, stretched to the frame.
    fn image(&mut self, area: AreaId, frame: Frame);
}

/// The pages of a document in order.
pub(crate) fn pages(tree: &AreaTree) -> impl Iterator<Item = (AreaId, &Area)> {
    tree.iter()
        .filter(|(_, node)| matches!(node.area.area_type, AreaType::Page))
        .map(|(id, node)| (id, &node.area))
}

/// The bytes of all images of a document.
pub(crate) fn images(tree: &AreaTree) -> impl Iterator<Item = (AreaId, &[u8])> {
    tree.iter()
        .filter(|(_, node)| matches!(node.area.area_type, AreaType::Viewport))
        .filter_map(|(id, node)| node.area.image_data().map(|data| (id, data)))
}

/// Paint everything inside of `parent`, whose top left corner is at `origin`.
/// `lines` has the texts of the tree.
pub(crate) fn paint_children(
    tree: &AreaTree,
    parent: AreaId,
    origin: (f64, f64),
    lines: &Lines,
    painter: &mut impl Painter,
) {
    for id in tree.children(parent) {
        if let Some(node) = tree.get(id) {
            paint_area(tree, id, &node.area, origin, lines, painter);
        }
    }
}

fn paint_area(
    tree: &AreaTree,
    id: AreaId,
    area: &Area,
    origin: (f64, f64),
    lines: &Lines,
    painter: &mut impl Painter,
) {
    let traits = &area.traits;
    let frame = Frame::new(
        origin.0 + area.geometry.x.to_pt(),
        origin.1 + area.geometry.y.to_pt(),
        area.width().to_pt(),
        area.height().to_pt(),
    );

    let clips = traits.overflow.is_some_and(|o| o.clips_content());
    if clips {
        painter.begin_clip(frame);
    }
    let opacity = traits.opacity.filter(|o| (o - 1.0).abs() > f64::EPSILON);
    if let Some(opacity) = opacity {
        painter.begin_opacity(opacity.clamp(0.0, 1.0));
    }

    paint_box(traits, frame, painter);

    let link = traits.link_destination.as_deref();
    if let Some(destination) = link {
        painter.begin_link(destination);
    }
    // The dots of a leader are the text of its area.
    let is_rule = traits.is_leader.as_deref() == Some("rule");
    match area.area_type {
        AreaType::Text | AreaType::Inline if is_rule => {
            let thickness = traits.rule_thickness.map_or(0.5, |t| t.to_pt());
            let style = traits.rule_style.as_deref().unwrap_or("solid");
            let color = traits.color.unwrap_or(Color::BLACK);
            for shape in shape::rule(frame, thickness, style, color) {
                painter.shape(&shape);
            }
        }
        AreaType::Text => {
            if let Some(run) = lines.run(id, area, frame) {
                painter.text(&run);
            }
        }
        _ => {
            if area.has_image_data() {
                painter.image(id, frame);
            }
            paint_children(tree, id, (frame.x, frame.y), lines, painter);
        }
    }
    if link.is_some() {
        painter.end_link();
    }

    if opacity.is_some() {
        painter.end_opacity();
    }
    if clips {
        painter.end_clip();
    }
}

/// Paint the background and the border of an area.
fn paint_box(traits: &TraitSet, frame: Frame, painter: &mut impl Painter) {
    let radii = traits
        .border_radius
        .map_or([0.0; 4], |radii| radii.map(|r| r.to_pt()));
    if let Some(color) = visible_background(traits) {
        painter.shape(&shape::background(frame, color, radii));
    }
    if let (Some(widths), Some(colors), Some(styles)) = (
        traits.border_width,
        traits.border_color,
        traits.border_style,
    ) {
        let widths = widths.map(|w| w.to_pt());
        for shape in shape::borders(frame, widths, colors, styles, radii) {
            painter.shape(&shape);
        }
    }
}

/// A number with at most three decimals and without trailing zeros.
pub(crate) fn number(value: f64) -> String {
    let text = format!("{value:.3}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" {
        "0".to_string()
    } else {
        text.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_short() {
        assert_eq!(number(12.0), "12");
        assert_eq!(number(841.8898), "841.89");
        assert_eq!(number(0.5), "0.5");
        assert_eq!(number(100.0), "100");
        assert_eq!(number(-0.0001), "0");
        assert_eq!(number(-2.25), "-2.25");
    }
}
