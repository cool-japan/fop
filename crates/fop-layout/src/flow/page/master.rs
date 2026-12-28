//! Page masters: which one a page has, and its regions
//!
//! Which `fo:simple-page-master` a page has is a function of its number and of what is on
//! it, so that the breaker can ask about pages that may never exist.

use crate::area::page::{open, Decoration, PageNode, PageNodeKind};
use crate::flow::axes::{Axes, LogicalPoint, LogicalRect, LogicalSize, PhysicalRect};
use crate::flow::inline::place::Reference;
use crate::flow::page::columns::Columns;
use crate::flow::Mpt;
use fop_context::EventId;
use fop_core::style::{
    AutoLength, BackgroundImage, DisplayAlign, LengthPercent, Overflow, PageSize, WritingMode,
};
use fop_core::tree::{BlankOrNotBlank, OddOrEven, PagePosition};
use fop_core::{ComputedStyle, FoNode, FoNodeData, FoTree, NodeId};
use fop_types::{DiagnosticCode, Length};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// All page masters of a sequence are used up, or none of the alternatives fits a page.
pub const NO_MASTER_LEFT: EventId = EventId::new("layout.no-page-master-left");
/// A page sequence master refers to a page master that does not exist.
pub const UNKNOWN_MASTER: EventId = EventId::new("layout.unknown-page-master");
/// Two page masters or page sequence masters have the same name.
pub const REPEATED_MASTER: EventId = EventId::new("layout.repeated-page-master");
/// The `flow-name` of an `fo:flow` is not the `region-name` of the region body.
pub const UNKNOWN_FLOW_NAME: EventId = EventId::new("layout.unknown-flow-name");

/// All page masters of a document
#[derive(Debug)]
pub struct PageMasters<'d> {
    tree: &'d FoTree,
    /// Every `fo:simple-page-master`
    simple: HashMap<&'d str, NodeId>,
    /// What every `fo:page-sequence-master` consists of
    sequences: HashMap<&'d str, Vec<Run<'d>>>,
    repeated: Vec<(NodeId, &'d str)>,
}

/// A sub-sequence specifier of an `fo:page-sequence-master` (6.4.8)
#[derive(Clone, Debug)]
struct Run<'d> {
    /// Of these the first one counts whose conditions a page meets.
    choices: Vec<Choice<'d>>,
    /// `maximum-repeats`; `None` is `no-limit`
    most: Option<u32>,
}

/// A page master with the conditions for its use (6.4.12)
#[derive(Clone, Copy, Debug)]
struct Choice<'d> {
    master: &'d str,
    position: PagePosition,
    side: OddOrEven,
    blank: BlankOrNotBlank,
}

impl<'d> Choice<'d> {
    fn always(master: &'d str) -> Self {
        Self {
            master,
            position: PagePosition::Any,
            side: OddOrEven::Any,
            blank: BlankOrNotBlank::Any,
        }
    }

    fn fits(&self, page: PageFacts) -> bool {
        let position = match self.position {
            PagePosition::Any => true,
            PagePosition::First => page.first,
            PagePosition::Last => page.last,
            PagePosition::Only => page.first && page.last,
            PagePosition::Rest => !page.first && !page.last,
        };
        let is_odd = !page.number.is_multiple_of(2);
        let side = match self.side {
            OddOrEven::Any => true,
            OddOrEven::Odd => is_odd,
            OddOrEven::Even => !is_odd,
        };
        let blank = match self.blank {
            BlankOrNotBlank::Any => true,
            BlankOrNotBlank::Blank => page.blank,
            BlankOrNotBlank::NotBlank => !page.blank,
        };
        position && side && blank
    }
}

/// What the choice of a page master depends on
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageFacts {
    /// The page, counted from 0 in its page sequence
    pub index: u32,
    /// The folio-number, whose parity counts (7.27.12)
    pub number: u64,
    /// The first page of the sequence
    pub first: bool,
    /// The last page of the sequence
    pub last: bool,
    /// Nothing of the flow is on it.
    pub blank: bool,
}

