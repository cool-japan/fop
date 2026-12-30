//! Places where a line can end (UAX #14)
//!
//! `icu_segmenter` finds them, or `unicode-linebreak` in a build without the
//! feature `segment-icu`. A search over all groups of three out of 60 characters,
//! and over each character up to U+1FFFF in 14 surroundings, found these
//! differences, where `|` is a place for a line end:
//!
//! | Text | `icu_segmenter` (Unicode 15.1) | `unicode-linebreak` (15.0) |
//! |---|---|---|
//! | spaces inside of quotation marks (LB15a, LB15b) | `« bonjour » |et` | `« |bonjour |» |et` |
//! | bracket after a quotation mark and a space (LB15 before 15.1) | `"a" |(b)` | `"a" (b)` |
//! | syllables of Balinese, Javanese and similar scripts (LB28a) | `ꦲ|ꦏ꧀ꦱ|ꦫ` | `ꦲꦏ꧀ꦱꦫ` |
//! | signs before an Arabic number, after a hyphen | `-\u{600}a` | `-|\u{600}a` |
//! | characters that are new in Unicode 15.1: U+2FFC to U+2FFF, U+31EF | `a|⿼|a` | `a⿼a` |
//! | four dotted circles in a row, a fault | `◌◌|◌◌` | `◌◌◌◌` |
//! | the signs U+1107F and U+1342F, whose class has changed | `漢𑁿漢` | `漢𑁿|漢` |
//!
//! Japanese text without such quotation marks has the same places in both. Only
//! `icu_segmenter` divides texts in Thai, Lao, Khmer and Burmese into words, by the models
//! that it has for these languages.

use crate::shape::{is_separator, is_word_space};
use std::borrow::Cow;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

/// How strict the rules for Japanese line ends are; the values of `line-break` in
/// CSS Text Level 3
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LineBreakRule {
    /// The rules of UAX #14
    #[default]
    Strict,
    /// Small kana and the prolonged sound mark can begin a line.
    Normal,
    /// Iteration marks such as `々` can begin a line, too.
    Loose,
    /// A line can end after every character.
    Anywhere,
}

/// Why a line can end at a place
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BreakKind {
    /// It has to, because of a line feed or the end of the text
    Mandatory,
    /// Between words
    Allowed,
    /// Inside of a word, where a hyphen appears
    Hyphen,
    /// Inside of a word that is longer than a line. Only layout makes these, from
    /// [`ShapedParagraph::emergency_breaks`](crate::ShapedParagraph::emergency_breaks).
    Emergency,
}

/// A place where a line can end
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BreakOpportunity {
    /// First byte of the next line
    pub offset: u32,
    /// End of this line without the spaces that vanish there
    pub content_end: u32,
    /// Why the line can end
    pub kind: BreakKind,
}

/// The opportunities of a text, the last of them at its end. `inside` are places in words,
/// where a line gets a hyphen.
pub(crate) fn opportunities(
    text: &str,
    rule: LineBreakRule,
    inside: &[u32],
) -> Vec<BreakOpportunity> {
    let breaks = between_words(text, rule);
    if inside.is_empty() {
        return breaks;
    }
    let mut all = Vec::with_capacity(breaks.len() + inside.len());
    let mut inside = inside.iter().copied().peekable();
    for at in breaks {
        while let Some(offset) = inside.next_if(|&offset| offset <= at.offset) {
            // What is known of a place without them counts more.
            if offset < at.offset {
                all.push(BreakOpportunity {
                    offset,
                    content_end: offset,
                    kind: BreakKind::Hyphen,
                });
            }
        }
        all.push(at);
    }
    all
}

fn between_words(text: &str, rule: LineBreakRule) -> Vec<BreakOpportunity> {
    let mut breaks = Vec::new();
    let mut start = 0;
    let mut add = |offset: usize| {
        if offset > start {
            breaks.push(opportunity(text, start..offset));
            start = offset;
        }
    };
    if rule == LineBreakRule::Anywhere {
        for (at, _) in text.grapheme_indices(true) {
            add(at);
        }
    } else {
        segment(text, rule, &mut add);
    }
    add(text.len());
    breaks
}

