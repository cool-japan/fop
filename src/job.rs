//! The steps of a conversion

use crate::configuration::Configuration;
use crate::error::{Error, ErrorKind, Result};
use crate::events::{JobSink, PROBLEMS_OMITTED};
use crate::input::Content;
use crate::options::Settings;
#[cfg(feature = "xslt")]
use crate::xslt::{self, Transformed};
use crate::{fonts, render, Context, Format, Target, Written};
use fop_context::{Event, Resource, Severity, StopReason};
use fop_core::xml::ParseLimits;
use fop_core::{FoTree, FoTreeBuilder};
use fop_fonts::{FontPolicy, FontSet, StandardFonts};
use fop_render::{Conversion, Engine};
use fop_resources::{ImageStoreOptions, Uri};
use std::fmt;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// One conversion, for programs that show its progress or do something between its steps
///
/// [`process`](crate::process) takes all steps:
///
/// ```
/// use fop::{Context, Format, Job, Settings, Target};
///
/// # fn main() -> fop::Result<()> {
/// # let document = br#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
/// #   <fo:layout-master-set>
/// #     <fo:simple-page-master master-name="page"><fo:region-body/></fo:simple-page-master>
/// #   </fo:layout-master-set>
/// #   <fo:page-sequence master-reference="page">
/// #     <fo:flow flow-name="xsl-region-body"><fo:block>Hello</fo:block></fo:flow>
/// #   </fo:page-sequence>
/// # </fo:root>"#;
/// let context = Context::new();
/// let configuration = context.configuration(Some(Format::Text))?;
/// let settings = Settings::new(&Format::Text.into(), &configuration)?;
/// let job = Job::new(&context, configuration, Some(settings))?;
///
/// let tree = job.parse(document, Some("letter.fo"))?;
/// job.report_problems(&tree)?;
/// let conversion = job.finish(job.conversion(None))?;
/// let mut text = Vec::new();
/// let written = job.convert(&tree, &conversion, Target::Writer(&mut text))?;
/// assert_eq!(written.pages, 1);
/// assert_eq!(String::from_utf8_lossy(&text).trim(), "Hello");
/// # Ok(())
/// # }
/// ```
pub struct Job {
    context: Context,
    configuration: Arc<Configuration>,
    settings: Option<Settings>,
    services: fop_context::Context,
    sink: Arc<JobSink>,
    /// The files that are read, and must not be written
    sources: Vec<PathBuf>,
}

impl fmt::Debug for Job {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Job")
            .field("context", &self.context)
            .field("settings", &self.settings)
            .finish_non_exhaustive()
    }
}

impl Job {
    /// Starts a conversion, and with it the time of
    /// [`Context::with_timeout`]. Without settings there is no output: the document can
    /// only be read.
    ///
    /// # Errors
    ///
    /// If there is a timeout, but no clock, or a resolution or quality out of its range
    pub fn new(
        context: &Context,
        configuration: Arc<Configuration>,
        settings: Option<Settings>,
    ) -> Result<Self> {
        settings.as_ref().map_or(Ok(()), Settings::check)?;
        let format = settings.as_ref().map(Settings::format);
        let sink = Arc::new(context.job_sink(format));
        let policy = context.event_policy(format, &configuration);
        Ok(Self {
            services: context.services(policy, Arc::clone(&sink))?,
            context: context.clone(),
            configuration,
            settings,
            sink,
            sources: context.files().map(Path::to_path_buf).collect(),
        })
    }

