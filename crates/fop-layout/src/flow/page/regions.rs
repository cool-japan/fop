//! Static content: what the regions around the body show on every page, and the bodies of
//! pages without text (6.4.20)

use super::breaker::{Chosen, Part, Place};
use super::inserts::{InsertKind, InsertRange, Inserts};
use super::master::{Choices, Problem, Region};
use crate::area::{append, close, PageNode};
use crate::events::{CONTENT_OVERFLOW, REPEATED_FLOW_NAME, UNKNOWN_FLOW_NAME};
use crate::flow::block::source::{report_lines, FlowSource, Surroundings};
use crate::flow::block::{BlockItem, BlockSource, Measure, Progress};
use crate::flow::build::{build_part, height, paint_fixed};
use crate::flow::check::Reports;
use crate::flow::element::List;
use crate::flow::inline::place::Reference;
use crate::flow::reference::{References, Retriever};
use crate::flow::tree::{FrameIds, Visit, Walk};
use crate::flow::{LayoutContext, Mpt};
use crate::Services;
use fop_context::{Event, Severity};
use fop_core::style::Overflow;
use fop_core::{FoNodeData, FoTree, NodeId, Result};
use fop_types::Length;
use std::collections::{HashMap, HashSet};

/// The static content for what stands above the footnotes
pub const FOOTNOTE_SEPARATOR: &str = "xsl-footnote-separator";
/// The static content for what stands below the before-floats
pub const FLOAT_SEPARATOR: &str = "xsl-before-float-separator";

/// For how many regions the areas of one static content are kept. Pages alternate between
/// few masters, but one with an indefinite height can have another region on every page.
const KEPT: usize = 8;

/// An `fo:static-content`
#[derive(Debug)]
struct Content<'d> {
    node: NodeId,
    /// Whether it depends on the page
    changes: bool,
    retrievers: Vec<Retriever<'d>>,
    /// The objects with an id
    ids: Vec<NodeId>,
    /// The areas of content that does not change, by region
    kept: Vec<Kept>,
    /// The boxes of such content between the text and footnotes or floats, by width
    lists: Vec<(Mpt, List<BlockItem>)>,
}

#[derive(Debug)]
struct Kept {
    node: Option<NodeId>,
    rect: [Mpt; 4],
    bound_at_end: bool,
    areas: Vec<PageNode>,
}

/// The `fo:static-content` of a page sequence that has any content, with its `flow-name`
fn static_contents(tree: &FoTree, sequence: NodeId) -> impl Iterator<Item = (NodeId, &str)> {
    tree.children(sequence).filter_map(|id| {
        let node = tree.get(id).filter(|node| node.has_children())?;
        match &node.data {
            FoNodeData::StaticContent { flow_name } => Some((id, flow_name.as_str())),
            _ => None,
        }
    })
}

/// The static content of a page sequence that no page can show, with the reason. `flow` is the
/// region that has the text.
#[must_use]
pub fn misplaced(
    tree: &FoTree,
    sequence: NodeId,
    flow: Option<&str>,
    masters: &Choices<'_>,
) -> Vec<Problem> {
    let mut used = HashSet::new();
    let mut problems = Vec::new();
    for (node, flow_name) in static_contents(tree, sequence) {
        let (id, message) = if used.contains(flow_name) {
            let message = format!(
                "there is more than one fo:static-content for \"{flow_name}\"; the first one is \
                 used"
            );
            (REPEATED_FLOW_NAME, message)
        } else if [FOOTNOTE_SEPARATOR, FLOAT_SEPARATOR].contains(&flow_name)
            || flow != Some(flow_name) && masters.has_region(flow_name)
        {
            used.insert(flow_name);
            continue;
        } else if flow == Some(flow_name) {
            let message = format!(
                "the region \"{flow_name}\" has the flow; the static content for it is left out"
            );
            (UNKNOWN_FLOW_NAME, message)
        } else {
            let message = format!(
                "no page master has a region with the name \"{flow_name}\"; the static content \
                 for it is left out"
            );
            (UNKNOWN_FLOW_NAME, message)
        };
        problems.push(Problem {
            node,
            id,
            param: ("flow", flow_name.to_owned()),
            message,
        });
    }
    problems
}

/// The static content of a page sequence, by the names of its regions
#[derive(Debug, Default)]
pub struct Statics<'d> {
    contents: HashMap<&'d str, Content<'d>>,
}

impl<'d> Statics<'d> {
    /// Looks for the static content of a page sequence with these page masters. Reports
    /// what no page can show. `flow` is the region that has the text.
    ///
    /// # Errors
    ///
    /// If one of the events stops the job
    pub fn new(
        tree: &'d FoTree,
        sequence: NodeId,
        flow: Option<&str>,
        masters: &Choices<'_>,
        services: Services<'_>,
    ) -> Result<Self> {
        let problems = misplaced(tree, sequence, flow, masters);
        let reports = Reports {
            tree,
            ctx: services.ctx,
        };
        reports.problems(&problems)?;
        let mut statics = Self::default();
        for (id, flow_name) in static_contents(tree, sequence) {
            if !problems.iter().any(|problem| problem.node == id) {
                let content = Content::new(tree, id, services)?;
                statics.contents.insert(flow_name, content);
            }
        }
        Ok(statics)
    }

