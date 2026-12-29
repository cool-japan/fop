//! Finished pages as the area tree that the renderers read today
//!
//! Stage 6 of the plan gives the renderers the pages themselves and deletes this
//! module. Texts go over with their glyphs. Until then some things are lost or not exact:
//!
//! - An area can be moved, but not turned or scaled. A transform is replaced by its
//!   translation, and turned content begins at the upper left corner of its viewport, with
//!   the event [`TRANSFORM_LOST`].
//! - The image of a background is left out, with the event [`BACKGROUND_LOST`].
//! - The place of a text is that of its line box, from which the renderers compute the
//!   baseline again. It can be off by half a millipoint.

use super::style::is_turned;
use super::Mpt;
use crate::area::page::{
    Decoration, LeaderRun, LinkTarget, PageArea, PageNode, PageNodeKind, PageSink, TextRun,
};
use crate::area::{Area, AreaContent, AreaId, AreaTree, AreaType, TextLine, TraitSet};
use crate::layout::properties::{traits, OverflowBehavior};
use crate::Services;
use fop_context::{Event, EventId, Severity};
use fop_core::style::{BackgroundImage, Keyword, RuleStyle};
use fop_core::{FoNodeData, FoTree, NodeId};
use fop_resources::ImageId;
use fop_types::{FopError, Length, Rect, Result};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Content is turned or scaled, which the renderers cannot paint yet.
pub const TRANSFORM_LOST: EventId = EventId::new("layout.transform-lost");

/// An image in a background is left out, because the area tree has no place for it.
pub const BACKGROUND_LOST: EventId = EventId::new("layout.background-lost");

/// Collects the pages of a document in an [`AreaTree`]
pub struct AreaTreeSink<'a> {
    fo: &'a FoTree,
    services: Services<'a>,
    tree: AreaTree,
    /// The places whose content is still to come, by page and number
    late: HashMap<(u32, u32), Open>,
    /// The objects whose background was reported
    reported: HashSet<Option<NodeId>>,
}

/// An area that takes children
#[derive(Clone, Copy, Debug)]
struct Open {
    area: AreaId,
    last_child: Option<AreaId>,
    /// Its upper left corner on the page
    at: [Mpt; 2],
    /// From the coordinates of its descendants to those of the page
    shift: [Mpt; 2],
    /// The first node that is not in it
    end: usize,
}

impl<'a> AreaTreeSink<'a> {
    /// A sink for the pages of `fo`, which were made with `services`
    #[must_use]
    pub fn new(fo: &'a FoTree, services: Services<'a>) -> Self {
        Self {
            fo,
            services,
            tree: AreaTree::new(),
            late: HashMap::new(),
            reported: HashSet::new(),
        }
    }

    /// All pages
    ///
    /// # Errors
    ///
    /// Fails if a place never got its content, which would be missing in the output.
    pub fn finish(self) -> Result<AreaTree> {
        match self.late.keys().min() {
            Some((page, place)) => Err(broken(format!(
                "place {place} on the page with the index {page} has no content"
            ))),
            None => Ok(self.tree),
        }
    }

    /// Adds areas to `parent`.
    fn add_nodes(&mut self, page: u32, mut parent: Open, nodes: &[PageNode]) -> Result<()> {
        parent.end = nodes.len();
        let mut open = vec![parent];
        for (number, node) in nodes.iter().enumerate() {
            while open.len() > 1 && open.last().is_some_and(|last| last.end <= number) {
                open.pop();
            }
            let Some(parent) = open.last_mut() else {
                break;
            };
            let end = usize::try_from(node.end).unwrap_or(usize::MAX);
            if end <= number || end > parent.end {
                return Err(broken(format!(
                    "node {number} ends at {end}, that around it at {}",
                    parent.end
                )));
            }
            if let Some(mut inner) = self.add_node(page, parent, node)? {
                inner.end = end;
                open.push(inner);
            } else if end != number + 1 {
                return Err(broken(format!(
                    "node {number} cannot have descendants: {:?}",
                    node.kind
                )));
            }
        }
        Ok(())
    }

