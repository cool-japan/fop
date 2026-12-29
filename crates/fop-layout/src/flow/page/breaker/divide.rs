//! Pages with several columns: what fits them, and which boxes are in which column

use super::{
    is_section, is_to_remake, is_too_long, Begun, Chosen, Cost, Fault, Node, PageBreaker, Parts,
    Passed, Place, Sheet,
};
use crate::flow::block::{BlockItem, BlockSource};
use crate::flow::build::height;
use crate::flow::element::{BreakTo, Elastic, List};
use crate::flow::page::columns::{self, arrange, Found, Piece, Reach, Room, Search, Start};
use crate::flow::page::inserts::InsertRange;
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
        [normal, last]: [Sheet; 2],
        list: &mut List<BlockItem>,
        source: &mut dyn BlockSource,
        cx: &mut LayoutContext<'_>,
    ) -> Result<[Found; 2]> {
        let is_other = last.measure != self.measure;
        // What is laid out for a last page is not laid out again inside of it.
        let is_final = normal.measure != self.measure;
        let ways = self.ways(start, normal.room(is_final), list, source, cx)?;
        if normal == last {
            return Ok([ways.clone(), ways]);
        }
        let len = self.room(last);
        let room = Room {
            len,
            ..last.room(is_other)
        };
        let others = self.ways(start, room, list, source, cx)?;
        Ok([ways, others])
    }

    /// The ways to end a page of one kind
    pub(super) fn ways(
        &mut self,
        start: Start,
        room: Room,
        list: &mut List<BlockItem>,
        source: &mut dyn BlockSource,
        cx: &mut LayoutContext<'_>,
    ) -> Result<Found> {
        // The first box tells how many columns it has.
        self.fill(list, source, cx, |l| start.joint < l.len())?;
        self.known.drop_before(self.nodes[0].joint);
        if let Some(known) = self.known.find(start, room).filter(|_| !self.is_cut_off) {
            self.look();
            return Ok(known);
        }
        let mut search = Search::new(start, room);
        let mut reach = start.joint + 1;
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
            }
            if self.is_cut_off {
                return Ok(search.end(reach));
            }
            let joint = reach;
            let looked = (section, Reach { joint, column });
            search.look(list, looked, &mut self.known, cx.services.ctx)?;
            self.look();
        }
        Ok(self.known.add(search, reach))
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
        let mut chosen = Vec::with_capacity(pages.len());
        for (page, passed) in pages.into_iter().zip(std::mem::take(&mut self.passed)) {
            let sheet = parts.sheet(page.place, page.last);
            let start = passed.begun.map(|begun| begun.start);
            let start = start.unwrap_or(Start::page(page.from));
            let has_sections = || (page.from + 1..page.to).any(|joint| is_section(list, joint));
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
