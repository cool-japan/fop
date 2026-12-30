//! Reader for `pdf:catalog` and `pdf:info`, whose elements are the objects of PDF

use super::events::{Event, StartTag};
use super::is_xml_space;
use super::report::excerpt;
use crate::tree::extensions::{PdfEntry, PdfEntryValue};
use crate::xml::Namespace;
use crate::Result;
use fop_types::Location;

/// Reads one such element and everything in it
pub(super) struct EntryReader {
    /// The open elements, outermost first
    open: Vec<Open>,
    /// Number of open elements in one that is ignored
    skipped: usize,
    /// What is wrong, for warnings
    pub(super) problems: Vec<(String, Location)>,
}

struct Open {
    key: String,
    kind: Kind,
    text: String,
    items: Vec<PdfEntry>,
    location: Location,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Boolean,
    Number,
    Name,
    String,
    Array,
    Dictionary,
}

impl Kind {
    fn of(name: &str) -> Option<Self> {
        Some(match name {
            "boolean" => Self::Boolean,
            "number" => Self::Number,
            "name" => Self::Name,
            "string" => Self::String,
            "array" => Self::Array,
            "dictionary" => Self::Dictionary,
            _ => return None,
        })
    }

    fn has_items(self) -> bool {
        matches!(self, Self::Array | Self::Dictionary)
    }
}

/// Nesting beyond which elements are ignored; the entries that have an effect have two.
const MAX_DEPTH: usize = 16;

impl EntryReader {
    /// Starts after the start tag of the outermost element.
    pub(super) fn new(location: Location) -> Self {
        Self {
            open: vec![Open {
                key: String::new(),
                kind: Kind::Dictionary,
                text: String::new(),
                items: Vec::new(),
                location,
            }],
            skipped: 0,
            problems: Vec::new(),
        }
    }

    /// Takes an event. At the end of the outermost element, its entries are returned.
    pub(super) fn record(&mut self, event: &Event<'_>) -> Result<Option<Vec<PdfEntry>>> {
        match event {
            Event::Start(_) if self.skipped > 0 => self.skipped += 1,
            Event::Start(start) => self.start(*start)?,
            Event::End if self.skipped > 0 => self.skipped -= 1,
            Event::End => return Ok(self.end()),
            Event::Text(text) | Event::CData(text) if self.skipped == 0 => {
                if let Some(open) = self.open.last_mut() {
                    open.text.push_str(text);
                }
            }
            _ => {}
        }
        Ok(None)
    }

    fn start(&mut self, start: &dyn StartTag) -> Result<()> {
        let location = start.location();
        let (name, namespace) = start.name()?;
        let is_known = namespace == Namespace::PdfExtensions;
        let around = self.open.last().map_or(Kind::Dictionary, |open| open.kind);
        let kind = Kind::of(&name)
            .filter(|_| is_known && around.has_items() && self.open.len() <= MAX_DEPTH);
        let Some(kind) = kind else {
            let name = start.qualified_name()?;
            self.problem(format!("the element {name} is ignored here"), location);
            self.skipped = 1;
            return Ok(());
        };
        let attributes = start.attributes()?;
        let key = attributes.into_iter().find(|(name, _)| name == "key");
        let key = key.map_or_else(String::new, |(_, key)| key.trim().to_string());
        if key.is_empty() && around == Kind::Dictionary {
            let name = start.qualified_name()?;
            self.problem(
                format!("{name} is ignored, because it has no key"),
                location,
            );
            self.skipped = 1;
            return Ok(());
        }
        self.open.push(Open {
            key,
            kind,
            text: String::new(),
            items: Vec::new(),
            location,
        });
        Ok(())
    }

    fn end(&mut self) -> Option<Vec<PdfEntry>> {
        let open = self.open.pop()?;
        if open.kind.has_items() && !open.text.chars().all(is_xml_space) {
            let text = excerpt(&open.text);
            self.problem(
                format!("the text \"{text}\" is ignored here"),
                open.location,
            );
        }
        let Some(around) = self.open.last_mut() else {
            return Some(open.items);
        };
        let text = open.text.trim_matches(is_xml_space);
        let value = match open.kind {
            Kind::Boolean => match text {
                "true" => Some(PdfEntryValue::Boolean(true)),
                "false" => Some(PdfEntryValue::Boolean(false)),
                _ => None,
            },
            Kind::Number => {
                let number = text.parse().ok().filter(|number: &f64| number.is_finite());
                number.map(PdfEntryValue::Number)
            }
            Kind::Name => Some(PdfEntryValue::Name(text.to_string())),
            Kind::String => Some(PdfEntryValue::String(text.to_string())),
            Kind::Array => Some(PdfEntryValue::Array(open.items)),
            Kind::Dictionary => Some(PdfEntryValue::Dictionary(open.items)),
        };
        match value {
            Some(value) => around.items.push(PdfEntry {
                key: open.key,
                value,
                location: open.location,
            }),
            None => {
                let what = if open.kind == Kind::Number {
                    "a number"
                } else {
                    "true or false"
                };
                let (key, text) = (excerpt(&open.key), excerpt(text));
                let message = format!("the entry {key} is ignored: \"{text}\" is not {what}");
                self.problem(message, open.location);
            }
        }
        None
    }

    fn problem(&mut self, message: String, location: Location) {
        self.problems.push((message, location));
    }
}
