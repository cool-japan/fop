//! Painting of text areas.

use super::fonts::{Mark, StyledFont};
use crate::pdf::cidfont::utf16_hex;
use crate::pdf::document::PdfPage;
use fop_layout::area::TraitSet;
use fop_layout::layout::TextAlign;
use fop_types::{Color, Length};
use std::fmt::Write;

/// Position and size of a text area on the page: left edge, distance of the
/// upper edge from the bottom of the page, width and height, in points.
#[derive(Debug, Clone, Copy)]
pub(super) struct TextBox {
    pub(super) left: f64,
    pub(super) top: f64,
    pub(super) width: f64,
    pub(super) height: f64,
}

/// The widest extra space, in units of the font size, that is added to a word
/// space of a justified line. An area that needs more is not a full line.
const MAX_STRETCH: f64 = 1.0;
/// The largest part of a word space that is taken away in a justified line. The
/// line breaker counts on a third.
const MAX_SHRINK: f64 = 0.34;

/// A number for a content stream: at most four decimals and no exponent.
struct Num(f64);

impl std::fmt::Display for Num {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let text = format!("{:.4}", self.0);
        let text = text.trim_end_matches('0').trim_end_matches('.');
        f.write_str(if text == "-0" { "0" } else { text })
    }
}

/// Paint `text` in the line area `area` and return the width it takes.
///
/// The baseline is where XSL-FO 1.1, 4.5 and 7.16.4 put it: half of the leading,
/// the difference between the line height and the extent of the font, goes above
/// the text and half below.
pub(super) fn paint_text(
    page: &mut PdfPage,
    text: &str,
    area: TextBox,
    traits: &TraitSet,
    font: &StyledFont,
) -> f64 {
    let size = traits.font_size.unwrap_or(Length::from_pt(12.0)).to_pt();
    let mut letter_spacing = traits.letter_spacing.map_or(0.0, Length::to_pt);
    let mut word_spacing = traits.word_spacing.map_or(0.0, Length::to_pt);

    // The dots of a leader repeat at a pattern width that fills its area
    // (XSL-FO 1.1, 7.22.5). A pattern width below that of a dot would make them
    // overlap and run past the end, so only as many are painted as fit.
    let is_leader = is_dot_leader(traits);
    let count = match text.chars().next().map(|c| width(font.mark(c))) {
        Some(dot @ 1..) if is_leader => {
            let dot = f64::from(dot) / 1000.0 * size;
            (area.width / dot + 1e-6).max(0.0) as usize
        }
        _ => usize::MAX,
    };
    let marks: Vec<(char, Mark)> = text
        .chars()
        .take(count)
        .map(|c| (c, font.mark(c)))
        .filter(|(_, mark)| *mark != Mark::Nothing)
        .collect();
    let gaps = marks.iter().filter(|(c, _)| is_word_space(*c)).count() as f64;
    let units: f64 = marks.iter().map(|(_, mark)| f64::from(width(*mark))).sum();
    if is_leader && !marks.is_empty() {
        let count = marks.len() as f64;
        letter_spacing = ((area.width - units / 1000.0 * size) / count).max(0.0);
    }
    let natural = |word_spacing: f64| {
        units / 1000.0 * size + marks.len() as f64 * letter_spacing + gaps * word_spacing
    };
    if traits.text_align == Some(TextAlign::Justify) && gaps > 0.0 {
        let slack = (area.width - natural(word_spacing)) / gaps;
        let space = marks
            .iter()
            .find(|(c, _)| is_word_space(*c))
            .map_or(0.0, |(_, mark)| f64::from(width(*mark)) / 1000.0 * size);
        if (-MAX_SHRINK * space..=MAX_STRETCH * size).contains(&slack) {
            word_spacing += slack;
        }
    }
    let total = natural(word_spacing);
    if marks.is_empty() || size <= 0.0 {
        return total;
    }

    let (ascent, descent) = (f64::from(font.ascent), f64::from(font.descent));
    let shift = traits.baseline_shift.unwrap_or(0.0) * size;
    let below_top = (area.height + (ascent + descent) / 1000.0 * size) / 2.0;
    let baseline = area.top - below_top + shift;

    let colour = traits.color.unwrap_or(Color::BLACK);
    let mut ops = String::new();
    // Spacing, colour and rendering mode outlive the text object (ISO 32000-1,
    // 9.3.1), so they get a graphics state of their own.
    let has_boxes = marks
        .iter()
        .any(|(_, mark)| matches!(mark, Mark::Missing { .. }));
    let changes_state = colour != Color::BLACK || letter_spacing != 0.0 || has_boxes;
    if changes_state {
        ops.push_str("q\n");
        let [r, g, b] = [colour.r, colour.g, colour.b].map(|v| Num(f64::from(v) / 255.0));
        let _ = writeln!(ops, "{r} {g} {b} rg {r} {g} {b} RG");
    }
    let _ = write!(ops, "BT\n{} {} Td\n", Num(area.left), Num(baseline));
    if letter_spacing != 0.0 {
        let _ = writeln!(ops, "{} Tc", Num(letter_spacing));
    }
    // Text in a transparent colour can still be searched.
    let invisible = colour.a == 0;
    if invisible {
        ops.push_str("3 Tr\n");
    }
    show(&mut ops, &marks, size, word_spacing, invisible);
    if invisible {
        ops.push_str("0 Tr\n");
    }
    ops.push_str("ET\n");
    if !invisible {
        let mut x = area.left;
        for &(c, mark) in &marks {
            if let Mark::Missing { width } = mark {
                missing_box(
                    &mut ops,
                    x,
                    baseline,
                    f64::from(width) / 1000.0 * size,
                    size,
                );
            }
            x += f64::from(width(mark)) / 1000.0 * size + letter_spacing;
            if is_word_space(c) {
                x += word_spacing;
            }
        }
        decorate(&mut ops, traits, font, area.left, baseline, total, size);
    }
    if changes_state {
        ops.push_str("Q\n");
    }
    page.content.extend_from_slice(ops.as_bytes());
    total
}

