//! Walking over the finished pages of the layout engine

use super::background::Tiles;
use super::{is_vector, shape, Frame, LinkArea, Painter, Picture, Shape, Target, TextRun};
use super::{Placed, Vectors};
use crate::engine::Conversion;
use fop_context::{Event, EventId, Severity};
use fop_core::style::{
    self, BackgroundAttachment, BackgroundImage, Keyword, RuleStyle, Visibility,
};
use fop_core::{ComputedStyle, FoNodeData, FoTree, NodeId};
use fop_layout::area::page::{Decoration, LinkTarget, PageNode, PageNodeKind};
use fop_layout::area::BorderStyle;
use fop_layout::flow::style::is_turned;
use fop_resources::{ImageError, ImageId};
use fop_types::{FopError, Length, Result, StopReason};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// A part of a background that no renderer paints.
pub(crate) const BACKGROUND_LEFT_OUT: EventId = EventId::new("render.background-left-out");

/// Rounded corners of a box that no renderer paints.
pub(crate) const CORNERS_LEFT_OUT: EventId = EventId::new("render.corners-left-out");

/// Such content is there when it is painted, so it cannot wait for more.
pub(crate) fn late_in_late(place: u32) -> FopError {
    FopError::Layout(format!(
        "place {place} is in the content of another place for later content"
    ))
}

/// The matrix `[a b c d e f]` for `x' = a x + c y + e` and `y' = b x + d y + f`
pub(crate) type Matrix = [f64; 6];

pub(crate) const IDENTITY: Matrix = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// First `inner`, then `outer`
pub(crate) fn concat(inner: Matrix, outer: Matrix) -> Matrix {
    let [a, b, c, d, e, f] = inner;
    let (x, y) = apply(outer, (e, f));
    let [oa, ob, oc, od, ..] = outer;
    [
        a * oa + b * oc,
        a * ob + b * od,
        c * oa + d * oc,
        c * ob + d * od,
        x,
        y,
    ]
}

pub(crate) fn apply([a, b, c, d, e, f]: Matrix, (x, y): (f64, f64)) -> (f64, f64) {
    (a * x + c * y + e, b * x + d * y + f)
}

/// `None` if the matrix makes a line of every shape
pub(crate) fn inverse([a, b, c, d, e, f]: Matrix) -> Option<Matrix> {
    let area = a * d - b * c;
    let [a, b, c, d] = [d, -b, -c, a].map(|part| part / area);
    let all = [a, b, c, d, -(a * e + c * f), -(b * e + d * f)];
    all.iter().all(|part| part.is_finite()).then_some(all)
}

/// A matrix for y downwards from the top of a page as one for y upwards from its bottom
pub(crate) fn upwards([a, b, c, d, e, f]: Matrix, height: f64) -> Matrix {
    [a, -b, -c, d, c * height + e, height - d * height - f]
}

/// The rectangle around what becomes of a rectangle; for turns by 90 degrees it is all of it.
pub(crate) fn bounds(matrix: Matrix, frame: Frame) -> Frame {
    let (right, bottom) = (frame.x + frame.width, frame.y + frame.height);
    let corners = [
        (frame.x, frame.y),
        (right, frame.y),
        (right, bottom),
        (frame.x, bottom),
    ]
    .map(|corner| apply(matrix, corner));
    let xs = corners.map(|(x, _)| x);
    let ys = corners.map(|(_, y)| y);
    let low = |values: [f64; 4]| values.into_iter().fold(f64::INFINITY, f64::min);
    let high = |values: [f64; 4]| values.into_iter().fold(f64::NEG_INFINITY, f64::max);
    let (x, y) = (low(xs), low(ys));
    Frame::new(x, y, high(xs) - x, high(ys) - y)
}

/// `None` if they have no area in common
pub(crate) fn intersection(a: Frame, b: Frame) -> Option<Frame> {
    let (x, y) = (a.x.max(b.x), a.y.max(b.y));
    let right = (a.x + a.width).min(b.x + b.width);
    let bottom = (a.y + a.height).min(b.y + b.height);
    (right > x && bottom > y).then(|| Frame::new(x, y, right - x, bottom - y))
}

