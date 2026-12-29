//! The places inside of the words of a paragraph where `hyphenate="true"` lets lines end
//! (XSL-FO 1.1, 7.10)
//!
//! A word is a row of letters. What is around it, such as punctuation, brackets, digits or a
//! hyphen that the author has written, is none. What looks like an address, a path or a name
//! in a program is left alone, because a hyphen would change it.

use super::items::{InlineKind, Piece};
use crate::events::{HYPHENATION_LANGUAGE, HYPHENATION_VARIANT};
use crate::hyphenation::Patterns;
use crate::Services;
use fop_context::{Context, Event, Severity};
use fop_core::style::{ComputedStyle, Language};
use fop_core::{FoTree, Result};
use fop_fonts::LanguageTag;
use std::ops::Range;
use std::sync::Arc;
use unicode_normalization::char::is_combining_mark;

const SOFT_HYPHEN: char = '\u{AD}';

/// The bytes inside of words before which a line can end with a hyphen, in their order
pub(super) fn word_breaks(
    text: &str,
    pieces: &[Piece],
    tree: &FoTree,
    services: Services<'_>,
) -> Result<Vec<u32>> {
    let mut points = Vec::new();
    if !pieces.iter().any(is_divided) {
        return Ok(points);
    }
    let mut words = Words {
        text,
        pieces,
        next: 0,
        tree,
        services,
        known: None,
    };
    let mut end = 0;
    for token in text.split(is_between_tokens) {
        let start = end;
        end += token.len();
        // The character after it
        let after = text.get(end..).and_then(|rest| rest.chars().next());
        if !token.is_empty() && !is_technical(token) {
            services.ctx.checkpoint()?;
            for part in parts(token) {
                words.divide(start + part.start..start + part.end, &mut points)?;
            }
        }
        end += after.map_or(0, char::len_utf8);
    }
    Ok(points)
}

fn is_divided(piece: &Piece) -> bool {
    piece.kind == InlineKind::Text && piece.frame.style.language.hyphenate
}

/// White space, the ends of paragraphs, objects, and control characters for the direction
fn is_between_tokens(c: char) -> bool {
    c.is_whitespace()
        || c.is_control()
        || matches!(c, '\u{FFFC}' | '\u{200B}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}')
}

/// Whether something between two spaces is an address, a path or a name in a program
fn is_technical(token: &str) -> bool {
    let token = token.trim_matches(|c: char| {
        matches!(
            c,
            '(' | ')' | '[' | ']' | '{' | '}' | '<' | '>' | ',' | ';' | '!' | '?' | '"'
        ) || matches!(
            c,
            '“' | '”' | '„' | '«' | '»' | '‹' | '›' | '‘' | '’' | '\'' | ':'
        )
    });
    if token.contains(['@', '\\', '_', '=', '#', '|'])
        || token.contains("://")
        || token.starts_with(['/', '~', '$', '%', '.'])
        || token
            .get(..4)
            .is_some_and(|start| start.eq_ignore_ascii_case("www."))
    {
        return true;
    }
    // A dot between two letters: a host, a file or `a.b()`. After one letter it can be an
    // abbreviation, such as `z.B`, which nothing divides anyway.
    let mut before = None;
    let mut letters = token.chars().peekable();
    while let Some(c) = letters.next() {
        let after = letters.peek().copied();
        let is_letter = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
        if c == '.' && is_letter(before) && is_letter(after) {
            return true;
        }
        before = Some(c);
    }
    false
}

/// The rows of letters in a token. Apostrophes are in them, and those with a digit next to
/// them are left out.
fn parts(token: &str) -> Vec<Range<usize>> {
    let is_inside = |c: char| {
        c.is_alphanumeric()
            || is_combining_mark(c)
            || matches!(c, '\'' | '\u{2019}' | '\u{200C}' | '\u{200D}' | SOFT_HYPHEN)
    };
    let mut parts = Vec::new();
    let mut start = 0;
    for part in token.split(|c| !is_inside(c)) {
        if !part.contains(char::is_numeric) && !part.is_empty() {
            parts.push(start..start + part.len());
        }
        start += part.len();
        let after = token.get(start..).and_then(|rest| rest.chars().next());
        start += after.map_or(0, char::len_utf8);
    }
    parts
}

