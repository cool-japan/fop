//! Expectation files: what they may contain and how each check is evaluated.
//!
//! `tests/corpus/README.md` describes the format for authors.

use crate::source::{is_leader, painted_words, split_words};
use crate::support::probe::{overprinted, reading_order, union, Area, Page, Probe, Target, Word};
use crate::support::toml::{self, Section, Value};
use std::collections::BTreeMap;

/// Tolerance in points for positions computed by hand.
const TOLERANCE: f64 = 0.5;

/// Borders are thin, so their width is compared more strictly.
const RULE_WIDTH_TOLERANCE: f64 = 0.05;

/// Outcome of one check before known failures are considered.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Pass,
    Fail(String),
    /// Not evaluated because the document produced no PDF.
    Blocked,
}

/// The two layout engines, until the new one replaces the other
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Engine {
    /// `fop_layout::layout`, which all front ends use
    Shipped,
    /// `fop_layout::flow`
    New,
}

impl Engine {
    /// The key for the marks of this engine
    pub fn mark(self) -> &'static str {
        match self {
            Engine::Shipped => "known_failure",
            Engine::New => "known_failure_new",
        }
    }
}

/// An expectation file
#[derive(Debug, Clone)]
pub struct Expectations {
    /// The document is converted by the new engine, too.
    pub new_engine: bool,
    pub checks: Vec<Check>,
}

#[derive(Debug, Clone)]
pub struct Check {
    /// Stable name for reports, such as `anchor#3 (line 42)`.
    pub name: String,
    pub kind: Kind,
    pub known: KnownFailure,
}

/// Why a check fails today, for each engine
#[derive(Debug, Clone, Default)]
pub struct KnownFailure {
    /// Finding ids
    shipped: Vec<String>,
    /// Finding ids, and the units of the design that are still to come
    new: Vec<String>,
}

impl KnownFailure {
    pub fn of(&self, engine: Engine) -> &[String] {
        match engine {
            Engine::Shipped => &self.shipped,
            Engine::New => &self.new,
        }
    }
}

#[derive(Debug, Clone)]
pub struct WordRef {
    pub page: usize,
    pub word: String,
    /// 1-based occurrence in reading order; without it the word must be unique.
    pub nth: Option<usize>,
}