impl<'d> PageMasters<'d> {
    /// Finds the page masters of a document. Of several with the same name the first one
    /// counts.
    #[must_use]
    pub fn compile(tree: &'d FoTree) -> Self {
        let mut masters = Self {
            tree,
            simple: HashMap::new(),
            sequences: HashMap::new(),
            repeated: Vec::new(),
        };
        let mut names = HashSet::new();
        for (id, node) in tree.iter() {
            let (FoNodeData::SimplePageMaster { master_name }
            | FoNodeData::PageSequenceMaster { master_name }) = &node.data
            else {
                continue;
            };
            let name = master_name.as_str();
            if !names.insert(name) {
                masters.repeated.push((id, name));
            } else if matches!(node.data, FoNodeData::SimplePageMaster { .. }) {
                masters.simple.insert(name, id);
            } else {
                masters.sequences.insert(name, runs(tree, id));
            }
        }
        masters
    }

    /// The masters that are not used because another one before them has their name
    /// (7.27.8), with this name
    #[must_use]
    pub fn repeated(&self) -> &[(NodeId, &'d str)] {
        &self.repeated
    }

    /// The page masters for a page sequence. `flow` is the `flow-name` of its flow.
    #[must_use]
    pub fn select(
        &self,
        sequence: &ComputedStyle,
        reference: &'d str,
        flow: Option<&str>,
    ) -> Choices<'d> {
        let simple = [Run {
            choices: vec![Choice::always(reference)],
            most: None,
        }];
        let given = if self.simple.contains_key(reference) {
            &simple[..]
        } else {
            self.sequences.get(reference).map_or(&[][..], Vec::as_slice)
        };
        let mut found = Choices {
            runs: Vec::new(),
            count: Some(0),
            default: Arc::new(PageMaster::fallback()),
            missing: Vec::new(),
            problems: Vec::new(),
        };
        let mut made: HashMap<&str, Arc<PageMaster>> = HashMap::new();
        for run in given {
            let mut choices = Vec::new();
            for choice in &run.choices {
                let Some(&id) = self.simple.get(choice.master) else {
                    found.missing.push(choice.master);
                    continue;
                };
                let master = made.entry(choice.master).or_insert_with(|| {
                    let new = PageMaster::new(self.tree, id, sequence, flow, &mut found.problems);
                    Arc::new(new)
                });
                choices.push((*choice, Arc::clone(master)));
            }
            // What comes after a run without a limit is never used.
            let Some(start) = found.count.filter(|_| !choices.is_empty()) else {
                continue;
            };
            if run.most != Some(0) {
                found.runs.push((start, choices));
                found.count = run.most.map(|most| start.saturating_add(most));
            }
        }
        found.missing.sort_unstable();
        found.missing.dedup();
        if let Some(flow) = flow {
            found.check_flow_name(flow);
        }
        found
    }
}

/// What an `fo:page-sequence-master` consists of
fn runs(tree: &FoTree, id: NodeId) -> Vec<Run<'_>> {
    let data = |id: NodeId| tree.get(id).map(|node| &node.data);
    // A negative number is taken as none.
    let count = |most: Option<i32>| most.map(|most| u32::try_from(most).unwrap_or(0));
    let alternative = |id: NodeId| match data(id)? {
        FoNodeData::ConditionalPageMasterReference {
            master_reference,
            page_position,
            odd_or_even,
            blank_or_not_blank,
        } => Some(Choice {
            master: master_reference,
            position: *page_position,
            side: *odd_or_even,
            blank: *blank_or_not_blank,
        }),
        _ => None,
    };
    let runs = tree.children(id).filter_map(|id| match data(id)? {
        FoNodeData::SinglePageMasterReference { master_reference } => Some(Run {
            choices: vec![Choice::always(master_reference)],
            most: Some(1),
        }),
        FoNodeData::RepeatablePageMasterReference {
            master_reference,
            maximum_repeats,
        } => Some(Run {
            choices: vec![Choice::always(master_reference)],
            most: count(*maximum_repeats),
        }),
        FoNodeData::RepeatablePageMasterAlternatives { maximum_repeats } => Some(Run {
            choices: tree.children(id).filter_map(alternative).collect(),
            most: count(*maximum_repeats),
        }),
        _ => None,
    });
    runs.collect()
}

/// Something in a page master that is not as the document wants it
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// The object
    pub node: NodeId,
    /// What it is about
    pub id: EventId,
    /// The parameter of the event
    pub param: (&'static str, String),
    /// Description for people
    pub message: String,
}

/// A page master with the conditions for its use
type Alternative<'d> = (Choice<'d>, Arc<PageMaster>);