/// Whether the text of an area is a row of equal dots.
pub(super) fn is_dot_leader(traits: &TraitSet) -> bool {
    traits.is_leader.as_deref() == Some("dots")
}

/// The characters that word spacing applies to (XSL-FO 1.1, 7.17.8).
fn is_word_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{A0}')
}

fn width(mark: Mark) -> u16 {
    match mark {
        Mark::Glyph { width, .. } | Mark::Missing { width } => width,
        Mark::Nothing => 0,
    }
}

/// Writes the elements of a `TJ` array.
#[derive(Default)]
struct Shown {
    array: String,
    /// The string that is being written
    string: String,
    composite: bool,
}

impl Shown {
    fn push(&mut self, code: u16, composite: bool) {
        self.composite = composite;
        if composite {
            let _ = write!(self.string, "{code:04X}");
            return;
        }
        // The upper byte of a one-byte code is zero.
        match code.to_be_bytes()[1] {
            byte @ (b'(' | b')' | b'\\') => {
                self.string.push('\\');
                self.string.push(char::from(byte));
            }
            byte @ b' '..=b'~' => self.string.push(char::from(byte)),
            byte => {
                let _ = write!(self.string, "\\{byte:03o}");
            }
        }
    }

    fn end_string(&mut self) {
        if !self.string.is_empty() {
            let (open, close) = if self.composite {
                ('<', '>')
            } else {
                ('(', ')')
            };
            self.array.push(open);
            self.array.push_str(&self.string);
            self.array.push(close);
            self.string.clear();
        }
    }

    /// Move the pen by `distance` points.
    fn advance(&mut self, distance: f64, size: f64) {
        self.end_string();
        let _ = write!(self.array, " {} ", Num(-distance * 1000.0 / size));
    }