#[derive(Debug, Clone)]
pub enum Kind {
    /// The document converts; with `or_error` a clean error is fine as well.
    Output {
        or_error: bool,
    },
    /// Share of source words found in the output.
    Recall {
        minimum: f64,
    },
    /// No more than this many overprinted word pairs.
    Overprint {
        maximum: usize,
    },
    /// Every word lies on its page.
    OnPage,
    PageCount(usize),
    PageSize {
        page: Option<usize>,
        size: (f64, f64),
        tolerance: f64,
    },
    /// All words of a page or area, in reading order.
    Words {
        page: usize,
        words: Vec<String>,
        within: Option<Area>,
    },
    /// The line holding the first word consists of these words, or begins
    /// with them.
    SameLine {
        page: usize,
        words: Vec<String>,
        begins: bool,
    },
    Anchor {
        at: WordRef,
        left: Option<f64>,
        right: Option<f64>,
        centre: Option<f64>,
        baseline: Option<f64>,
        tolerance: f64,
    },
    Offset {
        from: WordRef,
        to: WordRef,
        dx: Option<f64>,
        dy: Option<f64>,
        tolerance: f64,
    },
    Style {
        at: WordRef,
        font: Option<String>,
        size: Option<f64>,
        colour: Option<[f64; 3]>,
    },
    Link {
        at: WordRef,
        target: LinkTarget,
    },
    Bookmarks(Vec<(usize, String, usize)>),
    Fill {
        page: usize,
        colour: [f64; 3],
        area: Area,
        tolerance: f64,
    },
    Rule {
        page: usize,
        horizontal: bool,
        at: f64,
        from: f64,
        to: f64,
        width: Option<f64>,
        colour: Option<[f64; 3]>,
        tolerance: f64,
        /// For `from` and `to`, where corners may be joined in several ways.
        ends_tolerance: f64,
    },
    Image {
        page: usize,
        area: Area,
        tolerance: f64,
    },
    /// The word is painted nowhere.
    Absent(String),
    /// Every word of the page starts and ends between these x positions.
    Inside {
        page: usize,
        left: f64,
        right: f64,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum LinkTarget {
    Uri(String),
    Page(usize),
}

/// Removes keys from a section as they are read, so leftovers can be rejected.
struct Fields {
    values: BTreeMap<String, Value>,
}

impl Fields {
    fn text(&mut self, key: &str) -> Result<Option<String>, String> {
        match self.values.remove(key) {
            None => Ok(None),
            Some(Value::Text(s)) => Ok(Some(s)),
            Some(other) => Err(format!("{key} must be a string, not {other:?}")),
        }
    }

    fn number(&mut self, key: &str) -> Result<Option<f64>, String> {
        match self.values.remove(key) {
            None => Ok(None),
            Some(Value::Number(n)) => Ok(Some(n)),
            Some(other) => Err(format!("{key} must be a number, not {other:?}")),
        }
    }

    fn count(&mut self, key: &str) -> Result<Option<usize>, String> {
        match self.number(key)? {
            None => Ok(None),
            Some(n) if n >= 0.0 && n.fract() == 0.0 => Ok(Some(n as usize)),
            Some(n) => Err(format!("{key} must be a whole number, not {n}")),
        }
    }

    fn flag(&mut self, key: &str) -> Result<bool, String> {
        match self.values.remove(key) {
            None => Ok(false),
            Some(Value::Bool(b)) => Ok(b),
            Some(other) => Err(format!("{key} must be true or false, not {other:?}")),
        }
    }

    fn texts(&mut self, key: &str) -> Result<Option<Vec<String>>, String> {
        let items = match self.values.remove(key) {
            None => return Ok(None),
            Some(Value::Array(items)) => items,
            Some(other) => return Err(format!("{key} must be an array, not {other:?}")),
        };
        items
            .into_iter()
            .map(|item| match item {
                Value::Text(s) => Ok(s),
                other => Err(format!("{key} must hold strings, not {other:?}")),
            })
            .collect::<Result<_, _>>()
            .map(Some)
    }

    fn area(&mut self, key: &str) -> Result<Option<Area>, String> {
        let Some(value) = self.values.remove(key) else {
            return Ok(None);
        };
        let numbers: Option<Vec<f64>> = match &value {
            Value::Array(items) => items
                .iter()
                .map(|item| match item {
                    Value::Number(n) => Some(*n),
                    _ => None,
                })
                .collect(),
            _ => None,
        };
        numbers
            .and_then(|n| Area::try_from(n).ok())
            .map(Some)
            .ok_or_else(|| format!("{key} must be [left, top, right, bottom], not {value:?}"))
    }

    fn colour(&mut self) -> Result<Option<[f64; 3]>, String> {
        let Some(text) = self.text("colour")? else {
            return Ok(None);
        };
        let digits = text.strip_prefix('#').filter(|d| d.len() == 6);
        let value = digits
            .and_then(|d| u32::from_str_radix(d, 16).ok())
            .ok_or_else(|| format!("colour must be #rrggbb, not {text:?}"))?;
        Ok(Some(
            [16, 8, 0].map(|shift| f64::from(value >> shift & 0xFF) / 255.0),
        ))
    }

    fn tolerance(&mut self) -> Result<f64, String> {
        Ok(self.number("tolerance")?.unwrap_or(TOLERANCE))
    }

    /// 1-based in the file, 0-based here.
    fn page(&mut self, key: &str) -> Result<Option<usize>, String> {
        match self.count(key)? {
            None => Ok(None),
            Some(0) => Err(format!("{key} counts from 1")),
            Some(n) => Ok(Some(n - 1)),
        }
    }

    fn word_ref(&mut self, word: &str, page: usize, nth: &str) -> Result<WordRef, String> {
        Ok(WordRef {
            page,
            word: need(self.text(word)?, word)?,
            nth: self.count(nth)?,
        })
    }
}

fn need<T>(value: Option<T>, key: &str) -> Result<T, String> {
    value.ok_or_else(|| format!("missing key {key:?}"))
}

/// The implicit checks run for every document. A section of the same name can
/// adjust them or mark them as a known failure.
const IMPLICIT: [&str; 4] = ["output", "recall", "overprint", "on-page"];

pub fn parse(text: &str) -> Result<Expectations, String> {
    let mut sections = toml::parse(text)?;
    let mut head = Fields {
        values: sections.remove(0).values,
    };
    match head.values.remove("summary") {
        Some(Value::Text(summary)) if !summary.trim().is_empty() => {}
        _ => return Err("the file must start with a summary".into()),
    }
    let new_engine = head.flag("new_engine")?;
    if let Some(key) = head.values.keys().next() {
        return Err(format!("unknown top-level key {key:?}"));
    }
    let mut checks = Vec::new();
    for name in IMPLICIT {
        let at = sections.iter().position(|s| s.name == name);
        let section = at.map(|i| sections.remove(i));
        checks.push(parse_implicit(name, section)?);
    }
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for section in sections {
        if section.name != "check" || !section.repeated {
            return Err(format!(
                "line {}: unknown section {:?}",
                section.line, section.name
            ));
        }
        let line = section.line;
        let (kind_name, kind, known) =
            parse_check(section).map_err(|e| format!("check at line {line}: {e}"))?;
        let count = counts.entry(kind_name.clone()).or_default();
        *count += 1;
        checks.push(Check {
            name: format!("{kind_name}#{count} (line {line})"),
            kind,
            known,
        });
    }
    if counts.is_empty() {
        return Err("no [[check]] sections".into());
    }
    let marked = |check: &&Check| !check.known.new.is_empty();
    if let Some(check) = checks.iter().find(marked).filter(|_| !new_engine) {
        return Err(format!(
            "{}: known_failure_new has no effect without new_engine = true",
            check.name
        ));
    }
    Ok(Expectations { new_engine, checks })
}

fn known_failure(fields: &mut Fields) -> Result<KnownFailure, String> {
    let mut marks = |engine: Engine| {
        let key = engine.mark();
        let Some(ids) = fields.texts(key)? else {
            return Ok(Vec::new());
        };
        let allowed =
            |id: &&String| is_finding_id(id) || engine == Engine::New && is_unit_of_work(id);
        match ids.iter().find(|id| !allowed(id)) {
            Some(id) => Err(format!("{id:?} is not a finding id")),
            None if ids.is_empty() => Err(format!("{key} needs at least one finding id")),
            None => Ok(ids),
        }
    };
    Ok(KnownFailure {
        shipped: marks(Engine::Shipped)?,
        new: marks(Engine::New)?,
    })
}

/// The units that the new engine is built in are called `S4-I2` or `S5-B`.
fn is_unit_of_work(id: &str) -> bool {
    id.strip_prefix('S')
        .and_then(|rest| rest.split_once('-'))
        .is_some_and(|(stage, unit)| {
            let is = |text: &str, valid: fn(&u8) -> bool| {
                !text.is_empty() && text.as_bytes().iter().all(valid)
            };
            is(stage, u8::is_ascii_digit)
                && is(unit, |b| b.is_ascii_uppercase() || b.is_ascii_digit())
        })
}

/// Finding ids look like `table-01`, `gap-stylesheet-compat-v01` or `robust-v1`.
fn is_finding_id(id: &str) -> bool {
    id.rsplit_once('-').is_some_and(|(area, number)| {
        let digits = number.strip_prefix('v').unwrap_or(number);
        !area.is_empty()
            && area
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b == b'-' || b.is_ascii_digit())
            && !digits.is_empty()
            && digits.bytes().all(|b| b.is_ascii_digit())
    })
}

fn finish(fields: Fields) -> Result<(), String> {
    match fields.values.keys().next() {
        Some(key) => Err(format!("unknown key {key:?}")),
        None => Ok(()),
    }
}

fn parse_implicit(name: &str, section: Option<Section>) -> Result<Check, String> {
    let mut fields = Fields {
        values: section.map(|s| s.values).unwrap_or_default(),
    };
    let wrap = |e: String| format!("[{name}]: {e}");
    let known = known_failure(&mut fields).map_err(wrap)?;
    // A deviation from the default needs an explanation.
    let explained = fields.text("derivation").map_err(wrap)?.is_some();
    let adjusted = !fields.values.is_empty();
    if adjusted && !explained {
        return Err(wrap("an adjusted default needs a derivation".into()));
    }
    let kind = match name {
        "output" => Kind::Output {
            or_error: fields.flag("or_error").map_err(wrap)?,
        },
        "recall" => Kind::Recall {
            minimum: fields.number("minimum").map_err(wrap)?.unwrap_or(0.999),
        },
        "overprint" => Kind::Overprint {
            maximum: fields.count("maximum").map_err(wrap)?.unwrap_or(0),
        },
        _ => Kind::OnPage,
    };
    finish(fields).map_err(wrap)?;
    Ok(Check {
        name: name.into(),
        kind,
        known,
    })
}

fn parse_check(section: Section) -> Result<(String, Kind, KnownFailure), String> {
    let mut fields = Fields {
        values: section.values,
    };
    let f = &mut fields;
    let name = need(f.text("kind")?, "kind")?;
    let known = known_failure(f)?;
    let derivation = need(f.text("derivation")?, "derivation")?;
    if derivation.trim().is_empty() {
        return Err("empty derivation".into());
    }
    let page = f.page("page")?;
    let on_page = page.unwrap_or(0);
    let kind = match name.as_str() {
        "page-count" => Kind::PageCount(need(f.count("expect")?, "expect")?),
        "page-size" => Kind::PageSize {
            page,
            size: (
                need(f.number("width")?, "width")?,
                need(f.number("height")?, "height")?,
            ),
            tolerance: f.number("tolerance")?.unwrap_or(0.1),
        },
        "words" => Kind::Words {
            page: on_page,
            words: split_words(&need(f.text("expect")?, "expect")?),
            within: f.area("within")?,
        },
        "same-line" => Kind::SameLine {
            page: on_page,
            words: split_words(&need(f.text("expect")?, "expect")?),
            begins: f.flag("begins")?,
        },
        "anchor" => {
            let kind = Kind::Anchor {
                at: f.word_ref("word", on_page, "nth")?,
                left: f.number("left")?,
                right: f.number("right")?,
                centre: f.number("centre")?,
                baseline: f.number("baseline")?,
                tolerance: f.tolerance()?,
            };
            if let Kind::Anchor {
                left: None,
                right: None,
                centre: None,
                baseline: None,
                ..
            } = kind
            {
                return Err("an anchor needs left, right, centre or baseline".into());
            }
            kind
        }
        "offset" => {
            let to_page = f.page("to_page")?.unwrap_or(on_page);
            let kind = Kind::Offset {
                from: f.word_ref("from", on_page, "from_nth")?,
                to: f.word_ref("to", to_page, "to_nth")?,
                dx: f.number("dx")?,
                dy: f.number("dy")?,
                tolerance: f.tolerance()?,
            };
            if let Kind::Offset {
                dx: None, dy: None, ..
            } = kind
            {
                return Err("an offset needs dx or dy".into());
            }
            kind
        }
        "style" => {
            let kind = Kind::Style {
                at: f.word_ref("word", on_page, "nth")?,
                font: f.text("font")?,
                size: f.number("size")?,
                colour: f.colour()?,
            };
            if let Kind::Style {
                font: None,
                size: None,
                colour: None,
                ..
            } = kind
            {
                return Err("a style needs font, size or colour".into());
            }
            kind
        }
        "link" => {
            let target = match (f.text("uri")?, f.page("to_page")?) {
                (Some(uri), None) => LinkTarget::Uri(uri),
                (None, Some(page)) => LinkTarget::Page(page),
                _ => return Err("a link needs either uri or to_page".into()),
            };
            Kind::Link {
                at: f.word_ref("word", on_page, "nth")?,
                target,
            }
        }
        "bookmarks" => Kind::Bookmarks(
            need(f.texts("expect")?, "expect")?
                .iter()
                .map(|entry| parse_bookmark(entry))
                .collect::<Result<_, _>>()?,
        ),
        "fill" => Kind::Fill {
            page: on_page,
            colour: need(f.colour()?, "colour")?,
            area: need(f.area("area")?, "area")?,
            tolerance: f.tolerance()?,
        },
        "rule" => {
            let tolerance = f.tolerance()?;
            Kind::Rule {
                page: on_page,
                horizontal: match need(f.text("orientation")?, "orientation")?.as_str() {
                    "horizontal" => true,
                    "vertical" => false,
                    other => return Err(format!("unknown orientation {other:?}")),
                },
                at: need(f.number("at")?, "at")?,
                from: need(f.number("from")?, "from")?,
                to: need(f.number("to")?, "to")?,
                width: f.number("width")?,
                colour: f.colour()?,
                tolerance,
                ends_tolerance: f.number("ends_tolerance")?.unwrap_or(tolerance),
            }
        }
        "image" => Kind::Image {
            page: on_page,
            area: need(f.area("area")?, "area")?,
            tolerance: f.tolerance()?,
        },
        "absent" => Kind::Absent(need(f.text("word")?, "word")?),
        "inside" => Kind::Inside {
            page: on_page,
            left: need(f.number("left")?, "left")?,
            right: need(f.number("right")?, "right")?,
        },
        other => return Err(format!("unknown kind {other:?}")),
    };
    finish(fields)?;
    Ok((name, kind, known))
}

/// `"2 Title @5"` is a level-2 bookmark leading to page 5.
fn parse_bookmark(entry: &str) -> Result<(usize, String, usize), String> {
    let parsed = entry.split_once(' ').and_then(|(level, rest)| {
        let (title, page) = rest.rsplit_once(" @")?;
        let page = page.parse::<usize>().ok()?.checked_sub(1)?;
        Some((level.parse().ok()?, title.to_string(), page))
    });
    parsed.ok_or_else(|| format!("malformed bookmark {entry:?}"))
}

// ---------------------------------------------------------------------------
// Evaluation
// ---------------------------------------------------------------------------

/// Evaluate one check. `converted` is the parsed PDF or the reason there is
/// none; [`Kind::Output`] is the only check that can judge the latter.
pub fn evaluate(kind: &Kind, fo: &str, converted: &Result<Probe, Failure>) -> Outcome {
    let probe = match (kind, converted) {
        (Kind::Output { or_error: true }, Err(Failure::Rejected(_))) => return Outcome::Pass,
        (Kind::Output { .. }, Err(failure)) => return Outcome::Fail(failure.to_string()),
        (_, Err(_)) => return Outcome::Blocked,
        (_, Ok(probe)) => probe,
    };
    match check(kind, fo, probe) {
        Ok(()) => Outcome::Pass,
        Err(message) => Outcome::Fail(message),
    }
}

/// Why a document has no PDF.
#[derive(Debug, Clone, PartialEq)]
pub enum Failure {
    /// FOP returned an error.
    Rejected(String),
    /// FOP crashed or did not finish.
    Crashed(String),
    /// The harness could not read the PDF.
    Unreadable(String),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Failure::Rejected(e) => write!(f, "FOP returned an error: {e}"),
            Failure::Crashed(e) => write!(f, "FOP crashed: {e}"),
            Failure::Unreadable(e) => write!(f, "the PDF cannot be read: {e}"),
        }
    }
}

