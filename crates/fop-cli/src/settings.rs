//! The options for fonts, resources, limits and events.

use fop_context::{EventPolicy, Limits, Severity};
use fop_fonts::LanguageTag;
use fop_layout::hyphenation::PatternFiles;
use fop_resources::{AccessPolicy, PolicyResolver, Uri, UriError};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::config::Fonts;
use crate::error::{CliError, CliResult, ErrorContext, ErrorKind};
use crate::job::Input;

/// Where fonts come from, besides the standard ones
#[derive(Debug, PartialEq)]
pub struct FontOptions {
    pub files: Vec<PathBuf>,
    pub directories: Vec<PathBuf>,
    pub system: bool,
    /// The fonts of the configuration file, which are asked after those of the options
    pub configured: Fonts,
    /// Whether an entry for them that has no effect is an error
    pub is_strict: bool,
    /// Family, and the one to use in its place
    pub substitutions: Vec<(String, String)>,
}

impl FontOptions {
    pub fn new(files: Vec<PathBuf>, directories: Vec<PathBuf>, system: bool) -> CliResult<Self> {
        if let Some(file) = files.iter().find(|file| !file.is_file()) {
            return Err(CliError::io(format!(
                "Font file does not exist: {}",
                file.display()
            )));
        }
        if let Some(directory) = directories.iter().find(|directory| !directory.is_dir()) {
            return Err(CliError::io(format!(
                "Font directory does not exist: {}",
                directory.display()
            )));
        }
        Ok(Self {
            files,
            directories,
            system,
            configured: Fonts::default(),
            is_strict: false,
            substitutions: Vec::new(),
        })
    }
}

/// What the document may load, and what its references are relative to
#[derive(Debug)]
pub struct ResourceOptions {
    pub base: Option<Uri>,
    pub resolver: PolicyResolver,
    /// The resolution of pictures that have none
    pub source_resolution: Option<f64>,
    /// Files with patterns for hyphenation. They are read by the same rules.
    pub patterns: PatternFiles,
}

impl ResourceOptions {
    /// `configured` is the base in the configuration file.
    pub fn new(
        base: Option<String>,
        configured: Option<Uri>,
        allowed: Vec<PathBuf>,
        input: &Input,
    ) -> CliResult<Self> {
        let base = match (base, configured, input.location().file()) {
            (Some(base), ..) => Some(base_uri(&base)?),
            (None, Some(base), _) => Some(base),
            (None, None, Some(file)) => Some(uri_of_file(file)?),
            // The working directory would be a guess.
            (None, None, None) => None,
        };
        let policy = if allowed.is_empty() {
            AccessPolicy::any_local_file()
        } else {
            AccessPolicy::below(allowed)
        };
        let resolver = PolicyResolver::new(&policy, [])
            .or_error(ErrorKind::Io, || "--allow cannot be used".to_string())?;
        Ok(Self {
            base,
            resolver,
            source_resolution: None,
            patterns: PatternFiles::default(),
        })
    }
}

/// The files of `--hyphenation` after those of the configuration file, so that they count
pub fn pattern_files(mut files: PatternFiles, options: &[String]) -> CliResult<PatternFiles> {
    for option in options {
        let wrong = |reason: &str| CliError::usage(format!("--hyphenation {option}: {reason}"));
        let (language, path) = option
            .split_once('=')
            .ok_or_else(|| wrong("the form is LANG=FILE"))?;
        let language = LanguageTag::parse(language)
            .filter(|tag| tag.language().bytes().all(|b| b.is_ascii_alphabetic()))
            .ok_or_else(|| wrong("there is no language such as de or de-CH before the sign ="))?;
        let path = Path::new(path);
        if !path.is_file() {
            return Err(CliError::io(format!(
                "File with hyphenation patterns does not exist: {}",
                path.display()
            )));
        }
        files.add(language, uri_of_file(path)?);
    }
    Ok(files)
}

/// A URI, or the path of a file or directory
fn base_uri(text: &str) -> CliResult<Uri> {
    match Uri::parse(text) {
        Err(UriError::Relative) if text.trim().is_empty() => {
            Err(CliError::usage("--base-uri is empty"))
        }
        Err(UriError::Relative) => {
            let path = Path::new(text);
            // Without the separator at the end, the name of the directory would be
            // replaced, as that of a file is.
            if path.is_dir() {
                uri_of_file(&path.join(""))
            } else {
                uri_of_file(path)
            }
        }
        result => result.or_error(ErrorKind::Usage, || {
            format!("--base-uri {text} is not a URI")
        }),
    }
}

pub fn uri_of_file(path: &Path) -> CliResult<Uri> {
    let failed = || format!("There is no URI for the path {}", path.display());
    let path = std::path::absolute(path).or_error(ErrorKind::Io, failed)?;
    Uri::from_file_path(&path).or_error(ErrorKind::Io, failed)
}

/// When to stop
#[derive(Debug, PartialEq, Eq)]
pub struct ControlOptions {
    pub limits: Limits,
    pub timeout: Option<Duration>,
    pub policy: EventPolicy,
    /// [`EventLog`](crate::session::EventLog) stops the run, not the policy, which
    /// cannot leave out messages that do not matter for the format.
    pub abort_on: Severity,
}

