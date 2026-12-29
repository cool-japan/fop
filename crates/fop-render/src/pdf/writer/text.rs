//! Painting of text areas.

use super::fonts::{is_filler, Code, TextFonts};
use crate::paint::{decoration_bars, has_objects, items, readable, Decoration, Item};
use crate::pdf::cidfont::utf16_hex;
use crate::pdf::document::PdfPage;
use fop_fonts::{FontMetrics, PlacedGlyph, ShapedLine};
use fop_layout::area::Area;
use fop_layout::AreaId;
use fop_types::{Color, Length};
use std::fmt::Write;

/// Position and height of a text area on the page: left edge, distance of the
/// upper edge from the bottom of the page, and height, in points.
#[derive(Debug, Clone, Copy)]
pub(super) struct TextBox {
    pub(super) left: f64,
    pub(super) top: f64,
    pub(super) height: f64,
}

/// Distances from the place of a glyph in the line that are corrected, in units of
/// the font size
const TOLERANCE: f64 = 0.0005;

/// A number for a content stream: at most four decimals and no exponent.
pub(super) struct Num(pub(super) f64);

impl std::fmt::Display for Num {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(number) = in_ten_thousandths(self.0) {
            return write_number(number, f);
        }
        let text = format!("{:.4}", self.0);
        let text = text.trim_end_matches('0').trim_end_matches('.');
        f.write_str(if text == "-0" { "0" } else { text })
    }
}

/// A number in units of the fourth decimal, unless it is so near to the middle between two of
/// them that only all of its digits tell which one it is
///
/// A page has thousands of numbers, and it takes long to find all digits of one.
fn in_ten_thousandths(number: f64) -> Option<i64> {
    let product = number * 10_000.0;
    let rounded = product.round();
    // The product is wrong by less than 0.0001 below this limit.
    let is_sure = product.abs() < 1e11 && (product - rounded).abs() < 0.499;
    is_sure.then_some(rounded as i64)
}

/// Writes a number of ten-thousandths without zeros at the end.
fn write_number(number: i64, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    let (mut rest, mut decimals) = (number.unsigned_abs(), 4);
    while decimals > 0 && rest % 10 == 0 {
        rest /= 10;
        decimals -= 1;
    }
    // From the last digit on: at most twelve digits, a sign and a point
    let mut text = [0_u8; 20];
    let mut at = text.len();
    let mut put = |byte: u8| {
        at -= 1;
        text[at] = byte;
    };
    let mut place = 0;
    while place <= decimals || rest > 0 {
        if place == decimals && decimals > 0 {
            put(b'.');
        }
        put(b'0' + (rest % 10) as u8);
        rest /= 10;
        place += 1;
    }
    if number < 0 {
        put(b'-');
    }
    f.write_str(std::str::from_utf8(&text[at..]).unwrap_or_default())
}

/// Paint the line of the area `id` and return its width.
///
/// The baseline is where XSL-FO 1.1, 4.5 and 7.16.4 put it: half of the leading,
/// the difference between the line height and the extent of the font, goes above
/// the text and half below.
pub(super) fn paint_text(
    page: &mut PdfPage,
    (id, area): (AreaId, &Area),
    place: TextBox,
    fonts: &TextFonts,
) -> Length {
    let Some(line) = fonts.line(id, area) else {
        return Length::ZERO;
    };
    let total = line.width();
    let Some((metrics, run)) = fonts.metrics(line).zip(line.runs.first()) else {
        return total;
    };
    let size = run.size.to_pt();
    if size <= 0.0 {
        return total;
    }
    let traits = &area.traits;
    let scale = size / f64::from(metrics.units_per_em.max(1));
    let extent = f64::from(metrics.ascent) + f64::from(metrics.descent);
    let shift = traits.baseline_shift.unwrap_or(0.0) * size;
    let baseline = place.top - (place.height + extent * scale) / 2.0 + shift;

    let place = LineAt {
        line,
        has_objects: has_objects(area),
        left: place.left,
        baseline,
        size,
        color: traits.color.unwrap_or(Color::BLACK),
        decoration: Decoration::of_area(area),
        metrics,
    };
    page.content
        .extend_from_slice(line_operators(&place, fonts).as_bytes());
    total
}

