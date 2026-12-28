//! Containers with a window of their own in a flow, or with a place of their own
//!
//! Their content has a source of its own, which stays with the step that makes the box.
//! So it can be laid out again when the content goes on at another width.

use super::row::{CellEdge, CellSpace};
use super::{Block, FlowSource, Inside, Made, Step};
use crate::area::page::LinkTarget;
use crate::flow::axes::Axes;
use crate::flow::block::table::content_widths;
use crate::flow::block::viewport::{
    axes, edges, is_from_right, report_values, report_width, Across, Limits, Placed, Viewport,
    Within,
};
use crate::flow::block::{Anchor, BlockItem, Bound, BoxContent, Measure, Resume};
use crate::flow::build::height;
use crate::flow::element::{Elastic, List};
use crate::flow::frame::{Edge, FrameKind};
use crate::flow::inline::collect::Sources;
use crate::flow::inline::items::Container;
use crate::flow::page::inserts::Inserts;
use crate::flow::page::regions::whole;
use crate::flow::tree::{anchors, Walk};
use crate::flow::{LayoutContext, Mpt};
use fop_core::style::{AbsolutePosition, AutoLength, WritingMode};
use fop_core::{ComputedStyle, FoNode, NodeId, Result};
use fop_types::Length;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// Content in a window is not broken, so that its rows need no expensive places for that.
const UNBROKEN: Mpt = Mpt::MAX / 4;

/// What is known of the areas around a source
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Surroundings {
    /// The height that percentages in the outermost blocks refer to, if it is given
    pub height: Option<Mpt>,
    /// The width and height of the page
    pub page: [Mpt; 2],
    /// The width of the area that absolute positions refer to, if that is not the outermost
    /// one of the source
    pub area: Option<Mpt>,
    /// Whether the pages have a place for footnotes and before-floats of the source: it is
    /// that of the flow, or something in it that neither is one of them nor has a place of
    /// its own
    pub has_notes: bool,
    /// Whether some pages have several columns, so that `span` has a meaning
    pub has_columns: bool,
}

impl Surroundings {
    fn room(&self, width: Mpt, limits: Limits) -> Room {
        let longest = self.height;
        let longest = longest.or(Some(self.page[1]).filter(|height| *height > 0));
        Room {
            width: width.max(0),
            limits,
            longest: longest.unwrap_or(width).max(0),
        }
    }
}

/// How large a window can be
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Room {
    width: Mpt,
    limits: Limits,
    /// Turned lines without a given length are not longer than this.
    longest: Mpt,
}

/// The content of a window
#[derive(Debug)]
pub(super) struct Window<'t> {
    source: Box<FlowSource<'t>>,
    start: Resume,
    room: Room,
    made: Arc<Viewport>,
}

/// A container with an absolute position, and the block that it stands in
#[derive(Debug)]
pub(super) struct Floating<'t> {
    object: (NodeId, Arc<ComputedStyle>),
    axes: Axes,
    around: Arc<Block>,
    /// The block without content that stands for it in the flow
    place: Arc<Block>,
    window: RefCell<(Window<'t>, Arc<Placed>)>,
}

impl Floating<'_> {
    pub(super) fn node(&self) -> NodeId {
        self.object.0
    }

    pub(super) fn around(&self) -> &Arc<Block> {
        &self.around
    }

    pub(super) fn made(&self) -> Arc<Placed> {
        Arc::clone(&self.window.borrow().1)
    }
}

impl<'t> FlowSource<'t> {
    /// Tells what is around the source.
    #[must_use]
    pub fn with_surroundings(mut self, surroundings: Surroundings) -> Self {
        self.surroundings = surroundings;
        self
    }

    /// The directions of the innermost reference-area
    pub(in crate::flow) fn mode(&self) -> WritingMode {
        self.open
            .last()
            .map(|open| open.made.mode)
            .unwrap_or_default()
    }

    /// The height that percentages in the innermost block refer to, if it is given
    pub(in crate::flow) fn height(&self) -> Option<Mpt> {
        self.surroundings.height.filter(|_| self.open.len() == 1)
    }

    /// Lays out the content of a container as one box of the innermost block, which is that
    /// of the container. The walk is in it, and stays where it is.
    pub(in crate::flow::block) fn window(
        &mut self,
        object: (NodeId, Arc<ComputedStyle>),
        axes: Axes,
        limits: Limits,
        out: &mut List<BlockItem>,
        cx: &mut LayoutContext<'_>,
    ) -> Result<()> {
        let width = self.open.last().map_or(0, |open| open.made.width);
        let room = self.surroundings.room(width, limits);
        let window = self.new_window((object, axes), room, self.surroundings, cx)?;
        self.push_window(window, limits, out);
        Ok(())
    }

