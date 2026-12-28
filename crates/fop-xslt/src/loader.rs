//! What stylesheets and documents read, by way of the resolver of the job

use crate::catalog::Catalogs;
use crate::events;
use crate::names::Names;
use crate::text::{decode_text, decode_xml};
use fop_context::{Context, Event, Resource, Severity};
use fop_resources::{ResourceKind, ResourceRequest, ResourceResolver, Uri};
use oxixml_infoset::{
    ExternalEntity, ExternalEntityError, ExternalEntityResolver, NodeKind, NodeRef, ParseOptions,
    Tree, XdmNode, EXTERNAL_SUBSET_NAME,
};
use oxixml_xslt::{resolve_uri, ResourceError};
use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

/// How many elements of a stylesheet may be open at once. The processor calls itself for
/// every level, and an overflow of the stack would end the whole program.
#[cfg(not(target_arch = "wasm32"))]
const MAX_STYLESHEET_DEPTH: usize = 300;
#[cfg(target_arch = "wasm32")]
const MAX_STYLESHEET_DEPTH: usize = 60;

/// The same for documents, for which a level needs less of the stack
#[cfg(not(target_arch = "wasm32"))]
const MAX_DOCUMENT_DEPTH: usize = 1000;
#[cfg(target_arch = "wasm32")]
const MAX_DOCUMENT_DEPTH: usize = 200;

fn maximum_depth(kind: ResourceKind) -> usize {
    match kind {
        ResourceKind::Stylesheet => MAX_STYLESHEET_DEPTH,
        _ => MAX_DOCUMENT_DEPTH,
    }
}

/// Shared by the transformation and those who wait for it
#[derive(Clone)]
pub(crate) struct Loader(Arc<Inner>);

struct Inner {
    ctx: Context,
    resolver: Arc<dyn ResourceResolver>,
    catalogs: Option<Catalogs>,
    names: Names,
    /// What has been read, by URI. The main stylesheet and the XML document are here
    /// from the start: the caller has read them, whatever the resolver allows.
    trees: Mutex<HashMap<String, Parsed>>,
    /// The documents with the parts of the stylesheet
    modules: Mutex<Vec<NodeRef>>,
    /// Nobody waits for the result any more.
    is_abandoned: AtomicBool,
}

#[derive(Clone)]
struct Parsed {
    tree: Tree,
    /// How many elements are open at once
    depth: usize,
}

impl Parsed {
    fn new(tree: Tree) -> Self {
        let mut depth = 0;
        walk(&tree, |_, level| {
            depth = depth.max(level);
            true
        });
        Self { tree, depth }
    }

    /// Refuses a document that is nested too deeply.
    fn root(&self, kind: ResourceKind, uri: Option<&str>) -> Result<NodeRef, ResourceError> {
        let maximum = maximum_depth(kind);
        if self.depth <= maximum {
            return Ok(self.tree.root());
        }
        let mut position = None;
        walk(&self.tree, |node, level| {
            if level > maximum {
                position = node.source_position();
            }
            level <= maximum
        });
        Err(ResourceError::NotWellFormed {
            system_id: uri.map(str::to_string),
            message: format!("more than {maximum} elements are open at once"),
            position,
        })
    }
}

/// Calls `visit` with every element and the number of elements that are open there, in the
/// order of the document, until that returns `false`.
fn walk(tree: &Tree, mut visit: impl FnMut(&NodeRef, usize) -> bool) {
    let mut open = vec![(tree.root(), 0)];
    while let Some((node, outside)) = open.pop() {
        let mut level = outside;
        if node.node_kind() == NodeKind::Element {
            level += 1;
            if !visit(&node, level) {
                return;
            }
        }
        open.extend((node.children().into_iter().rev()).map(|child| (child, level)));
    }
}

impl fmt::Debug for Loader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Loader").finish_non_exhaustive()
    }
}

impl Loader {
    pub(crate) fn new(
        ctx: Context,
        resolver: Arc<dyn ResourceResolver>,
        catalogs: Option<Catalogs>,
        names: Names,
    ) -> Self {
        Self(Arc::new(Inner {
            ctx,
            resolver,
            catalogs: catalogs.map(Catalogs::for_one_run),
            names,
            trees: Mutex::default(),
            modules: Mutex::default(),
            is_abandoned: AtomicBool::new(false),
        }))
    }

    pub(crate) fn names(&self) -> &Names {
        &self.0.names
    }

