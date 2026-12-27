//! Family names and full names in all languages

use fop_types::font_metrics::is_invisible;
use read_fonts::tables::name::{Encoding, Name};
use read_fonts::FontRead;
use unicode_normalization::UnicodeNormalization;

/// Names of one kind that are kept of a face. Real fonts have a few per language.
const MAX_NAMES: usize = 256;
/// Names of one kind that are looked at, repeated ones included
const MAX_RECORDS: usize = 1024;
/// Characters of a name that is kept
const MAX_LENGTH: usize = 200;

/// The names of a face, as the font writes them and without repetitions
#[derive(Default)]
pub(super) struct FaceNames {
    /// Name IDs 16, 1 and 21, in this order
    pub(super) families: Vec<Box<str>>,
    /// Name IDs 4 and 6
    pub(super) full_names: Vec<Box<str>>,
}

impl FaceNames {
    pub(super) fn read(table: &[u8]) -> Self {
        Self {
            families: names(table, &[16, 1, 21]),
            full_names: names(table, &[4, 6]),
        }
    }
}

/// All names with one of these IDs, in the order of the IDs, English before others
fn names(table: &[u8], ids: &[u16]) -> Vec<Box<str>> {
    let mut found: Vec<Box<str>> = Vec::new();
    let Ok(table) = Name::read(table.into()) else {
        return found;
    };
    let wanted = table.name_record().iter().filter_map(|record| {
        let id = record.name_id().to_u16();
        let position = ids.iter().position(|&known| known == id)?;
        // Names in Shift JIS and other old encodings are left out. Fonts that
        // have them have the same names in Unicode.
        let (platform, encoding) = (record.platform_id(), record.encoding_id());
        if Encoding::new(platform, encoding) == Encoding::Unknown {
            return None;
        }
        // In Unicode, Macintosh and Windows. Arabic and Chinese have lower numbers
        // than the last one, so the order in the table does not help.
        let english = matches!((platform, record.language_id()), (0 | 1, 0) | (3, 0x409));
        Some(((position, !english), record))
    });
    // All faces of a collection can share one table with 65535 equal names, so not
    // only the names that are kept have a limit.
    let mut records: Vec<_> = wanted.take(MAX_RECORDS).collect();
    records.sort_by_key(|&(order, _)| order);
    for (_, record) in records {
        if found.len() >= MAX_NAMES {
            break;
        }
        let Ok(text) = record.string(table.string_data()) else {
            continue;
        };
        let text: String = text.chars().take(MAX_LENGTH + 1).collect();
        let name = text.trim_matches(|c: char| c.is_whitespace() || is_invisible(c));
        if !name.is_empty()
            && text.chars().count() <= MAX_LENGTH
            && !name.contains(char::REPLACEMENT_CHARACTER)
            && !found.iter().any(|known| **known == *name)
        {
            found.push(name.into());
        }
    }
    found
}

/// The form in which names are compared: without regard to case, to compatible
/// forms such as full-width letters, and to the number of spaces.
pub(crate) fn normalise(name: &str) -> Box<str> {
    let folded: String = name
        .nfkc()
        .flat_map(char::to_lowercase)
        .nfkc()
        .filter(|&c| !is_invisible(c))
        .collect();
    let words: Vec<&str> = folded.split_whitespace().collect();
    words.join(" ").into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_compared_in_one_form() {
        assert_eq!(
            &*normalise("  Noto   Sans\u{A0}CJK JP "),
            "noto sans cjk jp"
        );
        assert_eq!(normalise("ＭＳ 明朝"), normalise("MS\u{3000}明朝"));
        // Half-width katakana with a separate voicing mark
        assert_eq!(normalise("ｺﾞｼｯｸ"), normalise("ゴシック"));
        assert_ne!(normalise("Arial"), normalise("Arial Black"));
    }
}