    /// Adds files that must not be written.
    pub(crate) fn keep_files<'f>(&mut self, files: impl Iterator<Item = &'f Path>) {
        self.sources.extend(files.map(Path::to_path_buf));
    }

    /// Fails if an output file is one of the files that are read.
    pub(crate) fn refuse_source(&self, output: &Path) -> Result<()> {
        // What does not exist yet is none of them.
        let Ok(output) = std::fs::canonicalize(output) else {
            return Ok(());
        };
        let mut sources = self.sources.iter();
        let is_output = |file: &&PathBuf| std::fs::canonicalize(file).is_ok_and(|it| it == output);
        match sources.find(is_output) {
            Some(file) => Err(Error::options(format!(
                "The output file would overwrite the input file: {}",
                file.display()
            ))),
            None => Ok(()),
        }
    }

    #[cfg(feature = "xslt")]
    pub(crate) fn context(&self) -> &Context {
        &self.context
    }

    pub(crate) fn configuration(&self) -> &Configuration {
        &self.configuration
    }

    /// Limits, time and events of this conversion, for the crates below this one
    #[must_use]
    pub fn services(&self) -> &fop_context::Context {
        &self.services
    }

    pub(crate) fn output(&self) -> Result<&Settings> {
        let settings = self.settings.as_ref();
        settings.ok_or_else(|| Error::options("this job has no output"))
    }

    /// Fails if the conversion has to stop. This always looks at the clock.
    ///
    /// # Errors
    ///
    /// The reason
    pub fn check(&self) -> Result<()> {
        self.charge(Resource::Pages, 0)
    }

    /// Counts something against its limit.
    ///
    /// # Errors
    ///
    /// The reason why the conversion has to stop
    pub fn charge(&self, resource: Resource, amount: usize) -> Result<()> {
        // A length always fits.
        let result = self.services.charge(resource, amount as u64);
        result.map_err(|reason| self.stopped(reason))
    }

    /// Reports an event.
    ///
    /// # Errors
    ///
    /// The reason why the conversion has to stop
    pub fn report(&self, event: Event) -> Result<()> {
        let result = self.services.report(event);
        result.map_err(|reason| self.stopped(reason))
    }

    /// Reports what the configuration file has without an effect.
    ///
    /// # Errors
    ///
    /// The reason why the conversion has to stop
    pub fn report_findings(&self) -> Result<()> {
        let mut findings = self.configuration.findings.iter();
        findings.try_for_each(|event| self.report(event.clone()))
    }

    pub(crate) fn stopped(&self, reason: StopReason) -> Error {
        let StopReason::AbortedByEvent(id) = reason else {
            return Error::stopped(reason, format!("Stopped: {reason}"));
        };
        match self.sink.last(id) {
            Some(event) => {
                let message = format!("Stopped by the event {id}: {event}");
                let file = event.param("stylesheet").or(event.param("path"));
                Error::stopped(reason, message)
                    .at(event.location)
                    .in_file(file.map(str::to_string))
            }
            None => Error::stopped(reason, format!("Stopped by the event {id}")),
        }
    }

    /// The result of a step. If the conversion has to stop, this is the error, whatever the
    /// step has made of it.
    ///
    /// # Errors
    ///
    /// The reason why the conversion has to stop, or the error of the step
    pub fn finish<T>(&self, result: Result<T>) -> Result<T> {
        self.check()?;
        result
    }

    /// The events so far, which are forgotten here
    #[must_use]
    pub fn take_events(&self) -> Vec<Event> {
        self.sink.take()
    }

    /// Reads to the end, or a little more than the limit of the input allows.
    ///
    /// # Errors
    ///
    /// Those of the source
    pub fn read(&self, source: impl Read) -> io::Result<Vec<u8>> {
        let mut data = Vec::new();
        match self.services.limits().max_input_bytes {
            // One more byte shows that it is too much.
            Some(maximum) => source
                .take(maximum.saturating_add(1))
                .read_to_end(&mut data)?,
            None => { source }.read_to_end(&mut data)?,
        };
        Ok(data)
    }

    /// Makes an XSL-FO document with a stylesheet, which the input must have.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Stylesheet`], [`ErrorKind::Document`], [`ErrorKind::Io`] and the
    /// reasons to stop
    #[cfg(feature = "xslt")]
    pub fn transform(&self, mut input: crate::Input<'_>) -> Result<Transformed> {
        match input.stylesheet.take() {
            Some(stylesheet) => xslt::transform(self, input, stylesheet),
            None => Err(Error::options("the input has no stylesheet")),
        }
    }

    /// Lets events and errors name the stylesheets.
    #[cfg(feature = "xslt")]
    pub(crate) fn set_stylesheets(&self, origins: fop_xslt::Origins) {
        self.sink.set_stylesheets(origins);
    }

    /// Reads an XSL-FO document in the encoding that it declares. `name` is for messages.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Document`] and the reasons to stop
    pub fn parse(&self, document: &[u8], name: Option<&str>) -> Result<FoTree> {
        self.parse_content(&Content::Bytes(document.into()), name)
    }

    pub(crate) fn parse_content(
        &self,
        document: &Content<'_>,
        name: Option<&str>,
    ) -> Result<FoTree> {
        self.check()?;
        self.charge(Resource::InputBytes, document.len())?;
        let builder = FoTreeBuilder::new().with_limits(self.parse_limits());
        let tree = match document {
            Content::Text(text) => builder.parse_str(text),
            Content::Bytes(bytes) => builder.parse(&**bytes),
        };
        let failed = || match name {
            Some(name) => format!("Failed to parse XSL-FO document {name}"),
            None => "Failed to parse the XSL-FO document".to_string(),
        };
        let tree = tree.map_err(|error| {
            let error = Error::from_fop(ErrorKind::Document, failed, error);
            error.in_file(name.map(str::to_string))
        })?;
        Ok(self.with_page_size(tree))
    }

    /// The tree of a document that a stylesheet has made
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Stylesheet`] and the reasons to stop
    #[cfg(feature = "xslt")]
    pub fn parse_result(&self, document: &Transformed) -> Result<FoTree> {
        self.check()?;
        let tree = document.fo_tree(self.parse_limits(), self)?;
        Ok(self.with_page_size(tree))
    }

    fn parse_limits(&self) -> ParseLimits {
        let mut limits = ParseLimits::default();
        if let Some(depth) = self.services.limits().max_depth {
            limits.max_element_depth = usize::try_from(depth).unwrap_or(usize::MAX);
        }
        limits
    }

    fn with_page_size(&self, mut tree: FoTree) -> FoTree {
        let (width, height) = self.configuration.page_size;
        tree.set_default_page_size(width, height);
        tree
    }

    /// Reports the problems of a document that do not prevent its conversion, and counts its
    /// nodes.
    ///
    /// # Errors
    ///
    /// The reason why the conversion has to stop
    pub fn report_problems(&self, tree: &FoTree) -> Result<()> {
        for diagnostic in tree.diagnostics.iter() {
            self.report(Event::from(diagnostic))?;
        }
        let count = tree.diagnostics.suppressed();
        if count > 0 {
            let message = format!("{count} more problems of the document are not listed");
            let event = Event::new(PROBLEMS_OMITTED, Severity::Warning, message);
            self.report(event.with_param("count", count.to_string()))?;
        }
        self.charge(Resource::Nodes, tree.len())?;
        self.check()
    }

    /// Reports references to page masters, regions and IDs that do not exist, and names that
    /// are used twice. [`Self::convert`] does it itself, as far as they are used.
    ///
    /// # Errors
    ///
    /// The reason why the conversion has to stop
    pub fn check_references(&self, tree: &FoTree) -> Result<()> {
        let checked = fop_layout::check_references(tree, &self.services);
        let failed = || "Failed to check the XSL-FO document".to_string();
        self.finish(checked.map_err(|error| Error::from_fop(ErrorKind::Document, failed, error)))
    }

    pub(crate) fn fonts(&self, format: Format) -> Result<Arc<FontSet>> {
        let configuration = &self.configuration;
        self.context.fonts(format, configuration, || {
            fonts::load(self, &self.context.fonts, configuration)
        })
    }

    /// The services for layout and renderer: the fonts, which are used for measuring and
    /// painting alike, and the resources that the document may load. `base` is what
    /// references in it are relative to.
    ///
    /// # Errors
    ///
    /// Those of the fonts in the configuration, and the reason why the conversion has to
    /// stop
    pub fn conversion(&self, base: Option<Uri>) -> Result<Conversion> {
        let settings = self.output()?;
        let format = settings.format();
        // Plain text has no fonts.
        let fonts = if format == Format::Text {
            FontSet::standard_only()
        } else {
            self.fonts(format)?
        };
        // PDF/A and PDF/UA need all fonts in the file.
        let is_standard =
            matches!(settings, Settings::Pdf(settings) if settings.compliance.is_some());
        let policy = FontPolicy {
            // SVG names its fonts, and an image shows only their shapes.
            need_embedding: matches!(format, Format::Pdf | Format::PostScript),
            standard_fonts: if is_standard {
                StandardFonts::MustEmbed
            } else {
                StandardFonts::ByName
            },
        };
        let mut images = ImageStoreOptions::default();
        if let Some(resolution) = self.configuration.source_resolution {
            images = images.with_default_dpi(resolution);
        }
        let engine = Engine::new(fonts)
            .with_resolver(self.context.resolver())
            .with_image_options(images)
            .with_patterns(self.context.patterns(&self.configuration));
        Ok(engine.conversion_of(self.services.clone(), policy, base))
    }

    /// Lays out a document and writes each page as soon as it is finished.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Conversion`], [`ErrorKind::Conformance`], [`ErrorKind::Io`] and the
    /// reasons to stop. The output is of no use then.
    pub fn convert(
        &self,
        tree: &FoTree,
        conversion: &Conversion,
        target: Target<'_>,
    ) -> Result<Written> {
        render::convert(self, tree, conversion, target)
    }
}