    /// Write the operator for everything since the last call.
    fn flush(&mut self, ops: &mut String) {
        let plain = self.array.is_empty();
        self.end_string();
        if self.array.is_empty() {
            return;
        }
        if plain {
            let _ = writeln!(ops, "{} Tj", self.array);
        } else {
            let _ = writeln!(ops, "[{}] TJ", self.array.trim());
        }
        self.array.clear();
    }
}

/// Write the operators that show `marks`.
///
/// Word spaces are adjusted one by one, because the operator for it does not
/// apply to two-byte codes (ISO 32000-1, 9.3.3).
fn show(ops: &mut String, marks: &[(char, Mark)], size: f64, word_spacing: f64, invisible: bool) {
    let mut shown = Shown::default();
    let mut current = None;
    let mut rest = marks;
    while let Some(&(c, mark)) = rest.first() {
        match mark {
            Mark::Nothing => rest = &rest[1..],
            Mark::Glyph {
                font,
                composite,
                code,
                ..
            } => {
                if current != Some(font) {
                    shown.flush(ops);
                    let _ = writeln!(ops, "/F{font} {} Tf", Num(size));
                    current = Some(font);
                }
                shown.push(code, composite);
                if word_spacing != 0.0 && is_word_space(c) {
                    shown.advance(word_spacing, size);
                }
                rest = &rest[1..];
            }
            Mark::Missing { .. } => {
                shown.flush(ops);
                let count = rest
                    .iter()
                    .take_while(|(_, mark)| matches!(mark, Mark::Missing { .. }))
                    .count();
                let (missing, others) = rest.split_at(count);
                show_missing(ops, missing, size, invisible);
                current = Some(1);
                rest = others;
            }
        }
    }
    shown.flush(ops);
}

/// Characters without a glyph are invisible spaces of the right width with the
/// real text attached (ISO 32000-1, 14.9.4), so that it can still be searched
/// and copied. Boxes are painted over them.
fn show_missing(ops: &mut String, marks: &[(char, Mark)], size: f64, invisible: bool) {
    const SPACE: f64 = 278.0;
    let text: String = marks.iter().map(|&(c, _)| utf16_hex(c)).collect();
    let _ = writeln!(ops, "/Span <</ActualText <FEFF{text}>>> BDC");
    let _ = write!(ops, "/F1 {} Tf\n3 Tr\n[", Num(size));
    for &(_, mark) in marks {
        let _ = write!(ops, "( ) {} ", Num(SPACE - f64::from(width(mark))));
    }
    ops.truncate(ops.trim_end().len());
    ops.push_str("] TJ\n");
    if !invisible {
        ops.push_str("0 Tr\n");
    }
    ops.push_str("EMC\n");
}

/// A box like the `.notdef` glyph of most fonts.
fn missing_box(ops: &mut String, x: f64, baseline: f64, advance: f64, size: f64) {
    let line = 0.04 * size;
    let margin = 0.08 * advance;
    let _ = writeln!(
        ops,
        "{} w [] 0 d {} {} {} {} re S",
        Num(line),
        Num(x + margin),
        Num(baseline),
        Num(advance - 2.0 * margin),
        Num(0.7 * size)
    );
}

/// Lines below, above and through the text (XSL-FO 1.1, 7.17.4).
fn decorate(
    ops: &mut String,
    traits: &TraitSet,
    font: &StyledFont,
    x: f64,
    baseline: f64,
    width: f64,
    size: f64,
) {
    let Some(decoration) = traits.text_decoration else {
        return;
    };
    let (underline, thickness) = font.underline;
    for (is_set, centre) in [
        (decoration.underline, underline),
        (decoration.overline, font.ascent + thickness),
        (decoration.line_through, font.strikeout),
    ] {
        if is_set {
            let thickness = f64::from(thickness) / 1000.0 * size;
            let bottom = baseline + f64::from(centre) / 1000.0 * size - thickness / 2.0;
            let _ = writeln!(
                ops,
                "{} {} {} {} re f",
                Num(x),
                Num(bottom),
                Num(width),
                Num(thickness)
            );
        }
    }
}
