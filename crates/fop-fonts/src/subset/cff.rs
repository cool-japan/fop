//! Checks a CFF program before `subsetter` rewrites it
//!
//! `subsetter` 0.2.6 replaces calls of subroutines by their content without a
//! limit, so a few hundred bytes can ask for any amount of memory. It panics for
//! real numbers beyond the range of `f32` and for 256 font dictionaries. The
//! check reads the program the same way (Adobe Technical Notes 5176 and 5177),
//! and it is stricter where the two could disagree.

use super::IN_VAIN;
use crate::embed::{damaged, u16_at};
use crate::EmbedError;

/// Numbers, operators and bytes of masks in all glyphs together, after subroutines were put in:
/// this many, and [`STEPS_PER_BYTE`] for each byte of the program
const FREE_STEPS: usize = 1 << 20;
/// Complete fonts have up to 1.7 (440 fonts measured).
const STEPS_PER_BYTE: usize = 4;
/// All glyphs of Noto Serif CJK have 31 million. `subsetter` keeps about 24 bytes
/// for each.
const MAX_STEPS: usize = 1 << 26;
/// Nesting of subroutines (Technical Note 5177, appendix B)
const MAX_DEPTH: u8 = 10;
/// Operands of a charstring and of a dictionary
const MAX_OPERANDS: usize = 48;
/// Subroutines of all font dictionaries together
const MAX_SUBROUTINES: usize = 1 << 20;
/// `subsetter` searches the ranges of glyphs with the same font dictionary from the
/// first one, for each glyph. All of Noto Serif CJK takes 5 million steps.
const MAX_RANGE_STEPS: usize = 1 << 28;
/// Bytes of a private dictionary; real ones have about 100.
const MAX_PRIVATE: usize = 1 << 16;
/// Far beyond any useful number, and far enough from the end of `f32` that
/// products with 1000 stay finite.
const MAX_REAL: f32 = 1e30;

// Operators of dictionaries; those of two bytes have 12 as the first one.
const CHAR_STRINGS: u16 = 17;
const PRIVATE: u16 = 18;
const SUBRS: u16 = 19;
const FONT_MATRIX: u16 = 0x0C07;
const ROS: u16 = 0x0C1E;
const FD_ARRAY: u16 = 0x0C24;
const FD_SELECT: u16 = 0x0C25;

/// Fails if the program has another number of units per em than the font.
///
/// A font file is drawn by the number in its table `head`, but in a PDF file the
/// matrices of the program are all there is, and without any it is 1000. The glyphs
/// would have another size than their advances.
pub(super) fn check_scale(cff: &[u8], units_per_em: u16) -> Result<(), EmbedError> {
    let Dictionaries { top, fonts, .. } = Dictionaries::read(cff)?;
    let scale = |dictionary: &Dictionary| dictionary.get(FONT_MATRIX)?.first().copied();
    let fits = |font: Option<f64>| {
        let scale = match scale(&top) {
            Some(scale) => scale * font.unwrap_or(1.0),
            None => font.unwrap_or(0.001),
        };
        // Some fonts give few digits.
        (scale * f64::from(units_per_em) - 1.0).abs() < 0.01
    };
    // Single font dictionaries may have a scale of their own.
    let fits = match &fonts {
        Some(fonts) => fonts.is_empty() || fonts.iter().any(|font| fits(scale(font))),
        None => fits(None),
    };
    if fits {
        Ok(())
    } else {
        Err(EmbedError::Unsupported(
            "a CFF program for another number of units per em",
        ))
    }
}

/// Fails if the program is damaged, or if one of the glyphs is or needs too much.
pub(super) fn check(cff: &[u8], glyphs: impl Iterator<Item = u16>) -> Result<(), EmbedError> {
    let font = Font::read(cff)?;
    let mut limits = Limits::new(cff.len());
    for glyph in glyphs {
        limits.check(&font, glyph)?;
    }
    Ok(())
}

/// What is left for further glyphs
#[derive(Clone, Copy, Debug)]
pub(super) struct Limits {
    steps: usize,
    range_steps: usize,
    /// Steps that damaged glyphs may take in vain before they count as well
    in_vain: usize,
}

impl Limits {
    pub(super) fn new(length: usize) -> Self {
        let steps = (FREE_STEPS + STEPS_PER_BYTE * length).min(MAX_STEPS);
        Self {
            steps,
            range_steps: MAX_RANGE_STEPS,
            in_vain: steps.saturating_mul(IN_VAIN),
        }
    }

