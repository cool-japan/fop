//! The pages of a page sequence, as the breaker asks for them
//!
//! Which `fo:simple-page-master` a page has is a function of its number and of what is
//! on it, so that the breaker can ask about pages that may never exist.

use super::breaker::{Part, Parts, Place, Section};
use crate::flow::element::BreakTo;
use crate::flow::Master;
use fop_context::EventId;
use fop_core::tree::{BlankOrNotBlank, OddOrEven, PagePosition};
use fop_core::{FoNodeData, FoTree, NodeId};
use std::collections::HashMap;

/// A page ends where fewer lines than `orphans` or `widows` are on one side.
pub const TOO_FEW_LINES: EventId = EventId::new("layout.too-few-lines");
/// The end of the text does not fit the page master for the last page.
pub const LAST_PAGE_TOO_SMALL: EventId = EventId::new("layout.last-page-too-small");
/// All page masters of a sequence are used up, or none of the alternatives fits a page.
pub const NO_MASTER_LEFT: EventId = EventId::new("layout.no-page-master-left");
/// A page sequence master refers to a page master that does not exist.
pub const UNKNOWN_MASTER: EventId = EventId::new("layout.unknown-page-master");

/// A sub-sequence specifier of an `fo:page-sequence-master` (6.4.8)
#[derive(Clone, Debug)]
pub struct Run<'m> {
    /// Of these the first one counts whose conditions a page meets.
    choices: Vec<Choice<'m>>,
    /// `maximum-repeats`; `None` is `no-limit`
    most: Option<u32>,
}

/// A page master with the conditions for its use (6.4.12)
#[derive(Clone, Copy, Debug)]
struct Choice<'m> {
    master: &'m str,
    position: PagePosition,
    side: OddOrEven,
    blank: BlankOrNotBlank,
}

impl<'m> Choice<'m> {
    fn always(master: &'m str) -> Self {
        Self {
            master,
            position: PagePosition::Any,
            side: OddOrEven::Any,
            blank: BlankOrNotBlank::Any,
        }
    }

    fn fits(&self, page: Page) -> bool {
        let position = match self.position {
            PagePosition::Any => true,
            PagePosition::First => page.first,
            PagePosition::Last => page.last,
            PagePosition::Only => page.first && page.last,
            PagePosition::Rest => !page.first && !page.last,
        };
        let side = match self.side {
            OddOrEven::Any => true,
            OddOrEven::Odd => page.odd,
            OddOrEven::Even => !page.odd,
        };
        let blank = match self.blank {
            BlankOrNotBlank::Any => true,
            BlankOrNotBlank::Blank => page.blank,
            BlankOrNotBlank::NotBlank => !page.blank,
        };
        position && side && blank
    }
}

/// What the conditions of page masters ask for
#[derive(Clone, Copy, Debug)]
struct Page {
    first: bool,
    last: bool,
    odd: bool,
    blank: bool,
}

/// What every `fo:page-sequence-master` consists of, by name
#[must_use]
pub fn sequence_masters(tree: &FoTree) -> HashMap<&str, Vec<Run<'_>>> {
    let data = |id: NodeId| tree.get(id).map(|node| &node.data);
    // A negative number is taken as none.
    let count = |most: Option<i32>| most.map(|most| u32::try_from(most).unwrap_or(0));
    let mut masters = HashMap::new();
    for (id, node) in tree.iter() {
        let FoNodeData::PageSequenceMaster { master_name } = &node.data else {
            continue;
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
                choices: tree
                    .children(id)
                    .filter_map(|id| match data(id)? {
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
                    })
                    .collect(),
                most: count(*maximum_repeats),
            }),
            _ => None,
        });
        let runs = runs.collect();
        masters.entry(master_name.as_str()).or_insert(runs);
    }
    masters
}