/// `language`, `country` and `script`
type Properties = [Option<Arc<str>>; 3];

/// The language of the last word
struct Known {
    /// The properties that it is made of
    of: Properties,
    patterns: Option<Arc<Patterns>>,
}

struct Words<'a> {
    text: &'a str,
    pieces: &'a [Piece],
    /// The first piece that does not end before the last word
    next: usize,
    tree: &'a FoTree,
    services: Services<'a>,
    known: Option<Known>,
}

impl Words<'_> {
    /// Adds the places in a row of letters.
    fn divide(&mut self, word: Range<usize>, points: &mut Vec<u32>) -> Result<()> {
        let Some(text) = self.text.get(word.clone()) else {
            return Ok(());
        };
        if text.contains(SOFT_HYPHEN) {
            // The author knows better (CSS Text 3, 5.4).
            return Ok(());
        }
        let ends = |piece: &&Piece| piece.range.end as usize <= word.start;
        self.next += self.pieces[self.next..].iter().take_while(ends).count();
        let pieces = self.pieces;
        let all = pieces[self.next..].iter();
        let mut all = all.take_while(|piece| (piece.range.start as usize) < word.end);
        // Empty objects do not matter, but reserved text is not the text of the page.
        let Some(first) = all.next() else {
            return Ok(());
        };
        let (mut last, mut divided) = (first, is_divided(first));
        for piece in all.filter(|piece| !piece.range.is_empty()) {
            let same = [first, piece].map(|piece| tag_values(&piece.frame.style.language));
            if piece.kind != InlineKind::Text || same[0] != same[1] {
                return Ok(());
            }
            divided |= is_divided(piece);
            last = piece;
        }
        if !divided || first.kind != InlineKind::Text {
            return Ok(());
        }
        let Some(patterns) = self.patterns(first)? else {
            return Ok(());
        };
        let of = |style: &ComputedStyle| {
            let language = &style.language;
            let [before, after] = [
                language.hyphenation_remain_character_count,
                language.hyphenation_push_character_count,
            ];
            [before, after]
        };
        let bounds = patterns.bounds();
        let bounds = [
            of(&first.frame.style)[0].max(bounds[0]),
            of(&last.frame.style)[1].max(bounds[1]),
        ];
        let is_turkish = matches!(
            tag_values(&first.frame.style.language)[0],
            Some("tr" | "az")
        );
        let is_apostrophe = |c: char| matches!(c, '\'' | '\u{2019}');
        let mut start = word.start;
        let mut number = self.next;
        let parts = text.split(|c| !patterns.has_apostrophe() && is_apostrophe(c));
        for part in parts {
            // Those at the ends of a word are quotation marks.
            let trimmed = part.trim_start_matches(is_apostrophe);
            let begin = start + part.len() - trimmed.len();
            let trimmed = trimmed.trim_end_matches(is_apostrophe);
            let found = patterns.divisions(trimmed, bounds, is_turkish);
            let found = found.iter().map(|&at| begin + at as usize);
            points.extend(
                found
                    .filter(|&at| self.is_divided_at(at, &mut number))
                    .map(|at| at as u32),
            );
            start += part.len();
            let after = self.text.get(start..).and_then(|rest| rest.chars().next());
            start += after.map_or(0, char::len_utf8);
        }
        Ok(())
    }

    /// Whether the letters on both sides of a place are in text that is divided. `number` is
    /// that of a piece that does not begin after the place, and goes on with the places: a word
    /// can be in very many pieces.
    fn is_divided_at(&self, at: usize, number: &mut usize) -> bool {
        let from = |number: usize| {
            let pieces = self.pieces.get(number..).unwrap_or_default().iter();
            pieces.inspect(|_| super::collect::work(1))
        };
        let before = |letter: usize| move |piece: &&Piece| piece.range.end as usize <= letter;
        *number += from(*number).take_while(before(at - 1)).count();
        let after = *number + from(*number).take_while(before(at)).count();
        let has = |number: usize| self.pieces.get(number).is_some_and(is_divided);
        has(*number) && has(after)
    }

    /// The patterns for the language of a piece. That there are none is reported.
    fn patterns(&mut self, piece: &Piece) -> Result<Option<Arc<Patterns>>> {
        let language = &piece.frame.style.language;
        if let Some(known) = &self.known {
            if known.of.each_ref().map(Option::as_deref) == tag_values(language) {
                return Ok(known.patterns.clone());
            }
        }
        let tag = LanguageTag::new(
            language.language.as_deref().unwrap_or_default(),
            language.script.as_deref(),
            language.country.as_deref(),
        );
        let ctx = match self.tree.get(piece.frame.node) {
            Some(node) => self.services.ctx.at(node.location),
            None => self.services.ctx.clone(),
        };
        let patterns = match &tag {
            Some(tag) => self.services.hyphenation.patterns(&ctx, tag)?,
            None => None,
        };
        report(&ctx, tag.as_ref(), patterns.as_deref())?;
        self.known = Some(Known {
            of: [
                language.language.clone(),
                language.country.clone(),
                language.script.clone(),
            ],
            patterns: patterns.clone(),
        });
        Ok(patterns)
    }
}

