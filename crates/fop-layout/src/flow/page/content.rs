//! What a page shows of the flow: before-floats, the text in its columns, and footnotes

use super::breaker::Chosen;
use super::columns::Columns;
use super::inserts::{InsertKind, Inserts};
use super::master::Region;
use super::regions::whole;
use super::stack::Stack;
use crate::area::page::PageNode;
use crate::flow::block::source::report_lines;
use crate::flow::block::BlockItem;
use crate::flow::build::{self, build_part};
use crate::flow::element::List;
use crate::flow::reference::References;
use crate::flow::Mpt;
use crate::Services;
use fop_core::{FoTree, FopError, Result};

/// What is in the region body of a page
pub(in crate::flow) struct Content<'c> {
    list: &'c List<BlockItem>,
    parts: &'c [Chosen],
    /// Where each of these begins below the first one
    tops: Vec<Mpt>,
    /// The height of the text
    height: Mpt,
    inserts: &'c Inserts,
    /// The before-floats at the top
    above: Stack,
    /// The footnotes at the bottom
    below: Stack,
}

impl<'c> Content<'c> {
    /// What the breaker has chosen for a page, column by column
    pub fn new(list: &'c List<BlockItem>, parts: &'c [Chosen], inserts: &'c Inserts) -> Self {
        // Those of the page are with the last column.
        let last = parts.last();
        let floats = last.map(|part| part.floats).unwrap_or_default();
        let notes = last.map(|part| part.inserts).unwrap_or_default();
        let mut tops = Vec::with_capacity(parts.len());
        let (mut top, mut height) = (0, 0);
        for (number, part) in parts.iter().enumerate() {
            // Another section begins with its first column.
            if part.place.column == 0 && number > 0 && part.from < part.to {
                top = height;
            }
            tops.push(top);
            height = height.max(top + build::height(list, part));
        }
        Self {
            list,
            parts,
            tops,
            height,
            inserts,
            above: Stack::new(InsertKind::BeforeFloat, &inserts.floats, floats),
            below: Stack::new(InsertKind::Footnote, &inserts.notes, notes),
        }
    }

    /// Reports what is wrong in it.
    pub fn report(&self, tree: &FoTree, services: Services<'_>) -> Result<()> {
        for (kind, stack) in self.stacks() {
            for part in &stack.parts {
                if let Some(insert) = self.inserts.of(kind).get(part.number) {
                    report_lines(&insert.list, part.joints.clone(), tree, services)?;
                }
            }
        }
        for part in self.parts {
            report_lines(self.list, part.from..part.to, tree, services)?;
        }
        Ok(())
    }

    fn stacks(&self) -> [(InsertKind, &Stack); 2] {
        [
            (InsertKind::BeforeFloat, &self.above),
            (InsertKind::Footnote, &self.below),
        ]
    }

    /// The height that a page needs for it
    pub fn height(&self) -> Mpt {
        self.above.height + self.height + self.below.height
    }

    /// Where the text and the footnotes begin. `display-align` is for the room between the
    /// floats and the footnotes. If all of it is too high, nothing covers anything else.
    fn places(&self, body: &Region) -> [Mpt; 2] {
        let height = self.height();
        let text = self.above.height + body.display_align(height);
        let end = self.above.height + self.height;
        [text, end.max(body.size().b - self.below.height)]
    }

    /// Adds the areas of everything but the separators.
    pub fn build(
        &self,
        nodes: &mut Vec<PageNode>,
        (body, columns): (&Region, Columns),
        bound_at_end: bool,
        references: &mut References<'_>,
        services: Services<'_>,
    ) -> Result<()> {
        let [text, below] = self.places(body);
        let build = |kind, top: Mpt, nodes: &mut Vec<_>, references: &mut References<'_>| {
            let stack = if kind == InsertKind::Footnote {
                &self.below
            } else {
                &self.above
            };
            for part in &stack.parts {
                let Some(insert) = self.inserts.of(kind).get(part.number) else {
                    continue;
                };
                let reference = body.reference(top + part.at, bound_at_end);
                let chosen = Chosen {
                    from: part.joints.start,
                    to: part.joints.end,
                    ..whole(&insert.list, Mpt::MAX)
                };
                let list = &insert.list;
                build_part(nodes, list, &chosen, &reference, references, services)?;
            }
            Ok::<_, FopError>(())
        };
        build(InsertKind::BeforeFloat, 0, nodes, references)?;
        for (part, top) in self.parts.iter().zip(&self.tops) {
            if part.from >= part.to {
                continue;
            }
            let mut reference = body.reference(text + top, bound_at_end);
            if part.columns > 1 {
                let start = columns.start(part.place.column);
                reference = reference.cell(start, columns.width);
            }
            build_part(nodes, self.list, part, &reference, references, services)?;
        }
        build(InsertKind::Footnote, below, nodes, references)
    }

    /// Where the separators begin that the page has, and how much room there is for them
    pub fn separators(&self, body: &Region) -> Vec<(InsertKind, Mpt, Mpt)> {
        let tops = [0, self.places(body)[1]];
        let stacks = self.stacks().into_iter().zip(tops);
        let stacks = stacks.filter(|((_, stack), _)| !stack.parts.is_empty());
        let place = |((kind, stack), top): ((InsertKind, &Stack), Mpt)| {
            (kind, top + stack.separator, self.inserts.of(kind).separator)
        };
        stacks.map(place).collect()
    }
}