    /// Calls `each` for the damaged ones of the glyphs. All others are good together,
    /// also with those of earlier calls.
    ///
    /// # Errors
    ///
    /// Fails if the program itself is damaged.
    pub(super) fn sort_out(
        &mut self,
        cff: &[u8],
        glyphs: impl Iterator<Item = u16>,
        mut each: impl FnMut(u16, EmbedError),
    ) -> Result<(), EmbedError> {
        let font = Font::read(cff)?;
        for glyph in glyphs {
            let before = self.steps;
            if let Err(error) = self.check(&font, glyph) {
                // It is not in the subset, so others can have its steps.
                if let Some(in_vain) = self.in_vain.checked_sub(before - self.steps) {
                    self.in_vain = in_vain;
                    self.steps = before;
                }
                each(glyph, error);
            }
        }
        Ok(())
    }

    fn check(&mut self, font: &Font<'_>, glyph: u16) -> Result<(), EmbedError> {
        self.range_steps = self
            .range_steps
            .checked_sub(font.select.steps(glyph))
            .ok_or_else(|| damaged("its list of font dictionaries is too long"))?;
        let error = |what: &str| damaged(format!("glyph {glyph}: {what}"));
        let program = font.char_strings.get(usize::from(glyph));
        let program = program.ok_or_else(|| error("it has no outline"))?;
        let subroutines = font
            .select
            .dictionary(glyph)
            .and_then(|dictionary| font.subroutines.get(dictionary))
            .ok_or_else(|| error("it has no font dictionary"))?;
        let mut run = Run {
            global: &font.global,
            local: subroutines,
            stack: Vec::with_capacity(MAX_OPERANDS),
            hints: 0,
            mask_bytes: 0,
            steps: &mut self.steps,
        };
        match run.program(program, 0) {
            Ok(_) => Ok(()),
            Err(Stop::Seac) => Err(EmbedError::Unsupported(
                "a glyph made of two others by \"endchar\"",
            )),
            Err(Stop::TooLarge) => Err(damaged("its outlines are too large")),
            Err(Stop::Damaged(what)) => Err(error(what)),
        }
    }
}

/// Takes the outline away from `.notdef`: the first thing in it is its end.
pub(super) fn without_notdef(cff: &mut [u8]) -> Result<(), EmbedError> {
    const ENDCHAR: u8 = 14;
    let start = {
        let Dictionaries { top, .. } = Dictionaries::read(cff)?;
        let index = top.offset(CHAR_STRINGS).ok_or_else(broken)?;
        let list = cff.get(index..).and_then(Index::read);
        let (list, _) = list.ok_or_else(broken)?;
        // An empty one is no outline either.
        let first = list.get(0).filter(|program| !program.is_empty());
        let offset = first.and_then(|_| list.offset(0));
        offset.map(|at| index + 3 + (list.count + 1) * list.offset_size + at)
    };
    if let Some(byte) = start.and_then(|at| cff.get_mut(at)) {
        *byte = ENDCHAR;
    }
    Ok(())
}

/// The dictionaries that describe the program, and what is found on the way to them
struct Dictionaries<'a> {
    top: Dictionary,
    /// Only a program with CIDs has them.
    fonts: Option<Vec<Dictionary>>,
    global: Index<'a>,
}

impl<'a> Dictionaries<'a> {
    fn read(cff: &'a [u8]) -> Result<Self, EmbedError> {
        if cff.first() != Some(&1) {
            return Err(damaged("the CFF program has an unknown version"));
        }
        let header = usize::from(*cff.get(2).ok_or_else(broken)?);
        let rest = cff.get(header..).ok_or_else(broken)?;
        let (_names, rest) = Index::read(rest).ok_or_else(broken)?;
        let (top, rest) = Index::read(rest).ok_or_else(broken)?;
        // Not used here, but `subsetter` copies strings; none may contain another.
        let (_strings, rest) = Index::read(rest).ok_or_else(broken)?;
        let (global, _) = Index::read(rest).ok_or_else(broken)?;
        let top = Dictionary::read(top.get(0).ok_or_else(broken)?)?;
        let mut fonts = None;
        if top.get(ROS).is_some() {
            let array = Index::at(cff, &top, FD_ARRAY).ok_or_else(broken)?;
            if array.count > 255 {
                return Err(damaged("the CFF program has too many font dictionaries"));
            }
            let read = |data| Dictionary::read(data);
            fonts = Some(
                array
                    .all()
                    .into_iter()
                    .map(read)
                    .collect::<Result<_, _>>()?,
            );
        }
        Ok(Self { top, fonts, global })
    }
}

