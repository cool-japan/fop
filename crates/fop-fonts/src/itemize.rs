//! Dividing a paragraph into runs of one level, script and font

use crate::paragraph::{BaseDirection, ParagraphInput, TextStyle};
use crate::shape::{is_ideographic, is_separator, Script};
use crate::{ChosenFonts, FontError, FontKey, FontSession, HanForms};
use fop_context::Context;
use std::borrow::Cow;
use std::ops::Range;
use std::sync::Arc;
use unicode_bidi::{BidiClass, BidiInfo, Level};
use unicode_normalization::{is_nfc_quick, IsNormalized, UnicodeNormalization};
use unicode_script::{Script as UnicodeScript, UnicodeScript as _};
use unicode_segmentation::UnicodeSegmentation;

/// Stands for an image or another object in the text
pub(crate) const OBJECT: char = '\u{FFFC}';

/// A part of a paragraph that is shaped at once
#[derive(Clone, Debug)]
pub(crate) struct Item {
    pub range: Range<usize>,
    pub span: usize,
    pub level: u8,
    pub script: Script,
    pub font: FontKey,
    /// The first available font of the style
    pub primary: FontKey,
    /// No font has the characters, and that has been reported.
    pub missing: bool,
    pub object: bool,
}

/// A paragraph for UAX #9: ends after a line feed
#[derive(Clone, Copy, Debug)]
pub(crate) struct BidiParagraph {
    pub end: u32,
    pub level: u8,
}

pub(crate) struct Itemized {
    pub items: Vec<Item>,
    pub paragraphs: Vec<BidiParagraph>,
}

/// Divides the text. The spans have been checked.
pub(crate) fn itemize(
    session: &FontSession,
    ctx: &Context,
    input: &ParagraphInput<'_>,
) -> Result<Itemized, FontError> {
    let text = input.text;
    let base = match input.base_direction {
        BaseDirection::LeftToRight => Some(Level::ltr()),
        BaseDirection::RightToLeft => Some(Level::rtl()),
        BaseDirection::Auto => None,
    };
    let (levels, paragraphs) = levels(text, base);
    let scripts = script_runs(text);
    let fonts = font_runs(session, ctx, input)?;

    let mut items: Vec<Item> = Vec::new();
    let mut levels = levels.into_iter().peekable();
    let mut scripts = scripts.into_iter().peekable();
    let mut start = 0;
    for part in fonts {
        while start < part.end {
            while levels.next_if(|&(end, _)| end <= start).is_some() {}
            while scripts.next_if(|&(end, _)| end <= start).is_some() {}
            let (level_end, level) = levels.peek().copied().unwrap_or((text.len(), 0));
            let (script_end, script) = scripts.peek().copied().unwrap_or((text.len(), COMMON));
            let end = part.end.min(level_end);
            // An object has no script.
            let end = if part.object {
                end
            } else {
                end.min(script_end)
            };
            items.push(Item {
                range: start..end,
                span: part.span,
                level,
                script,
                font: part.font,
                primary: part.primary,
                missing: part.missing,
                object: part.object,
            });
            start = end;
        }
    }
    Ok(Itemized { items, paragraphs })
}

/// The parts of a text with the same level, and its paragraphs, of which each ends after a
/// line feed. `base` is the level of these if it is given.
fn levels(text: &str, base: Option<Level>) -> (Vec<(usize, u8)>, Vec<BidiParagraph>) {
    if base != Some(Level::rtl()) && !text.is_empty() && text.chars().all(is_plain) {
        let end = text.len();
        let paragraph = BidiParagraph {
            end: end as u32,
            level: 0,
        };
        return (vec![(end, 0)], vec![paragraph]);
    }
    let bidi = BidiInfo::new(text, base);
    let paragraphs = bidi.paragraphs.iter().map(|paragraph| BidiParagraph {
        end: paragraph.range.end as u32,
        level: paragraph.level.number(),
    });
    (level_runs(&bidi), paragraphs.collect())
}