    /// Adds the areas of the content for a region, if there is any.
    ///
    /// # Errors
    ///
    /// If the content cannot be laid out or the job has to stop
    pub fn add(
        &mut self,
        nodes: &mut Vec<PageNode>,
        region: &Region,
        bound_at_end: bool,
        ids: &mut FrameIds,
        references: &mut References<'d>,
        services: Services<'_>,
    ) -> Result<()> {
        let Some(content) = self.contents.get_mut(&*region.name) else {
            return Ok(());
        };
        let is_same = |kept: &&Kept| {
            (kept.node, kept.rect, kept.bound_at_end) == (region.node, region.rect, bound_at_end)
        };
        references.repeat(Some(region.transform()));
        if let Some(kept) = content.kept.iter().find(is_same) {
            references.end_again(&content.ids);
            append(nodes, kept.areas.iter().cloned());
        } else {
            let areas = content.areas(region, bound_at_end, ids, references, services)?;
            if !content.changes {
                if content.kept.len() == KEPT {
                    content.kept.remove(0);
                }
                content.kept.push(Kept {
                    node: region.node,
                    rect: region.rect,
                    bound_at_end,
                    areas: areas.clone(),
                });
            }
            append(nodes, areas);
        }
        references.repeat(None);
        Ok(())
    }

    /// The static content between the text and the footnotes, and that between the
    /// before-floats and the text
    #[must_use]
    pub fn separators(&self) -> [Option<NodeId>; 2] {
        [InsertKind::Footnote, InsertKind::BeforeFloat].map(|kind| {
            let content = self.contents.get(separator_name(kind));
            content.map(|content| content.node)
        })
    }

    /// Adds the areas of one of these. `reference` is where it begins, and `room` the height
    /// that the page has for it. `transform` is that of the region body.
    ///
    /// # Errors
    ///
    /// If the content cannot be laid out or the job has to stop
    pub fn add_separator(
        &mut self,
        nodes: &mut Vec<PageNode>,
        kind: InsertKind,
        (reference, room, transform): (&Reference, Mpt, Option<[f32; 6]>),
        ids: &mut FrameIds,
        references: &mut References<'d>,
        services: Services<'_>,
    ) -> Result<()> {
        let Some(content) = self.contents.get_mut(separator_name(kind)) else {
            return Ok(());
        };
        let tree = references.tree();
        let width = reference.size.i;
        let known = content.lists.iter().position(|(kept, _)| *kept == width);
        let place = if let Some(known) = known {
            known
        } else {
            // A list with a page number is good for this page only.
            if content.changes || content.lists.len() == KEPT {
                content.lists.clear();
            }
            let markers = references.retrieved(&content.retrievers);
            let mut cx = LayoutContext {
                tree,
                services,
                inserts: &mut Inserts::default(),
                ids,
                markers: &markers,
                numbers: references.numbers(),
            };
            let list = boxes(content.node, (width, None), references.sheet(), &mut cx)?;
            report_lines(&list, 0..list.len(), tree, services)?;
            content.lists.push((width, list));
            content.lists.len() - 1
        };
        let Some((_, list)) = content.lists.get(place) else {
            return Ok(());
        };
        let part = whole(list, Mpt::MAX);
        let over = height(list, &part) - room;
        if over > 0 {
            let name = separator_name(kind);
            let over = Length::from_mpt(over);
            let message = format!(
                "the static content of \"{name}\" is {over} higher with the page numbers and \
                 markers of this page than without them"
            );
            let event = Event::new(CONTENT_OVERFLOW, Severity::Warning, message);
            let mut event = event.with_param("region", name);
            if let Some(node) = tree.get(content.node) {
                event = event.at(node.location);
            }
            services.ctx.report(event)?;
        }
        references.repeat(Some(transform));
        build_part(nodes, list, &part, reference, references, services)?;
        references.repeat(None);
        references.turn(transform);
        if content.changes {
            content.lists.clear();
        }
        Ok(())
    }
}

/// The boxes of the static content between the text and footnotes or before-floats in a
/// column of this width, and their height. `page` is the size of the page.
///
/// # Errors
///
/// If the content cannot be laid out or the job has to stop
pub(in crate::flow) fn separator(
    content: NodeId,
    width: Mpt,
    page: [Mpt; 2],
    cx: &mut LayoutContext<'_>,
) -> Result<(List<BlockItem>, Mpt)> {
    // What is wrong in it is reported where it is on a page.
    let quiet = cx.services.ctx.without_events();
    let mut cx = LayoutContext {
        services: Services {
            ctx: &quiet,
            ..cx.services
        },
        inserts: &mut *cx.inserts,
        ids: &mut *cx.ids,
        ..*cx
    };
    let list = boxes(content, (width, None), page, &mut cx)?;
    let height = height(&list, &whole(&list, Mpt::MAX));
    Ok((list, height))
}

