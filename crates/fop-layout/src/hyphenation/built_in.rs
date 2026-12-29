//! The patterns inside of the program
//!
//! They are those of the project hyph-utf8 in the crate `hypher`. `Cargo.toml` switches on
//! the languages whose patterns have a licence that `deny.toml` allows. NOTICE has the
//! licences and the languages that are left out: the user can add files for them.

use super::Patterns;
use hypher::Lang;

/// A language with patterns
#[derive(Clone, Copy, Debug)]
pub(super) struct Language(Lang);

/// Words that the patterns for American English do not divide well. `hypher` leaves out
/// this list of the file with the patterns.
const ENGLISH: [&str; 14] = [
    "as-so-ciate",
    "as-so-ciates",
    "dec-li-na-tion",
    "oblig-a-tory",
    "phil-an-thropic",
    "present",
    "presents",
    "project",
    "projects",
    "reci-procity",
    "re-cog-ni-zance",
    "ref-or-ma-tion",
    "ret-ri-bu-tion",
    "ta-ble",
];

/// The code in ISO 639-1 for one of three letters in ISO 639-2
fn short(code: &str) -> Option<&'static str> {
    Some(match code {
        "asm" => "as",
        "bel" => "be",
        "ben" => "bn",
        "bul" => "bg",
        "ces" | "cze" => "cs",
        "dan" => "da",
        "deu" | "ger" => "de",
        "eng" => "en",
        "est" => "et",
        "fin" => "fi",
        "fra" | "fre" => "fr",
        "glg" => "gl",
        "guj" => "gu",
        "hin" => "hi",
        "hrv" => "hr",
        "ita" => "it",
        "kan" => "kn",
        "lat" => "la",
        "lit" => "lt",
        "mal" => "ml",
        "mar" => "mr",
        "mon" => "mn",
        "nob" | "nno" | "nor" => "no",
        "ori" => "or",
        "pan" => "pa",
        "pol" => "pl",
        "por" => "pt",
        "san" => "sa",
        "slv" => "sl",
        "spa" => "es",
        "sqi" | "alb" => "sq",
        "tam" => "ta",
        "tel" => "te",
        "tuk" => "tk",
        _ => return None,
    })
}

pub(super) fn patterns(language: &str) -> Option<Patterns> {
    let code = short(language).unwrap_or(language);
    let code = if matches!(code, "nb" | "nn") {
        "no"
    } else {
        code
    };
    let language = Lang::from_iso(code.as_bytes().try_into().ok()?)?;
    let (left, right) = language.bounds();
    let bounds = [left, right].map(|bound| u32::try_from(bound).unwrap_or(u32::MAX));
    let has_apostrophe = matches!(code, "fr" | "it");
    Some(Patterns::built_in(
        Language(language),
        bounds,
        has_apostrophe,
    ))
}

impl Language {
    pub fn is_english(self) -> bool {
        self.0 == Lang::English
    }

    pub fn points(self, word: &str) -> Vec<u32> {
        if self.0 == Lang::English {
            let is_it = |known: &&&str| {
                known.len() >= word.len() && known.split('-').flat_map(str::chars).eq(word.chars())
            };
            if let Some(known) = ENGLISH.iter().find(is_it) {
                return ends(known.split('-'));
            }
        }
        ends(hypher::hyphenate_bounded(word, self.0, 1, 1))
    }
}

/// The bytes where the parts of a word end, but for the last one
fn ends<'w>(parts: impl Iterator<Item = &'w str>) -> Vec<u32> {
    let mut ends: Vec<u32> = parts
        .scan(0, |end, part| {
            *end += part.len() as u32;
            Some(*end)
        })
        .collect();
    ends.pop();
    ends
}