impl ControlOptions {
    pub fn new(
        timeout: Option<f64>,
        strict: bool,
        limits: &[String],
        is_text: bool,
        abort_on: Option<String>,
        severities: &[String],
        strict_validation: bool,
    ) -> CliResult<Self> {
        let timeout = timeout
            .map(|seconds| match Duration::try_from_secs_f64(seconds) {
                Ok(timeout) if !timeout.is_zero() => Ok(timeout),
                _ => Err(CliError::usage(format!(
                    "Invalid time for --timeout: {seconds} (a number of seconds above 0)"
                ))),
            })
            .transpose()?;

        let first = if strict {
            Limits::strict()
        } else {
            Limits::default()
        };
        let limits = limits.iter().try_fold(first, set_limit)?;

        let mut policy = EventPolicy::default();
        if is_text {
            // The fonts do not matter for plain text, see `EventLog`.
            policy = policy.severity("fonts", Severity::Info);
        }
        if strict_validation {
            for name in STRICT_VALIDATION {
                policy = policy.severity(name, Severity::Fatal);
            }
        }
        for option in severities {
            let (name, value) = option.split_once('=').ok_or_else(|| {
                CliError::usage(format!(
                    "--severity {option} must have the form NAME=SEVERITY"
                ))
            })?;
            let severity = severity(value)?;
            let is_about_fonts = name.split('.').next() == Some("fonts");
            if !(is_text && is_about_fonts) {
                policy = policy.severity(name, severity);
            }
        }
        let abort_on = abort_on.map_or(Ok(Severity::Fatal), |value| severity(&value))?;
        Ok(Self {
            limits,
            timeout,
            policy,
            abort_on,
        })
    }
}

/// The mistakes for which `<strict-validation>` refuses a document
const STRICT_VALIDATION: [&str; 5] = [
    "fo.invalid-nesting",
    "fo.misplaced-content",
    "fo.unknown-element",
    "fo.unknown-property",
    "fo.duplicate-id",
];

/// The names for `--limit`
const LIMITS: [&str; 8] = [
    "input-bytes",
    "nodes",
    "depth",
    "pages",
    "areas",
    "image-pixels",
    "resource-bytes",
    "output-bytes",
];

/// Applies `NAME=NUMBER` or `NAME=none`.
fn set_limit(limits: Limits, option: &String) -> CliResult<Limits> {
    let wrong = |reason: String| CliError::usage(format!("--limit {option}: {reason}"));
    let (name, value) = option
        .split_once('=')
        .ok_or_else(|| wrong("the form is NAME=NUMBER".into()))?;
    let maximum = match value {
        "none" => None,
        number => Some(
            number
                .parse::<u64>()
                .map_err(|_| wrong(format!("'{value}' is neither a number nor 'none'")))?,
        ),
    };
    Ok(match name {
        "input-bytes" => limits.with_max_input_bytes(maximum),
        "nodes" => limits.with_max_nodes(maximum),
        "depth" => {
            // Layout calls itself for every level, and this is what its stack is
            // known to be enough for.
            let greatest = Limits::default().max_depth.unwrap_or(u64::MAX);
            if maximum.is_none_or(|depth| depth > greatest) {
                return Err(wrong(format!("the depth can be {greatest} at most")));
            }
            limits.with_max_depth(maximum)
        }
        "pages" => limits.with_max_pages(maximum),
        "areas" => limits.with_max_areas(maximum),
        "image-pixels" => limits.with_max_image_pixels(maximum),
        "resource-bytes" => limits.with_max_resource_bytes(maximum),
        "output-bytes" => limits.with_max_output_bytes(maximum),
        _ => {
            return Err(wrong(format!(
                "there is no limit '{name}' (there are: {})",
                LIMITS.join(", ")
            )))
        }
    })
}

fn severity(name: &str) -> CliResult<Severity> {
    match name {
        "info" => Ok(Severity::Info),
        "warning" => Ok(Severity::Warning),
        "error" => Ok(Severity::Error),
        "fatal" => Ok(Severity::Fatal),
        _ => Err(CliError::usage(format!(
            "Invalid severity: {name} (supported: info, warning, error, fatal)"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Name, default and strict value of each limit, as USAGE.md shows them
    #[test]
    fn the_table_of_limits_in_the_usage_guide_is_right() {
        let usage = include_str!("../USAGE.md");
        let rows: Vec<Vec<&str>> = usage
            .lines()
            .skip_while(|line| !line.starts_with("| Name | Limits |"))
            .skip(2)
            .take_while(|line| line.starts_with('|'))
            .map(|line| line.split('|').map(str::trim).collect())
            .collect();
        let names: Vec<_> = rows.iter().map(|row| row[1].trim_matches('`')).collect();
        assert_eq!(names, LIMITS);
        for (name, row) in names.into_iter().zip(&rows) {
            for (column, limits) in [(3, Limits::default()), (4, Limits::strict())] {
                // Setting the documented value changes nothing, and another one does.
                let set = |value| set_limit(limits.clone(), &format!("{name}={value}"));
                assert_eq!(set(row[column]).ok().as_ref(), Some(&limits), "{name}");
                assert_ne!(set("1").ok().as_ref(), Some(&limits), "{name}");
            }
        }
    }

    #[test]
    fn later_options_count() {
        let severities = ["fonts=error", "fonts=info"].map(String::from);
        let limits = ["pages=5", "pages=none", "nodes=7"].map(String::from);
        let options = ControlOptions::new(
            Some(1.5),
            true,
            &limits,
            false,
            Some("error".into()),
            &severities,
            false,
        );
        let options = options.map_err(|e| e.message()).expect("test: options");
        assert_eq!(options.timeout, Some(Duration::from_millis(1500)));
        assert_eq!(
            options.limits,
            Limits::strict()
                .with_max_pages(None)
                .with_max_nodes(Some(7))
        );
        assert_eq!(
            options.policy,
            EventPolicy::default()
                .severity("fonts", Severity::Error)
                .severity("fonts", Severity::Info)
        );
        assert_eq!(options.abort_on, Severity::Error);
    }
}
