use crate::catalog::Catalogs;
use crate::clock;
use crate::error::{place, XsltError};
use crate::events;
use crate::loader::{location_of, Loader, Unusable};
use crate::names::Names;
use crate::parameters::expanded;
use crate::result::FoResult;
use fop_context::{Context, Event, Resource, Severity, StopReason};
use fop_resources::{DenyAll, ResourceResolver, Uri};
use fop_types::Location;
use oxixml_infoset::{AtomicValue, ExpandedName, NodeRef};
use oxixml_xslt::{
    Cancellation, CompiledStylesheet, Message, Parameters, ResourceError, StaticOptions, Stylesheet,
};
use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

/// A document that the caller has read: the XML document or the main stylesheet
#[derive(Debug, Clone, Copy)]
pub struct Source<'a> {
    name: &'a str,
    bytes: &'a [u8],
    uri: Option<&'a Uri>,
}

impl<'a> Source<'a> {
    /// A document with a name for messages
    #[must_use]
    pub fn new(name: &'a str, bytes: &'a [u8]) -> Self {
        Self {
            name,
            bytes,
            uri: None,
        }
    }

    /// The absolute URI of the document, to which its references are relative. Without
    /// it, relative references are errors.
    #[must_use]
    pub fn with_uri(mut self, uri: &'a Uri) -> Self {
        self.uri = Some(uri);
        self
    }

    fn uri(&self) -> Option<&'a str> {
        self.uri.map(Uri::as_str)
    }
}

/// A stylesheet, and what it needs for a transformation
#[derive(Clone)]
pub struct Transformation<'a> {
    stylesheet: Source<'a>,
    parameters: Vec<(String, String)>,
    resolver: Arc<dyn ResourceResolver>,
    catalogs: Option<Catalogs>,
}

impl fmt::Debug for Transformation<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Transformation")
            .field("stylesheet", &self.stylesheet.name)
            .field("parameters", &self.parameters)
            .field("catalogs", &self.catalogs)
            .finish_non_exhaustive()
    }
}

/// The stack of the thread for the transformation, on which templates call each other
#[cfg(not(target_arch = "wasm32"))]
const STACK_SIZE: usize = 64 * 1024 * 1024;

/// The whole stack has 1 MiB, and the caller needs a part of it.
#[cfg(target_arch = "wasm32")]
const STACK_SIZE: usize = 512 * 1024;

/// So many instructions are allowed for each node that the document may have.
const STEPS_PER_NODE: u64 = 100;

/// So many nodes may be in the trees of the transformation at once for each of them.
/// Attributes are nodes there, and so is what is in variables.
const TREE_NODES_PER_NODE: u64 = 4;

/// So many bytes of text and names may be in these trees for each of their nodes.
const TEXT_PER_TREE_NODE: u64 = 10;

/// The nodes to calculate with if their number is not limited
const USUAL_NODES: u64 = 10_000_000;

/// How much the stylesheet may use. This depends on the nodes that the document may have.
#[derive(Clone, Copy)]
struct Maxima {
    steps: u64,
    nodes: u64,
    text: u64,
    /// Bytes of what is not in these trees: strings, sequences, the compiled stylesheet, and
    /// documents that it makes itself
    memory: Option<u64>,
}

impl Maxima {
    fn new(ctx: &Context) -> Self {
        let nodes = ctx.limits().max_nodes.unwrap_or(USUAL_NODES);
        let tree_nodes = nodes.saturating_mul(TREE_NODES_PER_NODE);
        Self {
            steps: nodes.saturating_mul(STEPS_PER_NODE),
            nodes: tree_nodes,
            text: tree_nodes.saturating_mul(TEXT_PER_TREE_NODE),
            memory: ctx.limits().max_stylesheet_memory,
        }
    }
}

impl<'a> Transformation<'a> {
    /// Transform with this stylesheet.
    #[must_use]
    pub fn new(stylesheet: Source<'a>) -> Self {
        Self {
            stylesheet,
            parameters: Vec::new(),
            resolver: Arc::new(DenyAll),
            catalogs: None,
        }
    }

