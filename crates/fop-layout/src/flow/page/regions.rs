//! Static content: what the regions around the body show on every page (6.4.20)

use super::breaker::{Chosen, Part, Place};
use super::inserts::{InsertRange, Inserts};
use super::master::{Choices, Region, UNKNOWN_FLOW_NAME};
use crate::area::page::{append, close, PageNode};
use crate::flow::block::source::{report_lines, FlowSource, Surroundings};
use crate::flow::block::{BlockItem, BlockSource, Measure, Progress};
use crate::flow::build::{build_part, height, paint_fixed};
use crate::flow::element::List;
use crate::flow::reference::{References, Retriever};
use crate::flow::style::CONTENT_OVERFLOW;
use crate::flow::tree::{FrameIds, Visit, Walk};
use crate::flow::{LayoutContext, Mpt};
use crate::Services;
use fop_context::{Event, EventId, Severity};
use fop_core::style::Overflow;
use fop_core::{FoNodeData, FoTree, NodeId, Result};
use fop_types::Length;
use std::collections::HashMap;

/// A page sequence has more than one `fo:static-content` for a region.
pub const REPEATED_FLOW_NAME: EventId = EventId::new("layout.repeated-flow-name");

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
}

#[derive(Debug)]
struct Kept {
    node: Option<NodeId>,
    rect: [Mpt; 4],
    bound_at_end: bool,
    areas: Vec<PageNode>,
}

/// The static content of a page sequence, by the names of its regions
#[derive(Debug, Default)]
pub struct Statics<'d> {
    contents: HashMap<&'d str, Content<'d>>,
}

impl<'d> Statics<'d> {
    /// Looks for the static content of a page sequence with these page masters. Reports
    /// what no page can show.
    ///
    /// # Errors
    ///
    /// If one of the events stops the job
    pub fn new(
        tree: &'d FoTree,
        sequence: NodeId,
        masters: &Choices<'_>,
        services: Services<'_>,
    ) -> Result<Self> {
        let mut statics = Self::default();
        for id in tree.children(sequence) {
            let Some(node) = tree.get(id).filter(|node| node.has_children()) else {
                continue;
            };
            let FoNodeData::StaticContent { flow_name } = &node.data else {
                continue;
            };
            let problem = if statics.contents.contains_key(flow_name.as_str()) {
                let message = format!(
                    "there is more than one fo:static-content for \"{flow_name}\"; the first \
                     one is used"
                );
                Some((REPEATED_FLOW_NAME, message))
            } else if ![FOOTNOTE_SEPARATOR, FLOAT_SEPARATOR].contains(&flow_name.as_str())
                && !masters.has_side(flow_name)
            {
                let message = format!(
                    "no page master has a region around the body with the name \
                     \"{flow_name}\"; the static content for it is left out"
                );
                Some((UNKNOWN_FLOW_NAME, message))
            } else {
                None
            };
            if let Some((event, message)) = problem {
                let event = Event::new(event, Severity::Warning, message);
                let event = event.with_param("flow", flow_name.as_str());
                services.ctx.report(event.at(node.location))?;
                continue;
            }
            let content = Content::new(tree, id, services)?;
            statics.contents.insert(flow_name, content);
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

    /// The height of what stands above the footnotes of a page, in a column of this width
    ///
    /// # Errors
    ///
    /// If the content cannot be laid out or the job has to stop
    pub fn footnote_separator(
        &self,
        width: Mpt,
        ids: &mut FrameIds,
        references: &References<'d>,
        services: Services<'_>,
    ) -> Result<Mpt> {
        let Some(content) = self.contents.get(FOOTNOTE_SEPARATOR) else {
            return Ok(0);
        };
        let list = boxes(
            content.node,
            (width, None),
            ids,
            references,
            &HashMap::new(),
            services,
        )?;
        Ok(height(&list, &whole(&list, Mpt::MAX)))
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
        let list = boxes(
            self.node,
            (room.i, Some(room.b)),
            ids,
            references,
            &markers,
            services,
        )?;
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

/// All boxes of a static content in a column of this width. `height` is that of the region.
fn boxes(
    content: NodeId,
    (width, height): (Mpt, Option<Mpt>),
    ids: &mut FrameIds,
    references: &References<'_>,
    markers: &HashMap<NodeId, NodeId>,
    services: Services<'_>,
) -> Result<List<BlockItem>> {
    let tree = references.tree();
    let mut cx = LayoutContext {
        tree,
        services,
        inserts: &mut Inserts::default(),
        ids,
        markers,
        numbers: references.numbers(),
    };
    let measure = Measure {
        column: width,
        span: width,
    };
    let surroundings = Surroundings {
        height,
        page: references.sheet(),
        area: None,
    };
    let mut source = FlowSource::new(tree, content, measure, &mut cx);
    source = source.with_surroundings(surroundings);
    let mut list = List::new();
    while source.more(Part::UNLIMITED, &mut list, &mut cx)? != Progress::Finished {}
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
        ratio: ratio as f32,
        inserts: InsertRange::default(),
        repeat: true,
        last: true,
    }
}
