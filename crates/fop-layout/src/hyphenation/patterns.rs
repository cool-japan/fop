//! Patterns and exceptions, and what they say about a word

use fop_types::NumberMap;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use unicode_normalization::UnicodeNormalization;
use unicode_segmentation::UnicodeSegmentation;

/// The longest pattern, in characters
const MAX_LENGTH: usize = 100;

/// The patterns of one language
#[derive(Debug, Default)]
pub struct Patterns {
    source: Source,
    /// The least numbers of letters before and after a division
    pub(super) bounds: [u32; 2],
    /// Whether an apostrophe is a letter for them
    pub(super) has_apostrophe: bool,
    cache: Mutex<Cache>,
}

/// The divisions of the last words by their [bounds](Patterns::bounds). Most words of a text
/// are in it many times.
type Cache = HashMap<[u32; 2], HashMap<Box<str>, Arc<[u32]>>>;

/// How many words are kept
const MOST_WORDS: usize = 20_000;

#[derive(Debug)]
enum Source {
    Own(Trie),
    #[cfg(feature = "hyphenation")]
    BuiltIn(super::built_in::Language),
}

impl Default for Source {
    fn default() -> Self {
        Self::Own(Trie::default())
    }
}

/// Patterns that are read from a file
#[derive(Debug, Default)]
struct Trie {
    /// The next node after a node and a character
    next: NumberMap<u64, u32>,
    /// For each node its value in `levels`; the first node is the root.
    nodes: Vec<Option<Box<[u8]>>>,
    /// Words without hyphens, with the bytes where they can be divided
    exceptions: HashMap<Box<str>, Vec<u32>>,
    /// What stands for each letter, if the file says which characters are letters
    classes: Option<HashMap<char, char>>,
}

impl Patterns {
    #[cfg(feature = "hyphenation")]
    pub(super) fn built_in(
        language: super::built_in::Language,
        bounds: [u32; 2],
        has_apostrophe: bool,
    ) -> Self {
        Self {
            source: Source::BuiltIn(language),
            bounds,
            has_apostrophe,
            cache: Mutex::default(),
        }
    }

    /// The least numbers of letters before and after a division in this language
    #[must_use]
    pub fn bounds(&self) -> [u32; 2] {
        self.bounds
    }

    /// Whether an apostrophe is a part of a word, as in French
    #[must_use]
    pub fn has_apostrophe(&self) -> bool {
        self.has_apostrophe
    }

    /// Whether these are the patterns for American English, which serve for all others, too
    #[must_use]
    pub fn is_american(&self) -> bool {
        match &self.source {
            Source::Own(_) => false,
            #[cfg(feature = "hyphenation")]
            Source::BuiltIn(language) => language.is_english(),
        }
    }

    /// The bytes in a word before which it can be divided. The word has to be in small
    /// letters and in the normalization form C, and an apostrophe has to be that of ASCII.
    /// The [bounds](Self::bounds) are not applied.
    #[must_use]
    pub fn points(&self, word: &str) -> Vec<u32> {
        match &self.source {
            Source::Own(trie) => trie.points(word),
            #[cfg(feature = "hyphenation")]
            Source::BuiltIn(language) => language.points(word),
        }
    }

    /// The bytes in a word before which it can be divided, with at least so many letters on
    /// both sides. The word can be in capitals and in any normalization form. Marks stay with
    /// their letter. For Turkish, the small letter of `I` is another one.
    #[must_use]
    pub fn divisions(&self, word: &str, bounds: [u32; 2], is_turkish: bool) -> Arc<[u32]> {
        let cache = || self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(known) = cache().get(&bounds).and_then(|words| words.get(word)) {
            return Arc::clone(known);
        }
        let found: Arc<[u32]> = divisions(word, self, bounds, is_turkish).into();
        let mut cache = cache();
        if cache.len() > 8
            || cache
                .get(&bounds)
                .is_some_and(|words| words.len() >= MOST_WORDS)
        {
            cache.clear();
        }
        let words = cache.entry(bounds).or_default();
        words.insert(word.into(), Arc::clone(&found));
        found
    }

    pub(super) fn is_empty(&self) -> bool {
        match &self.source {
            Source::Own(trie) => trie.nodes.len() < 2 && trie.exceptions.is_empty(),
            #[cfg(feature = "hyphenation")]
            Source::BuiltIn(_) => false,
        }
    }

    fn trie(&mut self) -> Option<&mut Trie> {
        match &mut self.source {
            Source::Own(trie) => Some(trie),
            #[cfg(feature = "hyphenation")]
            Source::BuiltIn(_) => None,
        }
    }

    /// Adds a pattern such as `.ab1c`.
    pub(super) fn add(&mut self, pattern: &str) -> Result<(), String> {
        let shown = || pattern.chars().take(40).collect::<String>();
        let mut levels = vec![0_u8];
        let mut letters = Vec::new();
        let mut was_digit = false;
        for c in fold(pattern).chars() {
            if let Some(level) = c.to_digit(10) {
                if was_digit {
                    return Err(format!("the pattern {} has two digits in a row", shown()));
                }
                if let Some(last) = levels.last_mut() {
                    *last = level as u8;
                }
                was_digit = true;
            } else if is_part_of_pattern(c) {
                self.has_apostrophe |= c == '\'';
                letters.push(c);
                levels.push(0);
                was_digit = false;
            } else {
                return Err(format!("{} is not a pattern", shown()));
            }
        }
        if letters.is_empty() || letters.len() > MAX_LENGTH {
            return Err(format!("{} is not a pattern", shown()));
        }
        if let Some(trie) = self.trie() {
            trie.insert(&letters, &levels);
        }
        Ok(())
    }