/// A line and its place on the page, with y upwards
pub(in crate::pdf) struct LineAt<'a> {
    pub line: &'a ShapedLine,
    /// See [`items`]
    pub has_objects: bool,
    pub left: f64,
    pub baseline: f64,
    /// Font size, and the sizes of the font at the first run
    pub size: f64,
    pub metrics: &'a FontMetrics,
    pub color: Color,
    pub decoration: Decoration,
}

/// The operators that paint a line, none if there is nothing in it
pub(in crate::pdf) fn line_operators(at: &LineAt<'_>, fonts: &TextFonts) -> String {
    let (left, baseline, color) = (at.left, at.baseline, at.color);
    // Text in a transparent colour can still be searched.
    let shown = Shown::of(at.line, at.has_objects, fonts, color.a == 0);
    if shown.ops.is_empty() {
        return String::new();
    }
    // Most lines have a colour and a place besides.
    let mut ops = String::with_capacity(shown.ops.len() + 64);
    let bars: Vec<_> = if color.a == 0 {
        Vec::new()
    } else {
        decoration_bars(at.decoration, at.metrics, at.size).collect()
    };
    let set_color = |ops: &mut String, color: Color| {
        let [r, g, b] = [color.r, color.g, color.b].map(|v| Num(f64::from(v) / 255.0));
        let _ = writeln!(ops, "{r} {g} {b} rg {r} {g} {b} RG");
    };
    // Colour and line width outlive the text object (ISO 32000-1, 9.3.1), so they get
    // a graphics state of their own.
    let changes_state = color != Color::BLACK
        || !shown.marks.is_empty()
        || bars.iter().any(|&(.., bar)| bar != color);
    if changes_state {
        ops.push_str("q\n");
        set_color(&mut ops, color);
    }
    let _ = write!(ops, "BT\n{} {} Td\n", Num(left), Num(baseline));
    ops.push_str(&shown.ops);
    ops.push_str("ET\n");
    if color.a != 0 {
        for mark in &shown.marks {
            missing_box(&mut ops, left, baseline, mark);
        }
        let mut last = color;
        for (edge, thickness, bar) in bars {
            if last != bar {
                set_color(&mut ops, bar);
                last = bar;
            }
            let _ = writeln!(
                ops,
                "{} {} {} {} re f",
                Num(left),
                Num(baseline + edge - thickness),
                Num(at.line.width().to_pt()),
                Num(thickness)
            );
        }
    }
    if changes_state {
        ops.push_str("Q\n");
    }
    ops
}

/// Writes the operators that show a line.
///
/// The pen of the reader goes on by the widths in the file. Wherever a glyph is not
/// where the pen is, because of kerning, spacing or justification, a number in the
/// array of `TJ` moves it (ISO 32000-1, 9.4.3). Room that all letters have is
/// character spacing instead, because readers take a large number for the end of a
/// word.
struct Shown<'a> {
    fonts: &'a TextFonts,
    ops: String,
    /// The array for `TJ` as far as it is written
    array: String,
    /// The string in the array that is being written
    string: String,
    composite: bool,
    /// Resource and size of the font
    font: Option<(usize, Length)>,
    /// Text rise
    rise: Length,
    /// Character spacing
    spacing: Length,
    /// Whether glyphs are invisible now, and whether all of them are
    hidden: bool,
    all_hidden: bool,
    /// Where the reader puts the next glyph, from the start of the line
    pen: f64,
    /// Where boxes stand in for glyphs
    marks: Vec<PlacedMark>,
    /// Whether the text goes from right to left
    backwards: bool,
    /// Where the operators of a row of marks begin, and its text
    row: Option<(usize, String)>,
}

/// A box in place of a glyph
struct PlacedMark {
    x: f64,
    y: f64,
    advance: f64,
    size: f64,
}