const fn separator_name(kind: InsertKind) -> &'static str {
    match kind {
        InsertKind::Footnote => FOOTNOTE_SEPARATOR,
        InsertKind::BeforeFloat => FLOAT_SEPARATOR,
    }
}

impl<'d> Content<'d> {
    fn new(tree: &'d FoTree, id: NodeId, services: Services<'_>) -> Result<Self> {
        let mut content = Self {
            node: id,
            changes: false,
            retrievers: Vec::new(),
            ids: Vec::new(),
            kept: Vec::new(),
            lists: Vec::new(),
        };
        content
            .ids
            .extend(tree.get(id).filter(|n| n.id.is_some()).map(|_| id));
        for step in Walk::inside(tree, id) {
            services.ctx.checkpoint()?;
            let Visit::Enter(id, node) = step else {
                continue;
            };
            if node.id.is_some() {
                content.ids.push(id);
            }
            match &node.data {
                FoNodeData::PageNumber
                | FoNodeData::PageNumberCitation { .. }
                | FoNodeData::PageNumberCitationLast { .. } => content.changes = true,
                FoNodeData::RetrieveMarker {
                    retrieve_class_name,
                    retrieve_position,
                    retrieve_boundary,
                } => {
                    content.changes = true;
                    content.retrievers.push(Retriever {
                        node: id,
                        class: retrieve_class_name.trim(),
                        position: *retrieve_position,
                        boundary: *retrieve_boundary,
                    });
                }
                _ => {}
            }
        }
        Ok(content)
    }

    /// Lays the content out for a region of the present page.
    fn areas(
        &self,
        region: &Region,
        bound_at_end: bool,
        ids: &mut FrameIds,
        references: &mut References<'d>,
        services: Services<'_>,
    ) -> Result<Vec<PageNode>> {
        let room = region.size();
        let markers = references.retrieved(&self.retrievers);
        let mut cx = LayoutContext {
            tree: references.tree(),
            services,
            inserts: &mut Inserts::default(),
            ids,
            markers: &markers,
            numbers: references.numbers(),
        };
        let size = (room.i, Some(room.b));
        let list = boxes(self.node, size, references.sheet(), &mut cx)?;
        let part = whole(&list, room.b);
        let height = height(&list, &part);
        let tree = references.tree();
        if height > room.b {
            let severity = match region.style.dimensions.overflow {
                Overflow::ErrorIfOverflow => Severity::Error,
                _ => Severity::Warning,
            };
            let over = Length::from_mpt(height - room.b);
            let message = format!(
                "the static content of \"{}\" is {over} higher than its region",
                region.name
            );
            let event = Event::new(CONTENT_OVERFLOW, severity, message);
            let mut event = event.with_param("region", &*region.name);
            if let Some(node) = tree.get(self.node) {
                event = event.at(node.location);
            }
            services.ctx.report(event)?;
        }
        let reference = region.reference(region.display_align(height), bound_at_end);
        let mut nodes = Vec::new();
        let viewport = region.begin(&mut nodes);
        build_part(&mut nodes, &list, &part, &reference, references, services)?;
        if let Some(viewport) = viewport {
            close(&mut nodes, viewport);
        }
        paint_fixed(&mut nodes, references, bound_at_end, services)?;
        report_lines(&list, 0..list.len(), tree, services)?;
        Ok(nodes)
    }
}

/// All boxes of a static content in a column of this width. `height` is that of the region,
/// and `page` the size of the page.
fn boxes(
    content: NodeId,
    (width, height): (Mpt, Option<Mpt>),
    page: [Mpt; 2],
    cx: &mut LayoutContext<'_>,
) -> Result<List<BlockItem>> {
    let measure = Measure {
        column: width,
        span: width,
    };
    let surroundings = Surroundings {
        height,
        page,
        area: None,
        has_notes: false,
        has_columns: false,
    };
    let mut source = FlowSource::new(cx.tree, content, measure, cx);
    source = source.with_surroundings(surroundings);
    let mut list = List::new();
    while source.more(Part::UNLIMITED, &mut list, cx)? != Progress::Finished {}
    Ok(list)
}

/// The boxes as one part: static content is never broken. If it is higher than `room`, its
/// spaces are shrunk.
pub(in crate::flow) fn whole(list: &List<BlockItem>, room: Mpt) -> Chosen {
    let extent = list.extent(0, list.len());
    let (over, elastic) = (extent.opt - room, extent.opt - extent.min);
    let ratio = if over > 0 && elastic > 0 {
        -(over as f64 / elastic as f64).min(1.0)
    } else {
        0.0
    };
    Chosen {
        from: 0,
        to: list.len(),
        place: Place::default(),
        columns: 1,
        ends_page: true,
        height: 0,
        ratio: ratio as f32,
        inserts: InsertRange::default(),
        floats: InsertRange::default(),
        repeat: true,
        last: true,
    }
}
