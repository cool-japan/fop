//! Pages with several columns: what fits them, and which boxes are in which column

use super::{
    is_section, is_to_remake, is_too_long, Begun, Chosen, Cost, Fault, Node, PageBreaker, Parts,
    Passed, Place, Sheet,
};
use crate::flow::block::{BlockItem, BlockSource};
use crate::flow::build::{height, work};
use crate::flow::element::{BreakTo, Elastic, List};
use crate::flow::page::columns::{self, arrange, Found, Piece, Reach, Room, Search, Start};
use crate::flow::page::inserts::{InsertAt, InsertKind, InsertRange, Inserts, Series};
use crate::flow::{LayoutContext, Mpt};
use fop_context::Context;
use fop_core::{FopError, Result};

impl PageBreaker {
    /// Where the text of the page begins that a state is at
    pub(super) fn start_of(&self, at: usize) -> Start {
        let begun = self.inside.filter(|_| at == 0);
        begun.map_or(Start::page(self.nodes[at].joint), |begun| begun.start)
    }

    /// Finds the ways to end a page with several columns, for a page inside of the text and for
    /// the last one, and takes the boxes for that from the source.
    pub(super) fn load_page(
        &mut self,
        start: Start,
        inserts: [InsertAt; 2],
        [normal, last]: [Sheet; 2],
        list: &mut List<BlockItem>,
        source: &mut dyn BlockSource,
        cx: &mut LayoutContext<'_>,
    ) -> Result<[Vec<Found>; 2]> {
        let is_other = last.measure != self.measure;
        // What is laid out for a last page is not laid out again inside of it.
        let is_final = normal.measure != self.measure;
        let room = normal.room(is_final);
        let ways = self.ways(start, inserts, room, list, source, cx)?;
        if normal == last {
            return Ok([ways.clone(), ways]);
        }
        let len = self.room(last);
        let room = Room {
            len,
            page: len,
            ..last.room(is_other)
        };
        let others = self.ways(start, inserts, room, list, source, cx)?;
        Ok([ways, others])
    }

    /// The ways to end a page of one kind that begins with these footnotes and before-floats
    ///
    /// If only some ways to divide it are tried out, their columns are as high as they can be.
    /// Other ways are looked for then that leave room for the footnotes and floats. If besides
    /// every line has a keep, each column costs as much as a page, so that pages with one column
    /// would be as good as full ones. There is not the time to find out that they are not, so
    /// only the ways are given that [`near`] keeps.
    pub(super) fn ways(
        &mut self,
        start: Start,
        inserts: [InsertAt; 2],
        room: Room,
        list: &mut List<BlockItem>,
        source: &mut dyn BlockSource,
        cx: &mut LayoutContext<'_>,
    ) -> Result<Vec<Found>> {
        let found = self.find_ways((start, inserts), room, list, source, cx)?;
        let is_begun = start != Start::page(start.joint);
        if self.is_cut_off || is_begun || !found.trace.is_narrow() {
            return Ok(vec![found]);
        }
        let from = start.joint;
        let farthest = farthest(&found, from);
        let due = |to: usize| due(list, cx.inserts, inserts, to, room.len);
        if due(farthest) == 0 {
            return Ok(vec![near(&found, &[farthest], 0, room, list)]);
        }
        // As far as the page can reach if its columns were full
        let columns = Mpt::from(room.columns.max(1));
        let (mut low, mut high) = (from, farthest);
        while low < high {
            let middle = high - (high - low) / 2;
            let text = list.extent(from, middle).min / columns;
            if text + due(middle) <= room.len {
                low = middle;
            } else {
                high = middle - 1;
            }
        }
        let len = room.len - due(low);
        if low > from && len == room.len {
            return Ok(vec![near(&found, &[farthest, low], 0, room, list)]);
        }
        if low > from {
            let lower = Room { len, ..room };
            let other = self.find_ways((start, inserts), lower, list, source, cx)?;
            let last = self::farthest(&other, from).min(low);
            if last > from {
                return Ok(vec![
                    near(&found, &[farthest], 0, room, list),
                    near(&other, &[last], 0, room, list),
                ]);
            }
        }
        // There is only room for a part of the first column.
        Ok(vec![near(&found, &[farthest], room.len, room, list)])
    }

