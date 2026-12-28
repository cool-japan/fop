//! The parts of composite glyphs

use super::{needed, table, IN_VAIN};
use crate::embed::{damaged, u16_at};
use crate::EmbedError;
use read_fonts::tables::loca::Loca;
use read_fonts::{FontRef, ReadError};
use subsetter::GlyphRemapper;

#[derive(Clone, Copy, Debug)]
enum State {
    New,
    /// The current glyph is a part of it
    Open,
    Done,
    /// It is damaged, or one of its parts is.
    Bad,
}

/// Adds the glyphs that composite glyphs are made of, in a fixed order.
///
/// `subsetter` would do it as well, but it reads a glyph again for each place
/// that uses it, and it panics if there are 65536 of them. `loca` is the table of
/// that name, which can differ from that of the font.
pub(super) fn add_components(
    tables: &FontRef<'_>,
    loca: &[u8],
    glyphs: &mut GlyphRemapper,
) -> Result<(), EmbedError> {
    let used: Vec<u16> = glyphs.remapped_gids().collect();
    let outlines = Outlines::read(tables, loca)?;
    let mut visited = Visited::new(tables);
    for glyph in used {
        visited.visit(&outlines, glyph, |glyph| {
            glyphs.remap(glyph);
        })?;
    }
    Ok(())
}

/// The outlines of a font by glyph
pub(super) struct Outlines<'a> {
    count: u16,
    loca: Loca<'a>,
    glyf: &'a [u8],
}

impl<'a> Outlines<'a> {
    pub(super) fn read(tables: &FontRef<'a>, loca: &'a [u8]) -> Result<Self, EmbedError> {
        let short = |what: &str| damaged(format!("the table \"{what}\" is cut off"));
        let read = |error: ReadError| damaged(error.to_string());
        let long = u16_at(needed(tables, b"head")?, 50).ok_or_else(|| short("head"))?;
        // Readers do not agree on what other values mean.
        if long > 1 {
            return Err(damaged("the format of the table \"loca\" is unknown"));
        }
        Ok(Self {
            count: u16_at(needed(tables, b"maxp")?, 4).ok_or_else(|| short("maxp"))?,
            loca: Loca::read(loca.into(), long == 1).map_err(read)?,
            glyf: needed(tables, b"glyf")?,
        })
    }

    /// The bytes of a glyph, `None` if the table does not have them
    fn data(&self, glyph: u16) -> Option<&'a [u8]> {
        let at = usize::from(glyph);
        let offset = |at: usize| self.loca.get_raw(at).map(|offset| offset as usize);
        self.glyf.get(offset(at)?..offset(at + 1)?)
    }

    /// The number of its bytes
    fn size(&self, glyph: u16) -> usize {
        self.data(glyph).map_or(0, <[u8]>::len)
    }

    /// The parts of a glyph from the last one to the first one
    fn parts(&self, glyph: u16) -> Result<Vec<u16>, EmbedError> {
        let cut_off = || damaged(format!("the outline of glyph {glyph} is cut off"));
        let data = self.data(glyph).ok_or_else(cut_off)?;
        let Some(contours) = u16_at(data, 0) else {
            return if data.is_empty() {
                Ok(Vec::new())
            } else {
                Err(cut_off())
            };
        };
        if contours & 0x8000 == 0 {
            is_simple_whole(data, contours).ok_or_else(cut_off)?;
            return Ok(Vec::new());
        }
        let mut parts = composite_parts(data).ok_or_else(cut_off)?;
        if parts.iter().any(|&part| part >= self.count) {
            let message = format!("glyph {glyph} has a part that does not exist");
            return Err(damaged(message));
        }
        parts.reverse();
        Ok(parts)
    }
}

/// The parts of a composite glyph, `None` if the data ends too early. `subsetter`
/// reads the same bytes and gives up the font then.
fn composite_parts(data: &[u8]) -> Option<Vec<u16>> {
    const WORDS: u16 = 0x0001;
    const SCALE: u16 = 0x0008;
    const MORE: u16 = 0x0020;
    const TWO_SCALES: u16 = 0x0040;
    const MATRIX: u16 = 0x0080;

    let mut parts = Vec::new();
    // After the number of contours and the box
    let mut at = 10;
    loop {
        let flags = u16_at(data, at)?;
        parts.push(u16_at(data, at + 2)?);
        at += if flags & WORDS != 0 { 8 } else { 6 };
        at += match flags {
            _ if flags & SCALE != 0 => 2,
            _ if flags & TWO_SCALES != 0 => 4,
            _ if flags & MATRIX != 0 => 8,
            _ => 0,
        };
        if at > data.len() {
            return None;
        }
        if flags & MORE == 0 {
            return Some(parts);
        }
    }
}

