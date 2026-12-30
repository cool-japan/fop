//! Containers: reference-areas in a flow, and those that are one box or have a place of
//! their own
//!
//! A container whose height follows from its content is a frame like others, which
//! breaks over pages. What is in it counts from its own edges, as [`Within`] tells. One
//! with a height of its own, or turned, is one box: a [`Viewport`] onto content that has
//! been laid out by itself. A container with an absolute position is such a window as well,
//! but it takes no room, and its place is known when the areas of a page are made.

use super::source::{report_lines, FlowSource};
use super::table::content_widths;
use super::{Anchor, BlockItem, Measure};
use crate::area::{close, open, Decoration, PageNode, PageNodeKind};
use crate::events::CONTENT_OVERFLOW;
use crate::flow::axes::{Axes, LogicalSize};
use crate::flow::build::{build_inside, height};
use crate::flow::element::List;
use crate::flow::frame::{Edge, Frame, FrameId, FrameKind};
use crate::flow::inline::place::Reference;
use crate::flow::page::breaker::Chosen;
use crate::flow::page::master::turn_matrix;
use crate::flow::page::regions::whole;
use crate::flow::reference::References;
use crate::flow::style::inline_edges;
use crate::flow::{LayoutContext, Mpt};
use crate::Services;
use fop_context::{Event, Severity};
use fop_core::style::{
    AbsolutePosition, AutoLength, DisplayAlign, Keyword, LengthRange, Overflow, WritingMode,
};
use fop_core::{ComputedStyle, FoNode, FoTree, NodeId, Result};
use fop_types::{DiagnosticCode, Length};
use std::ops::Range;
use std::sync::Arc;

/// The reference-area that places in a source count from, if it is not the outermost one
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Within {
    /// Where it begins, from the start edge of the outermost one
    pub start: Mpt,
    /// Its width
    pub width: Mpt,
    /// Its directions
    pub mode: WritingMode,
    /// Whether its lines run against those of the outermost one
    pub is_flipped: bool,
}

impl Within {
    /// The area on the page, with `outermost` around it. Distances in the
    /// block-progression-direction are still those from the edge of that one.
    #[must_use]
    pub fn reference(self, outermost: &Reference) -> Reference {
        let mut reference = outermost.cell(self.start, self.width);
        reference.axes.mode = self.mode;
        reference
    }
}

/// Whether lines begin at the right
pub(in crate::flow) const fn is_from_right(mode: WritingMode) -> bool {
    matches!(mode, WritingMode::RlTb | WritingMode::RlBt)
}

/// Whether blocks follow each other upwards
pub(in crate::flow) const fn is_upwards(mode: WritingMode) -> bool {
    matches!(
        mode,
        WritingMode::LrBt
            | WritingMode::RlBt
            | WritingMode::LrAlternatingRlBt
            | WritingMode::LrInvertingRlBt
    )
}

/// Whether nothing is painted outside of the window (7.21.2)
pub(in crate::flow) fn clips(style: &ComputedStyle) -> bool {
    matches!(
        style.dimensions.overflow,
        Overflow::Hidden | Overflow::ErrorIfOverflow
    )
}

/// The least, the given and the greatest size, as far as they are known
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Limits {
    pub min: Mpt,
    pub given: Option<Mpt>,
    pub max: Mpt,
}

impl Limits {
    /// None at all
    pub const AUTO: Self = Self {
        min: 0,
        given: None,
        max: Mpt::MAX,
    };

    /// `base` is what percentages refer to. Without it they are as if they were not given
    /// (7.15.3).
    pub fn new(range: &LengthRange, base: Option<Mpt>) -> Self {
        let length = |length: AutoLength| {
            let given = length.given()?;
            let length = match base {
                Some(base) => Some(given.resolve(Length::from_mpt(base))),
                None => given.as_length(),
            };
            Some(length?.to_mpt().max(0))
        };
        let min = length(range.minimum).unwrap_or(0);
        Self {
            min,
            given: length(range.optimum),
            max: length(range.maximum).unwrap_or(Mpt::MAX).max(min),
        }
    }

    /// Whether the content alone decides
    pub fn is_auto(&self) -> bool {
        self.given.is_none() && self.min == 0 && self.max == Mpt::MAX
    }