    /// The ways to end a page whose columns are not higher than its room
    ///
    /// If only some of them are tried out, none goes beyond a column up to which more footnotes
    /// and before-floats are due than fit the page. A thousand columns of text with many
    /// footnotes would else be looked through for each page with a few lines of it.
    fn find_ways(
        &mut self,
        (start, inserts): (Start, [InsertAt; 2]),
        room: Room,
        list: &mut List<BlockItem>,
        source: &mut dyn BlockSource,
        cx: &mut LayoutContext<'_>,
    ) -> Result<Found> {
        // The first box tells how many columns it has.
        self.fill(list, source, cx, |l| start.joint < l.len())?;
        self.known.drop_before(self.nodes[0].joint);
        let known = self.known.find(start, room, inserts);
        if let Some(known) = known.filter(|_| !self.is_cut_off) {
            self.look();
            return Ok(known);
        }
        let mut search = Search::new(start, room);
        let mut reach = start.joint + 1;
        let mut is_full = false;
        while let Some(section) = search.section(list) {
            reach = section.joint;
            let mut column = 0;
            for _ in 0..section.columns {
                let from = reach;
                reach = self.load_column(reach, section.len, list, source, cx)?;
                column = column.max(reach - from);
                if self.is_cut_off || columns::is_last_column(list, reach) {
                    break;
                }
                let ways = section.ways(Reach {
                    joint: reach,
                    column,
                });
                if self.known.is_many(ways)
                    && due(list, cx.inserts, inserts, reach, room.page) > room.page
                {
                    is_full = true;
                    break;
                }
            }
            if self.is_cut_off {
                return Ok(search.end(reach));
            }
            let joint = reach;
            let looked = (section, Reach { joint, column });
            search.look(list, looked, &mut self.known, cx.services.ctx)?;
            self.look();
        }
        let inserts = is_full.then_some(inserts);
        Ok(self.known.add(search, reach, inserts))
    }

    /// Takes boxes until a column that begins at `from` is too long or something ends it, and
    /// returns this joint.
    fn load_column(
        &mut self,
        from: usize,
        longest: Mpt,
        list: &mut List<BlockItem>,
        source: &mut dyn BlockSource,
        cx: &mut LayoutContext<'_>,
    ) -> Result<usize> {
        let mut end = from + 1;
        loop {
            self.look();
            self.fill(list, source, cx, |l| end < l.len())?;
            if self.is_cut_off
                || end >= list.len()
                || columns::is_stop(list, end)
                || is_too_long(list, from, end, longest)
            {
                return Ok(end.min(list.len()));
            }
            end += 1;
        }
    }