fn page(probe: &Probe, index: usize) -> Result<&Page, String> {
    probe.pages.get(index).ok_or_else(|| {
        format!(
            "there is no page {}, the document has {}",
            index + 1,
            probe.pages.len()
        )
    })
}

/// Visible words in reading order, without leader dots.
fn visible_words(page: &Page) -> Vec<&Word> {
    let mut words = reading_order(&page.words);
    words.retain(|w| w.visible && !is_leader(&w.text));
    words
}

fn lookup<'a>(probe: &'a Probe, at: &WordRef) -> Result<&'a Word, String> {
    let words = visible_words(page(probe, at.page)?);
    let hits: Vec<&Word> = words.into_iter().filter(|w| w.text == at.word).collect();
    let place = format!("{:?} on page {}", at.word, at.page + 1);
    match (hits.as_slice(), at.nth) {
        ([], _) => Err(format!("{place} is not painted")),
        ([word], None) => Ok(word),
        (_, None) => Err(format!("{place} is painted {} times", hits.len())),
        (_, Some(nth)) => nth
            .checked_sub(1)
            .and_then(|i| hits.get(i).copied())
            .ok_or_else(|| format!("{place} is painted {} times, not {nth}", hits.len())),
    }
}

/// Compare the given measurements; report every difference at once.
fn compare(what: &str, tolerance: f64, pairs: &[(&str, Option<f64>, f64)]) -> Result<(), String> {
    let differences: Vec<String> = pairs
        .iter()
        .filter_map(|&(name, expected, actual)| {
            let expected = expected?;
            let off = actual - expected;
            // NaN must count as a difference.
            (off.is_nan() || off.abs() > tolerance)
                .then(|| format!("{name} {actual:.2}, expected {expected:.2} ({off:+.2})"))
        })
        .collect();
    if differences.is_empty() {
        Ok(())
    } else {
        Err(format!("{what}: {}", differences.join("; ")))
    }
}

