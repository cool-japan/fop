//! What stylesheets and documents read, by way of the resolver of the job

use crate::catalog::Catalogs;
use crate::events;
use crate::names::Names;
use crate::text::{decode_text, decode_xml};
use fop_context::{Context, Event, Resource, Severity};
use fop_resources::{ResourceKind, ResourceRequest, ResourceResolver, Uri};
use oxixml_infoset::{
    ExternalEntity, ExternalEntityError, ExternalEntityResolver, NodeRef, ParseOptions, Tree,
    EXTERNAL_SUBSET_NAME,
};
use oxixml_xslt::{resolve_uri, ResourceError};
use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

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
    trees: Mutex<HashMap<String, Tree>>,
    /// Nobody waits for the result any more.
    is_abandoned: AtomicBool,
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
            is_abandoned: AtomicBool::new(false),
        }))
    }

    pub(crate) fn names(&self) -> &Names {
        &self.0.names
    }

    /// Whether there is no use in going on
    pub(crate) fn has_ended(&self) -> bool {
        self.0.is_abandoned.load(Ordering::Relaxed) || self.0.ctx.checkpoint().is_err()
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
    ) -> Result<NodeRef, ResourceError> {
        let tree = self.parse(&decode_xml(bytes)?, uri)?;
        let root = tree.root();
        if let Some(uri) = uri {
            self.trees().insert(uri.to_string(), tree);
        }
        Ok(root)
    }

    fn trees(&self) -> std::sync::MutexGuard<'_, HashMap<String, Tree>> {
        self.0.trees.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn parse(&self, text: &str, uri: Option<&str>) -> Result<Tree, ResourceError> {
        let mut options = ParseOptions::default()
            .record_source_positions(true)
            .read_external_subset(true);
        if let Some(uri) = uri {
            options = options.document_uri(uri);
        }
        Tree::parse_str_with_resolver(text, options, &mut Entities(self))
            .map_err(|error| ResourceError::not_well_formed(uri.unwrap_or_default(), &error))
    }

    fn document_of_kind(&self, uri: &str, kind: ResourceKind) -> Result<NodeRef, ResourceError> {
        let (uri, _) = uri.split_once('#').unwrap_or((uri, ""));
        if let Some(tree) = self.trees().get(uri) {
            return Ok(tree.root());
        }
        // Not under the lock, because entities of the document may come from here too.
        let text = decode_xml(&self.read(uri, kind)?)?;
        let tree = self.parse(&text, Some(uri))?;
        // Asking twice for a document gives the same nodes.
        let mut trees = self.trees();
        Ok(trees.entry(uri.to_string()).or_insert(tree).root())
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
        self.document_of_kind(uri, ResourceKind::Stylesheet)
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
