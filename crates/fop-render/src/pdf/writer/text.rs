//! Lines of text

use super::fonts::{is_filler, Code, TextFonts};
use super::tagging::{Artifact, Part, Reading, Tag};
use crate::paint::{decoration_bars, items_in, readable, Decoration, Item, LineOrder};
use crate::pdf::cidfont::utf16_hex;
use crate::pdf::document::structure::Mark;
use fop_fonts::{FontMetrics, PlacedGlyph, ShapedLine};
use fop_types::{Color, Length};
use std::fmt::Write;

/// Distances from the place of a glyph in the line that are corrected, in units of
/// the font size
const TOLERANCE: f64 = 0.0005;

/// Largest number in an array of `TJ`; a longer way is divided. No number in a file of
/// PDF 1.4 may be larger than 32767 (PDF Reference 1.4, appendix C; ISO 19005-1, 6.1.12).
const LARGEST: f64 = 32_000.0;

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

/// A line and its place on the page, with y upwards
pub(in crate::pdf) struct LineAt<'a> {
    pub line: &'a ShapedLine,
    pub left: f64,
    pub baseline: f64,
    /// Font size, and the sizes of the font at the first run
    pub size: f64,
    pub metrics: &'a FontMetrics,
    pub color: Color,
    pub decoration: Decoration,
    /// How it is written in a tagged document
    pub reading: Option<&'a Reading>,
}