fn same_colour(a: [f64; 3], b: [f64; 3]) -> bool {
    // PDF writers round to about three decimals.
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.003)
}

fn same_area(a: Area, b: Area, tolerance: f64) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() <= tolerance)
}

fn compare_words(expected: &[String], actual: &[&Word]) -> Result<(), String> {
    let actual: Vec<&str> = actual.iter().map(|w| w.text.as_str()).collect();
    let at = expected
        .iter()
        .map(String::as_str)
        .zip(actual.iter().copied())
        .position(|(e, a)| e != a)
        .unwrap_or(expected.len().min(actual.len()));
    if at == expected.len() && at == actual.len() {
        return Ok(());
    }
    let describe = |word: Option<&str>| word.map_or("the end".into(), |w| format!("{w:?}"));
    Err(format!(
        "word {} is {}, expected {} ({} words painted, {} expected): {:?}",
        at + 1,
        describe(actual.get(at).copied()),
        describe(expected.get(at).map(String::as_str)),
        actual.len(),
        expected.len(),
        actual.join(" "),
    ))
}

fn check(kind: &Kind, fo: &str, probe: &Probe) -> Result<(), String> {
    match kind {
        Kind::Output { .. } => Ok(()),
        Kind::Recall { minimum } => {
            let source = painted_words(fo)?;
            if source.is_empty() {
                return Ok(());
            }
            let mut painted: BTreeMap<&str, usize> = BTreeMap::new();
            for word in probe.pages.iter().flat_map(|p| &p.words) {
                if word.visible {
                    *painted.entry(&word.text).or_default() += 1;
                }
            }
            let mut missing = Vec::new();
            for word in &source {
                match painted.get_mut(word.as_str()) {
                    Some(count) if *count > 0 => *count -= 1,
                    _ => missing.push(word.as_str()),
                }
            }
            let recall = 1.0 - missing.len() as f64 / source.len() as f64;
            if recall >= *minimum {
                return Ok(());
            }
            let total = missing.len();
            missing.truncate(20);
            Err(format!(
                "{total} of {} source words are missing (recall {recall:.3}): {missing:?}",
                source.len()
            ))
        }
        Kind::Overprint { maximum } => {
            let mut pairs = Vec::new();
            for (index, page) in probe.pages.iter().enumerate() {
                for (a, b) in overprinted(&page.words) {
                    pairs.push(format!("{:?}/{:?} p.{}", a.text, b.text, index + 1));
                }
            }
            if pairs.len() <= *maximum {
                return Ok(());
            }
            let total = pairs.len();
            pairs.truncate(8);
            Err(format!(
                "{total} overprinted word pairs: {}",
                pairs.join(", ")
            ))
        }
        Kind::OnPage => {
            for (index, page) in probe.pages.iter().enumerate() {
                let off = page.words.iter().find(|w| {
                    w.ink[0] < -0.5
                        || w.ink[1] < -0.5
                        || w.ink[2] > page.width + 0.5
                        || w.ink[3] > page.height + 0.5
                });
                if let Some(word) = off {
                    return Err(format!(
                        "{:?} leaves page {}: {:.1?}",
                        word.text,
                        index + 1,
                        word.ink
                    ));
                }
            }
            Ok(())
        }
        Kind::PageCount(expected) if probe.pages.len() == *expected => Ok(()),
        Kind::PageCount(expected) => {
            Err(format!("{} pages, expected {expected}", probe.pages.len()))
        }
        Kind::PageSize {
            page: selected,
            size,
            tolerance,
        } => {
            let pages: Vec<usize> = match selected {
                Some(index) => vec![*index],
                None => (0..probe.pages.len()).collect(),
            };
            for index in pages {
                let page = page(probe, index)?;
                compare(
                    &format!("page {}", index + 1),
                    *tolerance,
                    &[
                        ("width", Some(size.0), page.width),
                        ("height", Some(size.1), page.height),
                    ],
                )?;
            }
            Ok(())
        }
        Kind::Words {
            page: index,
            words,
            within,
        } => {
            let mut actual = visible_words(page(probe, *index)?);
            if let Some([left, top, right, bottom]) = within {
                actual.retain(|w| {
                    let x = (w.x0 + w.x1) / 2.0;
                    (*left..=*right).contains(&x) && (*top..=*bottom).contains(&w.baseline)
                });
            }
            compare_words(words, &actual)
        }
        Kind::SameLine {
            page: index,
            words,
            begins,
        } => {
            let actual = visible_words(page(probe, *index)?);
            let first = words.first().ok_or("no words given")?;
            let mut nearest = format!("{first:?} is not painted");
            for start in actual.iter().filter(|w| w.text == *first) {
                let line: Vec<&Word> = actual
                    .iter()
                    .copied()
                    .filter(|w| (w.baseline - start.baseline).abs() <= TOLERANCE)
                    .collect();
                let found: Vec<&str> = line.iter().map(|w| w.text.as_str()).collect();
                let complete = found.len() == words.len() || (*begins && found.len() > words.len());
                if complete && found.iter().zip(words).all(|(a, b)| a == b) {
                    return Ok(());
                }
                nearest = format!("the line reads {:?}", found.join(" "));
            }
            Err(format!("{nearest}, expected {:?}", words.join(" ")))
        }
        Kind::Anchor {
            at,
            left,
            right,
            centre,
            baseline,
            tolerance,
        } => {
            let word = lookup(probe, at)?;
            compare(
                &format!("{:?}", at.word),
                *tolerance,
                &[
                    ("left", *left, word.x0),
                    ("right", *right, word.x1),
                    ("centre", *centre, (word.x0 + word.x1) / 2.0),
                    ("baseline", *baseline, word.baseline),
                ],
            )
        }
        Kind::Offset {
            from,
            to,
            dx,
            dy,
            tolerance,
        } => {
            let (a, b) = (lookup(probe, from)?, lookup(probe, to)?);
            compare(
                &format!("from {:?} to {:?}", from.word, to.word),
                *tolerance,
                &[
                    ("dx", *dx, b.x0 - a.x0),
                    ("dy", *dy, b.baseline - a.baseline),
                ],
            )
        }
        Kind::Style {
            at,
            font,
            size,
            colour,
        } => {
            let word = lookup(probe, at)?;
            let mut differences = Vec::new();
            if let Some(font) = font.as_ref().filter(|f| **f != word.font) {
                differences.push(format!("font {:?}, expected {font:?}", word.font));
            }
            if let Some(size) = size.filter(|s| (s - word.size).abs() > 0.01) {
                differences.push(format!("size {:.2}, expected {size:.2}", word.size));
            }
            if let Some(colour) = colour.filter(|c| !same_colour(*c, word.fill)) {
                differences.push(format!("colour {:.3?}, expected {colour:.3?}", word.fill));
            }
            if differences.is_empty() {
                Ok(())
            } else {
                Err(format!("{:?}: {}", at.word, differences.join("; ")))
            }
        }
        Kind::Link { at, target } => check_link(probe, at, target),
        Kind::Bookmarks(expected) => {
            let actual: Vec<String> = probe
                .outline
                .iter()
                .map(|b| match &b.target {
                    Some(Target::Page(page, _)) => {
                        format!("{} {} @{}", b.level, b.title, page + 1)
                    }
                    other => format!("{} {} @{other:?}", b.level, b.title),
                })
                .collect();
            let expected: Vec<String> = expected
                .iter()
                .map(|(level, title, page)| format!("{level} {title} @{}", page + 1))
                .collect();
            if actual == expected {
                Ok(())
            } else {
                Err(format!("bookmarks {actual:?}, expected {expected:?}"))
            }
        }
        Kind::Fill {
            page: index,
            colour,
            area,
            tolerance,
        } => {
            let page = page(probe, *index)?;
            let found = is_filled(page, *colour, *area, *tolerance);
            if found {
                Ok(())
            } else {
                Err(format!(
                    "no fill {colour:.3?} at {area:.1?}; fills: {:.1?}",
                    page.fills
                ))
            }
        }
        Kind::Rule {
            page: index,
            horizontal,
            at,
            from,
            to,
            width,
            colour,
            tolerance,
            ends_tolerance,
        } => {
            let page = page(probe, *index)?;
            let near = |a: f64, b: f64, tolerance: f64| (a - b).abs() <= tolerance;
            let found = page.rules.iter().any(|r| {
                r.horizontal == *horizontal
                    && near(r.at, *at, *tolerance)
                    && near(r.from, *from, *ends_tolerance)
                    && near(r.to, *to, *ends_tolerance)
                    && width.is_none_or(|w| near(r.width, w, RULE_WIDTH_TOLERANCE))
                    && colour.is_none_or(|c| same_colour(c, r.colour))
            });
            if found {
                Ok(())
            } else {
                Err(format!(
                    "no rule at {at:.1} from {from:.1} to {to:.1}; {} rules on the page, first {:.1?}",
                    page.rules.len(),
                    page.rules.iter().take(4).collect::<Vec<_>>()
                ))
            }
        }
        Kind::Image {
            page: index,
            area,
            tolerance,
        } => {
            let page = page(probe, *index)?;
            if page.images.iter().any(|a| same_area(*a, *area, *tolerance)) {
                Ok(())
            } else {
                Err(format!(
                    "no image at {area:.1?}; images: {:.1?}",
                    page.images
                ))
            }
        }
        Kind::Absent(text) => {
            let on = probe
                .pages
                .iter()
                .position(|p| p.words.iter().any(|w| w.visible && w.text == *text));
            match on {
                None => Ok(()),
                Some(index) => Err(format!("{text:?} is painted on page {}", index + 1)),
            }
        }
        Kind::Inside {
            page: index,
            left,
            right,
        } => {
            let words = visible_words(page(probe, *index)?);
            if words.is_empty() {
                return Err("the page has no words".into());
            }
            let out = words
                .iter()
                .find(|w| w.x0 < left - TOLERANCE || w.x1 > right + TOLERANCE);
            match out {
                None => Ok(()),
                Some(w) => Err(format!(
                    "{:?} spans {:.1}..{:.1}, outside {left:.1}..{right:.1}",
                    w.text, w.x0, w.x1
                )),
            }
        }
    }
}

