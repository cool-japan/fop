//! Where words can be divided at the end of a line
//!
//! The places come from patterns in the way of Liang (1983): those that are inside of the
//! program with the feature `hyphenation`, and files of the user. A file can be in the format
//! of TeX or in that of Apache FOP, and its patterns count more than those of the program.
//!
//! ```
//! use fop_context::Context;
//! use fop_fonts::LanguageTag;
//! use fop_layout::hyphenation::{Hyphenator, PatternFiles};
//! use fop_resources::{MemoryResolver, Uri};
//! use std::sync::Arc;
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let uri = Uri::parse("file:///patterns/hyph-x.tex")?;
//! let mut files = MemoryResolver::new();
//! files.insert(&uri, r"\patterns{a1b} \hyphenation{oca-bulary}".as_bytes().to_vec());
//! let language = LanguageTag::parse("qx").ok_or("no language")?;
//! let mut patterns = PatternFiles::default();
//! patterns.add(language.clone(), uri);
//!
//! let hyphenator = Hyphenator::new(Arc::new(files), Arc::new(patterns));
//! let patterns = hyphenator.patterns(&Context::default(), &language)?;
//! let patterns = patterns.ok_or("no patterns")?;
//! assert_eq!(patterns.points("cab"), [2]);
//! assert_eq!(patterns.points("ocabulary"), [3]);
//! # Ok(())
//! # }
//! ```

#[cfg(feature = "hyphenation")]
mod built_in;
mod patterns;
#[cfg(test)]
mod tests;
mod tex;
mod xml;

pub use patterns::Patterns;

use crate::events::{HYPHENATION_FILE, HYPHENATION_PART};
use fop_context::{Context, Event, Resource, Severity, StopReason};
use fop_fonts::LanguageTag;
use fop_resources::{DenyAll, ResourceError, ResourceKind, ResourceRequest, ResourceResolver, Uri};
use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

/// The most bytes of a file with patterns. The largest one of TeX has less than a tenth.
const MAX_BYTES: u64 = 16 << 20;

/// The files with patterns that the user has
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PatternFiles {
    base: Option<Uri>,
    files: Vec<(LanguageTag, Uri)>,
}

impl PatternFiles {
    /// Uses a file for a language. If the tag has a country, the file is only for that
    /// country; the script does not count. The last file for a language is used.
    pub fn add(&mut self, language: LanguageTag, file: Uri) {
        self.files.push((language, file));
    }

    /// Looks for the files of other languages below this URI. Their names are those of
    /// Apache FOP: `de_CH.xml`, and `de.xml` if that does not exist.
    pub fn set_base(&mut self, base: Uri) {
        self.base = Some(base);
    }

    /// Takes over the files of another value, which win over those that are here.
    pub fn extend(&mut self, other: &Self) {
        self.files.extend_from_slice(&other.files);
        if other.base.is_some() {
            self.base.clone_from(&other.base);
        }
    }

    /// The files for a language, the best first, and whether the user has named each of them
    fn of(&self, tag: &LanguageTag) -> Vec<(Uri, bool)> {
        let mut found = Vec::new();
        let country = tag.country();
        let countries = [country, None];
        for country in &countries[usize::from(country.is_none())..] {
            let is_it = |(other, _): &&(LanguageTag, Uri)| {
                other.language() == tag.language() && other.country() == *country
            };
            if let Some((_, file)) = self.files.iter().rev().find(is_it) {
                found.push((file.clone(), true));
                continue;
            }
            // The document gives the language, which must not become a path.
            let is_code = |code: &str| code.bytes().all(|b| b.is_ascii_alphanumeric());
            let codes = [Some(tag.language()), *country];
            if !codes.into_iter().flatten().all(is_code) {
                continue;
            }
            let name = match country {
                Some(country) => format!("{}_{country}.xml", tag.language()),
                None => format!("{}.xml", tag.language()),
            };
            let uri = self.base.as_ref();
            let uri = uri.and_then(|base| Uri::resolve(Some(base), &name).ok());
            found.extend(uri.map(|uri| (uri, false)));
        }
        found
    }
}

/// The patterns for the languages of one job
///
/// Files are read when the document has text in their language, and each problem is
/// reported once.
pub struct Hyphenator {
    resolver: Arc<dyn ResourceResolver>,
    files: Arc<PatternFiles>,
    known: Mutex<HashMap<LanguageTag, Known>>,
}

/// What has been found for a language
#[derive(Debug, Default)]
struct Known {
    patterns: Option<Arc<Patterns>>,
    /// What was wrong with the files. The first text can be one that is only measured, whose
    /// events nobody gets.
    problems: Vec<Event>,
}

impl fmt::Debug for Hyphenator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Hyphenator")
            .field("files", &self.files)
            .finish_non_exhaustive()
    }
}

impl Default for Hyphenator {
    /// With the patterns that are inside of the program only
    fn default() -> Self {
        Self::new(Arc::new(DenyAll), Arc::default())
    }
}