fn segment(text: &str, rule: LineBreakRule, mut add: impl FnMut(usize)) {
    let text = with_rule(text, rule);
    // LB7: never before a space, except at the start of a line. `icu_segmenter` finds
    // a place between two dotted circles and a space.
    let add = |offset: usize| {
        let (before, after) = text.split_at_checked(offset).unwrap_or((&text, ""));
        if !after.starts_with(' ') || before.ends_with(is_separator) {
            add(offset);
        }
    };
    #[cfg(feature = "segment-icu")]
    icu(&text).for_each(add);
    #[cfg(not(feature = "segment-icu"))]
    small(&text).into_iter().for_each(add);
}

/// The segmenters are used with their strict rules only. For the others, the
/// characters that they treat like ordinary kana are replaced by one of the same
/// length. The loose rules of `icu_segmenter` would also divide `「々`.
fn with_rule(text: &str, rule: LineBreakRule) -> Cow<'_, str> {
    let like_kana = |c: char| {
        let small = matches!(c,
            'ぁ' | 'ぃ' | 'ぅ' | 'ぇ' | 'ぉ' | 'っ' | 'ゃ' | 'ゅ' | 'ょ' | 'ゎ' | 'ゕ' | 'ゖ'
            | 'ァ' | 'ィ' | 'ゥ' | 'ェ' | 'ォ' | 'ッ' | 'ャ' | 'ュ' | 'ョ' | 'ヮ' | 'ヵ' | 'ヶ'
            | 'ー' | 'ㇰ'..='ㇿ' | '\u{FF67}'..='\u{FF70}');
        let repeated = matches!(c, '々' | '〻' | 'ゝ' | 'ゞ' | 'ヽ' | 'ヾ');
        match rule {
            LineBreakRule::Strict | LineBreakRule::Anywhere => false,
            LineBreakRule::Normal => small,
            LineBreakRule::Loose => small || repeated,
        }
    };
    if text.contains(like_kana) {
        text.replace(like_kana, "あ").into()
    } else {
        text.into()
    }
}

#[cfg(feature = "segment-icu")]
fn icu(text: &str) -> impl Iterator<Item = usize> + '_ {
    use icu_segmenter::options::LineBreakOptions;
    use icu_segmenter::LineSegmenter;
    // The default is the strictest value, as in UAX #14.
    let options = LineBreakOptions::default();
    let segmenter = if text.contains(is_without_spaces) {
        LineSegmenter::new_lstm(options)
    } else {
        LineSegmenter::new_for_non_complex_scripts(options)
    };
    segmenter.segment_str(text)
}

/// Thai, Lao, Burmese and Khmer, whose words are written without spaces between them
#[cfg(feature = "segment-icu")]
fn is_without_spaces(c: char) -> bool {
    matches!(c, '\u{E00}'..='\u{EFF}' | '\u{1000}'..='\u{109F}' | '\u{1780}'..='\u{17FF}'
        | '\u{19E0}'..='\u{19FF}' | '\u{A9E0}'..='\u{A9FF}' | '\u{AA60}'..='\u{AA7F}')
}

/// Whether two letters of Thai or Lao cannot be on different lines: a vowel that is written
/// before its consonant, or a sign that belongs to the letter before it
pub(crate) fn belongs_together(before: char, after: char) -> bool {
    matches!(before, '\u{E40}'..='\u{E44}' | '\u{EC0}'..='\u{EC4}')
        || matches!(
            after,
            '\u{E2F}'
                | '\u{E30}'
                | '\u{E32}'
                | '\u{E33}'
                | '\u{E45}'
                | '\u{E46}'
                | '\u{EAF}'
                | '\u{EB0}'
                | '\u{EB2}'
                | '\u{EB3}'
                | '\u{EBD}'
                | '\u{EC6}'
        )
}

#[cfg(any(test, not(feature = "segment-icu")))]
fn small(text: &str) -> Vec<usize> {
    use unicode_linebreak::linebreaks;
    let mut breaks: Vec<usize> = linebreaks(text).map(|(offset, _)| offset).collect();
    let found = breaks.len();
    breaks.extend(before_wide_brackets(text));
    if breaks.len() > found {
        breaks.sort_unstable();
        breaks.dedup();
    }
    breaks
}