impl<'a> Shown<'a> {
    fn of(line: &ShapedLine, has_objects: bool, fonts: &'a TextFonts, all_hidden: bool) -> Self {
        let mut shown = Self {
            fonts,
            ops: String::with_capacity(64),
            array: String::with_capacity(32),
            string: String::with_capacity(32),
            composite: false,
            font: None,
            rise: Length::ZERO,
            spacing: Length::ZERO,
            hidden: false,
            all_hidden,
            pen: 0.0,
            marks: Vec::new(),
            backwards: false,
            row: None,
        };
        items(line, has_objects, |item| match item {
            Item::Run {
                room, backwards, ..
            } => {
                shown.set_spacing(room);
                shown.backwards = backwards;
            }
            Item::Cluster(glyphs, text) => shown.cluster(glyphs, text),
            Item::Hint(..) => {}
            Item::Object { x, font, size, .. } => {
                let code = fonts.placeholder(font);
                shown.set_spacing(Length::ZERO);
                shown.begin_text("\u{FFFC}");
                shown.prepare(&code, Length::ZERO, size, true);
                // Before the scaling, which would shorten this way as well
                shown.move_to(x.to_pt(), size.to_pt());
                shown.flush();
                // Hardly any width, so that it does not cover the letter after it
                shown.ops.push_str("1 Tz\n");
                shown.glyph(&code, shown.pen, Length::ZERO, size, true);
                shown.flush();
                shown.ops.push_str("100 Tz\n");
                shown.pen += (0.01 - 1.0) * code.width / 1000.0 * size.to_pt();
                shown.end_text();
            }
        });
        shown.end_row();
        shown.flush();
        // These outlive the text object as well.
        shown.set_rise(Length::ZERO);
        shown.set_spacing(Length::ZERO);
        shown.set_hidden(false);
        shown
    }

