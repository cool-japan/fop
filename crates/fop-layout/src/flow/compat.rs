//! Finished pages as the area tree that the renderers read today
//!
//! Stage 6 of the plan gives the renderers the pages themselves and deletes this
//! module. Until then some things are lost or not exact:
//!
//! - An area can be moved, but not turned or scaled. A transform is replaced by its
//!   translation, with the event [`TRANSFORM_LOST`].
//! - Text goes over as strings, about one for each word, at the places of its glyphs.
//!   [`AreaContent::Line`] would keep the glyphs themselves, but the renderers do not
//!   use the glyphs of an area yet: they would lose the places in a justified line.
//!   The renderers choose the font again and put the letters of a word side by side,
//!   so kerning, ligatures, joined letters, accents that are characters of their own
//!   and glyphs above or below the baseline are not as layout has shaped them. A
//!   baseline is right if the first font of the style is one of the standard fonts,
//!   because a renderer takes the font box into account.
//! - Text from right to left is in the order in which it is painted, not in that of
//!   reading. PDF and PostScript show it as it should be; SVG viewers turn it round
//!   once more, and the text output has it backwards.

use super::Mpt;
use crate::area::page::{
    Decoration, LeaderRun, LinkTarget, PageArea, PageNode, PageNodeKind, PageSink, TextRun,
};
use crate::area::{Area, AreaContent, AreaId, AreaTree, AreaType, FontStyle, TraitSet};
use crate::layout::properties::{traits, OverflowBehavior};
use crate::Services;
use fop_context::{Event, EventId, Severity};
use fop_core::style::{Keyword, RuleStyle};
use fop_core::{FoNodeData, FoTree, NodeId};
use fop_fonts::{PlacedGlyph, RunKind};
use fop_resources::ImageId;
use fop_types::font_metrics::StandardFont;
use fop_types::{FopError, Length, Rect, Result};
use std::collections::HashMap;

/// Content is turned or scaled, which the renderers cannot paint yet.
pub const TRANSFORM_LOST: EventId = EventId::new("layout.transform-lost");