/// Whether a character does not change the direction or end a paragraph (UAX #9). Before
/// Hebrew there are only letters from left to right, and characters without a direction.
fn is_plain(c: char) -> bool {
    c < '\u{590}' && !c.is_control()
}

const COMMON: Script = Script(*b"Zyyy");

/// The end and the level of the parts with the same level. Tabs and line feeds,
/// with the spaces before them, have the level of the paragraph (UAX #9, L1); the
/// spaces at the end of a line follow when the line is known.
fn level_runs(bidi: &BidiInfo<'_>) -> Vec<(usize, u8)> {
    let mut runs: Vec<(usize, u8)> = Vec::new();
    let mut add = |end: usize, level: Level| match runs.last_mut() {
        Some(last) if last.1 == level.number() => last.0 = end,
        _ => runs.push((end, level.number())),
    };
    for paragraph in &bidi.paragraphs {
        let text = bidi.text.get(paragraph.range.clone()).unwrap_or("");
        // Spaces whose level is not known before the next character
        let mut spaces: Option<usize> = None;
        for (at, c) in text.char_indices() {
            let start = paragraph.range.start + at;
            let end = start + c.len_utf8();
            match bidi.original_classes.get(start) {
                Some(BidiClass::B | BidiClass::S) => {
                    spaces = None;
                    add(end, paragraph.level);
                }
                Some(class) if is_space_class(*class) => {
                    spaces.get_or_insert(start);
                }
                _ => {
                    if let Some(first) = spaces.take() {
                        add_spaces(bidi, first..start, &mut add);
                    }
                    let level = bidi.levels.get(start).copied();
                    add(end, level.unwrap_or(paragraph.level));
                }
            }
        }
        if let Some(first) = spaces {
            add_spaces(bidi, first..paragraph.range.end, &mut add);
        }
    }
    runs
}

fn add_spaces(bidi: &BidiInfo<'_>, range: Range<usize>, add: &mut impl FnMut(usize, Level)) {
    let text = bidi.text.get(range.clone()).unwrap_or("");
    for (at, c) in text.char_indices() {
        let start = range.start + at;
        let end = start + c.len_utf8();
        let mut level = bidi.levels.get(start).copied();
        if matches!(c, '\u{200C}' | '\u{200D}') {
            // A joiner has the level of what is before it (UAX #9, 5.2), but it can belong to
            // a letter behind it, whose form it decides.
            level = level.max(bidi.levels.get(end).copied());
        }
        add(end, level.unwrap_or(Level::ltr()));
    }
}

fn is_space_class(class: BidiClass) -> bool {
    use BidiClass::{BN, FSI, LRE, LRI, LRO, PDF, PDI, RLE, RLI, RLO, WS};
    matches!(
        class,
        WS | FSI | LRI | RLI | PDI | LRE | RLE | LRO | RLO | PDF | BN
    )
}

/// Whether a character at the end of a line goes to the end of the line (UAX #9,
/// L1), whatever its level is
pub(crate) fn follows_the_line(c: char) -> bool {
    let class = unicode_bidi::bidi_class(c);
    is_space_class(class) || matches!(class, BidiClass::S | BidiClass::B)
}