    /// Shows glyphs that belong together, and states their text unless the reader
    /// finds it by the glyph.
    fn cluster(&mut self, glyphs: &[PlacedGlyph<'_>], text: &str) {
        let text = readable(text);
        // Marks side by side have one text together, so that a reader finds the word.
        // From right to left it would have to be known before the first one.
        if !self.backwards && glyphs.iter().all(|glyph| self.fonts.code(glyph).is_none()) {
            if self.row.is_none() {
                self.flush();
            }
            let start = self.ops.len();
            let (_, row) = self.row.get_or_insert_with(|| (start, String::new()));
            row.push_str(&text);
            for glyph in glyphs {
                self.mark(glyph);
            }
            return;
        }
        self.end_row();
        let is_found = match glyphs {
            [glyph] => {
                let code = self.fonts.code(glyph);
                code.is_some_and(|code| code.text.as_deref() == Some(&*text))
            }
            _ => false,
        };
        if !is_found {
            self.begin_text(&text);
        }
        for glyph in glyphs {
            match self.fonts.code(glyph) {
                Some(code) if is_filler(glyph, glyphs, code) => {}
                Some(code) => self.glyph(code, glyph.x.to_pt(), glyph.y, glyph.size, false),
                None => self.mark(glyph),
            }
        }
        if !is_found {
            self.end_text();
        }
    }

    /// A mark for the eye, and an invisible glyph for the text
    fn mark(&mut self, glyph: &PlacedGlyph<'_>) {
        let code = self.fonts.placeholder(glyph.font);
        let x = glyph.x.to_pt();
        self.glyph(&code, x, glyph.y, glyph.size, true);
        self.marks.push(PlacedMark {
            x,
            y: glyph.y.to_pt(),
            advance: glyph.advance.to_pt(),
            size: glyph.size.to_pt(),
        });
    }

    fn end_row(&mut self) {
        if let Some((start, text)) = self.row.take() {
            self.flush();
            self.ops.insert_str(start, &span(&text));
            self.ops.push_str("EMC\n");
        }
    }

    fn begin_text(&mut self, text: &str) {
        self.end_row();
        self.flush();
        self.ops.push_str(&span(text));
    }

    fn end_text(&mut self) {
        self.flush();
        self.ops.push_str("EMC\n");
    }

    /// Set what a glyph needs.
    fn prepare(&mut self, code: &Code, y: Length, size: Length, hidden: bool) {
        if self.font != Some((code.font, size)) {
            self.flush();
            let _ = writeln!(self.ops, "/F{} {} Tf", code.font, Num(size.to_pt()));
            self.font = Some((code.font, size));
        }
        self.set_rise(y);
        self.set_hidden(hidden || self.all_hidden);
        self.composite = code.composite;
    }

    /// Put the pen of the reader to `x`, unless it is near enough.
    fn move_to(&mut self, x: f64, size: f64) {
        let distance = x - self.pen;
        if distance.abs() > TOLERANCE * size {
            self.end_string();
            // As it is written, so that rounding does not add up
            let number = (-distance * 1000.0 / size * 1e4).round() / 1e4;
            let _ = write!(self.array, " {} ", Num(number));
            self.pen -= number / 1000.0 * size;
        }
    }

    fn glyph(&mut self, code: &Code, x: f64, y: Length, size: Length, hidden: bool) {
        self.prepare(code, y, size, hidden);
        let size = size.to_pt();
        self.move_to(x, size);
        self.push(code.code);
        self.pen += code.width / 1000.0 * size + self.spacing.to_pt();
    }

    fn set_rise(&mut self, rise: Length) {
        if self.rise != rise {
            self.flush();
            let _ = writeln!(self.ops, "{} Ts", Num(rise.to_pt()));
            self.rise = rise;
        }
    }

    fn set_spacing(&mut self, spacing: Length) {
        if self.spacing != spacing {
            self.flush();
            let _ = writeln!(self.ops, "{} Tc", Num(spacing.to_pt()));
            self.spacing = spacing;
        }
    }

    fn set_hidden(&mut self, hidden: bool) {
        if self.hidden != hidden {
            self.flush();
            let _ = writeln!(self.ops, "{} Tr", if hidden { 3 } else { 0 });
            self.hidden = hidden;
        }
    }

    fn push(&mut self, code: u16) {
        if self.composite {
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

    /// Write the operator for everything since the last call.
    fn flush(&mut self) {
        let is_plain = self.array.is_empty();
        self.end_string();
        if self.array.is_empty() {
            return;
        }
        if is_plain {
            let _ = writeln!(self.ops, "{} Tj", self.array);
        } else {
            let _ = writeln!(self.ops, "[{}] TJ", self.array.trim());
        }
        self.array.clear();
    }
}

/// The operator for the text of what follows (ISO 32000-1, 14.9.4)
fn span(text: &str) -> String {
    format!("/Span <</ActualText <FEFF{}>>> BDC\n", utf16_hex(text))
}

/// A box like the `.notdef` glyph of most fonts.
fn missing_box(ops: &mut String, left: f64, baseline: f64, mark: &PlacedMark) {
    let line = 0.04 * mark.size;
    let margin = 0.08 * mark.advance;
    let _ = writeln!(
        ops,
        "{} w [] 0 d {} {} {} {} re S",
        Num(line),
        Num(left + mark.x + margin),
        Num(baseline + mark.y),
        Num(mark.advance - 2.0 * margin),
        Num(0.7 * mark.size)
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// All digits of a number, cut to four decimals by the standard library
    fn exact(number: f64) -> String {
        let text = format!("{number:.4}");
        let text = text.trim_end_matches('0').trim_end_matches('.');
        if text == "-0" { "0" } else { text }.to_owned()
    }

    #[test]
    fn numbers_have_no_needless_digits() {
        for (number, expected) in [
            (0.0, "0"),
            (-0.0, "0"),
            (-0.000_01, "0"),
            (12.0, "12"),
            (100.5, "100.5"),
            (0.05, "0.05"),
            (-0.000_1, "-0.0001"),
            (-841.889_8, "-841.8898"),
            (99_999.999_99, "100000"),
            // A tie in binary as well goes to the even digit.
            (0.031_25, "0.0312"),
            (1e13, "10000000000000"),
        ] {
            assert_eq!(Num(number).to_string(), expected);
        }
    }

    #[test]
    fn quick_numbers_are_those_of_the_standard_library() {
        let mut seed = 1_u64;
        for step in 0..200_000_u32 {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            let units = (seed >> 24) as i64 - (1 << 39);
            // Thousandths of a point, ties, and numbers with many digits
            let number = match step % 4 {
                0 => (units >> 12) as f64 / 1000.0,
                1 => ((units >> 16) as f64 + 0.5) / 10_000.0,
                2 => (units >> (seed % 32)) as f64 / 7.0,
                _ => units as f64 / 1e9,
            };
            assert_eq!(Num(number).to_string(), exact(number), "{number:e}");
        }
    }
}