fn broken() -> EmbedError {
    damaged("the CFF program is cut off or has wrong offsets")
}

struct Font<'a> {
    global: Vec<&'a [u8]>,
    char_strings: Index<'a>,
    /// By font dictionary; a font without CIDs has one.
    subroutines: Vec<Vec<&'a [u8]>>,
    select: Select<'a>,
}

impl<'a> Font<'a> {
    fn read(cff: &'a [u8]) -> Result<Self, EmbedError> {
        let Dictionaries { top, fonts, global } = Dictionaries::read(cff)?;
        let char_strings = Index::at(cff, &top, CHAR_STRINGS).ok_or_else(broken)?;
        let (dictionaries, select) = if let Some(fonts) = fonts {
            let select = top.offset(FD_SELECT).and_then(|at| cff.get(at..));
            let select = Select::read(select.ok_or_else(broken)?, char_strings.count);
            (fonts, select.ok_or_else(broken)?)
        } else {
            (vec![top], Select::One)
        };
        let mut subroutines = Vec::new();
        let mut count = 0;
        for dictionary in dictionaries {
            let local = private_subroutines(cff, &dictionary)?;
            count += local.len();
            if count > MAX_SUBROUTINES {
                return Err(damaged("the CFF program has too many subroutines"));
            }
            subroutines.push(local);
        }
        Ok(Self {
            global: global.all(),
            char_strings,
            subroutines,
            select,
        })
    }
}

fn private_subroutines<'a>(
    cff: &'a [u8],
    dictionary: &Dictionary,
) -> Result<Vec<&'a [u8]>, EmbedError> {
    let Some(private) = dictionary.get(PRIVATE) else {
        return Ok(Vec::new());
    };
    let wrong = || damaged("a private dictionary of the CFF program is missing");
    let &[size, start] = private else {
        return Err(wrong());
    };
    let (size, start) = (offset(size), offset(start));
    let (size, start) = size.zip(start).ok_or_else(wrong)?;
    let data = cff.get(start..).and_then(|data| data.get(..size));
    let data = data.filter(|data| data.len() <= MAX_PRIVATE);
    let private = Dictionary::read(data.ok_or_else(wrong)?)?;
    if private.get(SUBRS).is_none() {
        return Ok(Vec::new());
    }
    private
        .offset(SUBRS)
        .and_then(|at| cff.get(start..)?.get(at..))
        .and_then(Index::read)
        .map(|(index, _)| index.all())
        .ok_or_else(|| damaged("the subroutines of the CFF program are missing"))
}

/// A list of byte strings, one after the other
struct Index<'a> {
    count: usize,
    offset_size: usize,
    offsets: &'a [u8],
    data: &'a [u8],
}

impl<'a> Index<'a> {
    /// The list whose place a dictionary names
    fn at(cff: &'a [u8], dictionary: &Dictionary, operator: u16) -> Option<Self> {
        let data = cff.get(dictionary.offset(operator)?..)?;
        Some(Self::read(data)?.0)
    }

    /// The list at the start of `data`, and what follows it
    fn read(data: &'a [u8]) -> Option<(Self, &'a [u8])> {
        let count = usize::from(u16_at(data, 0)?);
        let mut index = Self {
            count,
            offset_size: 1,
            offsets: &[],
            data: &[],
        };
        if count == 0 {
            return Some((index, &data[2..]));
        }
        index.offset_size = usize::from(*data.get(2)?);
        if !(1..=4).contains(&index.offset_size) {
            return None;
        }
        let (offsets, rest) = data[3..].split_at_checked((count + 1) * index.offset_size)?;
        index.offsets = offsets;
        let (data, rest) = rest.split_at_checked(index.offset(count)?)?;
        index.data = data;
        // Else a small file could hold any number of large entries.
        let mut last = 0;
        for number in 0..=count {
            let offset = index.offset(number)?;
            if offset < last {
                return None;
            }
            last = offset;
        }
        Some((index, rest))
    }