/// What is around a node
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Surroundings {
    /// From the coordinates of the node to those of the page
    pub matrix: Matrix,
    /// What can be seen, in the coordinates of the page; `None` if nothing can
    pub visible: Option<Frame>,
    /// Whether `visibility` shows the box around the node
    pub is_shown: bool,
}

impl Surroundings {
    /// Those of a page of this size
    pub fn page((width, height): (i32, i32)) -> Self {
        let size = |side| Length::from_millipoints(side).to_pt();
        Self {
            matrix: IDENTITY,
            visible: Some(Frame::new(0.0, 0.0, size(width), size(height))),
            is_shown: true,
        }
    }
}

/// The rectangle of a node in points
pub(crate) fn frame(rect: [i32; 4]) -> Frame {
    let [x, y, width, height] = rect.map(|side| Length::from_millipoints(side).to_pt());
    Frame::new(x, y, width, height)
}

/// The content of late places by their numbers
pub(crate) type LateContent = HashMap<u32, Vec<PageNode>>;

/// An image with its size
type SizedImage = (ImageId, (Length, Length));

/// Walks over the pages of one document.
#[derive(Debug)]
pub(crate) struct PageWalker<'a> {
    fo: &'a FoTree,
    conversion: Conversion,
    /// The images of backgrounds by the object and its reference to the image. `None` for
    /// one that cannot be shown.
    backgrounds: HashMap<(Option<NodeId>, Arc<str>), Option<SizedImage>>,
    reported: HashSet<(Option<NodeId>, &'static str)>,
    vectors: Vectors,
}

/// A node whose descendants are being painted
struct Open {
    end: usize,
    clips: bool,
    transforms: bool,
    is_link: bool,
    is_group: bool,
    is_column: bool,
    outside: Surroundings,
}

impl<'a> PageWalker<'a> {
    /// `fo` and `conversion` have to be those of the layout.
    pub fn new(fo: &'a FoTree, conversion: &Conversion) -> Self {
        Self {
            fo,
            conversion: conversion.clone(),
            backgrounds: HashMap::new(),
            reported: HashSet::new(),
            vectors: Vectors::default(),
        }
    }

    pub fn conversion(&self) -> &Conversion {
        &self.conversion
    }

    /// Paints nodes with the content of their late places. For those that are not in `late`
    /// it calls [`Painter::late`].
    ///
    /// # Errors
    ///
    /// Fails if the job is stopped, or if the nodes are not a tree.
    pub fn paint(
        &mut self,
        nodes: &[PageNode],
        late: &LateContent,
        around: Surroundings,
        painter: &mut impl Painter,
    ) -> Result<()> {
        self.walk(nodes, late, around, painter, true)
    }