    /// Set a parameter of the stylesheet. The value is a string, not an expression, and
    /// becomes a value of the type that the stylesheet declares for it. The name may have
    /// a namespace, as in `{urn:example}name`. A parameter that the stylesheet does not
    /// declare has no effect, and gives a warning.
    #[must_use]
    pub fn with_parameter(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.parameters.push((name.into(), value.into()));
        self
    }

    /// Set what reads the other files that the stylesheet and the document name.
    /// Without it, all of them are refused.
    #[must_use]
    pub fn with_resolver(mut self, resolver: Arc<dyn ResourceResolver>) -> Self {
        self.resolver = resolver;
        self
    }

    /// Set the XML catalogs.
    #[must_use]
    pub fn with_catalogs(mut self, catalogs: Catalogs) -> Self {
        self.catalogs = Some(catalogs);
        self
    }

    /// Transform a document.
    ///
    /// This counts the bytes of the document, but not the nodes of the result, which
    /// the caller has when it makes the tree of them.
    ///
    /// The transformation has a thread of its own, with a large stack. If the job is
    /// cancelled or its time is up, this returns at once, and the thread ends at its next
    /// step. The steps, and the nodes and the text of the trees that the stylesheet makes,
    /// are limited in proportion to the maximum of nodes. What else it keeps in memory, such
    /// as strings, sequences and what it parses, is limited by
    /// [`Limits::max_stylesheet_memory`](fop_context::Limits::max_stylesheet_memory).
    ///
    /// # Errors
    ///
    /// See [`XsltError`].
    pub fn run(&self, ctx: &Context, document: Source<'_>) -> Result<FoResult, XsltError> {
        check(ctx)?;
        if !clock::has_time() {
            return Err(XsltError::NoClock);
        }
        ctx.charge(Resource::InputBytes, document.bytes.len() as u64)?;
        let names = Names::new(
            (self.stylesheet.name, self.stylesheet.uri()),
            (document.name, document.uri()),
        );
        let work = Work {
            loader: Loader::new(
                ctx.clone(),
                Arc::clone(&self.resolver),
                self.catalogs.clone(),
                names,
            ),
            stylesheet: Given::new(&self.stylesheet, true),
            document: Given::new(&document, false),
            parameters: self.parameters.clone(),
            maxima: Maxima::new(ctx),
        };
        work.finish(ctx)
    }
}

/// Always looks at the clock, which [`Context::checkpoint`] does now and then only.
fn check(ctx: &Context) -> Result<(), StopReason> {
    ctx.charge(Resource::ResourceBytes, 0)
}

/// A [`Source`] for another thread
struct Given {
    name: String,
    is_stylesheet: bool,
    bytes: Vec<u8>,
    uri: Option<String>,
}

impl Given {
    fn new(source: &Source<'_>, is_stylesheet: bool) -> Self {
        Self {
            name: source.name.to_string(),
            is_stylesheet,
            bytes: source.bytes.to_vec(),
            uri: source.uri().map(str::to_string),
        }
    }

    fn parse(&self, loader: &Loader) -> Result<NodeRef, XsltError> {
        let uri = self.uri.as_deref();
        let result = if self.is_stylesheet {
            loader.parse_stylesheet(&self.bytes, uri)
        } else {
            loader.parse_input(&self.bytes, uri)
        };
        let (error, left_out) = match result {
            Ok(root) => return Ok(root),
            Err(Unusable::Refused(entity, location)) => {
                return Err(XsltError::EntityRefused {
                    file: self.name.clone(),
                    is_stylesheet: self.is_stylesheet,
                    location: location.unwrap_or_else(Location::unknown),
                    entity: entity.name,
                    system_id: entity.system_id,
                })
            }
            Err(Unusable::NotXml(error, left_out)) => (error, left_out),
        };
        let (location, mut message) = match &error {
            ResourceError::NotWellFormed {
                message, position, ..
            } => (
                position.as_ref().and_then(location_of),
                loader.names().shorten(message),
            ),
            error => (None, loader.names().shorten(&error.to_string())),
        };
        // The declaration of an entity may be there.
        if ["is not declared", "unrecognized entity"]
            .iter()
            .any(|text| message.contains(text))
        {
            for reason in left_out {
                message.push_str("; ");
                message.push_str(&reason);
            }
        }
        Err(XsltError::NotXml {
            file: self.name.clone(),
            is_stylesheet: self.is_stylesheet,
            location: location.unwrap_or_else(Location::unknown),
            message,
        })
    }
}

