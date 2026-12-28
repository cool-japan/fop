//! Pages that wait for content which depends on later ones

use super::LateContent;
use fop_layout::area::page::{PageArea, PageNode, PageNodeKind};
use fop_types::{FopError, Result};
use std::collections::{HashMap, HashSet, VecDeque};

/// A page with all of its content
#[derive(Debug)]
pub(crate) struct CompletePage {
    pub page: PageArea,
    pub late: LateContent,
}

/// Holds pages back until everything on them is known, and gives them away in their order.
///
/// Only pages with late places, and those after them, are ever held.
#[derive(Debug, Default)]
pub(crate) struct HeldPages {
    /// The pages in order, with the places that are still open
    pages: VecDeque<(CompletePage, HashSet<u32>)>,
    /// The position that the first of them had among all pages
    first: usize,
    /// The positions of the pages by their index
    positions: HashMap<u32, usize>,
}

impl HeldPages {
    /// Adds a page and returns those that are complete now.
    pub fn page(&mut self, page: PageArea) -> Result<Vec<CompletePage>> {
        let open = late_places(&page)?;
        let position = self.first + self.pages.len();
        if !open.is_empty() && self.positions.insert(page.index, position).is_some() {
            return Err(FopError::Layout(format!(
                "there are two pages with the index {}",
                page.index
            )));
        }
        let late = LateContent::new();
        self.pages.push_back((CompletePage { page, late }, open));
        Ok(self.complete())
    }

    /// Adds the content of a place and returns the pages that are complete now.
    pub fn late(
        &mut self,
        page: u32,
        place: u32,
        nodes: Vec<PageNode>,
    ) -> Result<Vec<CompletePage>> {
        let position = self.positions.get(&page);
        let held = position.and_then(|position| self.pages.get_mut(position - self.first));
        let Some((held, open)) = held.filter(|(_, open)| open.contains(&place)) else {
            return Err(waits_for_none(page, place));
        };
        open.remove(&place);
        held.late.insert(place, nodes);
        Ok(self.complete())
    }

    fn complete(&mut self) -> Vec<CompletePage> {
        let mut complete = Vec::new();
        let is_complete = |held: &Self| held.pages.front().is_some_and(|(_, open)| open.is_empty());
        while is_complete(self) {
            let Some((page, _)) = self.pages.pop_front() else {
                break;
            };
            self.positions.remove(&page.page.index);
            self.first += 1;
            complete.push(page);
        }
        complete
    }

    /// Fails if a place never got its content, which would be missing in the output.
    pub fn finish(self) -> Result<()> {
        let mut open = self.pages.iter().flat_map(|(page, open)| {
            let index = page.page.index;
            open.iter().map(move |place| (index, *place))
        });
        match open.next() {
            Some((page, place)) => Err(without_content(page, place)),
            None => Ok(()),
        }
    }
}

/// The places on a page whose content is still to come
///
/// # Errors
///
/// Fails if a number is not on the page or twice, because something would be missing then.
pub(crate) fn late_places(page: &PageArea) -> Result<HashSet<u32>> {
    let mut places = HashSet::new();
    for node in &page.nodes {
        if let PageNodeKind::Late(place) = node.kind {
            if !places.insert(place) {
                return Err(FopError::Layout(format!(
                    "place {place} is twice on the page with the index {}",
                    page.index
                )));
            }
        }
    }
    match page.late.iter().find(|place| !places.contains(place)) {
        Some(place) => Err(FopError::Layout(format!(
            "place {place} is not on the page with the index {}, which waits for it",
            page.index
        ))),
        None => Ok(places),
    }
}

pub(crate) fn waits_for_none(page: u32, place: u32) -> FopError {
    FopError::Layout(format!(
        "content for place {place} on the page with the index {page}, which waits for none"
    ))
}

pub(crate) fn without_content(page: u32, place: u32) -> FopError {
    FopError::Layout(format!(
        "place {place} on the page with the index {page} has no content"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fop_layout::area::page::open;

    fn page(index: u32, late: &[u32]) -> PageArea {
        let mut nodes = Vec::new();
        for place in late {
            let node = PageNode::new(None, [0; 4], PageNodeKind::Late(*place));
            open(&mut nodes, node);
        }
        PageArea {
            index,
            late: late.to_vec(),
            nodes,
            ..PageArea::default()
        }
    }

    fn numbers(pages: Result<Vec<CompletePage>>) -> Vec<(u32, usize)> {
        let pages = pages.expect("test: pages");
        let number = |page: &CompletePage| (page.page.index, page.late.len());
        pages.iter().map(number).collect()
    }

    #[test]
    fn pages_come_in_order_when_they_are_complete() {
        let mut held = HeldPages::default();
        assert_eq!(numbers(held.page(page(0, &[]))), [(0, 0)]);
        assert_eq!(numbers(held.page(page(1, &[4, 5]))), []);
        assert_eq!(numbers(held.page(page(2, &[]))), []);
        assert_eq!(numbers(held.page(page(3, &[6]))), []);
        assert_eq!(numbers(held.late(3, 6, Vec::new())), []);
        assert_eq!(numbers(held.late(1, 5, Vec::new())), []);
        assert_eq!(
            numbers(held.late(1, 4, Vec::new())),
            [(1, 2), (2, 0), (3, 1)]
        );
        assert_eq!(numbers(held.page(page(4, &[]))), [(4, 0)]);
        held.finish().expect("test: complete");
    }

    #[test]
    fn places_get_their_content_once() {
        let mut held = HeldPages::default();
        held.page(page(7, &[1])).expect("test: page");
        for (at, place) in [(7, 2), (8, 1)] {
            let error = held.late(at, place, Vec::new()).expect_err("test: none");
            let expected = format!(
                "Layout error: content for place {place} on the page with the index {at}, \
                 which waits for none"
            );
            assert_eq!(error.to_string(), expected);
        }
        let error = held.finish().expect_err("test: open");
        let expected = "Layout error: place 1 on the page with the index 7 has no content";
        assert_eq!(error.to_string(), expected);
    }

    /// Content that would be missing in the output is an error at once, or at the end.
    #[test]
    fn places_are_on_their_page_once() {
        let error = |page| {
            let result = HeldPages::default().page(page);
            result.expect_err("test: a wrong page").to_string()
        };
        assert_eq!(
            error(page(3, &[8, 8])),
            "Layout error: place 8 is twice on the page with the index 3"
        );
        let mut nowhere = page(3, &[8]);
        nowhere.nodes.clear();
        assert_eq!(
            error(nowhere),
            "Layout error: place 8 is not on the page with the index 3, which waits for it"
        );
        let mut undeclared = page(3, &[8]);
        undeclared.late.clear();
        let mut held = HeldPages::default();
        assert_eq!(numbers(held.page(undeclared)), []);
        let error = held.finish().expect_err("test: open").to_string();
        assert_eq!(
            error,
            "Layout error: place 8 on the page with the index 3 has no content"
        );
    }
}
