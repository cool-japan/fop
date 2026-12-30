//! What conversions have in common

use crate::configuration::Configuration;
#[cfg(feature = "config")]
use crate::configuration::ConfigurationText;
use crate::error::{Error, ErrorContext, ErrorKind, Result};
use crate::events::JobSink;
use crate::fonts::{self, FontOptions};
use crate::{base_uri, uri_of_file, Format};
use fop_context::{CancelToken, Clock, EventPolicy, EventSink, Limits, Severity};
use fop_fonts::{FontSet, LanguageTag};
use fop_layout::hyphenation::PatternFiles;
#[cfg(feature = "fs")]
use fop_resources::AccessPolicy;
use fop_resources::{PolicyResolver, ResourceResolver, Uri};
use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// The mistakes for which `<strict-validation>` refuses a document
const STRICT_VALIDATION: [&str; 11] = [
    "fo.invalid-nesting",
    "fo.misplaced-content",
    "fo.unknown-element",
    "fo.unknown-property",
    "fo.missing-property",
    "fo.duplicate-id",
    "layout.unknown-page-master",
    "layout.repeated-page-master",
    "layout.unknown-flow-name",
    "layout.repeated-flow-name",
    "layout.unresolved-reference",
];

/// Fonts, configuration, access to files, limits and events, for any number of conversions
///
/// The default has the 14 standard fonts of PDF only, lets documents load `data:` URIs only,
/// and has [`Limits::default`].
///
/// A clone is cheap and shares the fonts that are read already, so a conversion can have a
/// receiver of events or a [`CancelToken`] of its own:
///
/// ```
/// use fop::{CancelToken, Context};
/// use std::time::Duration;
///
/// let shared = Context::new().with_timeout(Some(Duration::from_secs(30)));
/// let token = CancelToken::default();
/// let mine = shared.clone().with_cancel_token(token.clone());
/// token.cancel(); // ends conversions with `mine`, also from another thread
/// # let _ = mine;
/// ```
#[derive(Clone, Default)]
pub struct Context {
    pub(crate) fonts: FontOptions,
    configuration: Option<ConfigurationFile>,
    /// Belongs to the fields above, so it is replaced when one of them changes
    cache: Arc<Cache>,
    pub(crate) resolver: Option<Arc<dyn ResourceResolver>>,
    base: Option<Uri>,
    #[cfg(feature = "xslt")]
    catalogs: Vec<PathBuf>,
    patterns: PatternFiles,
    limits: Limits,
    timeout: Option<Duration>,
    clock: Option<Arc<dyn Clock>>,
    token: CancelToken,
    receiver: Option<Arc<dyn EventSink>>,
    severities: Vec<(String, Severity)>,
    abort_on: Option<Severity>,
    strict_validation: Option<bool>,
}

#[derive(Clone)]
#[cfg_attr(not(feature = "config"), allow(dead_code))]
enum ConfigurationFile {
    Path(PathBuf),
    Memory {
        name: String,
        document: Arc<[u8]>,
        uri: Uri,
    },
}

impl fmt::Debug for ConfigurationFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Path(path) => path.fmt(f),
            Self::Memory { name, .. } => name.fmt(f),
        }
    }
}

/// What was read already. A configuration can name other fonts for each format.
#[derive(Default)]
struct Cache {
    configurations: Mutex<HashMap<Option<Format>, Arc<Configuration>>>,
    fonts: Mutex<HashMap<Option<Format>, Arc<FontSet>>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Nothing is left half done in these maps.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl fmt::Debug for Context {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Context")
            .field("fonts", &self.fonts)
            .field("configuration", &self.configuration)
            .field("limits", &self.limits)
            .field("timeout", &self.timeout)
            .finish_non_exhaustive()
    }
}

impl Context {
    /// The default
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn change_fonts(mut self, change: impl FnOnce(&mut FontOptions)) -> Self {
        change(&mut self.fonts);
        self.cache = Arc::default();
        self
    }

    /// Adds a TrueType or OpenType file or collection. It is read when the first conversion
    /// needs fonts, or by [`Self::load_fonts`]; if it cannot be used, there is an event.
    #[must_use]
    pub fn with_font_file(self, path: impl Into<PathBuf>) -> Self {
        self.change_fonts(|fonts| fonts.files.push(path.into()))
    }

    /// Adds a font or a collection that is in memory.
    #[must_use]
    pub fn with_font_bytes(self, bytes: impl Into<Arc<[u8]>>) -> Self {
        self.change_fonts(|fonts| fonts.bytes.push(bytes.into()))
    }