/// Whether the fills of one colour cover exactly `area`. A background may be
/// painted in one piece or in adjacent pieces, for example cell by cell.
fn is_filled(page: &Page, colour: [f64; 3], area: Area, tolerance: f64) -> bool {
    let size = |[x0, y0, x1, y1]: Area| (x1 - x0).max(0.0) * (y1 - y0).max(0.0);
    let clip = |[x0, y0, x1, y1]: Area| {
        [
            x0.max(area[0]),
            y0.max(area[1]),
            x1.min(area[2]),
            y1.min(area[3]),
        ]
    };
    let pieces: Vec<Area> = page
        .fills
        .iter()
        .filter(|(c, piece)| same_colour(*c, colour) && size(clip(*piece)) > 0.0)
        .map(|(_, piece)| *piece)
        .collect();
    if pieces.iter().any(|a| same_area(*a, area, tolerance)) {
        return true;
    }
    let Some(whole) = pieces.iter().copied().reduce(union) else {
        return false;
    };
    let covered: f64 = pieces.iter().map(|a| size(*a)).sum();
    same_area(whole, area, tolerance) && (covered / size(area) - 1.0).abs() < 0.02
}

/// The word must be covered by a link area that leads to the target.
fn check_link(probe: &Probe, at: &WordRef, target: &LinkTarget) -> Result<(), String> {
    let word = lookup(probe, at)?;
    let x = (word.x0 + word.x1) / 2.0;
    let y = word.baseline - 0.25 * word.size;
    let links = &page(probe, at.page)?.links;
    let hits: Vec<&Target> = links
        .iter()
        .filter(|l| (l.area[0]..=l.area[2]).contains(&x) && (l.area[1]..=l.area[3]).contains(&y))
        .map(|l| &l.target)
        .collect();
    let matches = |t: &&Target| match (t, target) {
        (Target::Uri(a), LinkTarget::Uri(b)) => a == b,
        (Target::Page(a, _), LinkTarget::Page(b)) => a == b,
        _ => false,
    };
    if hits.iter().any(matches) {
        Ok(())
    } else if hits.is_empty() {
        Err(format!(
            "{:?} is not covered by a link; links: {links:.1?}",
            at.word
        ))
    } else {
        Err(format!(
            "{:?} links to {hits:?}, expected {target:?}",
            at.word
        ))
    }
}
