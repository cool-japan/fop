//! White space: what of it stays, across the borders of inlines
//!
//! XSL-FO 1.1 has these properties for characters, not for elements. So the
//! characters of a paragraph are looked at in a row, each with the values it has
//! where it stands. The order is that of 4.7.2 and 7.16:
//!
//! 1. `linefeed-treatment`, by [`linefeed`]
//! 2. `white-space-treatment="ignore"`, by [`treat`] like the rest
//! 3. `white-space-collapse`
//! 4. `white-space-treatment` at the start and the end of the paragraph and at
//!    preserved line feeds, where a line ends in any case
//!
//! What vanishes only if a line happens to end there is not removed. The
//! [boxes](super::items) leave it out of the length of such a line, with
//! [`Unit::vanishes_at_end`] and [`Unit::vanishes_at_start`].

use fop_core::style::{LinefeedTreatment, SuppressAtLineBreak, Text, WhiteSpaceTreatment};
use fop_core::NodeId;

/// Why a character of the document is not in the text of its paragraph
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Removed {
    /// A line feed with `linefeed-treatment="ignore"` (7.16.7)
    Linefeed,
    /// White space with `white-space-treatment="ignore"` (7.16.8)
    Ignored,
    /// `white-space-collapse="true"`: white space after other white space (7.16.12)
    Collapsed,
    /// `white-space-collapse="true"`: white space next to a line feed (7.16.12)
    BesideLinefeed,
    /// `white-space-treatment` or `suppress-at-line-break` at the start of a line
    /// (4.7.2, 7.16.8)
    LineStart,
    /// The same at the end of a line
    LineEnd,
}

impl Removed {
    /// All rules, in the order of their numbers
    pub const ALL: [Self; 6] = [
        Self::Linefeed,
        Self::Ignored,
        Self::Collapsed,
        Self::BesideLinefeed,
        Self::LineStart,
        Self::LineEnd,
    ];
}

/// How many characters each rule has removed, indexed by [`Removed`]
pub type RemovedCounts = [u32; Removed::ALL.len()];

/// What a character stands for
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UnitKind {
    /// A character of the document
    Character,
    /// A part of a page number or an object: never white space
    Fixed,
    /// A control character for the bidi algorithm, which layout has put in.
    /// White space on both sides of it is adjacent.
    Control,
}

/// A character of a paragraph with the properties that decide whether it stays
#[derive(Clone, Copy, Debug)]
pub struct Unit {
    /// The character
    pub c: char,
    /// The number of the piece that it belongs to
    pub piece: u32,
    /// What it stands for
    pub kind: UnitKind,
    /// Whether it belongs to the same character of the document as the one before it, for
    /// example the second of the two capital letters of ß
    pub continues: bool,
    /// The object or text of the document that it comes from
    pub source: Option<NodeId>,
    treatment: WhiteSpaceTreatment,
    collapse: bool,
    suppress: SuppressAtLineBreak,
}

impl Unit {
    /// A character with the properties of its place, after [`linefeed`]
    #[must_use]
    pub fn new(c: char, piece: u32, text: &Text, suppress: SuppressAtLineBreak) -> Self {
        Self {
            c,
            piece,
            kind: UnitKind::Character,
            continues: false,
            source: None,
            treatment: text.white_space_treatment,
            collapse: text.white_space_collapse,
            suppress,
        }
    }

    /// A character that is always kept
    #[must_use]
    pub const fn kept(c: char, piece: u32, kind: UnitKind) -> Self {
        Self {
            c,
            piece,
            kind,
            continues: false,
            source: None,
            treatment: WhiteSpaceTreatment::Preserve,
            collapse: false,
            suppress: SuppressAtLineBreak::Retain,
        }
    }

    /// The same character with its origin
    #[must_use]
    pub const fn of(self, source: NodeId) -> Self {
        Self {
            source: Some(source),
            ..self
        }
    }

    /// Whether it is white space of XML
    fn is_white(self) -> bool {
        self.kind == UnitKind::Character && matches!(self.c, ' ' | '\t' | '\n' | '\r')
    }

    /// 7.17.3: `auto` suppresses U+0020 only.
    fn is_suppressed(self) -> bool {
        self.kind == UnitKind::Character
            && match self.suppress {
                SuppressAtLineBreak::Auto => self.c == ' ',
                SuppressAtLineBreak::Suppress => true,
                SuppressAtLineBreak::Retain => false,
            }
    }

    /// Whether it has no length if a line ends after it
    #[must_use]
    pub fn vanishes_at_end(self) -> bool {
        use WhiteSpaceTreatment as T;
        let treated = matches!(
            self.treatment,
            T::IgnoreIfBeforeLinefeed | T::IgnoreIfSurroundingLinefeed
        );
        self.is_empty() || is_line_end(self.c) || treated && self.is_suppressed()
    }