    /// Does the step of a window again.
    pub(super) fn window_again(
        &mut self,
        mut window: Window<'t>,
        limits: Limits,
        out: &mut List<BlockItem>,
        cx: &mut LayoutContext<'_>,
    ) -> Result<()> {
        let width = self.open.last().map_or(0, |open| open.made.width);
        window.fit(self.surroundings.room(width, limits), cx)?;
        self.push_window(window, limits, out);
        Ok(())
    }

    fn push_window(&mut self, window: Window<'t>, limits: Limits, out: &mut List<BlockItem>) {
        let (start, before) = (out.len(), self.before());
        let Some(open) = self.open.last_mut() else {
            return;
        };
        open.block.note_box();
        open.at_start = false;
        let frame = Arc::clone(&open.made.frame);
        let made = Arc::clone(&window.made);
        let len = Elastic::rigid(made.size[1]);
        self.push(out, len, frame, BoxContent::Viewport(made), false);
        let step = Step::Window(window, limits);
        self.log(step, start..out.len(), Some(before));
    }

    /// Lays out the content of an object for the first time. The walk is in it.
    fn new_window(
        &mut self,
        (object, axes): ((NodeId, Arc<ComputedStyle>), Axes),
        room: Room,
        surroundings: Surroundings,
        cx: &mut LayoutContext<'_>,
    ) -> Result<Window<'t>> {
        let collector = self.collectors.last();
        let link = collector.and_then(|collector| collector.link(self.walk.tree()));
        Window::new(&self.walk, object, axes, room, (surroundings, link), cx)
    }

    /// Lays out a container with an absolute position. The walk is in it and goes on behind
    /// it. It takes no room and no part in keeps and breaks (7.6.1).
    pub(in crate::flow) fn place(
        &mut self,
        object: (NodeId, Arc<ComputedStyle>),
        axes: Axes,
        _: &mut List<BlockItem>,
        cx: &mut LayoutContext<'_>,
    ) -> Result<()> {
        let Some(open) = self.open.last() else {
            return Ok(());
        };
        let around = Arc::clone(&open.block);
        let place = Arc::new(Block {
            id: cx.ids.assign(),
            node: object.0,
            kind: FrameKind::Block,
            style: Arc::default(),
            inline: None,
            around: Some(Arc::clone(&around)),
            container: around.container_in().cloned(),
            is_flipped: false,
            is_place: true,
            table: None,
            spans: around.spans,
            inside: Inside::default(),
        });
        let geometry = self.geometry(&object.1, axes, &open.made);
        let room = self.placed_room(&geometry);
        // 6.12.3: no footnotes are allowed in it.
        let surroundings = Surroundings {
            has_notes: false,
            ..self.surroundings
        };
        let window = self.new_window((object.clone(), axes), room, surroundings, cx)?;
        self.skip();
        let placed = self.placed(&object, &around, geometry, &window);
        let floating = Rc::new(Floating {
            object,
            axes,
            around,
            place,
            window: RefCell::new((window, placed)),
        });
        self.push_floating(floating);
        Ok(())
    }

    /// Does the step of a container with an absolute position again.
    pub(super) fn floating_again(
        &mut self,
        floating: Rc<Floating<'t>>,
        cx: &mut LayoutContext<'_>,
    ) -> Result<()> {
        let made = self.open.last().map(|open| open.made.clone());
        if let Some(made) = made {
            self.fit_floating(&floating, &made, cx)?;
        }
        self.push_floating(floating);
        Ok(())
    }

    fn push_floating(&mut self, floating: Rc<Floating<'t>>) {
        let Some(open) = self.open.last_mut() else {
            return;
        };
        // Like a block without content, it stays with what is before it or goes with what
        // follows, whatever keeps and breaks ask for.
        open.block.note_empty();
        let (tree, place) = (self.walk.tree(), &floating.place);
        let made = place.make(
            tree,
            Some(&open.made),
            self.measure,
            None,
            [None, None],
            [0; 2],
        );
        self.anchors.push(Bound {
            anchor: Anchor::Placed(floating.node()),
            at: 2 * self.empty.len() as u32 + 1,
        });
        self.empty.push(made.frame);
        self.empty_blocks.push(Arc::clone(place));
        self.floating.push(Rc::clone(&floating));
        self.log(Step::Place(floating), 0..0, None);
    }

    /// Lays the container out for the present width. `made` is the block that it is in.
    pub(super) fn fit_floating(
        &self,
        floating: &Floating<'t>,
        made: &Made,
        cx: &mut LayoutContext<'_>,
    ) -> Result<()> {
        let geometry = self.geometry(&floating.object.1, floating.axes, made);
        let room = self.placed_room(&geometry);
        let mut window = floating.window.borrow_mut();
        window.0.fit(room, cx)?;
        window.1 = self.placed(&floating.object, &floating.around, geometry, &window.0);
        Ok(())
    }

    fn placed_room(&self, geometry: &Geometry) -> Room {
        let given = geometry.limits.given.or(geometry.between);
        let limits = Limits {
            given,
            ..geometry.limits
        };
        Room {
            longest: geometry.height,
            ..self.surroundings.room(geometry.width, limits)
        }
    }

    fn placed(
        &self,
        object: &(NodeId, Arc<ComputedStyle>),
        around: &Arc<Block>,
        geometry: Geometry,
        window: &Window<'t>,
    ) -> Arc<Placed> {
        let container = around.container_in();
        Arc::new(Placed {
            viewport: Arc::clone(&window.made),
            edges: geometry.edges,
            across: geometry.across,
            is_between: geometry.is_between,
            limits: geometry.limits,
            anchors: anchors(self.walk.tree(), object.0),
            container: container.map(|block| block.id),
            within: geometry.within,
        })
    }

    /// The place and size of a container with an absolute position in the block `made`, as
    /// far as they do not depend on the height of the area around it (7.6)
    fn geometry(&self, style: &ComputedStyle, axes: Axes, made: &Made) -> Geometry {
        let is_fixed = style.position.absolute == AbsolutePosition::Fixed;
        let Surroundings { page, area, .. } = self.surroundings;
        let around = match made.within {
            _ if is_fixed => page[0],
            Some(within) => within.width,
            // The outermost one is a column, or the whole width with span="all".
            None => area.unwrap_or_else(|| {
                let root = self.open.first();
                root.map_or(self.measure.column, |root| root.made.measure.column)
            }),
        };
        let base = Length::from_mpt(around);
        let length = |length: AutoLength| length.given().map(|l| l.resolve(base).to_mpt());
        let position = &style.position;
        let (left, right) = (length(position.left), length(position.right));
        let edges = edges(style, axes.mode, around);
        let widths = Limits::new(&style.dimensions.inline_progression, Some(around));
        // Without a position it begins where the content of the block does.
        let content = &made.content;
        let own = [0, 1].map(|side| edges[0][side]);
        let rest = match (left, right) {
            (Some(left), Some(right)) => around - left - right,
            (Some(at), None) | (None, Some(at)) => around - at,
            (None, None) => content.end - content.start - own[0] - own[1],
        };
        let is_from_right = is_from_right(made.mode);
        let across = match (left, right) {
            // 7.6: with too many values, the one at the end-edge gives way.
            (Some(_), Some(right)) if is_from_right => Across::Right(right),
            (Some(left), _) => Across::Left(left),
            (None, Some(right)) => Across::Right(right),
            (None, None) => Across::Static(content.start + own[usize::from(is_from_right)]),
        };
        let has = |length: AutoLength| length != AutoLength::Auto;
        let heights = &style.dimensions.block_progression;
        let height = if is_fixed {
            Some(page[1])
        } else {
            self.surroundings.height
        };
        let known = height.filter(|_| is_fixed || made.within.is_none());
        let limits = Limits::new(heights, known);
        let is_between = limits.given.is_none() && has(position.top) && has(position.bottom);
        // What `top` and `bottom` leave, if the height of the area around it is known. Turned
        // lines are as long as that, and percentages in it refer to that.
        let between = known.filter(|_| is_between).map(|height| {
            let length = |length: AutoLength| {
                let length = length.given().unwrap_or_default();
                length.resolve(Length::from_mpt(height)).to_mpt()
            };
            let rest = height - length(position.top) - length(position.bottom);
            limits.clamp(rest.max(0))
        });
        let longest = height.or(Some(page[1])).filter(|height| *height > 0);
        Geometry {
            width: widths.clamp(widths.given.unwrap_or(rest)).max(0),
            across,
            edges,
            is_between,
            between,
            limits,
            within: made.within,
            height: longest.unwrap_or(around),
        }
    }
}