/// The page masters of one page sequence
#[derive(Debug)]
pub struct Choices<'d> {
    /// The sub-sequences with their first pages
    runs: Vec<(u32, Vec<Alternative<'d>>)>,
    /// How many pages there are masters for, if there is a limit
    count: Option<u32>,
    /// Without any page master
    default: Arc<PageMaster>,
    missing: Vec<&'d str>,
    problems: Vec<Problem>,
}

impl<'d> Choices<'d> {
    /// Whether there is no page master with the name at all
    #[must_use]
    pub fn is_unknown(&self) -> bool {
        self.runs.is_empty()
    }

    /// The names of page masters that the `fo:page-sequence-master` refers to, but that
    /// do not exist. The references to them are left out.
    #[must_use]
    pub fn missing(&self) -> &[&'d str] {
        &self.missing
    }

    /// Every page master for pages with text should have a region body for the flow. Those
    /// for blank pages often have another one.
    fn check_flow_name(&mut self, flow: &str) {
        let choices = self.runs.iter().flat_map(|(_, choices)| choices);
        let mut seen = Vec::new();
        for (choice, master) in choices {
            let body = master.body();
            let Some(node) = body.node.filter(|node| !seen.contains(node)) else {
                continue;
            };
            if choice.blank == BlankOrNotBlank::Blank || &*body.name == flow {
                continue;
            }
            seen.push(node);
            self.problems.push(Problem {
                node,
                id: UNKNOWN_FLOW_NAME,
                param: ("flow", flow.to_owned()),
                message: format!(
                    "page master \"{}\" has no fo:region-body with the name \"{flow}\"; \
                     the flow is laid out in \"{}\"",
                    master.name(),
                    body.name
                ),
            });
        }
    }

    /// Whether a page master has an outer region with this name
    #[must_use]
    pub fn has_side(&self, name: &str) -> bool {
        let mut masters = self.runs.iter().flat_map(|(_, choices)| choices);
        masters.any(|(_, master)| {
            let mut sides = master.plan.sides.iter();
            sides.any(|side| &*side.region.name == name)
        })
    }

    /// What is wrong in the page masters or not taken into account
    #[must_use]
    pub fn problems(&self) -> &[Problem] {
        &self.problems
    }

    /// The master of a page, and whether it is meant for the page. If none is, the last
    /// one of its sub-sequence is used.
    #[must_use]
    pub fn master(&self, page: PageFacts) -> (&Arc<PageMaster>, bool) {
        // There can be as many as there are pages.
        let after = self.runs.partition_point(|(start, _)| *start <= page.index);
        let run = after.checked_sub(1).and_then(|run| self.runs.get(run));
        let Some((_, choices)) = run else {
            return (&self.default, true);
        };
        let found = choices.iter().find(|(choice, _)| choice.fits(page));
        let is_meant = found.is_some() && self.count.is_none_or(|count| page.index < count);
        let found = found.or(choices.last());
        (found.map_or(&self.default, |(_, master)| master), is_meant)
    }

    /// Whether pages for text can have more than one column
    #[must_use]
    pub fn has_columns(&self) -> bool {
        let mut masters = self.runs.iter().flat_map(|(_, choices)| choices);
        masters.any(|(_, master)| master.columns().count > 1)
    }

    /// The first page from which on the choice depends only on the parity of the number
    /// and on whether the page is the last one
    pub(super) fn settled(&self) -> u32 {
        let Some((start, choices)) = self.runs.last() else {
            return 0;
        };
        let any = PagePosition::Any;
        let has_conditions = choices.iter().any(|(choice, _)| choice.position != any);
        // The first page can be different.
        (*start).max(u32::from(has_conditions))
    }
}

/// Which region of a page it is
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RegionKind {
    /// `fo:region-body`
    Body,
    /// `fo:region-before`
    Before,
    /// `fo:region-after`
    After,
    /// `fo:region-start`
    Start,
    /// `fo:region-end`
    End,
}

/// A region on a page (6.4.14 to 6.4.18)
#[derive(Clone, Debug)]
pub struct Region {
    /// Which one it is
    pub kind: RegionKind,
    /// The formatting object; `None` if the page has no master
    pub node: Option<NodeId>,
    /// `region-name`
    pub name: Arc<str>,
    /// Its style
    pub style: Arc<ComputedStyle>,
    /// `x`, `y`, width and height on the page
    pub rect: [Mpt; 4],
    /// The directions of its content. The turns count from the page.
    pub axes: Axes,
}