/// Collects the pages of a document in an [`AreaTree`]
pub struct AreaTreeSink<'a> {
    fo: &'a FoTree,
    services: Services<'a>,
    tree: AreaTree,
    /// The places whose content is still to come, by page and number
    late: HashMap<(u32, u32), Open>,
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
                    shift = self.translation(node.node, matrix)?;
                }
                let mut area = new(self.region(node.node));
                area.traits.overflow = clip.then_some(OverflowBehavior::Hidden);
                area
            }
            PageNodeKind::Block(decoration) => {
                new(AreaType::Block).with_traits(decorated(decoration))
            }
            PageNodeKind::InlineBox(decoration) => {
                new(AreaType::Inline).with_traits(decorated(decoration))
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

    fn add_text(&mut self, parent: &mut Open, node: &PageNode, run: &TextRun) {
        let all = traits(&run.style);
        let slanted = matches!(all.font_style, Some(FontStyle::Italic | FontStyle::Oblique));
        let face = StandardFont::resolve(all.font_family.as_deref(), all.font_weight, slanted);
        // Only what a text needs. What acts on whole lines has been done by layout.
        let base = TraitSet {
            color: all.color,
            font_family: all.font_family,
            font_weight: all.font_weight,
            font_style: all.font_style,
            font_stretch: all.font_stretch,
            text_decoration: all.text_decoration,
            xml_lang: all.xml_lang,
            ..TraitSet::default()
        };
        for piece in pieces(run) {
            let size = piece.size.to_mpt();
            let (ascent, descent) = (Mpt::from(face.ascender()), Mpt::from(face.descender()));
            // The renderers put the middle of the font box into that of the area.
            let height = thousandths((ascent - descent) * size);
            let above = thousandths(ascent * size);
            let rect = [
                piece.x + Mpt::from(node.rect[0]),
                Mpt::from(run.baseline) - above,
                piece.width,
                height,
            ];
            let mut area = new(AreaType::Text);
            area.content = Some(AreaContent::Text(piece.text));
            area.traits = TraitSet {
                font_size: Some(piece.size),
                letter_spacing: given(piece.letter_spacing),
                word_spacing: given(piece.word_spacing),
                ..base.clone()
            };
            let rect = rect.map(|side| Length::from_mpt(side).millipoints());
            self.add_area(parent, rect, area);
        }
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
    fn translation(&self, node: Option<NodeId>, matrix: &[f32; 6]) -> Result<[Mpt; 2]> {
        let &[a, b, c, d, e, f] = matrix;
        if [a, b, c, d] != [1.0, 0.0, 0.0, 1.0] {
            let message = "content that is turned or scaled cannot be painted yet; it stands \
                           upright in its place";
            let mut event = Event::new(TRANSFORM_LOST, Severity::Warning, message);
            if let Some(node) = node.and_then(|node| self.fo.get(node)) {
                event = event.at(node.location);
            }
            self.services.ctx.report(event)?;
        }
        Ok([e, f].map(|distance| distance.round() as Mpt))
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

fn given(spacing: Mpt) -> Option<Length> {
    (spacing != 0).then(|| Length::from_mpt(spacing))
}

/// Rounds half away from zero.
fn thousandths(product: Mpt) -> Mpt {
    (product + 500 * product.signum()) / 1000
}

/// The traits of a box. Its content does not inherit them.
fn decorated(decoration: &Decoration) -> TraitSet {
    let all = traits(&decoration.style);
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

/// Characters that a renderer can place with one letter-spacing and word-spacing: a
/// word with the spaces after it, or less
#[derive(Debug, PartialEq, Eq)]
struct Piece {
    text: String,
    /// From the left end of the line
    x: Mpt,
    width: Mpt,
    size: Length,
    letter_spacing: Mpt,
    /// The room at each space besides that of the font
    word_spacing: Mpt,
}

/// The spaces to which the renderers apply word-spacing
fn is_space(text: &str) -> bool {
    matches!(text, " " | "\u{A0}")
}

/// The bracket that shows `c` in text from right to left (UAX #9, L4). The renderers
/// do not know the direction.
fn mirrored(c: char) -> char {
    const PAIRS: [(char, char); 10] = [
        ('(', ')'),
        ('<', '>'),
        ('[', ']'),
        ('{', '}'),
        ('\u{AB}', '\u{BB}'),
        ('\u{2039}', '\u{203A}'),
        ('\u{2208}', '\u{220B}'),
        ('\u{2264}', '\u{2265}'),
        ('\u{2282}', '\u{2283}'),
        ('\u{2286}', '\u{2287}'),
    ];
    let pair = PAIRS.iter().find(|&&(a, b)| c == a || c == b);
    pair.map_or(c, |&(a, b)| if c == a { b } else { a })
}

fn pieces(text: &TextRun) -> Vec<Piece> {
    let mut pieces = Vec::new();
    let mut start: Mpt = 0;
    for (number, run) in text.line.runs.iter().enumerate() {
        let line = text.line.part(number..number + 1);
        if run.kind == RunKind::Text {
            let mut builder = PieceBuilder {
                pieces: &mut pieces,
                letter_spacing: run.letter_spacing.to_mpt(),
                right_to_left: run.level % 2 == 1,
                piece: None,
            };
            for glyph in line.positions() {
                builder.glyph(&glyph, start);
            }
            builder.finish(start + line.width().to_mpt());
        }
        start += line.width().to_mpt();
    }
    pieces
}

struct PieceBuilder<'a> {
    pieces: &'a mut Vec<Piece>,
    letter_spacing: Mpt,
    right_to_left: bool,
    piece: Option<Growing>,
}

struct Growing {
    piece: Piece,
    /// Where the next character is without more room
    end: Mpt,
    spaces: Mpt,
    /// The renderer may give the last character another width, so that the next one
    /// needs a place of its own.
    ends: bool,
}

impl PieceBuilder<'_> {
    fn glyph(&mut self, glyph: &PlacedGlyph<'_>, start: Mpt) {
        let advance = glyph.advance.to_mpt();
        if let (false, Some(growing)) = (glyph.first_of_cluster, &mut self.piece) {
            growing.end += advance;
            growing.ends = true;
            return;
        }
        let x = start + glyph.x.to_mpt();
        // A soft hyphen is visible only at the end of a line. The renderers never
        // paint it.
        let text = match glyph.cluster_text {
            "\u{AD}" if advance > 0 => "-",
            text => text,
        };
        let space = is_space(text);
        // A glyph without a width takes no room, whatever the letter-spacing is.
        let invisible = advance == 0 && !space;
        let fits = self.piece.as_ref().is_some_and(|growing| {
            // The room before a space becomes part of the word-spacing.
            let place = invisible || space || (x - growing.end).abs() <= 1;
            !growing.ends && !glyph.missing && place && (space || growing.spaces == 0)
        });
        if !fits {
            self.finish(x);
        }
        let growing = self.piece.get_or_insert_with(|| Growing {
            piece: Piece {
                text: String::new(),
                x,
                width: 0,
                size: glyph.size,
                letter_spacing: self.letter_spacing,
                word_spacing: 0,
            },
            end: x,
            spaces: 0,
            ends: false,
        });
        if self.right_to_left {
            growing.piece.text.extend(text.chars().map(mirrored));
        } else {
            growing.piece.text.push_str(text);
        }
        if !invisible {
            growing.end += advance + self.letter_spacing;
        }
        growing.spaces += Mpt::from(space);
        growing.ends = glyph.missing || text.chars().count() != 1;
    }

    /// Ends the piece; `next` is where something else begins.
    fn finish(&mut self, next: Mpt) {
        if let Some(growing) = self.piece.take() {
            let mut piece = growing.piece;
            if growing.spaces > 0 {
                piece.word_spacing = (next - growing.end) / growing.spaces;
            }
            piece.width = growing.end + growing.spaces * piece.word_spacing - piece.x;
            self.pieces.push(piece);
        }
    }
}
