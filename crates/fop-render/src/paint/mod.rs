//! What the backends have in common: walking over the areas of a page and working out what
//! has to be painted where.
//!
//! All positions are in points from the top left corner of the page. A backend
//! implements [`Painter`] and never looks at the areas itself, so that the formats cannot
//! drift apart.
//!
//! There are two ways to it: [`paint_children`] for an area tree, and [`PageWalker`] for
//! the pages of the layout engine that will replace the one for area trees.

mod background;
mod glyphs;
mod held;
mod outline;
mod page;
mod shape;
mod text;
mod vector;

pub(crate) use background::Tiles;
#[cfg(feature = "raster")]
pub(crate) use glyphs::MAX_REPORTED;
pub(crate) use glyphs::{has_objects, items, readable, win_ansi_char, FontProblems, Item};
pub(crate) use held::{late_places, waits_for_none, without_content, CompletePage, HeldPages};
pub(crate) use outline::{outline_of, Drawing};
pub(crate) use page::{
    apply, bounds, concat, intersection, inverse, is_visible, late_in_late, upwards, LateContent,
    Matrix, PageWalker, Surroundings, IDENTITY,
};
pub(crate) use shape::{end_of_dots, Dash, Segment, Shape};
#[cfg(feature = "raster")]
pub(crate) use text::TextSource;
pub(crate) use text::{
    compatible_families, decoration_bars, other_fonts, Decoration, Lines, TextRun,
};

pub(crate) use vector::{
    is_vector, Abilities, Brush, Course, Gradient, Group, Line, Placed, Spread, TileUse, Vectors,
};

use crate::engine::Conversion;
use crate::visible_background;
use fop_context::EventId;
use fop_fonts::ShapedLine;
use fop_layout::area::page::PageNode;
use fop_layout::area::TraitSet;
use fop_layout::{Area, AreaId, AreaTree, AreaType};
use fop_resources::ImageId;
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

/// An image to be painted
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Picture {
    /// That of a viewport area
    Area(AreaId),
    /// One in the store of the conversion
    Id(ImageId),
}