    /// Adds a word as its parts, between which it can be divided.
    pub(super) fn add_exception(&mut self, parts: &[String]) {
        let mut word = String::new();
        let mut points = Vec::new();
        for part in parts {
            if !word.is_empty() {
                points.push(word.len() as u32);
            }
            word.push_str(&fold(part));
        }
        if points.last().is_some_and(|&at| at as usize == word.len()) {
            points.pop();
        }
        points.dedup();
        if let Some(trie) = self.trie().filter(|_| !word.is_empty()) {
            trie.exceptions.insert(word.into(), points);
        }
    }

    /// Adds characters that are one letter for the patterns, which have the first of them.
    pub(super) fn add_class(&mut self, class: &str) {
        // Patterns are in small letters.
        let Some(first) = class.chars().flat_map(char::to_lowercase).next() else {
            return;
        };
        self.has_apostrophe |= class.contains('\'');
        if let Some(trie) = self.trie() {
            let classes = trie.classes.get_or_insert_default();
            classes.extend(class.chars().map(|c| (c, first)));
        }
    }
}

/// Whether a character other than a digit can be in a pattern. Files have more than letters,
/// such as U+1FBF in Greek; the signs with a meaning in TeX show that a file is another one.
fn is_part_of_pattern(c: char) -> bool {
    !c.is_control()
        && !matches!(
            c,
            '\\' | '{' | '}' | '^' | '~' | '#' | '$' | '&' | '_' | '%' | '<' | '>'
        )
}

/// Whether a character can be in a word of an exception
pub(super) fn is_part_of_word(c: char) -> bool {
    c.is_alphabetic()
        || matches!(c, '\'' | '\u{B7}' | '\u{200C}' | '\u{200D}')
        || unicode_normalization::char::is_combining_mark(c)
}

/// A word as patterns have it
fn fold(text: &str) -> String {
    let letters = text.nfc().flat_map(char::to_lowercase);
    letters
        .map(|c| if c == '\u{2019}' { '\'' } else { c })
        .collect()
}

const fn key(node: u32, c: char) -> u64 {
    (node as u64) << 32 | c as u64
}

impl Trie {
    fn insert(&mut self, letters: &[char], levels: &[u8]) {
        if self.nodes.is_empty() {
            self.nodes.push(None);
        }
        let mut node = 0;
        for &c in letters {
            // There are fewer nodes than bytes in the file.
            let new = self.nodes.len() as u32;
            node = *self.next.entry(key(node, c)).or_insert(new);
            if node == new {
                self.nodes.push(None);
            }
        }
        if let Some(value) = self.nodes.get_mut(node as usize) {
            let mut levels: Box<[u8]> = levels.into();
            if let Some(old) = value.as_ref() {
                for (level, old) in levels.iter_mut().zip(old) {
                    *level = (*level).max(*old);
                }
            }
            *value = Some(levels);
        }
    }

    fn points(&self, word: &str) -> Vec<u32> {
        if let Some(points) = self.exceptions.get(word) {
            return points.clone();
        }
        let mut letters = Vec::with_capacity(word.len() + 2);
        letters.push('.');
        for c in word.chars() {
            match &self.classes {
                None => letters.push(c),
                Some(classes) => match classes.get(&c) {
                    Some(&c) => letters.push(c),
                    // Nothing is known of a word with this character.
                    None => return Vec::new(),
                },
            }
        }
        letters.push('.');
        // The level before each letter
        let mut found = vec![0_u8; letters.len() + 1];
        for start in 0..letters.len() {
            let mut node = 0;
            for &c in &letters[start..] {
                match self.next.get(&key(node, c)) {
                    Some(&next) => node = next,
                    None => break,
                }
                if let Some(Some(levels)) = self.nodes.get(node as usize) {
                    for (level, new) in found[start..].iter_mut().zip(levels) {
                        *level = (*level).max(*new);
                    }
                }
            }
        }
        let starts = word.char_indices().zip(&found[1..]).skip(1);
        let points = starts.filter(|(_, level)| *level % 2 == 1);
        points.map(|((at, _), _)| at as u32).collect()
    }
}

/// See [`Patterns::divisions`].
fn divisions(word: &str, patterns: &Patterns, bounds: [u32; 2], is_turkish: bool) -> Vec<u32> {
    // The end of each letter with its marks in the word, and in the word as patterns have it
    let mut ends: Vec<(usize, u32)> = Vec::new();
    let mut folded = String::with_capacity(word.len());
    let is_letter = |letter: &str| letter.chars().any(char::is_alphabetic);
    let count = word.graphemes(true).filter(|g| is_letter(g)).count();
    if (count as u32) < bounds[0].saturating_add(bounds[1]) {
        return Vec::new();
    }
    for (start, letter) in word.grapheme_indices(true) {
        for c in letter.nfc() {
            match c {
                '\u{2019}' => folded.push('\''),
                'I' if is_turkish => folded.push('ı'),
                'İ' if is_turkish => folded.push('i'),
                c => folded.extend(c.to_lowercase()),
            }
        }
        ends.push((start + letter.len(), folded.len() as u32));
    }
    let mut points = patterns.points(&folded).into_iter().peekable();
    let mut found = Vec::new();
    let (mut before, mut start) = (0, 0);
    for (end, end_folded) in ends {
        before += u32::from(is_letter(&word[start..end]));
        start = end;
        // Places inside of a letter are none.
        while points.next_if(|&at| at < end_folded).is_some() {}
        let is_point = points.next_if_eq(&end_folded).is_some();
        if is_point && before >= bounds[0] && count as u32 - before >= bounds[1] {
            found.push(end as u32);
        }
    }
    found
}