/// The end and the script of the parts with the same script. Characters of all
/// scripts, such as punctuation, join the part before them, or at the beginning
/// the one after. Han and kana are one part, as in a Japanese sentence.
fn script_runs(text: &str) -> Vec<(usize, Script)> {
    let mut runs: Vec<(usize, Script)> = Vec::new();
    let mut current: Option<UnicodeScript> = None;
    for (at, c) in text.char_indices() {
        if c.is_ascii() {
            // The most usual letters need no search in the table.
            if !c.is_ascii_alphabetic() || current == Some(UnicodeScript::Latin) {
                continue;
            }
        }
        let script = match c.script() {
            _ if is_ideographic(c) => match c.script() {
                script @ (UnicodeScript::Han | UnicodeScript::Bopomofo) => script,
                UnicodeScript::Hiragana | UnicodeScript::Katakana => UnicodeScript::Hiragana,
                // `、` or a letter of full width
                _ => UnicodeScript::Han,
            },
            UnicodeScript::Common | UnicodeScript::Inherited => continue,
            script => script,
        };
        match current {
            Some(before) if before != script => match join(before, script) {
                Some(joined) => current = Some(joined),
                None => {
                    runs.push((at, tag(before)));
                    current = Some(script);
                }
            },
            _ => current = Some(script),
        }
    }
    let last = current.map_or(COMMON, tag);
    runs.push((text.len(), last));
    runs
}

/// The script for a part with characters of both, if they are written together
fn join(a: UnicodeScript, b: UnicodeScript) -> Option<UnicodeScript> {
    use UnicodeScript::{Bopomofo, Han, Hiragana};
    match (a, b) {
        (Han, Hiragana) | (Hiragana, Han) => Some(Hiragana),
        (Han, Bopomofo) | (Bopomofo, Han) => Some(Bopomofo),
        _ => None,
    }
}

fn tag(script: UnicodeScript) -> Script {
    match script.short_name().as_bytes() {
        &[a, b, c, d] => Script([a, b, c, d]),
        _ => COMMON,
    }
}

/// A part of a span with one font
struct FontPart {
    end: usize,
    span: usize,
    font: FontKey,
    primary: FontKey,
    missing: bool,
    object: bool,
}

fn font_runs(
    session: &FontSession,
    ctx: &Context,
    input: &ParagraphInput<'_>,
) -> Result<Vec<FontPart>, FontError> {
    let mut parts: Vec<FontPart> = Vec::new();
    // Looks through the paragraph, so once for all spans
    let mut forms_of_text: Option<HanForms> = None;
    let mut before: Option<(&Arc<TextStyle>, Arc<ChosenFonts>, Option<FontKey>)> = None;
    for (span, given) in input.spans.iter().enumerate() {
        let range = given.range.start as usize..given.range.end as usize;
        if range.is_empty() {
            continue;
        }
        let style = &given.style;
        let same = before
            .take()
            .filter(|(old, ..)| Arc::ptr_eq(old, style) || *old == style);
        // Punctuation stays in the font before it only if the style is the same.
        let (fonts, mut previous) = match same {
            Some((_, fonts, font)) => (fonts, font),
            None => (session.fonts_for(ctx, &style.font)?, None),
        };
        let language = style.font.language.as_ref();
        let forms = language.and_then(HanForms::of_language).unwrap_or_else(|| {
            *forms_of_text.get_or_insert_with(|| HanForms::of(None, input.text))
        });
        let text = input.text.get(range.clone()).unwrap_or("");
        let mut start = range.start;
        for piece in text.split_inclusive(OBJECT) {
            let words = piece.strip_suffix(OBJECT);
            let has_object = words.is_some();
            let words = words.unwrap_or(piece);
            let prepared = Prepared::new(words);
            let runs = session
                .fonts()
                .font_runs(ctx, &fonts, &prepared.text, forms, previous)?;
            for run in runs {
                if !run.missing {
                    previous = Some(run.font);
                }
                let end = start + prepared.original(run.range.end);
                match parts.last_mut() {
                    Some(last)
                        if (last.span, last.font, last.missing, last.object)
                            == (span, run.font, run.missing, false) =>
                    {
                        last.end = end;
                    }
                    _ => parts.push(FontPart {
                        end,
                        span,
                        font: run.font,
                        primary: fonts.primary(),
                        missing: run.missing,
                        object: false,
                    }),
                }
            }
            start += piece.len();
            if has_object {
                parts.push(FontPart {
                    end: start,
                    span,
                    font: fonts.primary(),
                    primary: fonts.primary(),
                    missing: false,
                    object: true,
                });
            }
        }
        before = Some((style, fonts, previous));
    }
    Ok(parts)
}