    /// Divides the text of pages that are final among their columns. If a column ends beside a
    /// float, these are only the parts up to there, and the search goes on behind them.
    pub(super) fn divide(
        &mut self,
        pages: Vec<Chosen>,
        list: &List<BlockItem>,
        parts: &dyn Parts,
        ctx: &Context,
    ) -> Result<Vec<Chosen>> {
        let is_hurried = std::mem::take(&mut self.is_hurried);
        self.known.end_page();
        let mut chosen = Vec::with_capacity(pages.len());
        for (page, passed) in pages.into_iter().zip(std::mem::take(&mut self.passed)) {
            let sheet = parts.sheet(page.place, page.last);
            let start = passed.begun.map(|begun| begun.start);
            let start = start.unwrap_or(Start::page(page.from));
            let has_sections = || (page.from + 1..page.to).any(|joint| is_section(list, joint));
            let trace = passed.step.text.as_ref().map(|text| &text.trace);
            let is_narrow = trace.is_some_and(|trace| trace.is_narrow()) || is_hurried;
            if is_narrow && self.narrow.is_none_or(|last| last < page.place.page) {
                self.narrow = Some(page.place.page);
                self.faults.push(Fault::ManyColumns(page.from));
            }
            let is_plain = sheet.columns == 1 && !has_sections();
            if is_plain || page.from == page.to {
                self.note_faults(&passed.from, &passed.step, false);
                chosen.push(page);
                continue;
            }
            let mut pieces = if sheet.columns == 1 {
                sections(list, &page)
            } else {
                let Some(text) = &passed.step.text else {
                    let message = "a page was not divided among its columns";
                    return Err(FopError::Layout(message.into()));
                };
                let known = &mut self.known;
                arrange(
                    list,
                    (&text.trace, known),
                    (page.to, text.cost, text.height),
                    passed.step.room,
                    ctx,
                )?
            };
            let is_cut =
                |pair: &[Piece]| pair[1].column > pair[0].column && is_to_remake(list, pair[0].to);
            let cut = pieces.windows(2).position(is_cut);
            if let Some(cut) = cut {
                pieces.truncate(cut + 1);
            } else {
                self.note_faults(&passed.from, &passed.step, sheet.columns > 1);
            }
            let count = pieces.len();
            for (number, piece) in pieces.iter().enumerate() {
                let ends_page = cut.is_none() && number + 1 == count;
                if sheet.columns > 1 {
                    self.note_piece(piece, ends_page, list);
                }
                let none = |range: InsertRange| InsertRange {
                    from: range.from,
                    to: range.from,
                };
                chosen.push(Chosen {
                    from: piece.from,
                    to: piece.to,
                    place: Place {
                        page: page.place.page,
                        column: piece.column,
                        used: piece.used,
                        notes: sheet.len - passed.step.room,
                    },
                    columns: piece.columns,
                    ends_page,
                    height: 0,
                    ratio: piece.ratio as f32,
                    inserts: if ends_page {
                        page.inserts
                    } else {
                        none(page.inserts)
                    },
                    floats: if ends_page {
                        page.floats
                    } else {
                        none(page.floats)
                    },
                    repeat: piece.repeat,
                    last: page.last && ends_page,
                });
            }
            if let Some(last) = pieces.last().filter(|_| cut.is_some()) {
                let start = begin_after(list, &pieces, last, start);
                self.go_on_inside(start, &passed, list, parts);
                break;
            }
        }
        Ok(chosen)
    }

    /// Makes a place in the middle of a page the only state.
    fn go_on_inside(
        &mut self,
        start: Start,
        passed: &Passed,
        list: &List<BlockItem>,
        parts: &dyn Parts,
    ) {
        let from = &passed.from;
        let cited = passed.begun.map(|begun| begun.cited);
        self.inside = Some(Begun {
            start,
            cited: cited.unwrap_or(list.cited(from.joint)),
        });
        let sheets = [false, true].map(|last| parts.sheet(from.place, last));
        if (sheets[0].measure, sheets[0].columns) != (sheets[1].measure, sheets[1].columns) {
            // The columns that are final have another width.
            self.refused = Some(from.place.page);
        }
        (self.unsure, self.too_much) = (false, None);
        self.nodes = vec![Node {
            joint: start.joint,
            cost: Cost::default(),
            depth: 0,
            previous: 0,
            first: 0,
            ..from.clone()
        }];
        self.open.clear();
        let key = self.key(self.nodes[0].begins(), list, parts);
        self.open.insert(key, 0);
    }

    /// Notes what is wrong with a column.
    fn note_piece(&mut self, piece: &Piece, ends_page: bool, list: &List<BlockItem>) {
        if piece.overflow > 0 {
            self.faults
                .push(Fault::Overflow(piece.from, piece.overflow));
        }
        if !piece.repeat {
            self.faults.push(Fault::HeaderNotRepeated(piece.from));
        }
        let cost = list.joint(piece.to).map(|joint| joint.cost);
        let cost = cost.filter(|cost| !ends_page && !cost.section);
        if cost.is_some_and(|cost| cost.forced == BreakTo::None && cost.column.always > 0) {
            self.faults.push(Fault::KeepBroken(piece.to));
        }
    }
}

/// The last joint that a way goes to, or the first one if there is none
fn farthest(found: &Found, from: usize) -> usize {
    let joints = found.ways.iter().map(|way| way.to);
    joints.max().unwrap_or(from)
}

/// How many of the last joints are always kept if only some of the ways are
const LAST: usize = 4;

