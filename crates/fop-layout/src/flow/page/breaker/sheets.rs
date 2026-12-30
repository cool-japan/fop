//! The pages that have been asked for last

use super::{Part, Parts, Place, Section, Sheet};
use crate::flow::element::BreakTo;
use std::cell::RefCell;

/// How many pages are known at a time
const PAGES: usize = 16;

/// Asks for a page only once in a while. Every state of the search asks for the pages that
/// follow it, which are the same few ones for hundreds of states.
pub(super) struct Sheets<'p> {
    parts: &'p dyn Parts,
    /// For each page its first column, and the last one of the others. The page after one with
    /// several columns follows the last of them, so that both are asked for in turn.
    known: RefCell<[[Known; 2]; PAGES]>,
}

/// What is known of a page
#[derive(Clone, Copy, Default)]
struct Known {
    page: u32,
    column: u16,
    /// As it is, and as the last page
    sheets: [Option<Sheet>; 2],
    /// Where the next page begins
    next: Option<Place>,
}

impl<'p> Sheets<'p> {
    pub fn new(parts: &'p dyn Parts) -> Self {
        Self {
            parts,
            known: RefCell::default(),
        }
    }

    /// Gives what is known of a page, or finds it out.
    fn known<T: Copy>(
        &self,
        at: Place,
        find: impl FnOnce() -> T,
        part: impl Fn(&mut Known) -> &mut Option<T>,
    ) -> T {
        let index = at.page as usize % PAGES;
        let known = &mut self.known.borrow_mut()[index][usize::from(at.column > 0)];
        if (known.page, known.column) != (at.page, at.column) {
            *known = Known {
                page: at.page,
                column: at.column,
                ..Known::default()
            };
        }
        *part(known).get_or_insert_with(find)
    }
}

impl Parts for Sheets<'_> {
    fn part(&self, at: Place, section: Section, last: bool) -> Part {
        self.parts.part(at, section, last)
    }

    fn after(&self, at: Place, section: Section, to: BreakTo) -> Place {
        let sheet = self.sheet(at, false);
        if to != BreakTo::None || at.column + 1 < sheet.columns {
            return self.parts.after(at, section, to);
        }
        let find = || self.parts.after(at, section, to);
        self.known(at, find, |known| &mut known.next)
    }

    fn sheet(&self, at: Place, last: bool) -> Sheet {
        let find = || self.parts.sheet(at, last);
        self.known(at, find, |known| &mut known.sheets[usize::from(last)])
    }

    fn class(&self, page: u32) -> u32 {
        self.parts.class(page)
    }
}
