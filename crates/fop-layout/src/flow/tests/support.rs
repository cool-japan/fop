//! Building blocks of the tests: frames, lists, parts and random numbers

use crate::flow::block::{BlockItem, BlockSource, BoxContent, Measure, Progress, Resume};
use crate::flow::element::{BreakTo, Elastic, List};
use crate::flow::frame::{too_few_lines, Edge, Frame, FrameId, FrameKind, SpaceSpec};
use crate::flow::page::breaker::{Chosen, Fault, PageBreaker, Part, Parts, Place, Section, Sheet};
use crate::flow::page::inserts::{Insert, Inserts};
use crate::flow::tree::FrameIds;
use crate::flow::{LayoutContext, Mpt};
use crate::hyphenation::Hyphenator;
use crate::Services;
use fop_context::Context;
use fop_core::style::{Keep, KeepStrength};
use fop_core::{ComputedStyle, FoTree, NodeId, Result};
use fop_fonts::{FontPolicy, FontSession, FontSet, StandardFonts};
use fop_resources::{DenyAll, ImageStore, ImageStoreOptions};
use std::collections::HashMap;
use std::ops::RangeInclusive;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};

static STYLE: LazyLock<Arc<ComputedStyle>> = LazyLock::new(Arc::default);

pub const FONT_POLICY: FontPolicy = FontPolicy {
    need_embedding: false,
    standard_fonts: StandardFonts::ByName,
};

pub const ALWAYS: Keep = keep(KeepStrength::Always);

pub const fn keep(strength: KeepStrength) -> Keep {
    Keep {
        within_line: strength,
        within_column: strength,
        within_page: strength,
    }
}

/// What a test finds for each of its seeds. They are shared out among threads, because an
/// oracle over hundreds of documents takes minutes otherwise. The counters of the layout
/// belong to a thread, so that those of two seeds do not mix.
pub fn in_parallel<T: Send>(seeds: RangeInclusive<u64>, test: impl Fn(u64) -> T + Sync) -> Vec<T> {
    let count = std::thread::available_parallelism().map_or(1, usize::from);
    let next = AtomicU64::new(*seeds.start());
    let run = || {
        let mut found = Vec::new();
        loop {
            let seed = next.fetch_add(1, Ordering::Relaxed);
            if !seeds.contains(&seed) {
                return found;
            }
            found.push((seed, test(seed)));
        }
    };
    let mut found = Vec::new();
    std::thread::scope(|scope| {
        let threads: Vec<_> = (0..count.min(8)).map(|_| scope.spawn(run)).collect();
        for thread in threads {
            match thread.join() {
                Ok(some) => found.extend(some),
                // The message is that of the seed.
                Err(panic) => std::panic::resume_unwind(panic),
            }
        }
    });
    found.sort_unstable_by_key(|(seed, _)| *seed);
    found.into_iter().map(|(_, value)| value).collect()
}

/// A frame whose number is also that of its formatting object
pub fn frame_of(
    kind: FrameKind,
    parent: Option<&Arc<Frame>>,
    id: u32,
    together: Keep,
    set: impl FnOnce(&mut Frame),
) -> Arc<Frame> {
    let node = NodeId::from_index(id as usize);
    let mut frame = Frame::new(FrameId(id), node, Arc::clone(&STYLE), kind, parent);
    set(&mut frame);
    frame.seal(together)
}

pub fn block(parent: Option<&Arc<Frame>>, id: u32, set: impl FnOnce(&mut Frame)) -> Arc<Frame> {
    frame_of(FrameKind::Block, parent, id, Keep::default(), set)
}

pub fn space(len: Mpt) -> SpaceSpec {
    SpaceSpec {
        len: Elastic::rigid(len),
        ..SpaceSpec::NONE
    }
}

pub fn retained(len: Mpt) -> SpaceSpec {
    SpaceSpec {
        retain: true,
        ..space(len)
    }
}

pub fn border(border: Mpt, retain_border: bool) -> Edge {
    Edge {
        border,
        retain_border,
        ..Edge::default()
    }
}

/// `count` lines of one run
pub fn lines(
    list: &mut List<BlockItem>,
    frame: &Arc<Frame>,
    count: u32,
    height: Mpt,
    (orphans, widows): (u32, u32),
) {
    for line in 0..count {
        let few = too_few_lines(line, count - line, orphans, widows);
        push(list, frame, height, 0, few);
    }
}

/// A box that cites `notes` more footnotes
pub fn push(list: &mut List<BlockItem>, frame: &Arc<Frame>, height: Mpt, notes: u32, few: bool) {
    let cited = list.cited(list.len());
    let item = BlockItem::new(Arc::clone(frame), BoxContent::Empty);
    list.append(Elastic::rigid(height), cited..cited + notes, few, item);
}

/// One block of lines without a frame around it
pub fn paragraph(count: u32, height: Mpt, few: (u32, u32)) -> List<BlockItem> {
    let mut list = List::new();
    lines(&mut list, &block(None, 0, |_| {}), count, height, few);
    list.finish(Vec::new());
    list
}