impl Region {
    /// The size of the area for the content
    #[must_use]
    pub fn size(&self) -> LogicalSize {
        let [_, _, width, height] = self.rect;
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

    /// The area for the content, whose lines begin `down` below its before-edge. If the
    /// region is turned, the coordinates are those inside of the viewport that
    /// [`Region::begin`] opens.
    #[must_use]
    pub fn reference(&self, down: Mpt, bound_at_end: bool) -> Reference {
        let [x, y] = if self.axes.turns == 0 {
            [self.rect[0], self.rect[1]]
        } else {
            [0; 2]
        };
        Reference {
            origin: [x, y + down],
            size: self.size(),
            axes: self.axes,
            bound_at_end,
            above: down,
        }
    }

    /// Where content of a height begins, below the before-edge (7.14.4). Content that is
    /// too high begins at the edge.
    #[must_use]
    pub fn display_align(&self, height: Mpt) -> Mpt {
        let rest = (self.size().b - height).max(0);
        match self.style.stacking.display_align {
            DisplayAlign::Auto | DisplayAlign::Before => 0,
            DisplayAlign::Center => rest / 2,
            DisplayAlign::After => rest,
        }
    }

    /// Adds the background of the region.
    pub fn add_background(&self, nodes: &mut Vec<PageNode>) {
        let background = &self.style.background;
        if background.color.a == 0 && background.image == BackgroundImage::None {
            return;
        }
        let decoration = Decoration {
            style: Arc::clone(&self.style),
            // 6.4.14: a region has no border.
            open: [true; 4],
        };
        let kind = PageNodeKind::Block(decoration);
        open(nodes, PageNode::new(self.node, self.points(), kind));
    }

    /// Opens the viewport if the content is turned or clipped. The caller
    /// [closes](crate::area::page::close) it after the content.
    pub fn begin(&self, nodes: &mut Vec<PageNode>) -> Option<usize> {
        let clip = clips(&self.style);
        let transform = self.transform();
        (clip || transform.is_some()).then(|| {
            let kind = PageNodeKind::Viewport { transform, clip };
            open(nodes, PageNode::new(self.node, self.points(), kind))
        })
    }

    /// From the coordinates of the turned content to those of the page
    #[must_use]
    pub fn transform(&self) -> Option<[f32; 6]> {
        turn_matrix(self.rect, self.axes.turns)
    }

    fn points(&self) -> [i32; 4] {
        self.rect.map(|at| Length::from_mpt(at).millipoints())
    }
}

/// From the coordinates of content that is turned in a rectangle to those around it
pub(in crate::flow) fn turn_matrix(rect: [Mpt; 4], turns: u8) -> Option<[f32; 6]> {
    let [x, y, width, height] = rect;
    let (matrix, corner) = match turns {
        0 => return None,
        1 => ([0.0, -1.0, 1.0, 0.0], [x, y + height]),
        2 => ([-1.0, 0.0, 0.0, -1.0], [x + width, y + height]),
        _ => ([0.0, 1.0, -1.0, 0.0], [x + width, y]),
    };
    let ([a, b, c, d], [e, f]) = (matrix, corner.map(|at| at as f32));
    Some([a, b, c, d, e, f])
}

/// A page with its regions
#[derive(Clone, Debug)]
pub struct PageGeometry {
    /// Width and height
    pub size: (i32, i32),
    /// The region for the flow
    pub body: Region,
    /// The other regions, in the order in which they are painted: before, after, start
    /// and end. The body comes after them.
    pub sides: Vec<Region>,
}

/// One of the four outer regions, as the page master has it
#[derive(Clone, Debug)]
struct Side {
    region: Region,
    extent: LengthPercent,
    precedence: bool,
}

/// An `fo:simple-page-master` in a page sequence
#[derive(Clone, Debug)]
pub struct PageMaster {
    /// The page, for a master with a fixed height
    fixed: PageGeometry,
    /// What it is made from
    plan: Plan,
}

/// The measures of a page master
#[derive(Clone, Debug)]
struct Plan {
    /// `master-name`
    name: String,
    width: Mpt,
    /// `None` is `indefinite`: as high as the content
    height: Option<Mpt>,
    /// The directions of the page-reference-area
    axes: Axes,
    /// The margins of the page and of the region body: left, top, right and bottom
    margins: [[Mpt; 4]; 2],
    /// The regions, without their rectangles
    body: Region,
    sides: Vec<Side>,
}

/// The number of columns that a region body asks for
fn asked(body: &Region) -> u32 {
    body.style.page.column_count.max(1)
}

/// The size of A4 paper, for pages without a size
fn paper() -> [Mpt; 2] {
    [210.0, 297.0].map(|side| Length::from_mm(side).to_mpt())
}

/// A page is not higher than this, which leaves room for calculations with `i32`.
const HIGHEST: Mpt = i32::MAX as Mpt / 2;

impl PageMaster {
    /// A4 with a margin of an inch, for sequences without a simple page master
    fn fallback() -> Self {
        let [width, height] = paper();
        Plan {
            name: String::new(),
            width,
            height: Some(height),
            axes: Axes::default(),
            margins: [[Length::from_inch(1.0).to_mpt(); 4], [0; 4]],
            body: region(RegionKind::Body, None, "xsl-region-body"),
            sides: Vec::new(),
        }
        .into()
    }