impl Hyphenator {
    /// One with the patterns that are inside of the program only, for all jobs that have no
    /// files with patterns
    #[must_use]
    pub fn built_in() -> &'static Self {
        static BUILT_IN: OnceLock<Hyphenator> = OnceLock::new();
        BUILT_IN.get_or_init(Self::default)
    }

    /// Reads the files with `resolver`, whose policy counts for them, too.
    #[must_use = "the result should be used"]
    pub fn new(resolver: Arc<dyn ResourceResolver>, files: Arc<PatternFiles>) -> Self {
        Self {
            resolver,
            files,
            known: Mutex::default(),
        }
    }

    /// The patterns for a language, or `None` if there are none
    ///
    /// A file that cannot be used is reported, and the next best patterns take its place.
    ///
    /// # Errors
    ///
    /// Only if the job has to stop
    pub fn patterns(
        &self,
        ctx: &Context,
        tag: &LanguageTag,
    ) -> Result<Option<Arc<Patterns>>, StopReason> {
        let mut all = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        let known = match all.get(tag) {
            Some(known) => known,
            None => {
                let found = self.find(ctx, tag)?;
                all.entry(tag.clone()).or_insert(found)
            }
        };
        let (patterns, problems) = (known.patterns.clone(), known.problems.clone());
        // Nobody knows what a receiver of events does.
        drop(all);
        for problem in problems {
            ctx.report(problem)?;
        }
        Ok(patterns)
    }

    fn find(&self, ctx: &Context, tag: &LanguageTag) -> Result<Known, StopReason> {
        let mut known = Known::default();
        for (uri, is_named) in self.files.of(tag) {
            let (id, reason) = match self.fetch(ctx, &uri)? {
                Ok(bytes) => match parse(&bytes) {
                    Ok(found) => {
                        known.problems.extend(changed_words(&uri, &found));
                        known.patterns = Some(Arc::new(found.patterns));
                        return Ok(known);
                    }
                    Err(reason) => (HYPHENATION_FILE, reason),
                },
                Err(ResourceError::NotFound) if !is_named => continue,
                Err(error) => (error.event_id(), error.to_string()),
            };
            let name = file_name(&uri);
            let message = format!("the hyphenation patterns in {name} cannot be used: {reason}");
            let event = Event::new(id, Severity::Error, message);
            known.problems.push(event.with_param("uri", uri.as_str()));
        }
        #[cfg(feature = "hyphenation")]
        {
            known.patterns = built_in::patterns(tag.language()).map(Arc::new);
        }
        Ok(known)
    }

    /// The bytes of a file. The outer error stops the job.
    fn fetch(
        &self,
        ctx: &Context,
        uri: &Uri,
    ) -> Result<Result<Arc<[u8]>, ResourceError>, StopReason> {
        // The size is not known yet. This only asks whether to go on.
        ctx.charge(Resource::ResourceBytes, 0)?;
        let maximum = ctx.limits().max_resource_bytes.unwrap_or(u64::MAX);
        let maximum = maximum.min(MAX_BYTES);
        let data = self.resolver.resolve(&ResourceRequest {
            uri,
            kind: ResourceKind::Hyphenation,
            max_bytes: maximum,
        });
        Ok(match data {
            // A resolver of the caller may not care about the limit.
            Ok(data) if data.bytes.len() as u64 > maximum => {
                Err(ResourceError::TooLarge { maximum })
            }
            Ok(data) => Ok(data.bytes),
            Err(error) => Err(error),
        })
    }
}

/// The event for the exceptions that cannot be used as they are
fn changed_words(uri: &Uri, found: &Found) -> Option<Event> {
    let message = format!(
        "{} of the places in the exceptions of {} change the spelling of the word; words are not \
         divided there",
        found.changed,
        file_name(uri)
    );
    let event = Event::new(HYPHENATION_PART, Severity::Warning, message);
    let event = event.with_param("uri", uri.as_str());
    (found.changed > 0).then_some(event)
}

/// What a file has
#[derive(Debug, Default)]
struct Found {
    patterns: Patterns,
    /// Places in exceptions where a division changes letters, which is left out
    changed: usize,
}

fn parse(bytes: &[u8]) -> Result<Found, String> {
    let is_utf16 = bytes.starts_with(&[0xFE, 0xFF]) || bytes.starts_with(&[0xFF, 0xFE]);
    let first = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let first = first.iter().find(|b| !b.is_ascii_whitespace());
    let found = if is_utf16 || first == Some(&b'<') {
        xml::parse(bytes)?
    } else {
        tex::parse(bytes)?
    };
    if found.patterns.is_empty() {
        return Err("there are no patterns in it".to_owned());
    }
    Ok(found)
}

/// The last part of a URI. A message does not tell where the files of the user are.
fn file_name(uri: &Uri) -> &str {
    uri.as_str().rsplit('/').next().unwrap_or_default()
}