    fn offset(&self, number: usize) -> Option<usize> {
        let at = number * self.offset_size;
        let bytes = self.offsets.get(at..at + self.offset_size)?;
        let value = bytes
            .iter()
            .fold(0, |value, &byte| value << 8 | u32::from(byte));
        // They count from the byte before the data.
        usize::try_from(value.checked_sub(1)?).ok()
    }

    fn get(&self, number: usize) -> Option<&'a [u8]> {
        if number >= self.count {
            return None;
        }
        self.data
            .get(self.offset(number)?..self.offset(number + 1)?)
    }

    fn all(&self) -> Vec<&'a [u8]> {
        (0..self.count)
            .filter_map(|number| self.get(number))
            .collect()
    }
}

/// Operators with their operands
struct Dictionary(Vec<(u16, Vec<f64>)>);

impl Dictionary {
    fn read(data: &[u8]) -> Result<Self, EmbedError> {
        Self::parse(data).ok_or_else(|| damaged("a dictionary of the CFF program is not correct"))
    }

    fn parse(data: &[u8]) -> Option<Self> {
        let mut entries: Vec<(u16, Vec<f64>)> = Vec::new();
        let mut operands = Vec::new();
        let mut rest = data;
        while let Some((&first, after)) = rest.split_first() {
            let value = match first {
                0..=27 | 31 | 255 => {
                    let mut operator = u16::from(first);
                    rest = after;
                    if first == 12 {
                        let (&second, after) = after.split_first()?;
                        operator = 0x0C00 | u16::from(second);
                        rest = after;
                    }
                    // Which of two would count is not defined.
                    if entries.iter().any(|&(known, _)| known == operator) {
                        return None;
                    }
                    entries.push((operator, std::mem::take(&mut operands)));
                    continue;
                }
                29 => {
                    let (value, after) = after.split_first_chunk()?;
                    rest = after;
                    i32::from_be_bytes(*value).into()
                }
                30 => {
                    let (value, after) = real(after)?;
                    rest = after;
                    value.into()
                }
                _ => {
                    let (value, after) = short_integer(rest)?;
                    rest = after;
                    value.into()
                }
            };
            if operands.len() == MAX_OPERANDS {
                return None;
            }
            operands.push(value);
        }
        Some(Self(entries))
    }

    fn get(&self, operator: u16) -> Option<&[f64]> {
        let mut entries = self.0.iter();
        let found = entries.find(|&&(known, _)| known == operator);
        found.map(|(_, operands)| operands.as_slice())
    }

    fn offset(&self, operator: u16) -> Option<usize> {
        match self.get(operator)? {
            &[value] => offset(value),
            _ => None,
        }
    }
}

fn offset(value: f64) -> Option<usize> {
    let allowed = value.fract() == 0.0 && (0.0..=f64::from(i32::MAX)).contains(&value);
    allowed.then_some(value as usize)
}

/// The integers of one to three bytes that dictionaries and glyphs share
fn short_integer(data: &[u8]) -> Option<(i32, &[u8])> {
    let (&first, rest) = data.split_first()?;
    let long = |sign: i32, start: u8| {
        let (&second, rest) = rest.split_first()?;
        let value = i32::from(first - start) * 256 + i32::from(second) + 108;
        Some((sign * value, rest))
    };
    match first {
        28 => {
            let (value, rest) = rest.split_first_chunk()?;
            Some((i16::from_be_bytes(*value).into(), rest))
        }
        32..=246 => Some((i32::from(first) - 139, rest)),
        247..=250 => long(1, 247),
        251..=254 => long(-1, 251),
        _ => None,
    }
}

/// A decimal number with a digit in each half byte
fn real(data: &[u8]) -> Option<(f32, &[u8])> {
    let mut text = String::new();
    for (position, &byte) in data.iter().enumerate() {
        for digit in [byte >> 4, byte & 15] {
            match digit {
                0..=9 => text.push(char::from(b'0' + digit)),
                10 => text.push('.'),
                11 => text.push('E'),
                12 => text.push_str("E-"),
                14 => text.push('-'),
                15 => {
                    let value: f32 = text.parse().ok()?;
                    let rest = data.get(position + 1..)?;
                    return (value.abs() <= MAX_REAL).then_some((value, rest));
                }
                _ => return None,
            }
        }
        if text.len() > 60 {
            return None;
        }
    }
    None
}

