//! The parts of composite glyphs

use super::needed;
use crate::embed::{damaged, u16_at};
use crate::EmbedError;
use read_fonts::tables::glyf::{Glyf, Glyph};
use read_fonts::tables::loca::Loca;
use read_fonts::{FontRead, FontRef, ReadError};
use subsetter::GlyphRemapper;

#[derive(Clone, Copy)]
enum State {
    New,
    /// The current glyph is a part of it
    Open,
    Done,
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
    visit(tables, loca, &used, |glyph| {
        glyphs.remap(glyph);
    })
}

/// Calls `each` for the glyphs and their parts, each before its own parts and once.
/// Fails if one of them is damaged.
pub(super) fn visit(
    tables: &FontRef<'_>,
    loca: &[u8],
    used: &[u16],
    mut each: impl FnMut(u16),
) -> Result<(), EmbedError> {
    let short = |what: &str| damaged(format!("the table \"{what}\" is cut off"));
    let read = |error: ReadError| damaged(error.to_string());
    let count = u16_at(needed(tables, b"maxp")?, 4).ok_or_else(|| short("maxp"))?;
    let long = u16_at(needed(tables, b"head")?, 50).ok_or_else(|| short("head"))?;
    // Readers do not agree on what other values mean.
    if long > 1 {
        return Err(damaged("the format of the table \"loca\" is unknown"));
    }
    let loca = Loca::read(loca.into(), long == 1).map_err(read)?;
    let outlines = needed(tables, b"glyf")?;
    let glyf = Glyf::read(outlines.into()).map_err(read)?;
    // Glyphs do not overlap, so together they are not larger than the table.
    let mut left = outlines.len();

    let mut states = vec![State::New; 1 << 16];
    for &glyph in used {
        // The glyphs from this one down to the current one, with the parts that
        // were not visited yet, the first one last
        let mut open: Vec<(u16, Vec<u16>)> = Vec::new();
        let mut next = Some(glyph);
        loop {
            if let Some(glyph) = next {
                match states[usize::from(glyph)] {
                    State::Done => {}
                    State::Open => {
                        return Err(damaged(format!("glyph {glyph} is a part of itself")));
                    }
                    State::New => {
                        states[usize::from(glyph)] = State::Open;
                        each(glyph);
                        let offset = |at: usize| loca.get_raw(at).unwrap_or(0) as usize;
                        let at = usize::from(glyph);
                        let size = offset(at + 1).saturating_sub(offset(at));
                        left = left
                            .checked_sub(size)
                            .ok_or_else(|| damaged("the outlines of glyphs overlap"))?;
                        open.push((glyph, parts(glyph, count, &loca, &glyf)?));
                    }
                }
            }
            let Some((glyph, parts)) = open.last_mut() else {
                break;
            };
            next = parts.pop();
            if next.is_none() {
                states[usize::from(*glyph)] = State::Done;
                open.pop();
            }
        }
    }
    Ok(())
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

/// The parts of a glyph from the last one to the first one
fn parts(glyph: u16, count: u16, loca: &Loca<'_>, glyf: &Glyf<'_>) -> Result<Vec<u16>, EmbedError> {
    let data = loca
        .get_glyf(glyph.into(), glyf)
        .map_err(|error| damaged(format!("glyph {glyph}: {error}")))?;
    let Some(Glyph::Composite(composite)) = data else {
        return Ok(Vec::new());
    };
    let mut parts = Vec::new();
    for part in composite.components() {
        let part = u16::try_from(part.glyph.to_u32()).ok();
        match part.filter(|&part| part < count) {
            Some(part) => parts.push(part),
            None => {
                let message = format!("glyph {glyph} has a part that does not exist");
                return Err(damaged(message));
            }
        }
    }
    parts.reverse();
    Ok(parts)
}