    /// Adds the areas for one node. The result can have children.
    fn add_node(&mut self, page: u32, parent: &mut Open, node: &PageNode) -> Result<Option<Open>> {
        let mut shift = [0; 2];
        let area = match &node.kind {
            PageNodeKind::Text(run) => {
                self.add_text(parent, node, run);
                return Ok(None);
            }
            PageNodeKind::Leader(leader) => {
                if let Some(rule) = rule(leader, node.rect[3]) {
                    self.add_area(parent, node.rect, rule);
                }
                return Ok(None);
            }
            PageNodeKind::Image(image) => {
                let image = self.image(*image)?;
                self.add_area(parent, node.rect, image);
                return Ok(None);
            }
            PageNodeKind::Late(place) => {
                let mut open = self.add_area(parent, node.rect, new(AreaType::Block));
                // The content is in the coordinates around the place.
                open.shift = parent.shift;
                if self.late.insert((page, *place), open).is_some() {
                    return Err(broken(format!("place {place} is on page {page} twice")));
                }
                return Ok(None);
            }
            PageNodeKind::Viewport { transform, clip } => {
                if let Some(matrix) = transform {
                    shift = self.translation(node, matrix)?;
                }
                let mut area = new(self.region(node.node));
                area.traits.overflow = clip.then_some(OverflowBehavior::Hidden);
                area
            }
            PageNodeKind::Block(decoration) => {
                self.report_background(node.node, decoration)?;
                new(AreaType::Block).with_traits(decorated(decoration, false))
            }
            PageNodeKind::Column => new(AreaType::Column),
            PageNodeKind::InlineBox(decoration) => {
                self.report_background(node.node, decoration)?;
                let is_turned = is_turned(&decoration.style);
                new(AreaType::Inline).with_traits(decorated(decoration, is_turned))
            }
            PageNodeKind::Line { .. } => new(AreaType::Line),
            PageNodeKind::Link(target) => new(AreaType::Inline).with_traits(TraitSet {
                link_destination: Some(destination(target)),
                ..TraitSet::default()
            }),
        };
        let mut open = self.add_area(parent, node.rect, area);
        open.shift = [0, 1].map(|axis| parent.shift[axis] + shift[axis]);
        Ok(Some(open))
    }

    /// Adds an area as the last child. This does not walk along the children, unlike
    /// [`AreaTree::append_child`].
    fn add_area(&mut self, parent: &mut Open, rect: [i32; 4], mut area: Area) -> Open {
        let [x, y, width, height] = rect.map(Mpt::from);
        let at = [x + parent.shift[0], y + parent.shift[1]];
        area.geometry = Rect::new(
            Length::from_mpt(at[0] - parent.at[0]),
            Length::from_mpt(at[1] - parent.at[1]),
            Length::from_mpt(width),
            Length::from_mpt(height),
        );
        let id = self.tree.add_area(area);
        if let Some(node) = self.tree.get_mut(id) {
            node.parent = Some(parent.area);
        }
        match parent.last_child.replace(id) {
            Some(last) => {
                if let Some(last) = self.tree.get_mut(last) {
                    last.next_sibling = Some(id);
                }
            }
            None => {
                if let Some(parent) = self.tree.get_mut(parent.area) {
                    parent.first_child = Some(id);
                }
            }
        }
        Open {
            area: id,
            last_child: None,
            at,
            shift: parent.shift,
            end: 0,
        }
    }

