//! Files with patterns in the format of Apache FOP, whose root is `hyphenation-info`

use super::Found;
use fop_core::xml::{ParseLimits, XmlParser};
use quick_xml::events::Event;

/// What the text in an element is
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    None,
    Classes,
    Exceptions,
    Patterns,
}

/// A word of an exception that is read: its parts, between which it can be divided
struct Word {
    parts: Vec<String>,
    hyphen: char,
}

impl Word {
    fn push(&mut self, c: char) {
        if c == self.hyphen {
            self.parts.push(String::new());
        } else {
            self.push_str(c.encode_utf8(&mut [0; 4]));
        }
    }

    fn push_str(&mut self, text: &str) {
        match self.parts.last_mut() {
            Some(last) => last.push_str(text),
            None => self.parts.push(text.to_owned()),
        }
    }

    fn end(&mut self, found: &mut Found) {
        let parts = std::mem::take(&mut self.parts);
        found.patterns.add_exception(&parts);
    }
}

pub(super) fn parse(bytes: &[u8]) -> Result<Found, String> {
    let mut parser = XmlParser::with_limits(bytes, ParseLimits::default());
    let mut found = Found::default();
    let mut word = Word {
        parts: Vec::new(),
        hyphen: '-',
    };
    let mut part = Part::None;
    let mut is_root = true;
    // A text can come in several parts.
    let mut token = String::new();
    loop {
        let error = |error: fop_core::FopError| error.to_string();
        let event = parser.read_event().map_err(error)?;
        let text = match &event {
            Event::Start(start) => {
                parser.push_namespace_scope(start);
                let name = parser.extract_cdata(start.name().as_ref()).map_err(error)?;
                let attributes = parser.extract_attributes(start).map_err(error)?;
                let value = |name: &str| {
                    let mut attributes = attributes.iter();
                    attributes.find_map(|(n, value)| (n == name).then_some(value.as_str()))
                };
                if std::mem::take(&mut is_root) && name != "hyphenation-info" {
                    return Err(format!(
                        "the root element is {name} and not hyphenation-info"
                    ));
                }
                match name.as_str() {
                    "hyphen-char" => {
                        let mut value = value("value").unwrap_or_default().chars();
                        if let (Some(c), None) = (value.next(), value.next()) {
                            word.hyphen = c;
                        }
                    }
                    "hyphen-min" => {
                        for (bound, name) in
                            found.patterns.bounds.iter_mut().zip(["before", "after"])
                        {
                            if let Some(value) = value(name) {
                                *bound = value.trim().parse().map_err(|_| {
                                    format!("the value {name} of hyphen-min is not a number")
                                })?;
                            }
                        }
                    }
                    "classes" => part = Part::Classes,
                    "exceptions" => part = Part::Exceptions,
                    "patterns" => part = Part::Patterns,
                    "hyphen" if part == Part::Exceptions => {
                        let empty = |name| value(name).unwrap_or_default().is_empty();
                        let before = value("pre").unwrap_or_default();
                        let is_usual = before.is_empty() || before.chars().eq([word.hyphen]);
                        if is_usual && empty("no") && empty("post") {
                            word.push(word.hyphen);
                        } else {
                            found.changed += 1;
                            word.push_str(value("no").unwrap_or_default());
                        }
                    }
                    _ => {}
                }
                continue;
            }
            Event::End(end) => {
                parser.pop_namespace_scope();
                let name = parser.extract_cdata(end.name().as_ref()).map_err(error)?;
                if matches!(name.as_str(), "classes" | "exceptions" | "patterns") {
                    add(&mut found, part, &std::mem::take(&mut token))?;
                    word.end(&mut found);
                    part = Part::None;
                }
                continue;
            }
            Event::Text(text) => parser.extract_text(text),
            Event::CData(text) => parser.extract_cdata(text),
            Event::GeneralRef(name) => parser.resolve_reference(name),
            Event::Eof => break,
            _ => continue,
        };
        for c in text.map_err(error)?.chars() {
            match (part, c.is_whitespace()) {
                (Part::None, _) => {}
                (Part::Exceptions, true) => word.end(&mut found),
                (Part::Exceptions, false) => word.push(c),
                (_, true) => add(&mut found, part, &std::mem::take(&mut token))?,
                (_, false) => token.push(c),
            }
        }
    }
    Ok(found)
}

fn add(found: &mut Found, part: Part, token: &str) -> Result<(), String> {
    match part {
        _ if token.is_empty() => {}
        Part::Classes => found.patterns.add_class(token),
        Part::Patterns => found.patterns.add(token)?,
        Part::Exceptions | Part::None => {}
    }
    Ok(())
}
