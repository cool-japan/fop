//! Files with `\patterns{...}` and `\hyphenation{...}`, as TeX reads them
//!
//! The files of the project hyph-utf8 are of this kind. Their comments also tell how many
//! letters should stay together at the ends of a word.

use super::patterns::is_part_of_word;
use super::Found;

pub(super) fn parse(bytes: &[u8]) -> Result<Found, String> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let text = std::str::from_utf8(bytes)
        .map_err(|_| "it is neither XML nor a text in UTF-8".to_owned())?;
    let mut found = Found::default();
    let mut comments = Vec::new();
    let mut code = String::with_capacity(text.len());
    for line in text.lines() {
        let (before, comment) = match line.split_once('%') {
            Some((before, comment)) => (before, Some(comment)),
            None => (line, None),
        };
        comments.extend(comment);
        code.push_str(before);
        // A comment ends a line without a space, but no pattern goes on after it.
        code.push('\n');
    }
    if let Some(bounds) = bounds(&comments) {
        found.patterns.bounds = bounds;
    }
    for list in lists(&code, "\\patterns")? {
        for pattern in list.split_whitespace() {
            found.patterns.add(pattern)?;
        }
    }
    for list in lists(&code, "\\hyphenation")? {
        for word in list.split_whitespace() {
            if !word
                .chars()
                .all(|c| is_part_of_word(c) || c == '-' || c == '\u{2019}')
            {
                let word: String = word.chars().take(40).collect();
                return Err(format!("{word} is not a word with hyphens"));
            }
            let parts: Vec<String> = word.split('-').map(str::to_owned).collect();
            found.patterns.add_exception(&parts);
        }
    }
    Ok(found)
}

/// What is between the brackets after each use of a command
fn lists<'t>(code: &'t str, command: &str) -> Result<Vec<&'t str>, String> {
    let mut lists = Vec::new();
    for (at, _) in code.match_indices(command) {
        let rest = code[at + command.len()..].trim_start();
        // Others begin with the same letters.
        let Some(rest) = rest.strip_prefix('{') else {
            continue;
        };
        let end = rest.find('}');
        let end = end.ok_or_else(|| format!("{command} has no closing bracket"))?;
        lists.push(&rest[..end]);
    }
    Ok(lists)
}

/// The numbers in the comments of hyph-utf8:
///
/// ```text
/// hyphenmins:
///     typesetting:
///         left: 2
///         right: 3
/// ```
fn bounds(comments: &[&str]) -> Option<[u32; 2]> {
    let mut lines = comments.iter().map(|line| line.trim());
    lines.find(|line| *line == "hyphenmins:")?;
    let mut lines = lines.skip_while(|line| *line != "typesetting:").skip(1);
    let mut number = |name: &str| {
        let value = lines.next()?.strip_prefix(name)?;
        // A remark can follow.
        value.split_whitespace().next()?.parse::<u32>().ok()
    };
    Some([number("left:")?, number("right:")?])
}