    /// Adds glyphs, whose places count from the left edge of the area.
    fn add_text(&mut self, parent: &mut Open, node: &PageNode, run: &TextRun) {
        let Some(first) = run.line.runs.first() else {
            return;
        };
        // The renderers put the middle of the font box into that of the area. They take
        // the first font of the style, even if it has none of the characters.
        let font = self.services.fonts.fonts().set().metrics(first.primary);
        let units = Mpt::from(font.units_per_em.max(1));
        let at_size = |height: i32| divided(Mpt::from(height) * first.size.to_mpt(), units);
        let (above, below) = (at_size(font.ascent), -at_size(font.descent));
        let rect = [
            node.rect[0],
            points(Mpt::from(run.baseline) - above),
            points(run.line.width().to_mpt()),
            points(above + below),
        ];
        let all = traits(&run.style);
        // Only what a text needs. Spacing and alignment are in the places of the glyphs.
        let traits = TraitSet {
            color: all.color,
            font_family: all.font_family,
            font_size: Some(first.size),
            font_weight: all.font_weight,
            font_style: all.font_style,
            font_stretch: all.font_stretch,
            font_variant: all.font_variant,
            text_decoration: all.text_decoration,
            xml_lang: all.xml_lang,
            ..TraitSet::default()
        };
        let mut area = new(AreaType::Text).with_traits(traits);
        let line = TextLine::with_objects(Arc::clone(&run.line));
        area.content = Some(AreaContent::Line(line));
        self.add_area(parent, rect, area);
    }

    fn image(&self, image: ImageId) -> Result<Area> {
        let bytes = self.services.images.source(image);
        let bytes = bytes.ok_or_else(|| {
            FopError::Image("a page has an image that is not in the store of the job".into())
        })?;
        let mut area = new(AreaType::Viewport);
        area.content = Some(AreaContent::ImageData(bytes.to_vec()));
        Ok(area)
    }

    /// What is left of a transform. Reports if that is not all of it.
    fn translation(&self, node: &PageNode, matrix: &[f32; 6]) -> Result<[Mpt; 2]> {
        let &[a, b, c, d, e, f] = matrix;
        if [a, b, c, d] != [1.0, 0.0, 0.0, 1.0] {
            let message = "content that is turned or scaled cannot be painted yet; it stands \
                           upright in its place";
            let mut event = Event::new(TRANSFORM_LOST, Severity::Warning, message);
            if let Some(node) = node.node.and_then(|node| self.fo.get(node)) {
                event = event.at(node.location);
            }
            self.services.ctx.report(event)?;
            // The origin of turned content is another corner.
            return Ok([node.rect[0], node.rect[1]].map(Mpt::from));
        }
        Ok([e, f].map(|distance| distance.round() as Mpt))
    }

    /// Reports the image of a background once for each object.
    fn report_background(&mut self, id: Option<NodeId>, box_of: &Decoration) -> Result<()> {
        let image = &box_of.style.background.image;
        if *image == BackgroundImage::None || !self.reported.insert(id) {
            return Ok(());
        }
        let message = "background-image is not in the area tree and is left out";
        let mut event = Event::new(BACKGROUND_LOST, Severity::Warning, message);
        if let Some(node) = id.and_then(|id| self.fo.get(id)) {
            event = event.at(node.location);
        }
        Ok(self.services.ctx.report(event)?)
    }

    /// The text output puts the regions into the order of these types.
    fn region(&self, node: Option<NodeId>) -> AreaType {
        match node.and_then(|node| self.fo.get(node)).map(|n| &n.data) {
            Some(FoNodeData::RegionBody { .. }) => AreaType::Region,
            Some(FoNodeData::RegionBefore { .. }) => AreaType::Header,
            Some(FoNodeData::RegionAfter { .. }) => AreaType::Footer,
            Some(FoNodeData::RegionStart { .. }) => AreaType::SidebarStart,
            Some(FoNodeData::RegionEnd { .. }) => AreaType::SidebarEnd,
            _ => AreaType::Viewport,
        }
    }
}

impl PageSink for AreaTreeSink<'_> {
    fn page(&mut self, page: PageArea) -> Result<()> {
        let (width, height) = page.size;
        let mut area = new(AreaType::Page);
        area.geometry.width = Length::from_millipoints(width);
        area.geometry.height = Length::from_millipoints(height);
        let mut open = Open {
            area: self.tree.add_area(area),
            last_child: None,
            at: [0; 2],
            shift: [0; 2],
            end: 0,
        };
        // An id leads to the corner of an area, so each gets one without a size.
        for (id, point) in &page.ids {
            let (x, y) = point.at;
            let mark = self.add_area(&mut open, [x, y, 0, 0], new(AreaType::Block));
            // The first area of an object counts.
            self.tree
                .id_areas
                .entry(id.to_string())
                .or_insert(mark.area);
        }
        self.add_nodes(page.index, open, &page.nodes)
    }

    fn late(&mut self, page: u32, place: u32, nodes: Vec<PageNode>) -> Result<()> {
        let open = self.late.remove(&(page, place)).ok_or_else(|| {
            broken(format!(
                "content for place {place} on the page with the index {page}, which waits for none"
            ))
        })?;
        self.add_nodes(page, open, &nodes)
    }
}