    /// A size within the limits
    pub fn clamp(&self, size: Mpt) -> Mpt {
        size.min(self.max).max(self.min)
    }

    /// The size for content that needs this much: a given one grows as far as it may.
    pub fn size(&self, content: Mpt) -> Mpt {
        match self.given {
            Some(given) if self.max < Mpt::MAX => self.clamp(content.max(given)),
            Some(given) => given.max(self.min),
            None => self.clamp(content),
        }
    }
}

/// `start-indent` and `end-indent` of a container in a reference-area of this width.
/// `is_flipped` tells whether its lines run against those around it: margins of its own
/// have been taken for the sides that they are on in it.
fn indents(style: &ComputedStyle, column: Mpt, is_flipped: bool) -> [Mpt; 2] {
    let column = Length::from_mpt(column);
    let stacking = &style.stacking;
    let [start, end] =
        [stacking.start_indent, stacking.end_indent].map(|i| i.resolve(column).to_mpt());
    let has = |side: AutoLength| {
        side.given()
            .is_some_and(|m| m.resolve(column).to_mpt() != 0)
    };
    if is_flipped && (has(style.margin.left) || has(style.margin.right)) {
        [end, start]
    } else {
        [start, end]
    }
}

/// Where the content of a container begins and ends in the reference-area around it.
/// Percentages of its width refer to `around`, the width of the block around it.
pub(super) fn content(
    style: &ComputedStyle,
    measure: Measure,
    around: Mpt,
    is_flipped: bool,
) -> Range<Mpt> {
    let [start, end] = indents(style, measure.column, is_flipped);
    let range = &style.dimensions.inline_progression;
    let limits = Limits::new(range, Some(around));
    let room = measure.column - start - end;
    let width = match limits.given {
        Some(width) => limits.clamp(width),
        None if limits.is_auto() => room,
        None => limits.clamp(room.max(0)),
    };
    // 5.3.4: with a given width, the end-indent follows from the other values.
    let share = share_of_auto_margins(style, is_flipped).unwrap_or(0.0);
    let start = start + ((room - width).max(0) as f64 * share) as Mpt;
    start..start + width
}

/// How much of the room beside a box with a width of its own `margin="auto"` puts at its
/// start-side: half of it between two such margins, or all of it. Without such margins there is
/// no answer. The margins come from CSS2 (7.11), where this is 10.3.3; 5.3.2 does not say what
/// `auto` is as an indent. `is_flipped` is that of [`indents`].
pub(super) fn share_of_auto_margins(style: &ComputedStyle, is_flipped: bool) -> Option<f64> {
    let mut sides = [style.margin.left, style.margin.right].map(|side| side == AutoLength::Auto);
    if is_from_right(style.language.writing_mode) != is_flipped {
        sides.reverse();
    }
    match sides {
        [true, true] => Some(0.5),
        [true, false] => Some(1.0),
        [false, true] => Some(0.0),
        [false, false] => None,
    }
}

/// Border and padding of a container at its left and its right side, and at the before-
/// and the after-edge
pub(super) fn edges(style: &ComputedStyle, mode: WritingMode, base: Mpt) -> [[Mpt; 2]; 2] {
    let base = Length::from_mpt(base);
    let mut inline = inline_edges(style, base).map(Edge::len);
    if is_from_right(mode) {
        inline.reverse();
    }
    let block = super::source::block_edges(style, base).map(Edge::len);
    [inline, block]
}

/// Content that has been laid out for a window of its own
#[derive(Clone, Debug)]
pub struct Viewport {
    /// The formatting object
    pub node: NodeId,
    /// Its style
    pub style: Arc<ComputedStyle>,
    /// The width and height of the window: the content-rectangle of the object
    pub size: [Mpt; 2],
    /// The directions inside. The turns count from the area around it.
    pub axes: Axes,
    /// What is in it
    pub list: List<BlockItem>,
}

impl Viewport {
    /// The size of the reference-area in a window of this size
    fn room(&self, [width, height]: [Mpt; 2]) -> LogicalSize {
        if self.axes.turns.is_multiple_of(2) {
            LogicalSize {
                i: width,
                b: height,
            }
        } else {
            LogicalSize {
                i: height,
                b: width,
            }
        }
    }