/// Which font dictionary a glyph uses
enum Select<'a> {
    /// The only one
    One,
    /// A byte per glyph
    Each(&'a [u8]),
    /// First glyphs and dictionaries, ascending from glyph 0, then the end
    Ranges(Vec<(u16, u8)>, u16),
}

impl<'a> Select<'a> {
    fn read(data: &'a [u8], glyphs: usize) -> Option<Self> {
        match data.first()? {
            0 => Some(Self::Each(data.get(1..1 + glyphs)?)),
            3 => {
                let count = usize::from(u16_at(data, 1)?);
                let ranges = data.get(3..3 + 3 * count)?.chunks_exact(3);
                let ranges = ranges.map(|r| (u16::from_be_bytes([r[0], r[1]]), r[2]));
                let ranges: Vec<_> = ranges.collect();
                let end = u16_at(data, 3 + 3 * count)?;
                let ascending = ranges.is_sorted_by(|a, b| a.0 < b.0);
                let last = ranges.last()?.0;
                (ascending && last < end).then_some(Self::Ranges(ranges, end))
            }
            _ => None,
        }
    }

    /// How many ranges are before the glyph
    fn steps(&self, glyph: u16) -> usize {
        match self {
            Self::One | Self::Each(_) => 0,
            Self::Ranges(ranges, _) => ranges.partition_point(|&(first, _)| first <= glyph),
        }
    }

    fn dictionary(&self, glyph: u16) -> Option<usize> {
        match self {
            Self::One => Some(0),
            Self::Each(numbers) => numbers.get(usize::from(glyph)).copied().map(usize::from),
            Self::Ranges(_, end) if glyph >= *end => None,
            Self::Ranges(ranges, _) => {
                let next = ranges.partition_point(|&(first, _)| first <= glyph);
                ranges
                    .get(next.checked_sub(1)?)
                    .map(|&(_, number)| number.into())
            }
        }
    }
}

enum Stop {
    /// `endchar` with the numbers of two glyphs to put together
    Seac,
    TooLarge,
    Damaged(&'static str),
}

/// One glyph while its subroutines are followed
struct Run<'a, 's> {
    global: &'a [&'a [u8]],
    local: &'a [&'a [u8]],
    /// Whole numbers; others cannot name a subroutine.
    stack: Vec<Option<i32>>,
    hints: u16,
    mask_bytes: usize,
    steps: &'s mut usize,
}

impl Run<'_, '_> {
    /// Returns whether the glyph ended.
    fn program(&mut self, mut code: &[u8], depth: u8) -> Result<bool, Stop> {
        const CUT_OFF: Stop = Stop::Damaged("its outline is cut off");
        if depth > MAX_DEPTH {
            return Err(Stop::Damaged("its subroutines are nested too deeply"));
        }
        while let Some((&first, after)) = code.split_first() {
            self.count_steps(1)?;
            if matches!(first, 28 | 32..) {
                let value = if first == 255 {
                    let (value, after) = after.split_first_chunk().ok_or(CUT_OFF)?;
                    code = after;
                    let value = i32::from_be_bytes(*value);
                    (value & 0xFFFF == 0).then_some(value >> 16)
                } else {
                    let (value, after) = short_integer(code).ok_or(CUT_OFF)?;
                    code = after;
                    Some(value)
                };
                if self.stack.len() == MAX_OPERANDS {
                    return Err(Stop::Damaged("its outline has too many operands"));
                }
                self.stack.push(value);
                continue;
            }
            code = after;
            match first {
                // hstem, vstem, hstemhm, vstemhm
                1 | 3 | 18 | 23 => self.count_hints()?,
                // Lines and curves
                4..=8 | 21 | 22 | 24..=27 | 30 | 31 => self.stack.clear(),
                // callsubr and callgsubr
                10 | 29 => {
                    let list = if first == 10 { self.local } else { self.global };
                    let program = subroutine(list, self.stack.pop().flatten());
                    let program = program.ok_or(Stop::Damaged("a subroutine is missing"))?;
                    if self.program(program, depth + 1)? {
                        return Ok(true);
                    }
                }
                // return
                11 => return Ok(false),
                12 => {
                    let (&second, after) = code.split_first().ok_or(CUT_OFF)?;
                    code = after;
                    // The four kinds of flex; arithmetic is obsolete.
                    if !(34..=37).contains(&second) {
                        return Err(Stop::Damaged("its outline has an unknown operator"));
                    }
                    self.stack.clear();
                }
                // endchar
                14 if self.stack.len() >= 4 => return Err(Stop::Seac),
                14 => return Ok(true),
                // hintmask and cntrmask, with vertical hints before the first one
                19 | 20 => {
                    if self.mask_bytes == 0 {
                        self.count_hints()?;
                        self.mask_bytes = usize::from(self.hints.div_ceil(8));
                    }
                    // A long mask in a subroutine multiplies as well.
                    self.count_steps(self.mask_bytes)?;
                    code = code.get(self.mask_bytes..).ok_or(CUT_OFF)?;
                }
                _ => return Err(Stop::Damaged("its outline has an unknown operator")),
            }
        }
        Ok(false)
    }