struct Work {
    loader: Loader,
    stylesheet: Given,
    document: Given,
    parameters: Vec<(String, String)>,
    maxima: Maxima,
}

impl Work {
    #[cfg(target_arch = "wasm32")]
    fn finish(self, ctx: &Context) -> Result<FoResult, XsltError> {
        let result = self.transform();
        check(ctx)?;
        result
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn finish(self, ctx: &Context) -> Result<FoResult, XsltError> {
        use std::sync::mpsc::{channel, RecvTimeoutError};
        use std::time::Duration;

        /// How often to look whether the job is cancelled
        const INTERVAL: Duration = Duration::from_millis(20);

        let loader = self.loader.clone();
        let (sender, receiver) = channel();
        let thread = std::thread::Builder::new()
            .name("fop-xslt".into())
            .stack_size(STACK_SIZE)
            .spawn(move || {
                // Nobody listens if the job was stopped.
                let _ = sender.send(self.transform());
            })
            .map_err(XsltError::NoThread)?;
        let result = loop {
            match receiver.recv_timeout(INTERVAL) {
                Ok(result) => break result,
                Err(RecvTimeoutError::Timeout) => {
                    if let Err(reason) = check(ctx) {
                        loader.abandon();
                        return Err(reason.into());
                    }
                }
                // It has panicked, so there is an error to pass on.
                Err(RecvTimeoutError::Disconnected) => match thread.join() {
                    Err(panic) => std::panic::resume_unwind(panic),
                    Ok(()) => {
                        let error = std::io::Error::other("it has no result");
                        return Err(XsltError::NoThread(error));
                    }
                },
            }
        };
        // Whatever has become of it, the reason for the end of the job counts.
        check(ctx)?;
        result
    }

    fn transform(self) -> Result<FoResult, XsltError> {
        let loader = &self.loader;
        let stylesheet = self.stylesheet.parse(loader)?;
        let mut options = StaticOptions::new()
            .with_resolver(Arc::new(loader.clone()))
            .with_functions(oxixml_fn::exslt::registry())
            .with_stack_size(STACK_SIZE);
        if let Some(maximum) = self.maxima.memory {
            options = options.with_value_limit(maximum);
        }
        if let Some(uri) = &self.stylesheet.uri {
            options = options.with_base_uri(uri);
        }
        // Which of them are static is known only when the stylesheet is compiled. Other
        // ones have no effect here.
        for (name, value) in &self.parameters {
            let value = AtomicValue::untyped_atomic(value);
            options = options.with_static_parameter_name(expanded(name), value);
        }
        let messages = Arc::new(Messages::new(loader.clone(), self.stylesheet.name.clone()));
        let failed = |error| self.error(error, &messages);
        let stylesheet = Stylesheet::compile_with(&stylesheet, options).map_err(failed)?;
        let given = self.parameters_of(&stylesheet);
        let document = self.document.parse(loader)?;

        let job = loader.clone();
        let mut parameters = Parameters::new()
            .with_node_origins(true)
            // Only the tree is needed.
            .with_serialization(false)
            .with_stack_size(STACK_SIZE)
            .with_step_limit(self.maxima.steps)
            .with_node_limit(self.maxima.nodes)
            .with_text_limit(self.maxima.text)
            .with_cancellation(Cancellation::new(move || job.has_ended()));
        if let Some(maximum) = self.maxima.memory {
            parameters = parameters.with_value_limit(maximum);
        }
        for (name, value) in given {
            parameters = parameters.with_parameter_name(name, value);
        }
        let sink = Arc::clone(&messages);
        parameters = parameters.with_message_sink(move |message| sink.take(message));

        let result = stylesheet
            .transform_with(&document, &parameters)
            .map_err(failed)?;
        messages.recovered();
        FoResult::new(&result, loader, &self.stylesheet.name)
    }

    /// The parameters that the stylesheet declares, with their values. Warns of the others.
    fn parameters_of(&self, stylesheet: &CompiledStylesheet) -> Vec<(ExpandedName, AtomicValue)> {
        let declared: HashMap<_, _> = stylesheet
            .parameters()
            .map(|parameter| (parameter.name(), parameter))
            .collect();
        let mut given = Vec::new();
        for (name, value) in &self.parameters {
            let expanded = expanded(name);
            match declared.get(&expanded) {
                Some(parameter) if parameter.is_static() => {}
                Some(parameter) => {
                    // An untyped value is converted to the type that is declared.
                    let value = match parameter.sequence_type() {
                        Some(_) => AtomicValue::untyped_atomic(value),
                        None => AtomicValue::string(value),
                    };
                    given.push((expanded, value));
                }
                None => {
                    let message =
                        format!("the stylesheet has no parameter {name}; its value has no effect");
                    self.loader.report(
                        Event::new(events::UNKNOWN_PARAMETER, Severity::Warning, message)
                            .with_param("name", name)
                            .with_param("stylesheet", &self.stylesheet.name),
                    );
                }
            }
        }
        given
    }

    fn error(&self, error: oxixml_xslt::XsltError, messages: &Messages) -> XsltError {
        let names = self.loader.names();
        let (file, location) = place(error.location(), names);
        let file = file.unwrap_or_else(|| self.stylesheet.name.clone());
        if let Some(message) = messages.last_words(&error) {
            return XsltError::Terminated {
                file,
                location,
                message,
            };
        }
        if error.is("OXIXML0002") {
            return XsltError::TooManySteps {
                maximum: self.maxima.steps,
            };
        }
        if error.is("OXIXML0003") {
            // The code is the same for the limits of the trees; only the text tells them apart.
            if let Some(maximum) = self.maxima.memory {
                if error.message().contains("with_value_limit") {
                    return XsltError::Stopped(StopReason::LimitExceeded {
                        resource: Resource::StylesheetMemory,
                        maximum,
                    });
                }
            }
            return XsltError::TooLarge {
                nodes: self.maxima.nodes,
                text: self.maxima.text,
            };
        }
        XsltError::Stylesheet {
            file,
            location,
            code: error.code().unwrap_or("error").to_string(),
            message: names.shorten(error.message()),
        }
    }
}

/// Turns the messages of the stylesheet into events.
struct Messages {
    loader: Loader,
    stylesheet: String,
    state: Mutex<MessageState>,
}

#[derive(Default)]
struct MessageState {
    count: u64,
    /// A message that is to end the transformation. It becomes a part of the error,
    /// unless the stylesheet goes on in an `xsl:catch`.
    last: Option<Message>,
}

impl Messages {
    fn new(loader: Loader, stylesheet: String) -> Self {
        Self {
            loader,
            stylesheet,
            state: Mutex::default(),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, MessageState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn take(&self, message: &Message) {
        self.recovered();
        if message.terminates() {
            self.state().last = Some(message.clone());
        } else {
            self.report(message);
        }
    }

    /// The transformation has gone on after a message that should end it.
    fn recovered(&self) {
        let last = self.state().last.take();
        if let Some(message) = last {
            self.report(&message);
        }
    }

    /// The message that has ended the transformation, if that is what `error` says
    fn last_words(&self, error: &oxixml_xslt::XsltError) -> Option<String> {
        let last = self.state().last.take()?;
        if last.location() == error.location() {
            return Some(text(&last));
        }
        self.report(&last);
        None
    }

    fn report(&self, message: &Message) {
        let number = {
            let mut state = self.state();
            state.count += 1;
            state.count
        };
        let (file, location) = place(message.location(), self.loader.names());
        self.loader.report(
            Event::new(events::MESSAGE, Severity::Info, text(message))
                .at(location)
                .with_param("number", number.to_string())
                .with_param(
                    "stylesheet",
                    file.unwrap_or_else(|| self.stylesheet.clone()),
                ),
        );
    }
}

fn text(message: &Message) -> String {
    match message.text().trim() {
        "" => "(a message without text)".to_string(),
        text => text.to_string(),
    }
}
