//! The pages of a page sequence, as the breaker asks for them

use super::breaker::{Part, Parts, Place, Section};
use super::master::{Choices, PageFacts, PageMaster};
use super::number::Numbering;
use crate::flow::element::BreakTo;
use fop_context::EventId;
use std::sync::Arc;

/// A page ends where fewer lines than `orphans` or `widows` are on one side.
pub const TOO_FEW_LINES: EventId = EventId::new("layout.too-few-lines");
/// The end of the text does not fit the page master for the last page.
pub const LAST_PAGE_TOO_SMALL: EventId = EventId::new("layout.last-page-too-small");

/// The pages of one page sequence, with one column each
#[derive(Debug)]
pub struct Pages<'d> {
    /// The page masters
    pub masters: Choices<'d>,
    /// The page numbers
    pub numbering: Numbering,
}

impl Pages<'_> {
    /// The master of a page of the sequence, and whether it is meant for the page.
    ///
    /// `ends_text` tells whether the text ends there. If `force-page-count` adds a page
    /// after it, that one is the last page (7.27.6).
    #[must_use]
    pub fn master(&self, page: u32, ends_text: bool, blank: bool) -> (&Arc<PageMaster>, bool) {
        self.masters.master(PageFacts {
            index: page,
            number: self.numbering.number(page),
            first: page == 0,
            last: ends_text && !self.numbering.adds_page_after(page),
            blank,
        })
    }
}

impl Parts for Pages<'_> {
    fn part(&self, at: Place, _: Section, last: bool) -> Part {
        let room = self.master(at.page, last, false).0.room();
        Part {
            len: room.b,
            width: room.i,
            ends_page: true,
        }
    }

    fn after(&self, at: Place, _: Section, to: BreakTo) -> Place {
        let mut page = at.page + 1;
        let odd = self.numbering.is_odd(page);
        if to == BreakTo::OddPage && !odd || to == BreakTo::EvenPage && odd {
            page += 1;
        }
        Place { page, ..at }
    }

    fn class(&self, page: u32) -> u32 {
        let settled = self.masters.settled();
        if page < settled {
            page
        } else {
            settled.saturating_add((page - settled) % 2)
        }
    }
}