    fn count_steps(&mut self, count: usize) -> Result<(), Stop> {
        *self.steps = self.steps.checked_sub(count).ok_or(Stop::TooLarge)?;
        Ok(())
    }

    fn count_hints(&mut self) -> Result<(), Stop> {
        let pairs = self.stack.len() as u16 / 2;
        self.stack.clear();
        let hints = self.hints.checked_add(pairs);
        self.hints = hints.ok_or(Stop::Damaged("its outline has too many hints"))?;
        Ok(())
    }
}

/// The numbers in the program are lower than the positions, so that most of them
/// fit into one byte.
fn subroutine<'a>(list: &[&'a [u8]], number: Option<i32>) -> Option<&'a [u8]> {
    let bias = match list.len() {
        0..=1239 => 107,
        1240..=33899 => 1131,
        _ => 32768,
    };
    let position = usize::try_from(number? + bias).ok()?;
    list.get(position).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Technical Note 5176, table 5, and section 4
    #[test]
    fn numbers_of_dictionaries() {
        let data = [
            &[0x8B, 0xEF, 0x27, 0xFA, 0x7C, 0xFE, 0x7C, 0x1C, 0x27, 0x10][..],
            &[0x1C, 0xD8, 0xF0, 0x1D, 0x00, 0x01, 0x86, 0xA0],
            &[0x1D, 0xFF, 0xFE, 0x79, 0x60, 5],
            &[
                0x1E, 0xE2, 0xA2, 0x5F, 0x1E, 0x0A, 0x14, 0x05, 0x41, 0xC3, 0xFF, 12, 7,
            ],
        ];
        let dictionary = Dictionary::parse(&data.concat()).expect("test: a dictionary");
        let integers = [0., 100., -100., 1000., -1000., 10000., -10000., 1e5, -1e5];
        assert_eq!(dictionary.get(5), Some(&integers[..]));
        let reals = [-2.25, f64::from(0.140541e-3_f32)];
        assert_eq!(dictionary.get(0x0C07), Some(&reals[..]));
        assert_eq!(dictionary.get(7), None);
    }

    #[test]
    fn dictionaries_that_are_refused() {
        for (what, data) in [
            ("1E99", &[30, 0x1B, 0x99, 0xFF, 5][..]),
            ("1E31", &[30, 0x1B, 0x31, 0xFF, 5]),
            ("a reserved digit", &[30, 0x1D, 0xFF, 5]),
            ("no end of the number", &[30, 0x11, 0x11]),
            ("an operator twice", &[139, 5, 139, 5]),
            ("half an operator", &[139, 12]),
            ("half a number", &[29, 0, 0]),
            ("49 operands", &[139; 49]),
        ] {
            assert!(Dictionary::parse(data).is_none(), "{what}");
        }
    }

    #[test]
    fn font_dictionaries_by_glyph() {
        let ranges = [3, 0, 2, 0, 0, 4, 0, 2, 7, 0, 5];
        let select = Select::read(&ranges, 5).expect("test: correct");
        let numbers = [0, 1, 2, 4, 5].map(|glyph| select.dictionary(glyph));
        assert_eq!(numbers, [Some(4), Some(4), Some(7), Some(7), None]);
        let each = [0, 3, 1];
        let select = Select::read(&each, 2).expect("test: correct");
        assert_eq!(
            [1, 2].map(|glyph| select.dictionary(glyph)),
            [Some(1), None]
        );
        // Not ascending
        assert!(Select::read(&[3, 0, 2, 0, 2, 4, 0, 2, 7, 0, 5], 5).is_none());
        assert!(Select::read(&[3, 0, 0, 0, 5], 5).is_none());
    }
}