/// The places between a letter or digit and an East Asian opening bracket, as in
/// `ABC「`. Since Unicode 13, LB30 keeps only other brackets with the letter, which
/// `unicode-linebreak` does not know.
#[cfg(any(test, not(feature = "segment-icu")))]
fn before_wide_brackets(text: &str) -> impl Iterator<Item = usize> + '_ {
    use unicode_linebreak::{break_property, BreakClass};
    let (mut after_letter, mut joined, mut alone) = (false, false, true);
    text.char_indices().filter_map(move |(at, c)| {
        let class = break_property(c.into());
        let wide = matches!(c, '\u{2329}' | '\u{2E80}'..='\u{A4CF}' | '\u{FE17}' | '\u{FE30}'..='\u{FE6F}' | '\u{FF00}'..='\u{FFEF}');
        // Nothing parts what a joiner joins (LB8a).
        let found = after_letter && !joined && wide && class == BreakClass::OpenPunctuation;
        joined = class == BreakClass::ZeroWidthJoiner;
        match class {
            BreakClass::Alphabetic
            | BreakClass::HebrewLetter
            | BreakClass::Numeric
            // These count as letters (LB1).
            | BreakClass::Ambiguous
            | BreakClass::ComplexContext
            | BreakClass::Unknown => {
                after_letter = true;
            }
            // Accents belong to the letter, and count as one if there is none (LB9,
            // LB10).
            BreakClass::CombiningMark | BreakClass::ZeroWidthJoiner => after_letter |= alone,
            _ => after_letter = false,
        }
        alone = matches!(
            class,
            BreakClass::Space
                | BreakClass::ZeroWidthSpace
                | BreakClass::Mandatory
                | BreakClass::CarriageReturn
                | BreakClass::LineFeed
                | BreakClass::NextLine
        );
        found.then_some(at)
    })
}