/// `None` if the data of a glyph with contours of its own ends before the last point.
/// Readers of a PDF file show nothing then.
fn is_simple_whole(data: &[u8], contours: u16) -> Option<()> {
    const SHORT_X: u8 = 0x02;
    const SHORT_Y: u8 = 0x04;
    const REPEAT: u8 = 0x08;
    const SAME_X: u8 = 0x10;
    const SAME_Y: u8 = 0x20;

    let Some(last) = usize::from(contours).checked_sub(1) else {
        return Some(());
    };
    let points = usize::from(u16_at(data, 10 + 2 * last)?) + 1;
    let at = 12 + 2 * last;
    let mut at = at + 2 + usize::from(u16_at(data, at)?);
    let (mut seen, mut coordinates) = (0, 0);
    while seen < points {
        let flags = *data.get(at)?;
        at += 1;
        let mut count = 1;
        if flags & REPEAT != 0 {
            count += usize::from(*data.get(at)?);
            at += 1;
        }
        let bytes = |short, same| match (flags & short != 0, flags & same != 0) {
            (true, _) => 1,
            (false, true) => 0,
            (false, false) => 2,
        };
        // A repetition may go beyond the last point.
        let count = count.min(points - seen);
        coordinates += count * (bytes(SHORT_X, SAME_X) + bytes(SHORT_Y, SAME_Y));
        seen += count;
    }
    (at + coordinates <= data.len()).then_some(())
}

/// The glyphs that were visited, so that each of them is read once
#[derive(Clone, Debug)]
pub(super) struct Visited {
    states: Vec<State>,
    /// Bytes that further outlines may have. Glyphs do not overlap, so together
    /// they are not larger than the table.
    left: usize,
    /// Bytes that damaged glyphs may have before they count as well
    in_vain: usize,
}

impl Visited {
    pub(super) fn new(tables: &FontRef<'_>) -> Self {
        let left = table(tables, b"glyf").map_or(0, <[u8]>::len);
        Self {
            states: vec![State::New; 1 << 16],
            left,
            in_vain: left.saturating_mul(IN_VAIN),
        }
    }

    /// Calls `each` for the glyph and its parts, each before its own parts and once.
    /// Fails if one of them is damaged. After that the others can still be visited.
    pub(super) fn visit(
        &mut self,
        outlines: &Outlines<'_>,
        glyph: u16,
        each: impl FnMut(u16),
    ) -> Result<(), EmbedError> {
        // The glyphs from this one down to the current one, with the parts that
        // were not visited yet, the first one last
        let mut open = Vec::new();
        let result = self.visit_open(outlines, glyph, &mut open, each);
        for (glyph, _) in open {
            self.states[usize::from(glyph)] = State::Bad;
            // It is not in the subset, so others can have its place.
            let size = outlines.size(glyph);
            if let Some(in_vain) = self.in_vain.checked_sub(size) {
                self.in_vain = in_vain;
                self.left += size;
            }
        }
        result
    }

    fn visit_open(
        &mut self,
        outlines: &Outlines<'_>,
        glyph: u16,
        open: &mut Vec<(u16, Vec<u16>)>,
        mut each: impl FnMut(u16),
    ) -> Result<(), EmbedError> {
        let mut next = Some(glyph);
        loop {
            if let Some(glyph) = next {
                match self.states[usize::from(glyph)] {
                    State::Done => {}
                    State::Open => {
                        return Err(damaged(format!("glyph {glyph} is a part of itself")));
                    }
                    State::Bad => {
                        return Err(damaged(format!("glyph {glyph} is damaged")));
                    }
                    State::New => {
                        let left = self.left.checked_sub(outlines.size(glyph));
                        self.left =
                            left.ok_or_else(|| damaged("the outlines of glyphs overlap"))?;
                        self.states[usize::from(glyph)] = State::Open;
                        open.push((glyph, Vec::new()));
                        each(glyph);
                        let parts = outlines.parts(glyph)?;
                        if let Some(last) = open.last_mut() {
                            last.1 = parts;
                        }
                    }
                }
            }
            let Some((glyph, parts)) = open.last_mut() else {
                break;
            };
            next = parts.pop();
            if next.is_none() {
                self.states[usize::from(*glyph)] = State::Done;
                open.pop();
            }
        }
        Ok(())
    }
}

/// Takes the outline away from `.notdef`: it begins where the next glyph begins.
pub(super) fn without_notdef(head: &[u8], loca: &mut [u8]) {
    let size = if u16_at(head, 50) == Some(1) { 4 } else { 2 };
    if let Some((first, rest)) = loca.split_at_mut_checked(size) {
        if let Some(second) = rest.get(..size) {
            first.copy_from_slice(second);
        }
    }
}