/// Footnotes of one block each: how many lines, and their height
pub fn notes(separator: Mpt, notes: &[(u32, Mpt)], few: (u32, u32)) -> Inserts {
    let mut inserts = Inserts::default();
    inserts.notes.separator = separator;
    for &(count, height) in notes {
        let list = paragraph(count, height, few);
        inserts.notes.push(Insert::new(None, list));
    }
    inserts
}

/// Pages. The last height goes on.
pub struct Bodies {
    pub heights: Vec<Mpt>,
    /// The height of the page with the end of the flow, if it differs
    pub last: Option<Mpt>,
    /// The number of the first page
    pub number: u32,
    pub columns: u16,
}

impl Bodies {
    pub fn of(heights: &[Mpt]) -> Self {
        Self {
            heights: heights.to_vec(),
            last: None,
            number: 1,
            columns: 1,
        }
    }

    pub fn len(&self, page: u32, last: bool) -> Mpt {
        let len = self.heights[(page as usize).min(self.heights.len() - 1)];
        self.last.filter(|_| last).unwrap_or(len)
    }
}

impl Parts for Bodies {
    fn part(&self, at: Place, _: Section, last: bool) -> Part {
        Part {
            len: self.len(at.page, last),
            width: 0,
            ends_page: true,
        }
    }

    fn sheet(&self, at: Place, last: bool) -> Sheet {
        Sheet {
            columns: self.columns,
            len: self.len(at.page, last),
            measure: Measure::default(),
        }
    }

    fn after(&self, at: Place, _: Section, to: BreakTo) -> Place {
        let mut page = at.page + 1;
        let odd = (self.number + page) % 2 == 1;
        if to == BreakTo::OddPage && !odd || to == BreakTo::EvenPage && odd {
            page += 1;
        }
        Place { page, ..at }
    }

    fn class(&self, page: u32) -> u32 {
        // Forced breaks to odd and even pages see the parity as well.
        let settled = self.heights.len() as u32 - 1;
        if page <= settled {
            page
        } else {
            settled + (page - settled) % 2
        }
    }
}

/// Hands out a list that is there already, a number of boxes at a time.
pub struct Ready {
    list: List<BlockItem>,
    chunk: usize,
}

impl BlockSource for Ready {
    fn more(
        &mut self,
        _: Mpt,
        out: &mut List<BlockItem>,
        _: &mut LayoutContext<'_>,
    ) -> Result<Progress> {
        for _ in 0..self.chunk {
            let at = out.len();
            let joint = *self.list.joint(at).expect("test: joint");
            let Some(item) = self.list.get(at) else {
                out.close(joint);
                return Ok(Progress::Finished);
            };
            out.push(joint, item.clone());
        }
        Ok(Progress::More)
    }

    fn resume(&mut self, _: &Resume, _: Measure) -> Result<()> {
        Ok(())
    }

    fn lines_after(&self, _: &Resume, _: Measure, _: u32, _: &LayoutContext<'_>) -> Result<u32> {
        Ok(0)
    }
}

/// What the breaker makes of a list
pub struct Solved {
    pub parts: Vec<Chosen>,
    pub faults: Vec<Fault>,
    pub looks: u64,
}

impl Solved {
    pub fn ends(&self) -> Vec<usize> {
        self.parts.iter().map(|p| p.to).collect()
    }
}

/// Breaks a closed list as a page sequence would: boxes come in chunks, and
/// what is final is dropped.
pub fn solve_in(
    list: &List<BlockItem>,
    inserts: &mut Inserts,
    parts: &dyn Parts,
    chunk: usize,
) -> Solved {
    let tree = FoTree::default();
    let services = Services {
        ctx: &Context::default(),
        fonts: &FontSession::new(FontSet::standard_only(), FONT_POLICY),
        images: &ImageStore::new(Arc::new(DenyAll), ImageStoreOptions::default()),
        base: None,
        hyphenation: Hyphenator::built_in(),
    };
    let mut cx = LayoutContext {
        tree: &tree,
        services,
        inserts,
        ids: &mut FrameIds::default(),
        markers: &HashMap::new(),
        numbers: crate::flow::Numbers::default(),
    };
    let mut source = Ready {
        list: list.clone(),
        chunk,
    };
    let mut window = List::new();
    let mut breaker = PageBreaker::new(Place::default());
    let mut solved = Solved {
        parts: Vec::new(),
        faults: Vec::new(),
        looks: 0,
    };
    loop {
        let chosen = breaker
            .next(&mut window, &mut source, parts, &mut cx)
            .expect("test: the source does not fail");
        solved.faults.extend(breaker.take_faults());
        let Some(last) = chosen.last() else { break };
        window.drop_before(last.to);
        solved.parts.extend(chosen);
    }
    solved.looks = breaker.looks();
    // The parts cover everything, without gaps.
    let mut at = 0;
    for part in &solved.parts {
        assert_eq!(part.from, at);
        at = part.to;
    }
    assert_eq!(at, list.len());
    solved
}

pub fn solve(list: &List<BlockItem>, parts: &dyn Parts) -> Solved {
    solve_in(list, &mut Inserts::default(), parts, usize::MAX)
}

/// Random numbers that are the same in every run (xorshift)
pub struct Rng(pub u64);

impl Rng {
    pub fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) % n
    }

    pub fn one_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }
}