    /// The master `id` for pages of a sequence with the style `sequence`.
    ///
    /// The writing mode and orientation are those of the `fo:page-sequence` (6.4.5). If it
    /// has the initial ones, those that the page master and its regions have count, as in
    /// XSL 1.0.
    fn new(
        tree: &FoTree,
        id: NodeId,
        sequence: &ComputedStyle,
        flow: Option<&str>,
        problems: &mut Vec<Problem>,
    ) -> Self {
        let mut check = Check {
            tree,
            sequence,
            problems,
        };
        let Some((master, name)) = tree.get(id).and_then(|node| match &node.data {
            FoNodeData::SimplePageMaster { master_name } => Some((node, master_name)),
            _ => None,
        }) else {
            return Self::fallback();
        };
        let mode = check.mode(id, &master.style);
        let page_turns = turns(master.style.dimensions.reference_orientation);
        let mut bodies = Vec::new();
        let mut sides = Vec::new();
        for (id, node) in tree.children(id).filter_map(|c| Some((c, tree.get(c)?))) {
            let (kind, region_name) = match &node.data {
                FoNodeData::RegionBody { region_name } => (RegionKind::Body, region_name),
                FoNodeData::RegionBefore { region_name } => (RegionKind::Before, region_name),
                FoNodeData::RegionAfter { region_name } => (RegionKind::After, region_name),
                FoNodeData::RegionStart { region_name } => (RegionKind::Start, region_name),
                FoNodeData::RegionEnd { region_name } => (RegionKind::End, region_name),
                _ => continue,
            };
            let mut region = region(kind, Some((id, node)), region_name);
            region.axes = Axes {
                mode: check.mode(id, &node.style),
                turns: (page_turns + check.turns(&node.style)) % 4,
            };
            check.region(id, kind, &node.style);
            if kind == RegionKind::Body {
                bodies.push(region);
            } else {
                sides.push(Side {
                    region,
                    extent: node.style.page.extent,
                    precedence: node.style.page.precedence,
                });
            }
        }
        sides.sort_by_key(|side| side.region.kind as u8);
        let chosen = bodies.iter().position(|body| Some(&*body.name) == flow);
        let body = if bodies.is_empty() {
            // The content model asks for one; the parser reports this.
            region(RegionKind::Body, None, "xsl-region-body")
        } else {
            let chosen = bodies.swap_remove(chosen.unwrap_or(0));
            check.bodies(&chosen, &bodies, name);
            chosen
        };
        let margins = |node: Option<NodeId>, width| {
            let style = node.and_then(|node| tree.get(node)).map(|node| &node.style);
            style.map_or([0; 4], |style| margins(style, width))
        };
        let [paper_width, paper_height] = paper();
        let size = [&master.style.page.width, &master.style.page.height].map(|size| match size {
            PageSize::Length(length) => Some(length.to_mpt()),
            _ => None,
        });
        let width = size[0].unwrap_or(paper_width);
        let page_margins = margins(Some(id), width);
        let mut plan = Plan {
            name: name.clone(),
            width,
            height: Some(size[1].unwrap_or(paper_height)),
            axes: Axes {
                mode,
                turns: page_turns,
            },
            margins: [page_margins, [0; 4]],
            body,
            sides,
        };
        // Percentages refer to the width of the page-reference-area.
        let [left, top, right, bottom] = page_margins;
        let inner = if page_turns.is_multiple_of(2) {
            width - left - right
        } else {
            size[1].unwrap_or(paper_height) - top - bottom
        };
        plan.margins[1] = margins(plan.body.node, inner);
        let page = &master.style.page;
        // 7.27.13: of two indefinite dimensions, only that in the
        // block-progression-direction of the page-reference-area stays so.
        let along = usize::from(page_turns.is_multiple_of(2));
        let is_indefinite = [page.width, page.height].map(|size| size == PageSize::Indefinite);
        let is_open = along == 1 && plan.body.axes.turns.is_multiple_of(2);
        if is_indefinite[1] && is_open {
            plan.height = None;
        }
        for (side, property) in ["page-width", "page-height"].into_iter().enumerate() {
            let is_auto = side != along && is_indefinite[along];
            if is_indefinite[side] && !is_auto && !(side == 1 && is_open) {
                check.unsupported(id, property, "\"indefinite\"");
            }
        }
        let made = Self::from(plan);
        let body = made.body();
        if let Some(id) = body
            .node
            .filter(|_| u32::from(made.columns().count) != asked(body))
        {
            let scrolls = body.style.dimensions.overflow == Overflow::Scroll;
            check.columns(id, asked(body), scrolls);
        }
        made
    }