/// What is around an `fo:inline-container`
#[derive(Debug)]
pub(in crate::flow) struct Around {
    pub surroundings: Surroundings,
    /// Where the link around it leads
    pub link: Option<LinkTarget>,
    /// The width of the block that it is in
    pub base: Mpt,
    /// The directions outside of it
    pub mode: WritingMode,
}

/// Lays out an `fo:inline-container`. The walk is in it, and stays where it is.
///
/// Without a width it is as wide as its content needs to be, and not wider than the block
/// that it is in unless a word is.
pub(in crate::flow) fn inline_container<'t>(
    walk: &Walk<'t>,
    (id, style): (NodeId, Arc<ComputedStyle>),
    node: &'t FoNode,
    around: Around,
    sources: &mut Sources<'_>,
) -> Result<Container> {
    let mut inserts = Inserts::default();
    let mut cx = LayoutContext {
        tree: walk.tree(),
        services: sources.services,
        inserts: &mut inserts,
        ids: &mut *sources.ids,
        markers: sources.markers,
        numbers: sources.numbers,
    };
    let axes = axes(around.mode, &style, node, &cx)?;
    report_values(&style, node, &cx)?;
    let dimensions = &style.dimensions;
    let widths = Limits::new(&dimensions.inline_progression, Some(around.base));
    // The height of the block around it is not known.
    let limits = Limits::new(&dimensions.block_progression, None);
    let best = widths.given.unwrap_or(around.base);
    let known = Surroundings {
        height: None,
        ..around.surroundings
    };
    let room = known.room(widths.clamp(best), limits);
    let object = (id, Arc::clone(&style));
    let mut window = Window::new(walk, object, axes, room, (known, around.link), &mut cx)?;
    if widths.given.is_none() {
        let width = if axes.turns.is_multiple_of(2) {
            let [least, best] = content_widths(&window.made.list);
            best.min(around.base.max(least))
        } else {
            window.made.height()
        };
        window.fit(known.room(widths.clamp(width), limits), &mut cx)?;
    }
    let viewport = window.made;
    let [_, [above, below]] = edges(&style, axes.mode, around.base);
    let height = above + viewport.size[1] + below;
    let top = match viewport.baseline() {
        Some(down) => above + down,
        None => height,
    };
    Ok(Container {
        viewport,
        reach: [top, height - top],
        edge: above,
    })
}