/// A mistake of the layout, not of the document
fn broken(message: String) -> FopError {
    FopError::Layout(message)
}

/// An area whose geometry is set when it is added
fn new(area_type: AreaType) -> Area {
    let zero = Length::ZERO;
    Area::new(area_type, Rect::new(zero, zero, zero, zero))
}

/// Rounds half away from zero.
fn divided(product: Mpt, by: Mpt) -> Mpt {
    (product + by / 2 * product.signum()) / by
}

fn points(length: Mpt) -> i32 {
    Length::from_mpt(length).millipoints()
}

/// Makes the values for the top, right, bottom and left those of the mirror image.
fn turn<T>(sides: &mut Option<[T; 4]>) {
    if let Some(sides) = sides {
        sides.swap(1, 3);
    }
}

/// The traits of a box. Its content does not inherit them. `is_turned` tells whether its
/// left side is the right one of its style.
fn decorated(decoration: &Decoration, is_turned: bool) -> TraitSet {
    let mut all = traits(&decoration.style);
    if is_turned {
        turn(&mut all.border_width);
        turn(&mut all.border_color);
        turn(&mut all.border_style);
        if let Some(radii) = &mut all.border_radius {
            radii.swap(0, 1);
            radii.swap(2, 3);
        }
    }
    let [top, right, bottom, left] = decoration.open;
    let mut traits = TraitSet {
        background_color: all.background_color,
        border_width: all.border_width,
        border_color: all.border_color,
        border_style: all.border_style,
        border_radius: all.border_radius,
        opacity: all.opacity,
        role: all.role,
        xml_lang: all.xml_lang,
        ..TraitSet::default()
    };
    if let Some(widths) = &mut traits.border_width {
        for (width, _) in widths.iter_mut().zip(decoration.open).filter(|(_, o)| *o) {
            *width = Length::ZERO;
        }
    }
    if let Some(radii) = &mut traits.border_radius {
        // Top left, top right, bottom right, bottom left
        let corners = [top || left, top || right, bottom || right, bottom || left];
        for (radius, _) in radii.iter_mut().zip(corners).filter(|(_, o)| *o) {
            *radius = Length::ZERO;
        }
    }
    traits
}

/// The value of the trait, from which the renderers tell an id from a URI
fn destination(target: &LinkTarget) -> String {
    match target {
        LinkTarget::Id(id) => id.to_string(),
        LinkTarget::Uri(uri) => {
            let like_an_id = |c: char| c.is_alphanumeric() || "_-.\u{B7}".contains(c);
            if uri.chars().all(like_an_id) {
                format!("url(\"{uri}\")")
            } else {
                uri.to_string()
            }
        }
    }
}

/// The area for the rule of a leader; `None` if nothing is visible
fn rule(leader: &LeaderRun, thickness: i32) -> Option<Area> {
    let color = leader.style.text.color;
    let style = leader.style.leader.rule_style;
    match style {
        RuleStyle::None => None,
        // Fills are exact in every output.
        RuleStyle::Solid => Some(new(AreaType::Block).with_traits(TraitSet {
            background_color: Some(color),
            ..TraitSet::default()
        })),
        _ => Some(new(AreaType::Inline).with_traits(TraitSet {
            color: Some(color),
            is_leader: Some("rule".into()),
            rule_thickness: Some(Length::from_millipoints(thickness)),
            rule_style: Some(style.as_str().into()),
            ..TraitSet::default()
        })),
    }
}