    /// The columns of the region body. If there is no room for them, or the region is to be
    /// scrolled (6.4.14), there is one.
    #[must_use]
    pub fn columns(&self) -> Columns {
        let body = self.body();
        let span = body.size().i;
        let gap = body.style.page.column_gap;
        let gap = gap.resolve(Length::from_mpt(span)).to_mpt().max(0);
        let scrolls = body.style.dimensions.overflow == Overflow::Scroll;
        let columns = Columns::new(span, asked(body), gap).filter(|_| !scrolls);
        columns.unwrap_or(Columns::one(span))
    }

    /// `master-name`
    #[must_use]
    pub fn name(&self) -> &str {
        &self.plan.name
    }

    /// The page for content of a height, which matters only if the height of the page
    /// is `indefinite`
    #[must_use]
    pub fn geometry(&self, content: Mpt) -> Cow<'_, PageGeometry> {
        if self.plan.height.is_some() {
            return Cow::Borrowed(&self.fixed);
        }
        let height = content + self.plan.around();
        // Nothing at all does not make a page.
        let height = if height > 0 { height } else { paper()[1] };
        Cow::Owned(self.plan.geometry(height))
    }

    /// The size of the room for the flow
    #[must_use]
    pub fn room(&self) -> LogicalSize {
        let size = self.fixed.body.size();
        match self.plan.height {
            Some(_) => size,
            None => LogicalSize {
                b: HIGHEST - self.plan.around(),
                ..size
            },
        }
    }

    /// Whether its pages are not as high as their content
    #[must_use]
    pub fn has_fixed_height(&self) -> bool {
        self.plan.height.is_some()
    }

    /// The region for the flow, which has its true place only on pages of a fixed height
    #[must_use]
    pub fn body(&self) -> &Region {
        &self.fixed.body
    }
}

impl From<Plan> for PageMaster {
    fn from(plan: Plan) -> Self {
        let height = plan.height.unwrap_or_else(|| paper()[1]);
        Self {
            fixed: plan.geometry(height),
            plan,
        }
    }
}

impl Plan {
    /// The height of a page without that of its body
    fn around(&self) -> Mpt {
        let [page, body] = self.margins;
        page[1] + page[3] + body[1] + body[3]
    }