fn tag_values(language: &Language) -> [Option<&str>; 3] {
    [
        language.language.as_deref(),
        language.country.as_deref(),
        language.script.as_deref(),
    ]
}

fn report(ctx: &Context, tag: Option<&LanguageTag>, patterns: Option<&Patterns>) -> Result<()> {
    let event = match (tag, patterns) {
        (None, _) => Event::new(
            HYPHENATION_LANGUAGE,
            Severity::Warning,
            "hyphenate=\"true\" has no effect on text without a language: set language or xml:lang",
        )
        .with_param("language", "none"),
        (Some(tag), None) => Event::new(
            HYPHENATION_LANGUAGE,
            Severity::Warning,
            format!(
                "words in the language {} are not hyphenated: there are no patterns for it",
                tag.language()
            ),
        )
        .with_param("language", tag.language()),
        (Some(tag), Some(patterns)) => {
            let country = tag.country().filter(|country| *country != "US");
            let Some(country) = country.filter(|_| patterns.is_american()) else {
                return Ok(());
            };
            let message = format!(
                "words of en-{country} are hyphenated with the patterns for American English"
            );
            Event::new(HYPHENATION_VARIANT, Severity::Info, message).with_param("country", country)
        }
    };
    Ok(ctx.report(event)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only what a reader would take for words is one.
    #[test]
    fn words_and_other_things() {
        let words = |token: &str| {
            let found = parts(token).into_iter();
            let words: Vec<String> = found.map(|part| token[part].to_owned()).collect();
            words.join("|")
        };
        for (token, expected) in [
            ("„Silbentrennung“,", "Silbentrennung"),
            ("(l’éléphant)", "l’éléphant"),
            (
                "Eisenbahn-Knotenpunkt/Bahnhof",
                "Eisenbahn|Knotenpunkt|Bahnhof",
            ),
            ("3-dimensional", "dimensional"),
            ("mp3player", ""),
            ("e\u{301}le\u{300}ve", "e\u{301}le\u{300}ve"),
        ] {
            assert!(!is_technical(token), "{token}");
            assert_eq!(words(token), expected);
        }
        for token in [
            "http://example.org/documentation",
            "www.example.org",
            "(example.org)",
            "someone@example.org",
            "/usr/share/documentation",
            "C:\\Documents",
            "long_identifier",
            "key=value",
            "module.function()",
        ] {
            assert!(is_technical(token), "{token}");
        }
        // The dot at the end of a sentence
        assert!(!is_technical("documentation."));
        assert!(!is_technical("documentation...“"));
    }
}