    /// Whether it has no length if a line begins with it
    #[must_use]
    pub fn vanishes_at_start(self) -> bool {
        use WhiteSpaceTreatment as T;
        let treated = matches!(
            self.treatment,
            T::IgnoreIfAfterLinefeed | T::IgnoreIfSurroundingLinefeed
        );
        self.is_empty() || treated && self.is_suppressed()
    }

    /// Whether it has no length anywhere
    pub(super) fn is_empty(self) -> bool {
        self.kind == UnitKind::Control || self.c == '\u{200B}'
    }
}

/// Whether a line ends after this character: the mandatory breaks of UAX #14
#[must_use]
pub fn is_line_end(c: char) -> bool {
    matches!(
        c,
        '\n' | '\u{B}' | '\u{C}' | '\r' | '\u{85}' | '\u{2028}' | '\u{2029}'
    )
}

/// What `linefeed-treatment` makes of a character; `None` if it is ignored
#[must_use]
pub fn linefeed(c: char, treatment: LinefeedTreatment) -> Option<char> {
    if c != '\n' {
        return Some(c);
    }
    match treatment {
        LinefeedTreatment::Ignore => None,
        LinefeedTreatment::Preserve => Some('\n'),
        LinefeedTreatment::TreatAsSpace => Some(' '),
        LinefeedTreatment::TreatAsZeroWidthSpace => Some('\u{200B}'),
    }
}

/// Removes the white space of a paragraph that no line can have.
///
/// A tab or carriage return that stands for a collapsed run becomes a space, as
/// 7.16.12 says; a carriage return becomes one in any case, because it would end
/// the line.
///
/// `ends` tells whether lines begin and end with the text. The content of a leader stands
/// inside of a line, so that a space at its end stays.
pub fn treat(units: &mut Vec<Unit>, ends: bool, counts: &mut RemovedCounts) {
    let mut fate = vec![None; units.len()];
    collapse(units, &mut fate);
    for unit in units.iter_mut() {
        let single = unit.collapse && unit.c == '\t';
        if unit.kind == UnitKind::Character && (single || unit.c == '\r') {
            unit.c = ' ';
        }
    }
    trim(units, ends, &mut fate);
    for &removed in fate.iter().flatten() {
        counts[removed as usize] += 1;
    }
    let mut fate = fate.into_iter();
    units.retain(|_| fate.next().flatten().is_none());
}

/// `white-space-treatment="ignore"` and `white-space-collapse`
fn collapse(units: &[Unit], fate: &mut [Option<Removed>]) {
    // The white space since the last line feed or other character
    let mut run: Vec<usize> = Vec::new();
    let mut after_linefeed = false;
    let end_run =
        |run: &mut Vec<usize>, after: bool, before: bool, fate: &mut [Option<Removed>]| {
            if after || before {
                let collapses = |at: &usize| units[*at].collapse;
                // One that does not collapse stands between the line feed and others.
                let beside = run.iter().rev().take_while(|at| before && collapses(at));
                let after = run.iter().take_while(|at| after && collapses(at));
                for &at in after.chain(beside) {
                    fate[at] = Some(Removed::BesideLinefeed);
                }
            }
            for (number, at) in run.drain(..).enumerate() {
                if units[at].collapse && fate[at].is_none() && (after || number > 0) {
                    fate[at] = Some(Removed::Collapsed);
                }
            }
        };
    for (at, unit) in units.iter().enumerate() {
        if unit.kind == UnitKind::Control {
            continue;
        }
        if !unit.is_white() {
            end_run(&mut run, after_linefeed, false, fate);
            after_linefeed = false;
        } else if unit.c == '\n' {
            end_run(&mut run, after_linefeed, true, fate);
            after_linefeed = true;
        } else if unit.treatment == WhiteSpaceTreatment::Ignore {
            fate[at] = Some(Removed::Ignored);
        } else {
            run.push(at);
        }
    }
    end_run(&mut run, after_linefeed, false, fate);
}