/// Where a link leads
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Target<'a> {
    /// The trait of an area, which is an id or a URI
    Trait(&'a str),
    /// The object with this id
    Id(&'a str),
    Uri(&'a str),
}

/// A link. What is painted until its end belongs to it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct LinkArea<'a> {
    pub target: Target<'a>,
    /// What can be clicked. `None` if that is what is painted.
    pub frame: Option<Frame>,
    /// The part of it that is visible, in the coordinates of the page
    pub visible: Option<Frame>,
}

/// A link that is not in the output, because the format has no such links
pub(crate) const LINK_LEFT_OUT: EventId = EventId::new("render.link-left-out");

/// The operations an output format has to offer. `begin_*` and `end_*` calls
/// are always properly nested.
pub(crate) trait Painter {
    fn begin_clip(&mut self, frame: Frame);
    fn end_clip(&mut self);
    /// Up to `end_transform` the matrix leads from the coordinates of everything to those
    /// before.
    fn begin_transform(&mut self, matrix: Matrix);
    fn end_transform(&mut self);
    /// Everything up to `end_opacity` is painted as one group.
    fn begin_opacity(&mut self, opacity: f64);
    fn end_opacity(&mut self);
    fn begin_link(&mut self, link: &LinkArea<'_>);
    fn end_link(&mut self);
    fn shape(&mut self, shape: &Shape);
    fn text(&mut self, run: &TextRun<'_>);
    /// Paint an image, stretched to the frame.
    fn image(&mut self, image: Picture, frame: Frame);
    /// Paint the image of a background.
    fn background(&mut self, image: ImageId, tiles: &Tiles) {
        if tiles.is_inside() {
            self.image(Picture::Id(image), tiles.first);
        } else if (tiles.columns, tiles.rows) == (1, 1) {
            self.begin_clip(tiles.area);
            self.image(Picture::Id(image), tiles.first);
            self.end_clip();
        } else {
            self.tiles(image, tiles);
        }
    }
    /// Paint an image side by side.
    fn tiles(&mut self, image: ImageId, tiles: &Tiles);
    /// Content for the place comes when later pages are known.
    fn late(&mut self, _place: u32, _around: &Surroundings) {}
    /// The next area on a finished page that is in no other one
    fn begin_part(&mut self, _node: &PageNode) {}
    /// Everything up to `end_column` is read before what follows.
    fn begin_column(&mut self) {}
    fn end_column(&mut self) {}

    // The rest is for SVG images. A format without them shows nothing of it.

    fn abilities(&self) -> Abilities {
        Abilities::NONE
    }
    /// The lines that the next image has, which is the one with this number
    fn fonts(&mut self, _conversion: &Conversion, _image: ImageId, _lines: &[ShapedLine]) {}
    /// Everything up to `end_picture` is that image in this frame. If this returns `false`,
    /// it is on the page already and must not be painted; `end_picture` is not called then.
    fn begin_picture(&mut self, _image: ImageId, _frame: Frame) -> bool {
        true
    }
    fn end_picture(&mut self) {}
    /// Fill a path by one of the two rules.
    fn fill(&mut self, _path: &[Segment], _is_even_odd: bool, _brush: Brush<'_>) {}
    fn stroke(&mut self, _path: &[Segment], _line: &Line, _brush: Brush<'_>) {}
    /// Up to `end_clip` only what is in the path can be seen.
    fn begin_clip_path(&mut self, _path: &[Segment], _is_even_odd: bool) {
        self.begin_clip(Frame::new(0.0, 0.0, 0.0, 0.0));
    }
    fn begin_group(&mut self, _group: &Group) {}
    fn end_group(&mut self) {}
    /// Up to `end_mask` a mask is painted instead, in shades of gray. The next group gets
    /// it, and shows as much of itself as the mask is white.
    fn begin_mask(&mut self) {}
    fn end_mask(&mut self) {}
    /// Up to `end_tile` the cell of a pattern is painted, whose corner is at (0, 0). The
    /// next [`Brush::Tile`] has it. The matrix leads to the coordinates of that shape.
    fn begin_tile(&mut self, _size: (f64, f64), _matrix: Matrix) {}
    fn end_tile(&mut self) {}
    /// Paint a picture of an SVG image, or a part of one that had to become pixels.
    fn pixels(&mut self, image: ImageId, frame: Frame) {
        self.image(Picture::Id(image), frame);
    }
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
        painter.begin_link(&LinkArea {
            target: Target::Trait(destination),
            frame: None,
            visible: Some(frame),
        });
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
                painter.image(Picture::Area(id), frame);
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
    let mut out = String::new();
    push_number(&mut out, value);
    out
}

/// A factor of a matrix with at most six decimals; three would show on a large page.
pub(crate) fn factor(value: f64) -> String {
    let text = format!("{value:.6}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" { "0" } else { text }.to_string()
}

/// Adds a [`number`]. Outlines have very many of them, so this avoids the exact but slow
/// formatting of `f64` where the result is certain.
pub(crate) fn push_number(out: &mut String, value: f64) {
    let thousandths = value.abs() * 1000.0;
    let rounded = thousandths.round();
    let is_tie = ((thousandths - rounded).abs() - 0.5).abs() < 1e-4;
    if thousandths.is_nan() || thousandths >= 1e12 || is_tie {
        let text = format!("{value:.3}");
        let text = text.trim_end_matches('0').trim_end_matches('.');
        out.push_str(if text == "-0" { "0" } else { text });
        return;
    }
    // Below the limit, so it fits.
    let rounded = rounded as u64;
    if value < 0.0 && rounded > 0 {
        out.push('-');
    }
    // From the last digit to the first one
    let (mut digits, mut start) = ([0; 16], 16);
    let (mut rest, mut place) = (rounded, 0);
    let mut push = |byte: u8| {
        start -= 1;
        digits[start] = byte;
    };
    let mut is_shown = false;
    while rest > 0 || place < 4 {
        let digit = (rest % 10) as u8;
        is_shown |= digit != 0 || place >= 3;
        if place == 3 && !rounded.is_multiple_of(1000) {
            push(b'.');
        }
        if is_shown {
            push(b'0' + digit);
        }
        rest /= 10;
        place += 1;
    }
    out.extend(digits[start..].iter().map(|&byte| char::from(byte)));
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

    /// The fast way gives what the formatting of the standard library gives.
    #[test]
    fn numbers_are_rounded_exactly() {
        let exact = |value: f64| {
            let text = format!("{value:.3}");
            let text = text.trim_end_matches('0').trim_end_matches('.');
            if text == "-0" { "0" } else { text }.to_string()
        };
        let mut seed = 7_u64;
        let mut values = vec![0.0, -0.0, 0.0005, 0.0015, 1.0005, 1e9, 1e15, -0.0005];
        values.extend((0..3000).map(|n| f64::from(n) * 0.0005));
        for _ in 0..20_000 {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            let digits = [1e3, 1e6, 1e9, 1e13][(seed >> 60) as usize % 4];
            values.push((seed >> 20) as f64 / digits);
        }
        for value in values {
            assert_eq!(number(value), exact(value), "{value:?}");
            assert_eq!(number(-value), exact(-value), "{value:?}");
        }
        assert_eq!(number(f64::INFINITY), "inf");
    }
}