/// The content of a side float
#[derive(Debug)]
pub(super) struct FloatWindow<'t> {
    window: Window<'t>,
    surroundings: Surroundings,
    /// The width of the reference-area that it is made for
    area: Mpt,
}

impl<'t> FloatWindow<'t> {
    /// Lays out the content of a float in a reference-area of the width `area`. The walk is
    /// before the float or behind it.
    pub(super) fn new(
        walk: &Walk<'t>,
        (node, style): (NodeId, Arc<ComputedStyle>),
        (surroundings, link, mode): (Surroundings, Option<LinkTarget>, WritingMode),
        area: Mpt,
        cx: &mut LayoutContext<'_>,
    ) -> Result<Self> {
        let surroundings = Surroundings {
            height: None,
            has_notes: false,
            ..surroundings
        };
        let axes = Axes { mode, turns: 0 };
        let room = surroundings.room(area, Limits::AUTO);
        let object = (node, Arc::clone(&style));
        let window = Window::new(walk, object, axes, room, (surroundings, link), cx)?;
        let mut float = Self {
            window,
            surroundings,
            area,
        };
        float.shrink(cx)?;
        report_width(&float.made(), &style, area, cx)?;
        Ok(float)
    }

    /// Lays the content out again if the area has another width.
    pub(super) fn fit(&mut self, area: Mpt, cx: &mut LayoutContext<'_>) -> Result<()> {
        if area == self.area {
            return Ok(());
        }
        self.area = area;
        let room = self.surroundings.room(area, Limits::AUTO);
        self.window.fit(room, cx)?;
        self.shrink(cx)
    }

    /// Makes it as wide as its content needs it (6.12.2).
    fn shrink(&mut self, cx: &mut LayoutContext<'_>) -> Result<()> {
        let [least, best] = content_widths(&self.window.made.list);
        let width = best.min(self.area.max(least));
        let room = self.surroundings.room(width, Limits::AUTO);
        self.window.fit(room, cx)
    }