/// What vanishes where a line begins or ends in any case
fn trim(units: &[Unit], ends: bool, fate: &mut [Option<Removed>]) {
    let mut line_start = ends;
    // What would vanish if the line ended here
    let mut tail: Vec<usize> = Vec::new();
    for (at, unit) in units.iter().enumerate() {
        if fate[at].is_some() || unit.is_empty() {
            continue;
        }
        if is_line_end(unit.c) {
            for at in tail.drain(..) {
                fate[at] = Some(Removed::LineEnd);
            }
            line_start = true;
        } else if line_start && unit.vanishes_at_start() {
            fate[at] = Some(Removed::LineStart);
        } else {
            line_start = false;
            if unit.vanishes_at_end() {
                tail.push(at);
            } else {
                tail.clear();
            }
        }
    }
    for at in tail.into_iter().filter(|_| ends) {
        fate[at] = Some(Removed::LineEnd);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The text that stays, and how many characters each rule has removed
    fn treated(text: &str, change: impl Fn(&mut Text)) -> (String, RemovedCounts) {
        let mut style = Text::default();
        change(&mut style);
        let mut counts = RemovedCounts::default();
        let mut units = Vec::new();
        for c in text.chars() {
            match linefeed(c, style.linefeed_treatment) {
                Some(c) => units.push(Unit::new(c, 0, &style, SuppressAtLineBreak::Auto)),
                None => counts[Removed::Linefeed as usize] += 1,
            }
        }
        treat(&mut units, true, &mut counts);
        let stays: String = units.iter().map(|unit| unit.c).collect();
        let removed: u32 = counts.iter().sum();
        assert_eq!(
            stays.chars().count() + removed as usize,
            text.chars().count()
        );
        (stays, counts)
    }

    fn text(source: &str, change: impl Fn(&mut Text)) -> String {
        treated(source, change).0
    }

    #[test]
    fn initial_values() {
        // One space of the indent goes at the start of the line, the others
        // because they follow it; the same at the end.
        assert_eq!(
            treated("\n   a \t b\n c\n  ", |_| {}),
            ("a b c".to_owned(), [0, 0, 3 + 2 + 1 + 2, 0, 1, 1])
        );
        assert_eq!(text("a\tb\rc", |_| {}), "a b c");
        assert_eq!(text(" \n\t ", |_| {}), "");
        // White space of XML only
        assert_eq!(
            text("\u{A0}\u{A0} \u{3000}", |_| {}),
            "\u{A0}\u{A0} \u{3000}"
        );
    }

    /// 7.16.7
    #[test]
    fn linefeeds() {
        use LinefeedTreatment::{Ignore, Preserve, TreatAsZeroWidthSpace};
        let with = |treatment| treated("a \n\n b\nc", move |t| t.linefeed_treatment = treatment);
        assert_eq!(with(Ignore), ("a bc".to_owned(), [3, 0, 1, 0, 0, 0]));
        assert_eq!(with(Preserve), ("a\n\nb\nc".to_owned(), [0, 0, 0, 2, 0, 0]));
        let zero = with(TreatAsZeroWidthSpace);
        assert_eq!(zero, ("a \u{200B}\u{200B} b\u{200B}c".to_owned(), [0; 6]));
    }

    /// 7.16.8, without collapsing
    #[test]
    fn treatment_around_linefeeds() {
        use WhiteSpaceTreatment as T;
        for (treatment, expected, counts) in [
            (T::Ignore, "a\nbc", [0, 6, 0, 0, 0, 0]),
            (T::Preserve, " a  \n b c ", [0; 6]),
            (T::IgnoreIfBeforeLinefeed, " a\n b c", [0, 0, 0, 0, 0, 3]),
            (T::IgnoreIfAfterLinefeed, "a  \nb c ", [0, 0, 0, 0, 2, 0]),
            (T::IgnoreIfSurroundingLinefeed, "a\nb c", [0, 0, 0, 0, 2, 3]),
        ] {
            let found = treated(" a  \n b c ", |t| {
                t.linefeed_treatment = LinefeedTreatment::Preserve;
                t.white_space_collapse = false;
                t.white_space_treatment = treatment;
            });
            assert_eq!(found, (expected.to_owned(), counts), "{treatment:?}");
        }
    }

    /// 7.16.12: collapsing discards spaces next to a line feed also where
    /// `white-space-treatment` would preserve them.
    #[test]
    fn collapsing_beside_linefeeds() {
        let found = treated(" a  \n  b ", |t| {
            t.linefeed_treatment = LinefeedTreatment::Preserve;
            t.white_space_treatment = WhiteSpaceTreatment::Preserve;
        });
        assert_eq!(found, (" a\nb ".to_owned(), [0, 0, 0, 4, 0, 0]));
    }

    /// The usual setting for program code
    #[test]
    fn preserved_code() {
        let code = "\n  if x:\n\n\t  run()  ";
        let found = text(code, |t| {
            t.linefeed_treatment = LinefeedTreatment::Preserve;
            t.white_space_treatment = WhiteSpaceTreatment::Preserve;
            t.white_space_collapse = false;
        });
        assert_eq!(found, code);
    }

    /// 7.17.3: a character other than a space vanishes only if it is told to,
    /// and with it the space next to it (4.7.2: the deletion is repeated).
    #[test]
    fn other_characters_can_be_suppressed() {
        let style = Text::default();
        let unit = |c, suppress| Unit::new(c, 0, &style, suppress);
        use SuppressAtLineBreak::{Auto, Retain, Suppress};
        let mut units = vec![
            unit(' ', Retain),
            unit('a', Auto),
            unit(' ', Auto),
            unit('-', Suppress),
            unit(' ', Auto),
        ];
        let mut counts = RemovedCounts::default();
        treat(&mut units, true, &mut counts);
        assert_eq!(units.iter().map(|u| u.c).collect::<String>(), " a");
        assert_eq!(counts, [0, 0, 0, 0, 0, 3]);
    }

    #[test]
    fn controls_do_not_part_white_space() {
        let style = Text::default();
        let space = Unit::new(' ', 0, &style, SuppressAtLineBreak::Auto);
        let letter = Unit::new('a', 0, &style, SuppressAtLineBreak::Auto);
        let control = Unit::kept('\u{202B}', 0, UnitKind::Control);
        let fixed = Unit::kept(' ', 0, UnitKind::Fixed);
        let mut units = vec![control, space, letter, space, control, space, fixed];
        treat(&mut units, true, &mut RemovedCounts::default());
        let text: String = units.iter().map(|u| u.c).collect();
        assert_eq!(text, "\u{202B}a \u{202B} ");
    }

    /// Every text of up to four characters, each with one of several settings, against
    /// the sentences of 7.16.8 and 7.16.12 taken one after the other
    #[test]
    fn short_texts_against_the_definitions() {
        use WhiteSpaceTreatment as T;
        let mut kinds = vec![('a', T::IgnoreIfSurroundingLinefeed, true)];
        for c in [' ', '\n'] {
            for treatment in [T::Ignore, T::Preserve, T::IgnoreIfBeforeLinefeed] {
                kinds.extend([(c, treatment, true), (c, treatment, false)]);
            }
        }
        kinds.push((' ', T::IgnoreIfAfterLinefeed, false));
        let expected = |text: &[(char, T, bool)]| -> Vec<(char, T, bool)> {
            let white = |c: char| c == ' ' || c == '\n';
            let mut text = text.to_vec();
            text.retain(|&(c, treatment, _)| c != ' ' || treatment != T::Ignore);
            // `the immediately preceding` one is white space
            let all = text.clone();
            let mut before = std::iter::once('a').chain(all.iter().map(|unit| unit.0));
            text.retain(|&(c, _, collapse)| {
                let before = before.next().unwrap_or('a');
                !(c == ' ' && collapse && white(before))
            });
            // Any space that is still next to a line feed, one by one
            while let Some(at) = (0..text.len().saturating_sub(1))
                .find(|&at| text[at].0 == ' ' && text[at].2 && text[at + 1].0 == '\n')
            {
                text.remove(at);
            }
            // The glyph-areas that would be the first or last of a line, again and again
            loop {
                let first = |at: usize| at == 0 || text[at - 1].0 == '\n';
                let last = |at: usize| at + 1 == text.len() || text[at + 1].0 == '\n';
                let deleted = (0..text.len()).find(|&at| {
                    let (c, treatment, _) = text[at];
                    let both = treatment == T::IgnoreIfSurroundingLinefeed;
                    c == ' '
                        && (first(at) && (both || treatment == T::IgnoreIfAfterLinefeed)
                            || last(at) && (both || treatment == T::IgnoreIfBeforeLinefeed))
                });
                let Some(at) = deleted else {
                    return text;
                };
                text.remove(at);
            }
        };
        let mut number = 0;
        for length in 0..=4_u32 {
            for mut code in 0..kinds.len().pow(length) {
                let text: Vec<_> = (0..length)
                    .map(|_| {
                        let kind = kinds[code % kinds.len()];
                        code /= kinds.len();
                        kind
                    })
                    .collect();
                let mut units: Vec<Unit> = Vec::new();
                for &(c, treatment, collapse) in &text {
                    let style = Text {
                        white_space_treatment: treatment,
                        white_space_collapse: collapse,
                        ..Text::default()
                    };
                    units.push(Unit::new(c, 0, &style, SuppressAtLineBreak::Auto));
                }
                treat(&mut units, true, &mut RemovedCounts::default());
                let found: Vec<_> = units
                    .iter()
                    .map(|u| (u.c, u.treatment, u.collapse))
                    .collect();
                assert_eq!(found, expected(&text), "{text:?}");
                number += 1;
            }
        }
        assert_eq!(number, (14_usize.pow(5) - 1) / 13);
    }
}