    /// `is_page` tells whether the nodes are not those of a late place.
    fn walk(
        &mut self,
        nodes: &[PageNode],
        late: &LateContent,
        around: Surroundings,
        painter: &mut impl Painter,
        is_page: bool,
    ) -> Result<()> {
        self.conversion.context().checkpoint()?;
        let mut now = around;
        let mut open: Vec<Open> = Vec::new();
        for (number, node) in nodes.iter().enumerate() {
            close(&mut open, number, &mut now, painter);
            let end = usize::try_from(node.end).unwrap_or(usize::MAX);
            let limit = open.last().map_or(nodes.len(), |open| open.end);
            if end <= number || end > limit {
                return Err(FopError::Layout(format!(
                    "node {number} of a page ends at {end}, that around it at {limit}"
                )));
            }
            let mut inside = Open {
                end,
                clips: false,
                transforms: false,
                is_link: false,
                is_group: false,
                is_column: false,
                outside: now,
            };
            if is_page && open.is_empty() {
                painter.begin_part(node);
            }
            let place = frame(node.rect);
            match &node.kind {
                PageNodeKind::Viewport { transform, clip } => {
                    if *clip {
                        painter.begin_clip(place);
                        let place = bounds(now.matrix, place);
                        now.visible = now.visible.and_then(|seen| intersection(seen, place));
                        inside.clips = true;
                    }
                    if let Some([a, b, c, d, e, f]) = transform {
                        let points = |distance: &f32| f64::from(*distance) / 1000.0;
                        let [a, b, c, d] = [a, b, c, d].map(|part| f64::from(*part));
                        let matrix = [a, b, c, d, points(e), points(f)];
                        painter.begin_transform(matrix);
                        now.matrix = concat(matrix, now.matrix);
                        inside.transforms = true;
                    }
                }
                PageNodeKind::Column => {
                    painter.begin_column();
                    inside.is_column = true;
                }
                PageNodeKind::Block(decoration) | PageNodeKind::InlineBox(decoration) => {
                    let opacity = f64::from(decoration.style.background.opacity);
                    if opacity < 1.0 {
                        let opacity = opacity.max(0.0);
                        painter.begin_opacity(opacity);
                        inside.is_group = true;
                    }
                    let is_shown =
                        is_visible(&decoration.style) && self.is_visible(node.node, now.is_shown);
                    now.is_shown = is_visible(&decoration.style);
                    if is_shown {
                        let is_inline = matches!(node.kind, PageNodeKind::InlineBox(_));
                        let turned = is_inline && is_turned(&decoration.style);
                        self.paint_box(node.node, decoration, turned, place, painter)?;
                    }
                }
                PageNodeKind::Line { .. } => {}
                PageNodeKind::Text(run) => {
                    if is_visible(&run.style) {
                        if let Some(run) = TextRun::of_page(&self.conversion, run, place.x) {
                            painter.text(&run);
                        }
                    }
                }
                PageNodeKind::Leader(leader) => {
                    if is_visible(&leader.style) {
                        paint_rule(&leader.style, place, painter);
                    }
                }
                PageNodeKind::Image(image) => {
                    if self.is_visible(node.node, now.is_shown) {
                        if is_vector(&self.conversion, *image) {
                            let image = self.placed(node.node, *image);
                            self.vectors
                                .paint(&self.conversion, &image, place, painter)?;
                        } else {
                            painter.image(Picture::Id(*image), place);
                        }
                    }
                }
                PageNodeKind::Link(target) => {
                    // What cannot be seen cannot be clicked.
                    if self.is_visible(node.node, now.is_shown) {
                        let target = match target {
                            LinkTarget::Id(id) => Target::Id(id),
                            LinkTarget::Uri(uri) => Target::Uri(uri),
                        };
                        let on_page = bounds(now.matrix, place);
                        painter.begin_link(&LinkArea {
                            target,
                            frame: Some(place),
                            visible: now.visible.and_then(|seen| intersection(seen, on_page)),
                        });
                        inside.is_link = true;
                    }
                }
                PageNodeKind::Late(place) if !is_page => return Err(late_in_late(*place)),
                PageNodeKind::Late(place) => match late.get(place) {
                    Some(nodes) => self.walk(nodes, &LateContent::new(), now, painter, false)?,
                    None => painter.late(*place, &now),
                },
            }
            open.push(inside);
        }
        close(&mut open, usize::MAX, &mut now, painter);
        Ok(())
    }

    /// Whether the object is visible that made an area. `is_shown` tells it for the box
    /// around the area.
    ///
    /// Only text and boxes have a style of their own. The style in the tree is another one
    /// for the content of an `fo:marker`: what it inherits there comes from the place of the
    /// marker, and not from that where it is retrieved (XSL-FO 1.1, 6.13.6).
    fn is_visible(&self, node: Option<NodeId>, is_shown: bool) -> bool {
        let Some(node) = node.and_then(|node| self.fo.get(node)) else {
            return true;
        };
        let own = is_visible(&node.style);
        if own == is_shown {
            return own;
        }
        let mut around = node.parent();
        while let Some(node) = around.and_then(|node| self.fo.get(node)) {
            if matches!(node.data, FoNodeData::Marker { .. }) {
                let is_inherited = is_visible(&node.style) == own;
                return if is_inherited { is_shown } else { own };
            }
            around = node.parent();
        }
        own
    }