    /// Refuse all further work.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn abandon(&self) {
        self.0.is_abandoned.store(true, Ordering::Relaxed);
    }

    /// Report an event, unless the job has ended for the caller. If it stops the job,
    /// that is noticed at the next step.
    pub(crate) fn report(&self, event: Event) {
        if !self.0.is_abandoned.load(Ordering::Relaxed) {
            let _ = self.0.ctx.report(event);
        }
    }

    /// Parse a document that the caller has, and keep it for those who ask for its URI.
    pub(crate) fn parse_given(
        &self,
        bytes: &[u8],
        uri: Option<&str>,
        kind: ResourceKind,
    ) -> Result<NodeRef, ResourceError> {
        let parsed = self.parse(&decode_xml(bytes)?, uri)?;
        let root = parsed.root(kind, uri)?;
        if kind == ResourceKind::Stylesheet {
            self.modules_mut().push(root.clone());
        }
        if let Some(uri) = uri {
            self.trees().insert(uri.to_string(), parsed);
        }
        Ok(root)
    }

    fn trees(&self) -> std::sync::MutexGuard<'_, HashMap<String, Parsed>> {
        self.0.trees.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn modules_mut(&self) -> std::sync::MutexGuard<'_, Vec<NodeRef>> {
        (self.0.modules.lock()).unwrap_or_else(PoisonError::into_inner)
    }

    /// The documents that the parts of the stylesheet are in, as far as they are read
    pub(crate) fn modules(&self) -> Vec<NodeRef> {
        self.modules_mut().clone()
    }

    fn parse(&self, text: &str, uri: Option<&str>) -> Result<Parsed, ResourceError> {
        let mut options = ParseOptions::default()
            .record_source_positions(true)
            .read_external_subset(true);
        if let Some(uri) = uri {
            options = options.document_uri(uri);
        }
        Tree::parse_str_with_resolver(text, options, &mut Entities(self))
            .map(Parsed::new)
            .map_err(|error| ResourceError::not_well_formed(uri.unwrap_or_default(), &error))
    }

    fn document_of_kind(&self, uri: &str, kind: ResourceKind) -> Result<NodeRef, ResourceError> {
        let (uri, _) = uri.split_once('#').unwrap_or((uri, ""));
        if let Some(parsed) = self.trees().get(uri) {
            return parsed.root(kind, Some(uri));
        }
        // Not under the lock, because entities of the document may come from here too.
        let text = decode_xml(&self.read(uri, kind)?)?;
        let parsed = self.parse(&text, Some(uri))?;
        // Asking twice for a document gives the same nodes.
        let mut trees = self.trees();
        let parsed = trees.entry(uri.to_string()).or_insert(parsed);
        parsed.root(kind, Some(uri))
    }

    fn read(&self, uri: &str, kind: ResourceKind) -> Result<Arc<[u8]>, ResourceError> {
        use fop_resources::ResourceError as Reason;

        let refused = |reason: &dyn fmt::Display| ResourceError::refused(reason.to_string());
        if self.0.is_abandoned.load(Ordering::Relaxed) {
            return Err(refused(&"the job has ended"));
        }
        self.0.ctx.checkpoint().map_err(|stop| refused(&stop))?;
        let failed = |message: String| ResourceError::Unreadable { message };
        let uri = Uri::parse(uri).map_err(|error| failed(error.to_string()))?;
        let request = ResourceRequest {
            uri: &uri,
            kind,
            max_bytes: (self.0.ctx.limits().max_resource_bytes).unwrap_or(u64::MAX),
        };
        let data = self.0.resolver.resolve(&request).map_err(|error| {
            let is_refused = matches!(
                error,
                Reason::Denied | Reason::TooLarge { .. } | Reason::UnsupportedScheme(_)
            );
            match error {
                Reason::NotFound => ResourceError::NotFound,
                error if is_refused => refused(&error),
                error => failed(error.to_string()),
            }
        })?;
        self.0
            .ctx
            .charge(Resource::ResourceBytes, data.bytes.len() as u64)
            .map_err(|stop| refused(&stop))?;
        Ok(data.bytes)
    }
}

impl oxixml_xslt::Resolver for Loader {
    fn document(&self, uri: &str) -> Option<NodeRef> {
        self.document_result(uri).ok()
    }

    fn document_result(&self, uri: &str) -> Result<NodeRef, ResourceError> {
        self.document_of_kind(uri, ResourceKind::Entity)
    }

    fn stylesheet_result(&self, uri: &str) -> Result<NodeRef, ResourceError> {
        let root = self.document_of_kind(uri, ResourceKind::Stylesheet)?;
        self.modules_mut().push(root.clone());
        Ok(root)
    }

    fn unparsed_text_result(
        &self,
        uri: &str,
        encoding: Option<&str>,
    ) -> Result<String, ResourceError> {
        decode_text(&self.read(uri, ResourceKind::Entity)?, encoding)
    }

    /// The catalogs come in here, so that what a file refers to in turn is relative to
    /// the place at which it is found.
    fn resolve_uri(&self, href: &str, base: Option<&str>) -> String {
        let uri = resolve_uri(href, base);
        let catalogs = self.0.catalogs.as_ref();
        catalogs
            .and_then(|catalogs| catalogs.uri(&self.0.ctx, &uri))
            .unwrap_or(uri)
    }
}

/// Reads the external entities of a document.
struct Entities<'a>(&'a Loader);

impl ExternalEntityResolver for Entities<'_> {
    fn resolve(
        &mut self,
        entity: &ExternalEntity<'_>,
    ) -> Result<Option<String>, ExternalEntityError> {
        let Loader(inner) = self.0;
        let location = entity.location();
        let uri = inner
            .catalogs
            .as_ref()
            .and_then(|catalogs| catalogs.entity(&inner.ctx, entity.public_id, &location))
            .unwrap_or(location);
        let result = self
            .0
            .read(&uri, ResourceKind::Entity)
            .and_then(|bytes| decode_xml(&bytes));
        let error = match result {
            Ok(text) => return Ok(Some(text)),
            Err(error) => error,
        };
        // Without its document type, a document can still be used, as XML allows it for
        // processors that do not validate. The text of an entity is a part of it.
        if entity.name == EXTERNAL_SUBSET_NAME || entity.name.starts_with('%') {
            let message = format!(
                "the document type definition {} is left out, with its entities and default \
                 attributes: {error}",
                inner.names.of(&uri)
            );
            self.0.report(
                Event::new(events::DTD_NOT_READ, Severity::Warning, message)
                    .with_param("uri", uri)
                    .with_param("reason", error.to_string()),
            );
            return Ok(None);
        }
        Err(ExternalEntityError::Io {
            system_id: entity.system_id.to_string(),
            source: std::io::Error::other(error.to_string()),
        })
    }
}