/// The operators that paint a line, none if there is nothing in it. If they contain the marked
/// content of a tagged document, what that is of comes too.
pub(in crate::pdf) fn line_operators(
    at: &LineAt<'_>,
    fonts: &TextFonts,
) -> (String, Option<Vec<Mark>>) {
    let (left, baseline, color) = (at.left, at.baseline, at.color);
    let none = Reading::default();
    let reading = at.reading.unwrap_or(&none);
    let only;
    let mut parts = reading.parts.as_slice();
    // Text in a transparent colour can still be searched.
    let all_hidden = color.a == 0;
    let mut shown = Shown::of(at.line, fonts, all_hidden, at.reading, parts);
    if let Some(whole) = reading.whole.filter(|_| shown.states_text) {
        // Such texts are marked content with a number of their own, and not nested in another
        // one. The structure means the same, but poppler 26.01 takes the end of a nested one
        // for that of the other and does not find the text after it.
        only = [(0, whole)];
        parts = &only;
        shown = Shown::of(at.line, fonts, all_hidden, at.reading, parts);
    }
    let has_marks = !parts.is_empty();
    if shown.ops.is_empty() {
        return (String::new(), None);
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
    // The text is in marked content of its own if it is of several elements.
    let is_apart = has_marks && color.a != 0 && !(shown.marks.is_empty() && bars.is_empty());
    if is_apart {
        ops.push_str(Artifact::Layout.operator());
    }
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
    if is_apart {
        ops.push_str("EMC\n");
    }
    if changes_state {
        ops.push_str("Q\n");
    }
    (ops, has_marks.then_some(shown.made))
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
    /// In a tagged document, the elements whose text has not begun
    parts: &'a [(u32, Part)],
    /// The one whose text has begun last
    part: Option<Part>,
    /// Whether it has marked content yet, and whether that is open
    is_marked: bool,
    is_open: bool,
    /// The number of the first marked content, and what those so far are of
    first: usize,
    made: Vec<Mark>,
    /// Whether the text of the glyphs that come now is stated, and whether some was
    is_stated: bool,
    states_text: bool,
    /// Whether the text is that of a tagged document
    is_tagged: bool,
}

/// A box in place of a glyph
struct PlacedMark {
    x: f64,
    y: f64,
    advance: f64,
    size: f64,
}

impl<'a> Shown<'a> {
    fn of(
        line: &ShapedLine,
        fonts: &'a TextFonts,
        all_hidden: bool,
        reading: Option<&Reading>,
        parts: &'a [(u32, Part)],
    ) -> Self {
        let order = match reading {
            Some(_) => LineOrder::Reading,
            None => LineOrder::Visual,
        };
        // The cluster that a space follows, counted from the end
        let mut left = 0_usize;
        if reading.is_some_and(|reading| reading.space_after) {
            items_in(line, order, |item| {
                left += usize::from(matches!(item, Item::Cluster(..)));
            });
        }
        // The byte of the text that comes next
        let mut at = 0;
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
            parts,
            part: None,
            is_marked: false,
            is_open: false,
            first: reading.map_or(0, |reading| reading.next),
            made: Vec::new(),
            is_stated: false,
            states_text: false,
            is_tagged: reading.is_some(),
        };
        items_in(line, order, |item| match item {
            Item::Run {
                run,
                room,
                backwards,
            } => {
                at = run.range.start;
                shown.set_spacing(room);
                shown.backwards = backwards;
            }
            Item::Cluster(glyphs, text) => {
                shown.go_to(at);
                at = at.saturating_add(length(text));
                left = left.wrapping_sub(1);
                shown.cluster(glyphs, text, left == 0);
            }
            Item::Hint(_, text) => at = at.saturating_add(length(text)),
            Item::Object {
                at: start,
                x,
                font,
                size,
            } => {
                shown.go_to(start);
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
        shown.go_to(u32::MAX);
        shown.end_part();
        // These outlive the text object as well.
        shown.set_rise(Length::ZERO);
        shown.set_spacing(Length::ZERO);
        shown.set_hidden(false);
        shown
    }

    /// Begins the text of the elements up to this byte. One without any glyph gets marked
    /// content as well, because its number is known already.
    fn go_to(&mut self, at: u32) {
        while let Some(((start, part), rest)) = self.parts.split_first() {
            if *start > at {
                break;
            }
            self.end_part();
            self.part = Some(*part);
            self.is_marked = false;
            self.parts = rest;
        }
    }

    fn end_part(&mut self) {
        self.end_row();
        self.flush();
        if !self.is_marked {
            self.open();
        }
        self.close();
    }

    /// Sees to it that glyphs are in the marked content of their element.
    fn open(&mut self) {
        let Some(part) = self.part.filter(|_| !self.is_open) else {
            return;
        };
        let operator = part.operator(self.first + self.made.len());
        self.ops.push_str(&operator);
        self.made.extend(part.tag.mark());
        self.is_open = true;
        self.is_marked = true;
    }

    fn close(&mut self) {
        if std::mem::take(&mut self.is_open) {
            self.ops.push_str("EMC\n");
        }
    }

    /// Comes before the operator of [`Self::span`].
    fn prepare_span(&mut self) {
        match self.part {
            Some(part) if matches!(part.tag, Tag::Content(..)) => self.close(),
            _ => self.open(),
        }
    }

    /// The operator for the text of what follows (ISO 32000-1, 14.9.4)
    fn span(&mut self, text: &str) -> String {
        self.states_text = true;
        let text = utf16_hex(text);
        let Some(mark) = self.part.and_then(|part| part.tag.mark()) else {
            return format!("/Span <</ActualText <FEFF{text}>>> BDC\n");
        };
        let number = self.first + self.made.len();
        self.made.push(mark);
        self.is_marked = true;
        format!("/Span <</MCID {number} /ActualText <FEFF{text}>>> BDC\n")
    }

    /// Shows glyphs that belong together, and states their text unless the reader
    /// finds it by the glyph. A space can follow that has none.
    fn cluster(&mut self, glyphs: &[PlacedGlyph<'_>], text: &str, has_space: bool) {
        let mut text = readable(text);
        // A space at the end of the line is better than one that the text of the last glyph
        // has: some readers do not know that. From right to left it would be over other glyphs.
        let last = glyphs.last().filter(|_| has_space && !self.backwards);
        let space = last.and_then(|last| {
            let code = self.fonts.code(last).and_then(|_| self.fonts.space(last))?;
            Some((code, last.y, last.size))
        });
        if has_space && space.is_none() {
            text.to_mut().push(' ');
        }
        // What such a character means is known only here (ISO 19005-2, 6.2.11.7.3).
        let is_private = self.is_tagged && text.contains(is_private);
        // Marks side by side have one text together, so that a reader finds the word.
        // From right to left it would have to be known before the first one.
        if !self.backwards && glyphs.iter().all(|glyph| self.fonts.code(glyph).is_none()) {
            if self.row.is_none() {
                self.flush();
                self.prepare_span();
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
                !is_private && code.is_some_and(|code| code.text.as_deref() == Some(&*text))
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
        if let Some((code, y, size)) = space {
            self.glyph(&code, self.pen, y, size, false);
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
        if self.row.is_some() {
            self.flush();
        }
        if let Some((start, text)) = self.row.take() {
            let operator = self.span(&text);
            self.ops.insert_str(start, &operator);
            self.ops.push_str("EMC\n");
        }
    }

    fn begin_text(&mut self, text: &str) {
        self.end_row();
        self.flush();
        self.prepare_span();
        let operator = self.span(text);
        self.ops.push_str(&operator);
        self.is_stated = true;
    }

    fn end_text(&mut self) {
        self.flush();
        self.ops.push_str("EMC\n");
        self.is_stated = false;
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
            let mut rest = (-distance * 1000.0 / size * 1e4).round() / 1e4;
            while rest != 0.0 {
                let number = rest.clamp(-LARGEST, LARGEST);
                let _ = write!(self.array, " {} ", Num(number));
                self.pen -= number / 1000.0 * size;
                rest = ((rest - number) * 1e4).round() / 1e4;
            }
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
        if !self.is_stated && self.row.is_none() {
            self.open();
        }
        if is_plain {
            let _ = writeln!(self.ops, "{} Tj", self.array);
        } else {
            let _ = writeln!(self.ops, "[{}] TJ", self.array.trim());
        }
        self.array.clear();
    }
}

fn length(text: &str) -> u32 {
    u32::try_from(text.len()).unwrap_or(u32::MAX)
}

/// Whether a character has a meaning only for some people
fn is_private(c: char) -> bool {
    matches!(c, '\u{E000}'..='\u{F8FF}' | '\u{F0000}'..='\u{10FFFF}')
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