    /// Adds the fonts of a directory and of those in it.
    #[cfg(feature = "system-fonts")]
    #[must_use]
    pub fn with_font_directory(self, path: impl Into<PathBuf>) -> Self {
        self.change_fonts(|fonts| fonts.directories.push(path.into()))
    }

    /// Sets whether to use the fonts that are installed, which is not so by default. If the
    /// configuration file has a section for fonts, it has to ask for them too.
    ///
    /// Without them no font of the system is used for anything. PNG and JPEG draw all text, so
    /// they need a font that was added, and fail with [`Error::FONT_MISSING`] otherwise.
    #[cfg(feature = "system-fonts")]
    #[must_use]
    pub fn with_system_fonts(self, enabled: bool) -> Self {
        self.change_fonts(|fonts| fonts.system = enabled)
    }

    /// Uses these fonts and no others, whatever else is set.
    #[must_use]
    pub fn with_font_set(self, set: Arc<FontSet>) -> Self {
        self.change_fonts(|fonts| fonts.set = Some(set))
    }

    /// Uses a configuration file of Apache FOP (`fop.xconf`), see [`Configuration`]. What an
    /// option says wins over it. The file is read once for each format.
    #[cfg(feature = "config")]
    #[must_use]
    pub fn with_configuration_file(mut self, path: impl Into<PathBuf>) -> Self {
        self.configuration = Some(ConfigurationFile::Path(path.into()));
        self.cache = Arc::default();
        self
    }

    /// Uses a configuration file whose content is in memory. `name` is for messages, and
    /// references in the file are relative to `uri`. Fonts that do not have a `file:` URI
    /// come from the [resolver](Self::with_resolver).
    #[cfg(feature = "config")]
    #[must_use]
    pub fn with_configuration_text(
        mut self,
        name: impl Into<String>,
        document: impl Into<Arc<[u8]>>,
        uri: Uri,
    ) -> Self {
        self.configuration = Some(ConfigurationFile::Memory {
            name: name.into(),
            document: document.into(),
            uri,
        });
        self.cache = Arc::default();
        self
    }

    /// Sets which files documents, stylesheets and patterns for hyphenation can load, and
    /// forgets [`Self::with_resolver`]. The document, the stylesheet, fonts and catalogs that
    /// the caller names are always read.
    ///
    /// An external entity of an XML document that the policy does not allow is an error with
    /// the code [`Error::EXTERNAL_ENTITY`]. [`AccessPolicy::any_local_file`] does not allow
    /// them, because the document could then bring any file into the output;
    /// [`AccessPolicy::allow_kind`] with
    /// [`InputEntity`](fop_resources::ResourceKind::InputEntity) does, and so does
    /// [`AccessPolicy::below`] in its directories.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Io`](crate::ErrorKind::Io) if a directory of the policy does not exist
    #[cfg(feature = "fs")]
    pub fn with_access(self, policy: &AccessPolicy) -> Result<Self> {
        use crate::error::{ErrorContext, ErrorKind};
        let resolver = PolicyResolver::new(policy, []).or_error(ErrorKind::Io, || {
            "The files that documents may load cannot be determined".into()
        })?;
        Ok(self.with_resolver(Arc::new(resolver)))
    }

    /// Sets what loads everything that documents, stylesheets and patterns name, in place of
    /// `with_access`.
    #[must_use]
    pub fn with_resolver(mut self, resolver: Arc<dyn ResourceResolver>) -> Self {
        self.resolver = Some(resolver);
        // Such a configuration takes its fonts from there.
        if matches!(self.configuration, Some(ConfigurationFile::Memory { .. })) {
            self.cache = Arc::default();
        }
        self
    }

    /// Sets what relative references in documents are relative to, unless the
    /// [input](crate::Input::with_base) says it: a URI, a file or a directory. Without this,
    /// it is the base in the configuration file, or the document itself if it is a file.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Options`](crate::ErrorKind::Options) if it is empty or not a URI
    pub fn with_base(mut self, base: &str) -> Result<Self> {
        self.base = Some(base_uri(base)?);
        Ok(self)
    }

    /// Adds an XML catalog for the files that stylesheets and XML documents name. The
    /// catalog itself is always read; the access policy is for the files that it leads to, which
    /// count as named by the caller, also if they are external entities of the document.
    #[cfg(feature = "xslt")]
    #[must_use]
    pub fn with_catalog(mut self, path: impl Into<PathBuf>) -> Self {
        self.catalogs.push(path.into());
        self
    }