    /// Its content as one part in a window of this size, and how high it is
    fn part(&self, size: [Mpt; 2]) -> (Chosen, Mpt) {
        let part = whole(&self.list, self.room(size).b);
        let height = height(&self.list, &part);
        (part, height)
    }

    /// The width without breaks inside of words, and the one without breaks at all
    #[must_use]
    pub fn widths(&self) -> [Mpt; 2] {
        let given = self.style.dimensions.inline_progression.optimum.given();
        if given.is_some_and(|given| given.as_length().is_some())
            || !self.axes.turns.is_multiple_of(2)
        {
            [self.size[0]; 2]
        } else {
            content_widths(&self.list)
        }
    }

    /// From the top of the window to the baseline of the first line, unless it is turned
    #[must_use]
    pub fn first_baseline(&self) -> Option<Mpt> {
        if self.axes.turns != 0 || is_upwards(self.axes.mode) {
            return None;
        }
        let (_, height) = self.part(self.size);
        Some(self.shift(self.room(self.size).b, height) + self.list.first_baseline()?)
    }

    /// How far below the before-edge content of a height begins (7.14.4)
    fn shift(&self, room: Mpt, height: Mpt) -> Mpt {
        let rest = (room - height).max(0);
        match self.style.stacking.display_align {
            DisplayAlign::Auto | DisplayAlign::Before => 0,
            DisplayAlign::Center => rest / 2,
            DisplayAlign::After => rest,
        }
    }

    /// Adds the areas of the content. `x` and `y` are the upper left corner of the window.
    ///
    /// # Errors
    ///
    /// If a line cannot be shaped or the job has to stop
    pub fn paint(
        &self,
        nodes: &mut Vec<PageNode>,
        [x, y, width, height]: [Mpt; 4],
        bound_at_end: bool,
        references: &mut References<'_>,
        services: Services<'_>,
    ) -> Result<()> {
        let size = [width, height];
        let (part, content) = self.part(size);
        let room = self.room(size);
        let down = self.shift(room.b, content);
        let rect = [x, y, width, height];
        let transform = turn_matrix(rect, self.axes.turns);
        let viewport = transform.is_some().then(|| {
            let rect = rect.map(|at| Length::from_mpt(at).millipoints());
            let kind = PageNodeKind::Viewport {
                transform,
                clip: false,
            };
            open(nodes, PageNode::new(Some(self.node), rect, kind))
        });
        let before = transform.map(|matrix| references.turn_inside(matrix));
        let [x, y] = if viewport.is_some() { [0; 2] } else { [x, y] };
        let reference = Reference {
            origin: [
                x,
                if is_upwards(self.axes.mode) {
                    y - down
                } else {
                    y + down
                },
            ],
            size: room,
            axes: self.axes,
            bound_at_end,
            above: down,
        };
        build_inside(nodes, &self.list, &part, &reference, references, services)?;
        if let Some(before) = before {
            references.turn(before);
        }
        if let Some(viewport) = viewport {
            close(nodes, viewport);
        }
        Ok(())
    }

    /// The same, and hides what is outside of the window if the object asks for that.
    ///
    /// # Errors
    ///
    /// Those of [`Viewport::paint`]
    pub fn paint_window(
        &self,
        nodes: &mut Vec<PageNode>,
        rect: [Mpt; 4],
        bound_at_end: bool,
        references: &mut References<'_>,
        services: Services<'_>,
    ) -> Result<()> {
        let window = clips(&self.style).then(|| {
            let rect = clip(&self.style, rect).map(|at| Length::from_mpt(at).millipoints());
            open(nodes, PageNode::new(Some(self.node), rect, CLIP))
        });
        self.paint(nodes, rect, bound_at_end, references, services)?;
        if let Some(window) = window {
            close(nodes, window);
        }
        Ok(())
    }

    /// From the top of the window to its baseline (6.6.8), `None` for the after-edge of the
    /// object. Lines from the bottom to the top count as if there were none.
    pub(super) fn baseline(&self) -> Option<Mpt> {
        let height = self.size[1];
        if !self.axes.turns.is_multiple_of(2) {
            return Some(height / 2);
        }
        if is_upwards(self.axes.mode) {
            return None;
        }
        let (_, content) = self.part(self.size);
        let down = self.shift(self.room(self.size).b, content) + self.list.first_baseline()?;
        Some(if self.axes.turns == 0 {
            down
        } else {
            height - down
        })
    }