/// `line` is the text since the opportunity before.
fn opportunity(text: &str, line: Range<usize>) -> BreakOpportunity {
    let (start, offset) = (line.start, line.end);
    let part = text.get(line).unwrap_or("");
    let vanishes = |c| is_separator(c) || c == '\u{200B}' || is_word_space(c) && c != '\u{A0}';
    let kind = match part.chars().next_back() {
        _ if offset == text.len() => BreakKind::Mandatory,
        Some(c) if is_separator(c) => BreakKind::Mandatory,
        Some('\u{AD}') => BreakKind::Hyphen,
        _ => BreakKind::Allowed,
    };
    // The caller checks that the text has less than 4 GiB.
    BreakOpportunity {
        offset: offset as u32,
        content_end: (start + part.trim_end_matches(vanishes).len()) as u32,
        kind,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STRICT: LineBreakRule = LineBreakRule::Strict;

    fn divided(text: &str, breaks: impl IntoIterator<Item = usize>) -> String {
        let mut start = 0;
        let mut parts = Vec::new();
        for offset in breaks.into_iter().filter(|&offset| offset > 0) {
            parts.push(&text[start..offset]);
            start = offset;
        }
        parts.join("|")
    }

    fn with(text: &str, rule: LineBreakRule) -> String {
        let breaks = opportunities(text, rule, &[]);
        divided(text, breaks.iter().map(|at| at.offset as usize))
    }

    /// Line starts and ends that Japanese typesetting forbids (JIS X 4051: 行頭禁則,
    /// 行末禁則), and the rules of UAX #14 for Latin text
    #[test]
    fn places_in_japanese_and_latin_text() {
        for (text, expected) in [
            ("東京、「大阪」。", "東|京、|「大|阪」。"),
            ("キャッシュー々", "キャッ|シュー々"),
            ("ABC「東京」def", "ABC|「東|京」|def"),
            ("no-break\u{A0}space", "no-|break\u{A0}space"),
            ("a b  c", "a |b  |c"),
            ("a\u{2329}b", "a|\u{2329}b"),
            ("http://example.org/a", "http://|example.org/|a"),
        ] {
            assert_eq!(with(text, STRICT), expected);
            assert_eq!(divided(text, small(text)), expected, "the small one");
        }
    }

    /// UAX #14, LB7
    #[test]
    fn no_line_begins_with_a_space() {
        assert_eq!(with("◌◌ a", STRICT), "◌◌ |a");
        assert_eq!(with("a\n b", STRICT), "a\n| |b");
    }

    #[test]
    fn looser_rules() {
        let text = "キャッシュー々「々";
        assert_eq!(
            with(text, LineBreakRule::Normal),
            "キ|ャ|ッ|シ|ュ|ー々|「々"
        );
        assert_eq!(
            with(text, LineBreakRule::Loose),
            "キ|ャ|ッ|シ|ュ|ー|々|「々"
        );
        let text = "a。e\u{301} b";
        assert_eq!(with(text, LineBreakRule::Anywhere), "a|。|e\u{301}| |b");
    }

    #[test]
    fn kinds_of_places_and_the_spaces_that_vanish() {
        use BreakKind::{Allowed, Hyphen, Mandatory};
        let kinds = |text| {
            let all = opportunities(text, STRICT, &[]).into_iter();
            all.map(|at| (at.offset, at.content_end, at.kind))
                .collect::<Vec<_>>()
        };
        assert_eq!(kinds(""), []);
        assert_eq!(
            kinds("ab  c\u{AD}d\ne"),
            [
                (4, 2, Allowed),
                (7, 7, Hyphen),
                (9, 8, Mandatory),
                (10, 10, Mandatory)
            ]
        );
        assert_eq!(kinds("\r\n \n"), [(2, 0, Mandatory), (4, 2, Mandatory)]);
        // Neither a space without break nor one of a Japanese paragraph vanishes.
        assert_eq!(kinds("a\u{A0}"), [(3, 3, Mandatory)]);
        assert_eq!(kinds("\u{3000}"), [(3, 3, Mandatory)]);
    }

    /// The table at the head of this file
    #[cfg(feature = "segment-icu")]
    #[test]
    fn differences_between_the_segmenters() {
        for (text, by_icu, by_small) in [
            ("« bonjour » et", "« bonjour » |et", "« |bonjour |» |et"),
            ("\"a\" (b)", "\"a\" |(b)", "\"a\" (b)"),
            ("ꦲꦏ꧀ꦱꦫ", "ꦲ|ꦏ꧀ꦱ|ꦫ", "ꦲꦏ꧀ꦱꦫ"),
            ("-\u{600}a", "-\u{600}a", "-|\u{600}a"),
            ("a⿼a", "a|⿼|a", "a⿼a"),
            ("◌◌◌◌", "◌◌|◌◌", "◌◌◌◌"),
            ("漢𑁿漢", "漢𑁿漢", "漢𑁿|漢"),
        ] {
            assert_eq!(divided(text, icu(text)), by_icu);
            assert_eq!(divided(text, small(text)), by_small);
        }
    }

    /// Words by the models: "Thai language", "country", "hello" and "people" in the four
    /// scripts whose words have no spaces between them
    #[cfg(feature = "segment-icu")]
    #[test]
    fn words_without_spaces() {
        for (text, expected) in [
            ("ภาษาไทยภาษา", "ภาษา|ไทย|ภาษา"),
            ("ພາສາລາວພາສາ", "ພາສາ|ລາວ|ພາສາ"),
            ("ភាសាខ្មែរភាសា", "ភាសា|ខ្មែរ|ភាសា"),
            ("မြန်မာစကားမြန်မာ", "မြန်မာ|စကား|မြန်မာ"),
        ] {
            assert_eq!(divided(text, icu(text)), expected);
            assert_eq!(divided(text, small(text)), text, "the small one");
        }
        // Text around them is not changed by that.
        assert_eq!(
            divided("東京、「大阪」ภาษาไทย a", icu("東京、「大阪」ภาษาไทย a")),
            "東|京、|「大|阪」|ภาษา|ไทย |a"
        );
    }

    #[cfg(feature = "segment-icu")]
    #[test]
    fn the_segmenters_agree_on_japanese_text() {
        let characters: Vec<char> =
            "漢あぁアァー々、。「」（）・！？…‥―〜　 aB1,.-(%￥¥\u{3099}\u{FFFC}"
                .chars()
                .collect();
        let each = || characters.iter();
        for (a, b, c) in
            each().flat_map(|a| each().flat_map(move |b| each().map(move |c| (a, b, c))))
        {
            let text: String = ['字', *a, *b, *c, '字'].iter().collect();
            assert_eq!(divided(&text, icu(&text)), divided(&text, small(&text)));
        }
    }
}