    fn geometry(&self, height: Mpt) -> PageGeometry {
        let content = inside([0, 0, self.width, height], self.margins[0]);
        let turns = self.axes.turns;
        // The page-reference-area as it is when its top is at the top
        let local = |[_, _, width, height]: [Mpt; 4]| {
            let (width, height) = if turns.is_multiple_of(2) {
                (width, height)
            } else {
                (height, width)
            };
            [0, 0, width, height]
        };
        let whole = local(content);
        let on_page = |region: &Region, rect| Region {
            rect: turned(rect, content, turns),
            ..region.clone()
        };
        let area = LogicalSize {
            i: whole[2],
            b: whole[3],
        };
        // Percentages refer to the page-viewport-area, which is never turned.
        let extent = |kind| {
            let side = self.sides.iter().find(|side| side.region.kind == kind);
            side.map_or((0, false), |side| {
                let is_block = matches!(kind, RegionKind::Before | RegionKind::After);
                let base = Length::from_mpt(if is_block { height } else { self.width });
                let extent = side.extent.resolve(base).to_mpt().max(0);
                (extent, side.precedence)
            })
        };
        let (before, before_first) = extent(RegionKind::Before);
        let (after, after_first) = extent(RegionKind::After);
        let ((start, _), (end, _)) = (extent(RegionKind::Start), extent(RegionKind::End));
        // Who takes a corner takes it from the other one.
        let across = |is_first: bool| {
            if is_first {
                (0, area.i)
            } else {
                (start, area.i - start - end)
            }
        };
        let top = if before_first { before } else { 0 };
        let bottom = if after_first { after } else { 0 };
        let place = |kind| {
            let (at, size) = match kind {
                RegionKind::Body => ((0, 0), (area.i, area.b)),
                RegionKind::Before => {
                    let (at, size) = across(before_first);
                    ((at, 0), (size, before))
                }
                RegionKind::After => {
                    let (at, size) = across(after_first);
                    ((at, area.b - after), (size, after))
                }
                RegionKind::Start => ((0, top), (start, area.b - top - bottom)),
                RegionKind::End => ((area.i - end, top), (end, area.b - top - bottom)),
            };
            let rect = LogicalRect {
                at: LogicalPoint { i: at.0, b: at.1 },
                size: LogicalSize {
                    i: size.0.max(0),
                    b: size.1.max(0),
                },
            };
            let PhysicalRect {
                x,
                y,
                width,
                height,
            } = self.axes.physical(rect, area);
            [x, y, width, height]
        };
        let sides = self.sides.iter().map(|side| &side.region);
        PageGeometry {
            size: (
                Length::from_mpt(self.width).millipoints(),
                Length::from_mpt(height).millipoints(),
            ),
            body: on_page(&self.body, inside(whole, self.margins[1])),
            sides: sides
                .map(|region| on_page(region, place(region.kind)))
                .collect(),
        }
    }
}

/// A region whose place is not known yet
fn region(kind: RegionKind, node: Option<(NodeId, &FoNode)>, name: &str) -> Region {
    Region {
        kind,
        node: node.map(|(id, _)| id),
        name: name.into(),
        style: node.map_or_else(Arc::default, |(_, node)| Arc::clone(&node.style)),
        rect: [0; 4],
        axes: Axes::default(),
    }
}

/// Whether content is not painted outside of its region (7.21.2)
fn clips(style: &ComputedStyle) -> bool {
    matches!(
        style.dimensions.overflow,
        Overflow::Hidden | Overflow::ErrorIfOverflow
    )
}

/// The margins at the left, top, right and bottom of something inside of an area of this
/// width
fn margins(style: &ComputedStyle, width: Mpt) -> [Mpt; 4] {
    let margin = &style.margin;
    let sides = [margin.left, margin.top, margin.right, margin.bottom];
    sides.map(|side: AutoLength| {
        let side = side.given().unwrap_or_default();
        side.resolve(Length::from_mpt(width)).to_mpt()
    })
}

/// A rectangle without its margins
fn inside([x, y, width, height]: [Mpt; 4], [left, top, right, bottom]: [Mpt; 4]) -> [Mpt; 4] {
    let (width, height) = (width - left - right, height - top - bottom);
    [x + left, y + top, width, height]
}

/// Where a rectangle in a turned area is around it. `area` is the area as it is there.
fn turned([x, y, width, height]: [Mpt; 4], area: [Mpt; 4], turns: u8) -> [Mpt; 4] {
    let [left, top, across, down] = area;
    match turns {
        0 => [left + x, top + y, width, height],
        1 => [left + y, top + down - x - width, height, width],
        2 => [
            left + across - x - width,
            top + down - y - height,
            width,
            height,
        ],
        _ => [left + across - y - height, top + x, height, width],
    }
}