/// Those of the ways to end a page that are of use if there are so many: the last ones up to one
/// of these joints, and earlier ones that cost less if at most half a column is empty then or if
/// no keep is against the end of the page. Besides, all whose text is at most as high as `least`.
fn near(found: &Found, joints: &[usize], least: Mpt, room: Room, list: &List<BlockItem>) -> Found {
    let from = found.trace.start().joint;
    let mut is_kept = vec![false; found.ways.len()];
    for &joint in joints {
        let (mut last, mut count) = (None, 0);
        let mut cheapest: Option<Cost> = None;
        let before = found.ways.iter().zip(&mut is_kept).rev();
        for (way, is_kept) in before.filter(|(way, _)| way.to <= joint) {
            if last.replace(way.to) != Some(way.to) {
                count += 1;
            }
            let end = list.joint(way.to).map(|joint| joint.cost);
            let end = end.filter(|end| end.forced == BreakTo::None);
            let end = end.map_or_else(Cost::default, |end| Cost {
                always: u32::from(end.page.always),
                keeps: end.page.integers,
                lines: u32::from(end.lines),
                ..Cost::default()
            });
            let is_far = list.extent(way.to, joint).min > room.page / 2;
            let cost = way.cost + end;
            let is_cheaper = cheapest.is_none_or(|cheapest| cost < cheapest);
            if count <= LAST || is_cheaper && (!is_far || end.always == 0) {
                *is_kept = true;
            }
            if is_cheaper {
                cheapest = Some(cost);
            }
            if is_far && end.always == 0 {
                break;
            }
        }
    }
    let ways = found.ways.iter().zip(is_kept);
    let ways = ways
        .filter(|(way, is_kept)| *is_kept || least > 0 && list.extent(from, way.to).min <= least);
    Found {
        ways: ways.map(|(way, _)| *way).collect(),
        ..found.clone()
    }
}

/// The room that the footnotes and before-floats take that wait from two places on and are due
/// up to a joint, or that of so many of them that nothing else fits a page of this length
fn due(
    list: &List<BlockItem>,
    inserts: &Inserts,
    [notes, floats]: [InsertAt; 2],
    to: usize,
    len: Mpt,
) -> Mpt {
    let (note, float) = (InsertKind::Footnote, InsertKind::BeforeFloat);
    taken(&inserts.notes, note, notes, list.cited(to), len)
        + taken(&inserts.floats, float, floats, list.floated(to), len)
}

/// The room that the footnotes or before-floats take that wait from a place on and are due
/// before `due`, or that of so many of them that nothing else fits a page of this length
fn taken(series: &Series, kind: InsertKind, (first, start): InsertAt, due: u32, len: Mpt) -> Mpt {
    let mut height = 0;
    for number in first..due {
        work(1);
        let (is_first, start) = (number == first, if number == first { start } else { 0 });
        height += series.rest(number, start as usize);
        if !is_first || kind == InsertKind::Footnote {
            height += series.space((number, start), is_first);
        }
        if height > len {
            break;
        }
    }
    match kind {
        _ if first >= due => 0,
        InsertKind::Footnote => height + series.separator,
        InsertKind::BeforeFloat => height + series.separator + series.space_after(due - 1),
    }
}

/// The sections of a page with one column. They stand in different reference-areas.
fn sections(list: &List<BlockItem>, page: &Chosen) -> Vec<Piece> {
    let mut pieces = Vec::new();
    let (mut from, mut used) = (page.from, 0);
    for to in from + 1..=page.to {
        if to == page.to || is_section(list, to) {
            pieces.push(Piece {
                from,
                to,
                column: 0,
                columns: 1,
                used,
                ratio: page.ratio.into(),
                repeat: page.repeat,
                overflow: 0,
            });
            used += height(list, &Chosen { from, to, ..*page });
            from = to;
        }
    }
    pieces
}

/// Where the page goes on after the last of these columns
fn begin_after(list: &List<BlockItem>, pieces: &[Piece], last: &Piece, start: Start) -> Start {
    let mut next = Start {
        joint: last.to,
        column: last.column + 1,
        used: last.used,
        tallest: 0,
        text: 0,
    };
    if start.column > 0 && last.used == start.used {
        (next.tallest, next.text) = (start.tallest, start.text);
    }
    for piece in pieces.iter().filter(|piece| piece.used == last.used) {
        let mut len = list.extent(piece.from, piece.to);
        if !piece.repeat {
            for (joint, side) in [(piece.from, 1), (piece.to, 0)] {
                let joint = list.joint(joint);
                len = len - joint.map_or(Elastic::ZERO, |joint| joint.repeated[side]);
            }
        }
        let len = len.at(piece.ratio);
        next.tallest = next.tallest.max(len);
        next.text += len;
    }
    next
}
