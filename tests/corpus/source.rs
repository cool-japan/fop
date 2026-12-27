//! The words an FO document asks for, read straight from its source.
//!
//! This is a separate small scanner, not FOP's parser, because lost text is one
//! of the defects the corpus has to detect. Inputs are assumed to be well-formed.

/// Elements whose text is not painted where it stands.
const NOT_PAINTED: [&str; 7] = [
    "layout-master-set",
    "declarations",
    "bookmark-tree",
    "title",
    "marker",
    "instream-foreign-object",
    "folio-prefix",
];

/// Elements that do not separate the words around their tags.
const INLINE: [&str; 5] = [
    "inline",
    "basic-link",
    "wrapper",
    "bidi-override",
    "character",
];

/// Words of the document in source order.
pub fn painted_words(fo: &str) -> Result<Vec<String>, String> {
    let mut text = String::new();
    // Depth inside a subtree that is not painted.
    let mut skipping = 0usize;
    let mut rest = fo;
    while let Some(at) = rest.find('<') {
        if skipping == 0 {
            push_references(&mut text, &rest[..at])?;
        }
        rest = &rest[at..];
        if let Some(body) = rest.strip_prefix("<!--") {
            rest = after(body, "-->")?;
        } else if let Some(body) = rest.strip_prefix("<![CDATA[") {
            let end = body.find("]]>").ok_or("unterminated CDATA section")?;
            if skipping == 0 {
                text.push_str(&body[..end]);
            }
            rest = &body[end + 3..];
        } else if let Some(body) = rest.strip_prefix("<?") {
            rest = after(body, "?>")?;
        } else if let Some(body) = rest.strip_prefix("<!") {
            rest = after(body, if body.contains("]>") { "]>" } else { ">" })?;
        } else {
            let end = tag_end(rest)?;
            let tag = &rest[1..end];
            rest = &rest[end + 1..];
            let closing = tag.starts_with('/');
            let empty = tag.ends_with('/');
            let name = tag
                .trim_start_matches('/')
                .split(|c: char| c.is_whitespace() || c == '/')
                .next()
                .unwrap_or_default();
            let local = name.rsplit(':').next().unwrap_or_default();
            if skipping > 0 {
                if closing {
                    skipping -= 1;
                } else if !empty {
                    skipping += 1;
                }
            } else if !closing && !empty && NOT_PAINTED.contains(&local) {
                skipping = 1;
            } else if local == "character" && !closing {
                push_references(&mut text, attribute(tag, "character").unwrap_or_default())?;
            } else if !INLINE.contains(&local) {
                text.push(' ');
            }
        }
    }
    Ok(split_words(&text))
}

/// Words separated by white space, without leader dots.
pub fn split_words(text: &str) -> Vec<String> {
    text.split(char::is_whitespace)
        .filter(|w| !w.is_empty() && !is_leader(w))
        .map(str::to_string)
        .collect()
}

/// A word of dots only comes from a dot leader (or is an ellipsis, which no
/// check depends on).
pub fn is_leader(word: &str) -> bool {
    word.chars().all(|c| c == '.')
}

fn after<'a>(text: &'a str, end: &str) -> Result<&'a str, String> {
    text.split_once(end)
        .map(|(_, rest)| rest)
        .ok_or_else(|| format!("missing {end:?}"))
}

/// Index of the `>` that ends the tag at the start of `text`.
fn tag_end(text: &str) -> Result<usize, String> {
    let mut quote = None;
    for (i, c) in text.char_indices() {
        match (quote, c) {
            (None, '>') => return Ok(i),
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), _) if q == c => quote = None,
            _ => {}
        }
    }
    Err("unterminated tag".into())
}

fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let at = tag.find(&format!(" {name}="))? + name.len() + 2;
    let quote = tag[at..].chars().next()?;
    tag[at + 1..].split(quote).next()
}

fn push_references(out: &mut String, text: &str) -> Result<(), String> {
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let (name, tail) = rest[at + 1..]
            .split_once(';')
            .ok_or("unterminated reference")?;
        out.push(match name {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            _ => name
                .strip_prefix('#')
                .and_then(|digits| match digits.strip_prefix('x') {
                    Some(hex) => u32::from_str_radix(hex, 16).ok(),
                    None => digits.parse().ok(),
                })
                .and_then(char::from_u32)
                .ok_or_else(|| format!("unsupported reference &{name};"))?,
        });
        rest = tail;
    }
    out.push_str(rest);
    Ok(())
}