/// A text as the search for fonts needs it: ends of lines are invisible, and a
/// letter with an accent is one character where Unicode has one, because that is
/// what is shaped.
struct Prepared<'a> {
    text: Cow<'a, str>,
    /// Ends of the graphemes whose length has changed, here and in the original
    changed: Vec<(usize, usize)>,
}

impl<'a> Prepared<'a> {
    fn new(original: &'a str) -> Self {
        let mut text = Cow::Borrowed(original);
        let mut changed = Vec::new();
        if original.bytes().all(|byte| (b' '..=b'~').contains(&byte)) {
            // Nothing to replace, and nothing to put together
            return Self { text, changed };
        }
        if original.contains(is_separator) {
            // Of the same length as what they replace
            let invisible = |c: char| match c {
                _ if !is_separator(c) => c,
                '\u{2028}' | '\u{2029}' => '\u{2060}',
                '\u{85}' => '\u{AD}',
                _ => '\u{1}',
            };
            text = Cow::Owned(original.chars().map(invisible).collect());
        }
        if is_nfc_quick(text.chars()) != IsNormalized::Yes {
            let mut composed = String::with_capacity(text.len());
            for (at, cluster) in text.grapheme_indices(true) {
                // A single character stays what it is, such as a Han character
                // for compatibility.
                if cluster.chars().nth(1).is_none() {
                    composed.push_str(cluster);
                    continue;
                }
                let start = composed.len();
                composed.extend(cluster.nfc());
                if composed.len() - start != cluster.len() {
                    changed.push((composed.len(), at + cluster.len()));
                }
            }
            text = Cow::Owned(composed);
        }
        Self { text, changed }
    }

    /// The place in the original for the end of a grapheme
    fn original(&self, at: usize) -> usize {
        let next = self.changed.partition_point(|&(end, _)| end <= at);
        match next.checked_sub(1).and_then(|last| self.changed.get(last)) {
            Some(&(here, original)) => original + (at - here),
            None => at,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Texts without a letter from right to left have the levels of the whole algorithm.
    #[test]
    fn plain_texts_have_the_levels_of_the_algorithm() {
        let mut seed = 7_u64;
        let mut next = |most: usize| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) as usize % most
        };
        let chars: Vec<char> = (' '..'\u{590}').filter(|&c| is_plain(c)).collect();
        for _ in 0..5_000 {
            // Digits and signs have the most rules.
            let text: String = (0..=next(12))
                .map(|_| {
                    let most = if next(3) == 0 { chars.len() } else { 40 };
                    chars[next(most)]
                })
                .collect();
            for base in [None, Some(Level::ltr())] {
                let bidi = BidiInfo::new(&text, base);
                let (runs, paragraphs) = levels(&text, base);
                assert_eq!(runs, level_runs(&bidi), "{text:?}");
                let ends: Vec<(u32, u8)> = paragraphs.iter().map(|p| (p.end, p.level)).collect();
                let expected = bidi.paragraphs.iter();
                let expected: Vec<(u32, u8)> = expected
                    .map(|p| (p.range.end as u32, p.level.number()))
                    .collect();
                assert_eq!(ends, expected, "{text:?}");
            }
        }
    }

    /// Scripts.txt of Unicode: the letters of ASCII are Latin, all else in it is of all scripts.
    #[test]
    fn scripts_of_ascii() {
        for c in (0..128_u8).map(char::from) {
            let expected = if c.is_ascii_alphabetic() {
                UnicodeScript::Latin
            } else {
                UnicodeScript::Common
            };
            assert_eq!(c.script(), expected, "{c:?}");
        }
        let runs = script_runs("1 a b\u{3B1}1 c");
        let (latin, greek) = (Script(*b"Latn"), Script(*b"Grek"));
        assert_eq!(runs, [(5, latin), (9, greek), (10, latin)]);
    }
}