    fn paint_box(
        &mut self,
        node: Option<NodeId>,
        decoration: &Decoration,
        turned: bool,
        place: Frame,
        painter: &mut impl Painter,
    ) -> Result<()> {
        let mut edges = Edges::of(decoration, turned);
        let has_corners = edges.radii.iter().any(|radius| *radius > 0.0);
        if has_corners && !shape::can_be_round(edges.widths, edges.colors, edges.styles) {
            edges.radii = [0.0; 4];
            let what = "rounded corners are possible only between borders that are solid or \
                        double and alike on all sides; the corners are square";
            self.leave_out(node, CORNERS_LEFT_OUT, what)?;
        }
        let background = &decoration.style.background;
        // XSL-FO 1.1, 4.2.3 and 7.8: the background is that of the padding rectangle.
        let (padding, radii) = shape::inside(place, edges.widths, edges.radii);
        if !background.color.is_transparent() && padding.width > 0.0 && padding.height > 0.0 {
            painter.shape(&shape::background(padding, background.color, radii));
        }
        match &background.image {
            BackgroundImage::None => {}
            BackgroundImage::Gradient(_) => {
                let what = "a gradient as background-image is not painted";
                self.leave_out(node, BACKGROUND_LEFT_OUT, what)?;
            }
            BackgroundImage::Uri(source) => {
                if background.attachment == BackgroundAttachment::Fixed {
                    let what = "background-attachment=\"fixed\" is not possible on paper; the \
                                image is where \"scroll\" puts it";
                    self.leave_out(node, BACKGROUND_LEFT_OUT, what)?;
                }
                let tiles = self
                    .background_image(node, source)?
                    .and_then(|(image, size)| Some((image, Tiles::of(background, padding, size)?)));
                if let Some((image, tiles)) = tiles {
                    if radii.iter().any(|radius| *radius > 0.0) {
                        let what = "the image of a background is not cut off by rounded corners";
                        self.leave_out(node, CORNERS_LEFT_OUT, what)?;
                    }
                    if is_vector(&self.conversion, image) {
                        let image = self.placed(node, image);
                        self.vectors
                            .background(&self.conversion, &image, &tiles, painter)?;
                    } else {
                        painter.background(image, &tiles);
                    }
                }
            }
        }
        for shape in shape::borders(place, edges.widths, edges.colors, edges.styles, edges.radii) {
            painter.shape(&shape);
        }
        Ok(())
    }

    fn placed(&self, node: Option<NodeId>, image: ImageId) -> Placed {
        let node = node.and_then(|node| self.fo.get(node));
        (image, node.map(|node| node.location))
    }

    /// Each problem of an object is reported once, not for each of its areas.
    fn leave_out(
        &mut self,
        node: Option<NodeId>,
        id: EventId,
        message: &'static str,
    ) -> std::result::Result<(), StopReason> {
        if !self.reported.insert((node, message)) {
            return Ok(());
        }
        let mut event = Event::new(id, Severity::Warning, message);
        if let Some(node) = node.and_then(|node| self.fo.get(node)) {
            event = event.at(node.location);
        }
        self.conversion.context().report(event)
    }

    /// The image of a background with its size
    fn background_image(
        &mut self,
        node: Option<NodeId>,
        source: &Arc<str>,
    ) -> Result<Option<SizedImage>> {
        let key = (node, Arc::clone(source));
        if let Some(known) = self.backgrounds.get(&key) {
            return Ok(*known);
        }
        let services = self.conversion.services();
        // Only layout itself makes areas for no object, and those have no images.
        let image = match node.map(|node| services.load_image(self.fo, node, source)) {
            Some(Ok(image)) => services
                .images
                .info(image)
                .map(|info| (image, info.intrinsic_size(services.images.default_dpi()))),
            Some(Err(ImageError::Stopped(reason))) => return Err(reason.into()),
            // It has been reported.
            Some(Err(_)) | None => None,
        };
        self.backgrounds.insert(key, image);
        Ok(image)
    }
}