    /// How high the content is
    pub(super) fn height(&self) -> Mpt {
        self.part(self.size).1
    }

    /// Reports what is wrong in the content, and content that is higher than a window of
    /// this size.
    ///
    /// # Errors
    ///
    /// If one of the events stops the job
    pub fn report(&self, size: [Mpt; 2], tree: &FoTree, services: Services<'_>) -> Result<()> {
        let (_, height) = self.part(size);
        self.report_height(height - self.room(size).b, tree, services)?;
        report_lines(&self.list, 0..self.list.len(), tree, services)
    }

    /// Reports turned lines that have been broken for another length than they have in a window
    /// of this size.
    fn report_lines_of(&self, size: [Mpt; 2], tree: &FoTree, services: Services<'_>) -> Result<()> {
        let [made, now] = [self.size, size].map(|size| self.room(size).i);
        if (made - now).abs() <= 1 {
            return Ok(());
        }
        let node = tree.get(self.node);
        let name = node.map_or("", |node| node.data.element_name());
        let [made, now] = [made, now].map(Length::from_mpt);
        let message = format!(
            "the height of the turned fo:{name} was not known before its page: its lines are \
             broken and aligned for {made}, not for {now}"
        );
        let id = DiagnosticCode::UnsupportedPropertyValue.event_id();
        let event = Event::new(id, Severity::Warning, message).with_param("property", "bottom");
        let event = match node {
            Some(node) => event.at(node.location),
            None => event,
        };
        Ok(services.ctx.report(event)?)
    }

    fn report_height(&self, over: Mpt, tree: &FoTree, services: Services<'_>) -> Result<()> {
        // Rounding can add something.
        if over <= 1 {
            return Ok(());
        }
        let node = tree.get(self.node);
        let name = node.map_or("", |node| node.data.element_name());
        let over = Length::from_mpt(over);
        let message = format!("the content of fo:{name} is {over} higher than it");
        overflow(&self.style, node, message, services)
    }
}

/// Reports content that is larger than its area. That is an error if the object says so
/// (7.21.2).
fn overflow(
    style: &ComputedStyle,
    node: Option<&FoNode>,
    message: String,
    services: Services<'_>,
) -> Result<()> {
    let severity = match style.dimensions.overflow {
        Overflow::ErrorIfOverflow => Severity::Error,
        _ => Severity::Warning,
    };
    let event = Event::new(CONTENT_OVERFLOW, severity, message);
    let mut event = event.with_param("element", node.map_or("", |node| node.data.element_name()));
    if let Some(node) = node {
        event = event.at(node.location);
    }
    Ok(services.ctx.report(event)?)
}

/// Where an absolutely positioned container is in its line direction
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Across {
    /// From the left side
    Left(Mpt),
    /// From the right side
    Right(Mpt),
    /// Where it would be without a position: from the start edge
    Static(Mpt),
}

/// A container with an absolute position (7.6)
#[derive(Clone, Debug)]
pub struct Placed {
    pub(in crate::flow) viewport: Arc<Viewport>,
    /// Border and padding at the left and right side, and at the top and the bottom
    pub(super) edges: [[Mpt; 2]; 2],
    pub(super) across: Across,
    /// The height is what `top` and `bottom` leave.
    pub(super) is_between: bool,
    pub(super) limits: Limits,
    pub(super) anchors: Vec<Anchor>,
    /// The container around it in the same source, whose area it is placed on
    pub(super) container: Option<FrameId>,
    /// The area of that container; `None` is the outermost one
    pub(super) within: Option<Within>,
}

impl Placed {
    /// The formatting object
    #[must_use]
    pub fn node(&self) -> NodeId {
        self.viewport.node
    }

    /// The container around it in the same list of boxes
    #[must_use]
    pub fn container(&self) -> Option<FrameId> {
        self.container
    }

    /// The area that [`Placed::inline`] counts from
    #[must_use]
    pub fn within(&self) -> Option<Within> {
        self.within
    }

    /// Whether it is placed on the page, not on an area of the content
    #[must_use]
    pub fn is_fixed(&self) -> bool {
        self.viewport.style.position.absolute == AbsolutePosition::Fixed
    }

    /// `z-index`
    #[must_use]
    pub fn level(&self) -> i32 {
        self.viewport.style.position.z_index.unwrap_or(0)
    }