    /// Uses a file with patterns for hyphenation, in the format of Apache FOP, for a
    /// language such as `de` or `de-CH`. The access policy is for these files too.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Options`](crate::ErrorKind::Options) if the language is not a tag such
    /// as `de` or `de-CH`, and [`ErrorKind::Io`](crate::ErrorKind::Io) if the path has no URI,
    /// or is on a network share
    pub fn with_hyphenation(self, language: &str, path: &Path) -> Result<Self> {
        let uri = uri_of_file(path)?;
        // Not only when a word is divided: this is a file on a network share.
        uri.to_file_path().or_error(ErrorKind::Io, || {
            format!(
                "Hyphenation patterns cannot be read from {}",
                path.display()
            )
        })?;
        self.with_hyphenation_uri(language, uri)
    }

    /// The same for a file with this URI, which the [resolver](Self::with_resolver) loads
    ///
    /// # Errors
    ///
    /// Those of [`Self::with_hyphenation`]
    pub fn with_hyphenation_uri(mut self, language: &str, uri: Uri) -> Result<Self> {
        let tag = LanguageTag::parse(language)
            .filter(|tag| tag.language().bytes().all(|b| b.is_ascii_alphabetic()))
            .ok_or_else(|| {
                Error::options(format!(
                    "'{language}' is not a language such as de or de-CH"
                ))
            })?;
        self.patterns.add(tag, uri);
        Ok(self)
    }