/// Ends what ends before the node `number`.
fn close(open: &mut Vec<Open>, number: usize, now: &mut Surroundings, painter: &mut impl Painter) {
    while let Some(last) = open.pop_if(|last| last.end <= number) {
        if last.is_link {
            painter.end_link();
        }
        if last.is_group {
            painter.end_opacity();
        }
        if last.transforms {
            painter.end_transform();
        }
        if last.clips {
            painter.end_clip();
        }
        if last.is_column {
            painter.end_column();
        }
        *now = last.outside;
    }
}

/// `collapse` is for rows of tables and otherwise the same as `hidden`.
pub(crate) fn is_visible(style: &ComputedStyle) -> bool {
    style.stacking.visibility == Visibility::Visible
}

fn paint_rule(style: &ComputedStyle, place: Frame, painter: &mut impl Painter) {
    let color = style.text.color;
    let is_empty = place.width <= 0.0 || place.height <= 0.0 || color.is_transparent();
    match style.leader.rule_style {
        _ if is_empty => {}
        RuleStyle::None => {}
        RuleStyle::Solid => painter.shape(&Shape::Rectangle {
            frame: place,
            color,
        }),
        style => {
            for shape in shape::rule(place, place.height, style.as_str(), color) {
                painter.shape(&shape);
            }
        }
    }
}

/// The borders of a box in the order top, right, bottom, left, and the radii of its
/// corners in the order top left, top right, bottom right, bottom left
struct Edges {
    widths: [f64; 4],
    colors: [fop_types::Color; 4],
    styles: [BorderStyle; 4],
    radii: [f64; 4],
}

impl Edges {
    /// `turned` tells whether the left side of the box is the right one of its style.
    fn of(decoration: &Decoration, turned: bool) -> Self {
        let style = &decoration.style;
        let mode = style.language.writing_mode;
        let mut sides = style.border.sides.physical(mode);
        let corners = style.border.radii;
        let mut radii = [
            corners.before_start,
            corners.before_end,
            corners.after_end,
            corners.after_start,
        ];
        let is_from_right = matches!(mode, style::WritingMode::RlTb | style::WritingMode::RlBt);
        if turned {
            sides.swap(1, 3);
        }
        if turned != is_from_right {
            radii.swap(0, 1);
            radii.swap(2, 3);
        }
        let [top, right, bottom, left] = decoration.open;
        let cut = [top || left, top || right, bottom || right, bottom || left];
        let styles = sides.map(|side| border_style(side.style));
        Self {
            widths: std::array::from_fn(|side| {
                let is_there = !decoration.open[side]
                    && !matches!(styles[side], BorderStyle::None | BorderStyle::Hidden);
                let width = sides[side].width.length.as_length();
                width.filter(|_| is_there).unwrap_or_default().to_pt()
            }),
            colors: sides.map(|side| side.color),
            styles,
            radii: std::array::from_fn(|corner| {
                if cut[corner] {
                    0.0
                } else {
                    radii[corner].to_pt()
                }
            }),
        }
    }
}

fn border_style(style: style::BorderStyle) -> BorderStyle {
    match style {
        style::BorderStyle::None => BorderStyle::None,
        style::BorderStyle::Hidden => BorderStyle::Hidden,
        style::BorderStyle::Dotted => BorderStyle::Dotted,
        style::BorderStyle::Dashed => BorderStyle::Dashed,
        style::BorderStyle::Solid => BorderStyle::Solid,
        style::BorderStyle::Double => BorderStyle::Double,
        style::BorderStyle::Groove => BorderStyle::Groove,
        style::BorderStyle::Ridge => BorderStyle::Ridge,
        style::BorderStyle::Inset => BorderStyle::Inset,
        style::BorderStyle::Outset => BorderStyle::Outset,
    }
}

#[cfg(test)]
mod tests;