    /// Where its content begins without a position, from the start edge, and how wide it is
    #[must_use]
    pub fn inline(&self) -> Range<Mpt> {
        let start = match self.across {
            Across::Static(start) => start,
            _ => 0,
        };
        start..start + self.viewport.size[0]
    }

    /// The content-rectangle in an `area` of the page. `at` is the upper left corner that
    /// it has without a position.
    fn rect(&self, area: [Mpt; 4], at: [Mpt; 2]) -> [Mpt; 4] {
        let [left, top, across, down] = area;
        let [width, mut height] = self.viewport.size;
        let x = match self.across {
            Across::Left(x) => left + x,
            Across::Right(x) => left + across - x - width,
            Across::Static(_) => at[0],
        };
        let position = &self.viewport.style.position;
        let length = |length: AutoLength| {
            let length = length.given()?;
            Some(length.resolve(Length::from_mpt(down)).to_mpt())
        };
        let y = match (length(position.top), length(position.bottom)) {
            (Some(y), Some(below)) if self.is_between => {
                height = self.limits.clamp((down - y - below).max(0));
                top + y
            }
            (Some(y), _) => top + y,
            (None, Some(below)) => top + down - below - height,
            // The place in the flow is that of the border-rectangle.
            (None, None) => at[1] + self.edges[1][0],
        };
        [x, y, width, height]
    }

    /// Adds its areas; see [`Placed::rect`].
    ///
    /// # Errors
    ///
    /// If a line cannot be shaped or the job has to stop
    pub fn paint(
        &self,
        nodes: &mut Vec<PageNode>,
        area: [Mpt; 4],
        at: [Mpt; 2],
        bound_at_end: bool,
        references: &mut References<'_>,
        services: Services<'_>,
    ) -> Result<()> {
        let rect = self.rect(area, at);
        let [x, y, width, height] = rect;
        let [[left, right], [above, below]] = self.edges;
        let outer = [
            x - left,
            y - above,
            width + left + right,
            height + above + below,
        ];
        let points = |rect: [Mpt; 4]| rect.map(|at| Length::from_mpt(at).millipoints());
        let style = &self.viewport.style;
        let decoration = Decoration {
            style: Arc::clone(style),
            open: [false; 4],
            goes_on: false,
        };
        let node = Some(self.node());
        let kind = PageNodeKind::Block(decoration);
        let block = open(nodes, PageNode::new(node, points(outer), kind));
        references.object(&self.anchors, points(outer), [false; 2]);
        let viewport = &self.viewport;
        if self.is_between {
            let (_, content) = viewport.part([width, height]);
            let over = content - viewport.room([width, height]).b;
            viewport.report_height(over, references.tree(), services)?;
            viewport.report_lines_of([width, height], references.tree(), services)?;
        }
        viewport.paint_window(nodes, rect, bound_at_end, references, services)?;
        close(nodes, block);
        Ok(())
    }

    /// Reports what is wrong in it.
    ///
    /// # Errors
    ///
    /// If one of the events stops the job
    pub fn report(&self, tree: &FoTree, services: Services<'_>) -> Result<()> {
        if self.is_between {
            // The height is known on the page.
            let list = &self.viewport.list;
            report_lines(list, 0..list.len(), tree, services)
        } else {
            self.viewport.report(self.viewport.size, tree, services)
        }
    }
}

/// A window that hides what is outside of it
pub(in crate::flow) const CLIP: PageNodeKind = PageNodeKind::Viewport {
    transform: None,
    clip: true,
};

/// The part of a content-rectangle that can be seen: `clip` moves its sides inwards
/// (7.21.1).
pub(in crate::flow) fn clip(style: &ComputedStyle, rect: [Mpt; 4]) -> [Mpt; 4] {
    let Some(clip) = &style.dimensions.clip else {
        return rect;
    };
    let [x, y, width, height] = rect;
    let side = |side: AutoLength, base: Mpt| {
        let side = side.given().unwrap_or_default();
        side.resolve(Length::from_mpt(base)).to_mpt()
    };
    let (left, top) = (side(clip.left, width), side(clip.top, height));
    let (right, bottom) = (side(clip.right, width), side(clip.bottom, height));
    [
        x + left,
        y + top,
        (width - left - right).max(0),
        (height - top - bottom).max(0),
    ]
}