/// The pages of one page sequence, with one column each
#[derive(Debug)]
pub(in crate::flow) struct Pages<'m> {
    /// The sub-sequences with their first pages
    runs: Vec<(u32, Vec<(Choice<'m>, Master)>)>,
    /// How many pages there are masters for, if there is a limit
    count: Option<u32>,
    /// Without any page master
    default: Master,
    /// The names of page masters that the sequence refers to, but that do not exist
    missing: Vec<&'m str>,
    /// The index of the first page of the sequence in the document
    first: u32,
}

impl<'m> Pages<'m> {
    /// The pages for a `master-reference`. `first` is the index of the first one in the
    /// document.
    pub(in crate::flow) fn new(
        masters: &HashMap<&'m str, Master>,
        sequences: &HashMap<&'m str, Vec<Run<'m>>>,
        reference: &'m str,
        first: u32,
    ) -> Self {
        let simple = [Run {
            choices: vec![Choice::always(reference)],
            most: None,
        }];
        let given = if masters.contains_key(reference) {
            &simple[..]
        } else {
            sequences.get(reference).map_or(&[][..], Vec::as_slice)
        };
        let names = given.iter().flat_map(|run| &run.choices);
        let names = names.map(|choice| choice.master);
        let mut missing: Vec<_> = names.filter(|name| !masters.contains_key(name)).collect();
        missing.sort_unstable();
        missing.dedup();
        let mut runs = Vec::new();
        let mut count = Some(0_u32);
        for run in given.iter().filter(|run| run.most != Some(0)) {
            let Some(start) = count else {
                break;
            };
            let choices = run.choices.iter();
            let choices = choices.filter_map(|c| Some((*c, *masters.get(c.master)?)));
            let choices: Vec<_> = choices.collect();
            if choices.is_empty() {
                continue;
            }
            runs.push((start, choices));
            count = run.most.map(|most| start.saturating_add(most));
        }
        Self {
            runs,
            count,
            default: Master::default(),
            missing,
            first,
        }
    }

    /// Whether there is no page master with the name at all
    pub(in crate::flow) fn is_unknown(&self) -> bool {
        self.runs.is_empty()
    }

    /// The names of page masters that the `fo:page-sequence-master` refers to, but that
    /// do not exist. The references to them are left out.
    pub(in crate::flow) fn missing(&self) -> &[&'m str] {
        &self.missing
    }

    /// The regions with a property that is not taken into account, and its name
    pub(in crate::flow) fn ignored(&self) -> Vec<(NodeId, &'static str)> {
        let masters = self.runs.iter().flat_map(|(_, choices)| choices);
        let mut ignored: Vec<_> = masters.filter_map(|(_, master)| master.ignored).collect();
        ignored.sort_unstable();
        ignored.dedup();
        ignored
    }

    /// The master of a page of the sequence, and whether it is meant for the page. If
    /// none is, the last one of its sub-sequence is used.
    pub(in crate::flow) fn master(&self, page: u32, last: bool, blank: bool) -> (&Master, bool) {
        let run = self.runs.iter().rfind(|(start, _)| *start <= page);
        let Some((_, choices)) = run else {
            return (&self.default, true);
        };
        let page_facts = Page {
            first: page == 0,
            last,
            odd: self.is_odd(page),
            blank,
        };
        let found = choices.iter().find(|(choice, _)| choice.fits(page_facts));
        let is_meant = found.is_some() && self.count.is_none_or(|count| page < count);
        let found = found.or(choices.last());
        (found.map_or(&self.default, |(_, master)| master), is_meant)
    }

    /// Whether the number of a page is odd, counted from 1 in the whole document
    fn is_odd(&self, page: u32) -> bool {
        (self.first + page).is_multiple_of(2)
    }
}

impl Parts for Pages<'_> {
    fn part(&self, at: Place, _: Section, last: bool) -> Part {
        let (master, _) = self.master(at.page, last, false);
        Part {
            len: master.body.size.b,
            width: master.body.size.i,
            ends_page: true,
        }
    }

    fn after(&self, at: Place, _: Section, to: BreakTo) -> Place {
        let mut page = at.page + 1;
        let odd = self.is_odd(page);
        if to == BreakTo::OddPage && !odd || to == BreakTo::EvenPage && odd {
            page += 1;
        }
        Place { page, ..at }
    }

    fn class(&self, page: u32) -> u32 {
        let last_run = self.runs.last();
        let has_conditions = last_run.is_some_and(|(_, choices)| {
            choices
                .iter()
                .any(|(choice, _)| choice.position != PagePosition::Any)
        });
        // The first page can be different.
        let settled = last_run.map_or(0, |(start, _)| *start);
        let settled = settled.max(u32::from(has_conditions));
        if page < settled {
            page
        } else {
            settled.saturating_add((page - settled) % 2)
        }
    }
}
