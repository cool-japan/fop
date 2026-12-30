//! The options for fonts, resources, limits and events.

use fop::{base_uri, uri_of_file, AccessPolicy, Context, Limits, Severity, Uri};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::error::{CliError, CliResult, ErrorKind};
use crate::job::Input;

/// Where fonts come from, besides the standard ones and the configuration file
#[derive(Debug, PartialEq)]
pub struct FontOptions {
    pub files: Vec<PathBuf>,
    pub directories: Vec<PathBuf>,
    pub system: bool,
}

impl FontOptions {
    pub fn new(files: Vec<PathBuf>, directories: Vec<PathBuf>, system: bool) -> CliResult<Self> {
        if let Some(file) = files.iter().find(|file| !file.is_file()) {
            return Err(
                CliError::io(format!("Font file does not exist: {}", file.display())).in_file(file),
            );
        }
        if let Some(directory) = directories.iter().find(|directory| !directory.is_dir()) {
            return Err(CliError::io(format!(
                "Font directory does not exist: {}",
                directory.display()
            ))
            .in_file(directory));
        }
        Ok(Self {
            files,
            directories,
            system,
        })
    }

    pub fn apply(&self, context: Context) -> Context {
        let context = self.files.iter().fold(context, Context::with_font_file);
        let directories = self.directories.iter();
        let context = directories.fold(context, Context::with_font_directory);
        context.with_system_fonts(self.system)
    }
}

/// What references in the document are relative to. `configured` is the base in the
/// configuration file.
pub fn base(
    option: Option<String>,
    configured: Option<&Uri>,
    input: &Input,
) -> CliResult<Option<Uri>> {
    if let Some(base) = option {
        let uri = base_uri(&base).map_err(|error| {
            let error = CliError::from(error);
            match error.kind {
                ErrorKind::Usage if base.trim().is_empty() => error.renamed("--base-uri is empty"),
                ErrorKind::Usage => error.renamed(format_args!("--base-uri {base} is not a URI")),
                _ => error,
            }
        });
        return uri.map(Some);
    }
    match (configured, input.location().file()) {
        (Some(base), _) => Ok(Some(base.clone())),
        (None, Some(file)) => Ok(Some(uri_of_file(file)?)),
        // The working directory would be a guess.
        (None, None) => Ok(None),
    }
}

/// Lets the document load the files of `--allow`, or any without that.
pub fn with_access(context: Context, allowed: Vec<PathBuf>) -> CliResult<Context> {
    let policy = if allowed.is_empty() {
        AccessPolicy::any_local_file()
    } else {
        AccessPolicy::below(allowed)
    };
    context
        .with_access(&policy)
        .map_err(|error| CliError::from(error).renamed("--allow cannot be used"))
}

/// Adds the files of `--hyphenation`.
pub fn with_patterns(mut context: Context, options: &[String]) -> CliResult<Context> {
    for option in options {
        let wrong = |reason: &str| CliError::usage(format!("--hyphenation {option}: {reason}"));
        let (language, path) = option
            .split_once('=')
            .ok_or_else(|| wrong("the form is LANG=FILE"))?;
        let path = Path::new(path);
        let added = context.with_hyphenation(language, path);
        context = added.map_err(|error| match error.kind() {
            fop::ErrorKind::Options => {
                wrong("there is no language such as de or de-CH before the sign =")
            }
            _ => error.into(),
        })?;
        if !path.is_file() {
            return Err(CliError::io(format!(
                "File with hyphenation patterns does not exist: {}",
                path.display()
            ))
            .in_file(path));
        }
    }
    Ok(context)
}

/// Adds the files of `--catalog`.
pub fn with_catalogs(context: Context, files: &[PathBuf]) -> Context {
    #[cfg(feature = "xslt")]
    return files.iter().fold(context, Context::with_catalog);
    // They are refused then.
    #[cfg(not(feature = "xslt"))]
    {
        let _ = files;
        context
    }
}

/// When to stop
#[derive(Debug, PartialEq, Eq)]
pub struct ControlOptions {
    pub limits: Limits,
    pub timeout: Option<Duration>,
    /// Name and severity of events
    pub severities: Vec<(String, Severity)>,
    pub abort_on: Severity,
}

impl ControlOptions {
    pub fn new(
        timeout: Option<f64>,
        strict: bool,
        limits: &[String],
        abort_on: Option<String>,
        severities: &[String],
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

        let severities = severities.iter().map(|option| {
            let (name, value) = option.split_once('=').ok_or_else(|| {
                CliError::usage(format!(
                    "--severity {option} must have the form NAME=SEVERITY"
                ))
            })?;
            Ok((name.to_string(), severity(value)?))
        });
        let severities = severities.collect::<CliResult<_>>()?;
        let abort_on = abort_on.map_or(Ok(Severity::Fatal), |value| severity(&value))?;
        Ok(Self {
            limits,
            timeout,
            severities,
            abort_on,
        })
    }

    pub fn apply(&self, context: Context) -> Context {
        let context = context
            .with_limits(self.limits.clone())
            .with_timeout(self.timeout)
            .with_abort_on(self.abort_on);
        let severities = self.severities.iter();
        severities.fold(context, |context, (name, severity)| {
            context.with_severity(name, *severity)
        })
    }
}

/// The names for `--limit`
const LIMITS: [&str; 9] = [
    "input-bytes",
    "nodes",
    "depth",
    "pages",
    "areas",
    "image-pixels",
    "resource-bytes",
    "output-bytes",
    "stylesheet-memory",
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
        "stylesheet-memory" => limits.with_max_stylesheet_memory(maximum),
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
    use fop::{Configuration, Format};
    use fop_context::EventPolicy;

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
        let options =
            ControlOptions::new(Some(1.5), true, &limits, Some("error".into()), &severities);
        let options = options.map_err(|e| e.message()).expect("test: options");
        assert_eq!(options.timeout, Some(Duration::from_millis(1500)));
        assert_eq!(
            options.limits,
            Limits::strict()
                .with_max_pages(None)
                .with_max_nodes(Some(7))
        );
        let context = options.apply(Context::new());
        assert_eq!(
            context.event_policy(Some(Format::Pdf), &Configuration::default()),
            EventPolicy::default()
                .severity("fonts", Severity::Error)
                .severity("fonts", Severity::Info)
        );
        assert_eq!(options.abort_on, Severity::Error);
    }
}