/// Lays out an `fo:block-container`.
///
/// The [`Visit::Enter`](crate::flow::tree::Visit::Enter) of the object has been taken. The
/// walk of the source has to be behind the object afterwards, or in it if its content
/// follows in the same source.
pub(super) fn block_container<'t>(
    source: &mut FlowSource<'t>,
    id: NodeId,
    node: &'t FoNode,
    out: &mut List<BlockItem>,
    cx: &mut LayoutContext<'_>,
) -> Result<()> {
    let style = Arc::clone(source.walk.style(id, node));
    let axes = axes(source.mode(), &style, node, cx)?;
    report_values(&style, node, cx)?;
    if style.position.absolute != AbsolutePosition::Auto {
        return source.place((id, style), axes, out, cx);
    }
    let range = &style.dimensions.block_progression;
    let limits = Limits::new(range, source.height());
    let is_same = axes.turns == 0 && is_upwards(axes.mode) == is_upwards(source.mode());
    source.enter(id, node, FrameKind::Reference(axes), cx);
    if !is_same || !limits.is_auto() {
        if axes.turns != 0 && style.dimensions.inline_progression.optimum == AutoLength::Auto {
            let message = "the width of a turned container is not given; it has what is there";
            let event = DiagnosticCode::InvalidPropertyValue.event_id();
            let event = Event::new(event, Severity::Warning, message);
            let event = event.with_param("property", "inline-progression-dimension");
            cx.services.ctx.report(event.at(node.location))?;
        }
        source.window((id, style), axes, limits, out, cx)?;
        source.skip();
        source.leave(out);
    }
    Ok(())
}

/// Reports a container that reaches beyond the area that it is in.
pub(super) fn report_reach(frame: &Frame, tree: &FoTree, services: Services<'_>) -> Result<()> {
    // Rounding can add something.
    if frame.over <= 1 {
        return Ok(());
    }
    let node = tree.get(frame.node);
    let name = node.map_or("", |node| node.data.element_name());
    let over = Length::from_mpt(frame.over);
    let message = format!("fo:{name} is {over} wider than the area that it is in");
    overflow(&frame.style, node, message, services)
}

/// Reports a float that is wider than the area where it stands.
pub(super) fn report_width(
    viewport: &Viewport,
    style: &ComputedStyle,
    area: Mpt,
    cx: &LayoutContext<'_>,
) -> Result<()> {
    let over = viewport.size[0] - area;
    if over <= 1 {
        return Ok(());
    }
    let node = cx.tree.get(viewport.node);
    let name = node.map_or("", |node| node.data.element_name());
    let over = Length::from_mpt(over);
    let message = format!("fo:{name} is {over} wider than the area that it is in");
    overflow(style, node, message, cx.services)
}

/// Reports values of properties that have no effect on a container yet.
pub(super) fn report_values(
    style: &ComputedStyle,
    node: &FoNode,
    cx: &LayoutContext<'_>,
) -> Result<()> {
    if style.dimensions.overflow == Overflow::Repeat {
        unsupported(node, "overflow", "repeat", cx)?;
    }
    Ok(())
}

/// The directions in a container. `around` are those outside of it.
pub(in crate::flow) fn axes(
    around: WritingMode,
    style: &ComputedStyle,
    node: &FoNode,
    cx: &LayoutContext<'_>,
) -> Result<Axes> {
    let mut mode = style.language.writing_mode;
    if !mode.is_horizontal() {
        unsupported(node, "writing-mode", "a vertical one", cx)?;
        mode = around;
    } else if mode.is_alternating() {
        unsupported(node, "writing-mode", mode.as_str(), cx)?;
    }
    Ok(Axes {
        mode,
        turns: (style.dimensions.reference_orientation / 90 % 4) as u8,
    })
}

fn unsupported(
    node: &FoNode,
    property: &'static str,
    value: &str,
    cx: &LayoutContext<'_>,
) -> Result<()> {
    let name = node.data.element_name();
    let message = format!("{property} of fo:{name} has no effect yet if it is {value}");
    let id = DiagnosticCode::UnsupportedPropertyValue.event_id();
    let event = Event::new(id, Severity::Warning, message).with_param("property", property);
    Ok(cx.services.ctx.report(event.at(node.location))?)
}