/// `reference-orientation` in quarter turns
fn turns(degrees: u16) -> u8 {
    (degrees / 90 % 4) as u8
}

/// Looks for what is wrong in a page master or not taken into account.
struct Check<'a> {
    tree: &'a FoTree,
    sequence: &'a ComputedStyle,
    problems: &'a mut Vec<Problem>,
}

impl Check<'_> {
    /// The writing mode of the page or of a region
    fn mode(&mut self, id: NodeId, style: &ComputedStyle) -> WritingMode {
        let given = self.sequence.language.writing_mode;
        let mode = if given == WritingMode::default() {
            style.language.writing_mode
        } else {
            given
        };
        if mode.is_horizontal() {
            mode
        } else {
            self.unsupported(id, "writing-mode", "a vertical one");
            WritingMode::default()
        }
    }

    /// The quarter turns of a region on the page-reference-area
    fn turns(&self, style: &ComputedStyle) -> u8 {
        let given = turns(self.sequence.dimensions.reference_orientation);
        if given == 0 {
            turns(style.dimensions.reference_orientation)
        } else {
            given
        }
    }

    fn region(&mut self, id: NodeId, kind: RegionKind, style: &ComputedStyle) {
        let (sides, padding) = (&style.border.sides, &style.border.padding);
        let borders = [sides.before, sides.after, sides.start, sides.end];
        let paddings = [padding.before, padding.after, padding.start, padding.end];
        for (property, lengths) in [
            ("border-width", borders.map(|side| side.width)),
            ("padding", paddings),
        ] {
            if lengths.iter().any(|l| l.length != LengthPercent::ZERO) {
                let name = self.element(id);
                self.problems.push(Problem {
                    node: id,
                    id: DiagnosticCode::InvalidPropertyValue.event_id(),
                    param: ("property", property.into()),
                    message: format!("{property} of fo:{name} has to be 0 and is taken as that"),
                });
            }
        }
        if style.dimensions.clip.is_some() && clips(style) {
            self.unsupported(id, "clip", "a rectangle");
        }
        if kind == RegionKind::Body {
            self.flow_sides(id, style);
        }
    }

    /// Reports columns that a region body cannot have.
    fn columns(&mut self, id: NodeId, count: u32, scrolls: bool) {
        let reason = if scrolls {
            "together with overflow=\"scroll\""
        } else {
            "because they would have no width"
        };
        self.problems.push(Problem {
            node: id,
            id: DiagnosticCode::InvalidPropertyValue.event_id(),
            param: ("property", "column-count".into()),
            message: format!(
                "fo:region-body cannot have {count} columns {reason}; it has one column"
            ),
        });
    }

    /// The objects in the flow know only the writing mode of the page sequence, which
    /// decides where `margin-left` and `text-align="left"` are for them.
    fn flow_sides(&mut self, id: NodeId, style: &ComputedStyle) {
        let initial = WritingMode::default();
        let [around, own] = [self.sequence, style].map(|style| style.language.writing_mode);
        if around == initial && own != initial && own.is_horizontal() {
            self.problems.push(Problem {
                node: id,
                id: DiagnosticCode::UnsupportedPropertyValue.event_id(),
                param: ("property", "writing-mode".into()),
                message: "the writing-mode of fo:region-body is not that of fo:page-sequence, \
                          which decides what left and right are in the flow"
                    .into(),
            });
        }
    }

    /// Only one region body is used.
    fn bodies(&mut self, chosen: &Region, others: &[Region], master: &str) {
        for id in others.iter().filter_map(|other| other.node) {
            self.problems.push(Problem {
                node: id,
                id: DiagnosticCode::UnsupportedElement.event_id(),
                param: ("element", "region-body".into()),
                message: format!(
                    "page master \"{master}\" has more than one fo:region-body; only \
                     \"{}\" is used",
                    chosen.name
                ),
            });
        }
    }

    fn unsupported(&mut self, id: NodeId, property: &'static str, value: &str) {
        let name = self.element(id);
        self.problems.push(Problem {
            node: id,
            id: DiagnosticCode::UnsupportedPropertyValue.event_id(),
            param: ("property", property.into()),
            message: format!("{property} of fo:{name} has no effect yet if it is {value}"),
        });
    }

    fn element(&self, id: NodeId) -> &str {
        let node = self.tree.get(id);
        node.map_or("", |node| node.data.element_name())
    }
}