    pub(super) fn made(&self) -> Arc<Viewport> {
        Arc::clone(&self.window.made)
    }
}

struct Geometry {
    width: Mpt,
    across: Across,
    edges: [[Mpt; 2]; 2],
    is_between: bool,
    /// That height, if it is known already
    between: Option<Mpt>,
    limits: Limits,
    within: Option<Within>,
    /// The height of the area around it, about
    height: Mpt,
}

/// The place of the content of a window
fn space(line: Mpt) -> CellSpace {
    CellSpace {
        start: 0,
        measure: Measure {
            column: line,
            span: line,
        },
        containing: line,
        shift: 0,
        edge: Some(CellEdge {
            block: [Edge::default(); 2],
            inline: [0; 2],
        }),
    }
}

impl<'t> Window<'t> {
    /// Lays out the content of an object for the first time. The walk is in it or before it.
    fn new(
        walk: &Walk<'t>,
        (node, style): (NodeId, Arc<ComputedStyle>),
        axes: Axes,
        room: Room,
        (surroundings, link): (Surroundings, Option<LinkTarget>),
        cx: &mut LayoutContext<'_>,
    ) -> Result<Self> {
        let is_turned = !axes.turns.is_multiple_of(2);
        let line = match (is_turned, room.limits.given) {
            (false, _) => room.width,
            (true, Some(given)) => given,
            // It is not known yet how long the lines are.
            (true, None) => room.longest,
        };
        let surroundings = Surroundings {
            height: if is_turned {
                Some(room.width)
            } else {
                room.limits.given
            },
            area: None,
            ..surroundings
        };
        let kind = FrameKind::Reference(axes);
        let made = FlowSource::apart(
            walk.within(node),
            (node, Arc::clone(&style)),
            kind,
            (space(line), surroundings),
            (link, UNBROKEN),
            cx,
        )?;
        let (source, cell) = made;
        let start = cell.list.resume(0).unwrap_or(Resume {
            joint: 0,
            node,
            offset: 0,
            cells: Vec::new(),
            lines_before: 0,
        });
        let mut window = Window {
            source,
            start,
            room,
            made: Arc::new(Viewport {
                node,
                style,
                size: [0; 2],
                axes,
                list: cell.list,
            }),
        };
        window.settle(line, cx)?;
        Ok(window)
    }

    /// Lays the content out again if there is another room for it.
    fn fit(&mut self, room: Room, cx: &mut LayoutContext<'_>) -> Result<()> {
        if room == self.room {
            return Ok(());
        }
        let is_turned = !self.made.axes.turns.is_multiple_of(2);
        let before = self.line();
        let line = match (is_turned, room.limits.given) {
            (false, _) => room.width,
            (true, Some(given)) => given,
            (true, None) => room.longest,
        };
        self.room = room;
        if line != before {
            self.lay_out(line, cx)?;
        }
        self.settle(line, cx)
    }

    /// The length of the lines
    fn line(&self) -> Mpt {
        let [width, height] = self.made.size;
        if self.made.axes.turns.is_multiple_of(2) {
            width
        } else {
            height
        }
    }

    fn lay_out(&mut self, line: Mpt, cx: &mut LayoutContext<'_>) -> Result<()> {
        let cell = self
            .source
            .cell_at(&self.start, space(line), UNBROKEN, cx)?;
        self.made = Arc::new(Viewport {
            node: self.made.node,
            style: Arc::clone(&self.made.style),
            size: self.made.size,
            axes: self.made.axes,
            list: cell.list,
        });
        Ok(())
    }

    /// Finds the size of the window, whose content has lines of this length.
    fn settle(&mut self, line: Mpt, cx: &mut LayoutContext<'_>) -> Result<()> {
        let Room {
            width,
            limits,
            longest,
        } = self.room;
        let size = if self.made.axes.turns.is_multiple_of(2) {
            let list = &self.made.list;
            let content = height(list, &whole(list, limits.max));
            [width, limits.size(content)]
        } else {
            let mut fitting = line;
            if limits.given.is_none() {
                // The lines are as long as they need to be, but not longer than there is room.
                let [least, best] = content_widths(&self.made.list);
                fitting = limits.clamp(best.min(longest.max(least)));
            }
            if fitting != line {
                self.lay_out(fitting, cx)?;
            }
            [width, fitting]
        };
        if size != self.made.size {
            Arc::make_mut(&mut self.made).size = size;
        }
        Ok(())
    }
}