    /// Sets the limits. [`Limits::strict`] is for documents of strangers.
    #[must_use]
    pub fn with_limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    /// Sets the time for each conversion.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Option<Duration>) -> Self {
        self.timeout = timeout;
        self
    }

    /// Sets the clock for the timeout. `wasm32-unknown-unknown` has none of its own.
    #[must_use]
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = Some(clock);
        self
    }

    /// Sets the token that ends the conversions of this context.
    #[must_use]
    pub fn with_cancel_token(mut self, token: CancelToken) -> Self {
        self.token = token;
        self
    }

    /// Sets who gets each event when it happens. A receiver can end the conversion. All
    /// events of a conversion that succeeds are in its [`Report`](crate::Report) too.
    #[must_use]
    pub fn with_event_receiver(mut self, receiver: Arc<dyn EventSink>) -> Self {
        self.receiver = Some(receiver);
        self
    }

    /// Sets the severity of all events with this name, or whose name starts with it and a
    /// dot. The longest name counts, and the last of equal ones.
    #[must_use]
    pub fn with_severity(mut self, name: impl Into<String>, severity: Severity) -> Self {
        self.severities.push((name.into(), severity));
        self
    }

    /// Ends conversions at the first event of this severity or a higher one, instead of
    /// [`Severity::Fatal`]. Events about options do not count.
    #[must_use]
    pub fn with_abort_on(mut self, severity: Severity) -> Self {
        self.abort_on = Some(severity);
        self
    }

    /// Sets whether documents are refused because of wrong nesting, unknown elements and
    /// properties, required properties that are missing, repeated IDs, and references to page
    /// masters, regions and IDs that do not exist. Without this, the configuration file says it, and the
    /// default is `false`.
    #[must_use]
    pub fn with_strict_validation(mut self, enabled: bool) -> Self {
        self.strict_validation = Some(enabled);
        self
    }

    /// The configuration for a format, or for none
    ///
    /// # Errors
    ///
    /// Those of reading the configuration file: it does not exist, or a value is wrong
    pub fn configuration(&self, format: Option<Format>) -> Result<Arc<Configuration>> {
        #[cfg(feature = "config")]
        if let Some(file) = &self.configuration {
            if let Some(known) = lock(&self.cache.configurations).get(&format) {
                return Ok(Arc::clone(known));
            }
            let read = Arc::new(match file {
                ConfigurationFile::Path(path) => Configuration::read(path, format)?,
                ConfigurationFile::Memory {
                    name,
                    document,
                    uri,
                } => {
                    let text = ConfigurationText {
                        document,
                        name,
                        uri,
                        resolver: &*self.resolver(),
                        max_font_bytes: self.limits.max_resource_bytes.unwrap_or(u64::MAX),
                    };
                    Configuration::from_text(text, format)?
                }
            });
            let mut known = lock(&self.cache.configurations);
            return Ok(Arc::clone(known.entry(format).or_insert(read)));
        }
        let _ = (format, &self.configuration, &self.cache.configurations);
        Ok(Arc::default())
    }

    /// Reads the fonts for a format, unless that was done before, and returns them. The
    /// first conversion does the same. Their problems are reported when they are read, and
    /// not again.
    ///
    /// # Errors
    ///
    /// Those of the configuration, and the reason why it had to stop
    pub fn load_fonts(&self, format: Format) -> Result<Arc<FontSet>> {
        let configuration = self.configuration(Some(format))?;
        crate::Job::new(self, configuration, None)?.fonts(format)
    }

    /// The fonts for a format. `load` is only called if they are not known.
    pub(crate) fn fonts(
        &self,
        format: Format,
        configuration: &Configuration,
        load: impl FnOnce() -> Result<Arc<FontSet>>,
    ) -> Result<Arc<FontSet>> {
        if let Some(set) = &self.fonts.set {
            return Ok(Arc::clone(set));
        }
        let key = configuration.fonts.is_some().then_some(format);
        if let Some(known) = lock(&self.cache.fonts).get(&key) {
            return Ok(Arc::clone(known));
        }
        // Without the lock: a receiver of events may convert something itself.
        let set = load()?;
        Ok(Arc::clone(
            lock(&self.cache.fonts).entry(key).or_insert(set),
        ))
    }

    /// Whether the installed fonts are used with this configuration
    #[must_use]
    pub fn uses_system_fonts(&self, configuration: &Configuration) -> bool {
        fonts::uses_system(&self.fonts, configuration)
    }

    /// The policy that gives events their severity
    #[must_use]
    pub fn event_policy(
        &self,
        format: Option<Format>,
        configuration: &Configuration,
    ) -> EventPolicy {
        let is_text = format == Some(Format::Text);
        let mut policy = EventPolicy::default();
        if is_text {
            // The fonts do not matter for plain text, see `JobSink`.
            policy = policy.severity("fonts", Severity::Info);
        }
        let is_strict = self.strict_validation;
        if is_strict.unwrap_or(configuration.strict_validation) {
            for name in STRICT_VALIDATION {
                policy = policy.severity(name, Severity::Fatal);
            }
        }
        for (name, severity) in &self.severities {
            let is_about_fonts = name.split('.').next() == Some("fonts");
            if !(is_text && is_about_fonts) {
                policy = policy.severity(name, *severity);
            }
        }
        policy
    }

    pub(crate) fn job_sink(&self, format: Option<Format>) -> JobSink {
        let abort_on = self.abort_on.unwrap_or(Severity::Fatal);
        JobSink::new(
            self.receiver.clone(),
            abort_on,
            format == Some(Format::Text),
        )
    }

    /// The services for one job, whose time starts here
    pub(crate) fn services(
        &self,
        policy: EventPolicy,
        sink: Arc<JobSink>,
    ) -> Result<fop_context::Context> {
        let mut services = fop_context::Context::builder()
            .limits(self.limits.clone())
            .cancel_token(self.token.clone())
            .policy(policy)
            .sink(sink);
        if let Some(clock) = &self.clock {
            services = services.clock(Arc::clone(clock));
        }
        if let Some(timeout) = self.timeout {
            services = services.deadline(timeout);
        }
        services
            .build()
            .map_err(|error| Error::options(error.to_string()).because(error))
    }

    pub(crate) fn resolver(&self) -> Arc<dyn ResourceResolver> {
        match &self.resolver {
            Some(resolver) => Arc::clone(resolver),
            None => Arc::new(PolicyResolver::default()),
        }
    }

    /// The patterns of the configuration, and after them those of the options, so that they
    /// count
    pub(crate) fn patterns(&self, configuration: &Configuration) -> PatternFiles {
        let mut patterns = configuration.patterns.clone();
        patterns.extend(&self.patterns);
        patterns
    }

    #[cfg(feature = "xslt")]
    pub(crate) fn catalogs(&self) -> &[PathBuf] {
        &self.catalogs
    }

    /// The configuration file and the catalogs
    pub(crate) fn files(&self) -> impl Iterator<Item = &Path> {
        #[cfg(feature = "xslt")]
        let catalogs = self.catalogs.iter();
        #[cfg(not(feature = "xslt"))]
        let catalogs = [].iter();
        let configuration = match &self.configuration {
            Some(ConfigurationFile::Path(path)) => Some(path),
            _ => None,
        };
        let files = configuration.into_iter().chain(catalogs);
        files.map(PathBuf::as_path)
    }

    /// What references are relative to, if the input does not say it
    pub(crate) fn base(&self, configuration: &Configuration) -> Option<Uri> {
        self.base.as_ref().or(configuration.base.as_ref()).cloned()
    }
}
