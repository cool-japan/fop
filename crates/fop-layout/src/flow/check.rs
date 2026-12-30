//! What is wrong with the names in a document: those of page masters, regions and objects
//!
//! Layout reports it on its way. [`check_references`] finds the same without layout, for
//! programs that only want to know whether a document is right.

use super::page::master::{Choices, PageMasters, Problem};
use super::page::number::NumberFormat;
use super::page::regions::misplaced;
use super::reference::{check_citation, internal_destinations, unresolved};
use super::unsupported::is_reported;
use crate::events::{REPEATED_MASTER, UNKNOWN_MASTER};
use fop_context::{Context, Event, EventId, Severity};
use fop_core::{FoNodeData, FoTree, NodeId};
use fop_types::{DiagnosticCode, Result};

/// Reports references to page masters, regions and ids that do not exist, and names that are
/// used twice, without laying out the document.
///
/// The events are those of a conversion. It looks at the whole document, also at parts that
/// are on no page, such as an `fo:marker` that nothing retrieves. Whether an object that a
/// reference leads to is on a page, only layout can tell. Ids that are used twice are in
/// [`FoTree::diagnostics`].
///
/// # Errors
///
/// If one of the events stops the job
pub fn check_references(tree: &FoTree, ctx: &Context) -> Result<()> {
    let masters = PageMasters::compile(tree);
    let report = Reports { tree, ctx };
    report.repeated_masters(&masters)?;
    for (id, node) in tree.iter() {
        ctx.checkpoint()?;
        match &node.data {
            FoNodeData::PageSequence { master_reference } => {
                let flow = flow(tree, id).map(|(_, name)| name);
                let choices = masters.select(&node.style, master_reference, flow);
                report.sequence(id, master_reference, &choices, &NumberFormat::new(tree, id))?;
                report.problems(&misplaced(tree, id, flow, &choices))?;
            }
            FoNodeData::PageNumberCitation { .. } | FoNodeData::PageNumberCitationLast { .. } => {
                check_citation(ctx, tree, id)?;
            }
            _ => {}
        }
    }
    for (location, id) in internal_destinations(tree) {
        ctx.checkpoint()?;
        if !tree.id_registry().has_id(id) {
            unresolved(ctx, tree, Some(location), id)?;
        }
    }
    Ok(())
}

/// The flow of a page sequence with its name, if it has any content
pub(super) fn flow(tree: &FoTree, sequence: NodeId) -> Option<(NodeId, &str)> {
    tree.children(sequence).find_map(|child| {
        let node = tree.get(child).filter(|node| node.has_children())?;
        match &node.data {
            FoNodeData::Flow { flow_name } => Some((child, flow_name.as_str())),
            _ => None,
        }
    })
}

/// Where what is wrong with a document is reported
#[derive(Clone, Copy)]
pub(super) struct Reports<'a> {
    pub tree: &'a FoTree,
    pub ctx: &'a Context,
}

impl Reports<'_> {
    /// Reports page masters that are not used because another one has their name.
    pub fn repeated_masters(self, masters: &PageMasters<'_>) -> Result<()> {
        for (id, name) in masters.repeated() {
            let message =
                format!("there is more than one page master \"{name}\"; the first one is used");
            self.warn(REPEATED_MASTER, message, ("master", name), *id)?;
        }
        Ok(())
    }

    /// Reports what is wrong with the page masters and the number format of the page sequence
    /// `id`.
    pub fn sequence(
        self,
        id: NodeId,
        master_reference: &str,
        masters: &Choices<'_>,
        format: &NumberFormat,
    ) -> Result<()> {
        if masters.is_unknown() {
            // Without a name, the parser has said it already.
            if !master_reference.is_empty() {
                let message =
                    format!("there is no page master \"{master_reference}\"; the pages are A4");
                let master = ("master", master_reference);
                // No page is as the document wants it.
                self.report(UNKNOWN_MASTER, Severity::Error, message, master, id)?;
            }
        } else {
            for name in masters.missing() {
                let message = format!(
                    "there is no page master \"{name}\"; the references to it in \
                     \"{master_reference}\" are left out"
                );
                self.warn(UNKNOWN_MASTER, message, ("master", name), id)?;
            }
        }
        self.problems(masters.problems())?;
        if format.is_replaced() {
            let message = "there is no numbering sequence for this format; the page numbers \
                           are arabic";
            let event = DiagnosticCode::UnsupportedPropertyValue.event_id();
            self.warn(event, message.into(), ("property", "format"), id)?;
        }
        Ok(())
    }

    /// Reports each of these problems.
    pub fn problems(self, problems: &[Problem]) -> Result<()> {
        problems.iter().try_for_each(|problem| {
            let (name, value) = &problem.param;
            self.warn(
                problem.id,
                problem.message.clone(),
                (name, value),
                problem.node,
            )
        })
    }

    /// Reports something about the object `node`.
    pub fn warn(
        self,
        id: EventId,
        message: String,
        (name, value): (&'static str, &str),
        node: NodeId,
    ) -> Result<()> {
        self.report(id, Severity::Warning, message, (name, value), node)
    }

    fn report(
        self,
        id: EventId,
        severity: Severity,
        message: String,
        (name, value): (&'static str, &str),
        node: NodeId,
    ) -> Result<()> {
        let mut event = Event::new(id, severity, message).with_param(name, value);
        if let Some(node) = self.tree.get(node) {
            event = event.at(node.location);
        }
        Ok(self.ctx.report(event)?)
    }

    /// Reports that the content of an object is not laid out, unless the parser has said that
    /// the object has no effect.
    pub fn not_laid_out(self, node: &fop_core::FoNode) -> Result<()> {
        if is_reported(&node.data) {
            return Ok(());
        }
        let name = node.data.element_name();
        let message = format!("the content of fo:{name} is not laid out yet");
        let id = DiagnosticCode::UnsupportedElement.event_id();
        let event = Event::new(id, Severity::Warning, message).with_param("element", name);
        Ok(self.ctx.report(event.at(node.location))?)
    }
}
