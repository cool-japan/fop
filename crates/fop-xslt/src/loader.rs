//! What stylesheets and documents read, by way of the resolver of the job

use crate::catalog::Catalogs;
use crate::events;
use crate::names::Names;
use crate::text::{decode_text, decode_xml};
use fop_context::{Context, Event, Resource, Severity};
use fop_resources::{ResourceKind, ResourceRequest, ResourceResolver, Uri};
use fop_types::Location;
use oxixml_infoset::{
    ExternalEntity, ExternalEntityError, ExternalEntityResolver, NodeRef, ParseOptions,
    SourcePosition, Tree, XdmNode, EXTERNAL_SUBSET_NAME,
};
use oxixml_xslt::{resolve_uri, ResourceError};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::hash::{DefaultHasher, Hash, Hasher};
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
    /// Hashes of the files in them
    contents: Mutex<HashSet<u64>>,
    /// Nobody waits for the result any more.
    is_abandoned: AtomicBool,
}

/// Who has written a document, and so decides which files its entities name
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Author {
    /// The stylesheet, and what it loads
    Caller,
    /// The XML document, of which the caller may know nothing
    Input,
}

/// Why a file is not there
enum Failure {
    /// The policy, or the resolver of the caller, does not allow it.
    Denied,
    Other(ResourceError),
}

impl From<ResourceError> for Failure {
    fn from(error: ResourceError) -> Self {
        Self::Other(error)
    }
}

impl From<Failure> for ResourceError {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::Denied => Self::refused(fop_resources::ResourceError::Denied.to_string()),
            Failure::Other(error) => error,
        }
    }
}

/// Why the XML document or the main stylesheet cannot be used
pub(crate) enum Unusable {
    Refused(RefusedEntity, Option<Location>),
    /// With what was said of its document type definitions
    NotXml(ResourceError, Vec<String>),
}

impl From<ResourceError> for Unusable {
    fn from(error: ResourceError) -> Self {
        Self::NotXml(error, Vec::new())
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
            contents: Mutex::default(),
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

    /// Parse the main stylesheet, and keep it for those who ask for its URI.
    pub(crate) fn parse_stylesheet(
        &self,
        bytes: &[u8],
        uri: Option<&str>,
    ) -> Result<NodeRef, Unusable> {
        let mut entities = Entities::new(self, Author::Caller);
        let tree = self.parse(&decode_xml(bytes)?, uri, &mut entities, false)?;
        Ok(self.keep(tree, uri))
    }

    /// Parse the XML document, and keep it in the same way.
    pub(crate) fn parse_input(&self, bytes: &[u8], uri: Option<&str>) -> Result<NodeRef, Unusable> {
        let text = decode_xml(bytes)?;
        let mut entities = Entities::new(self, Author::Input);
        let tree = self.parse(&text, uri, &mut entities, false)?;
        // The namespace can be written in many ways, and be declared in an entity.
        if entities.has_include || text.contains(INCLUDE) {
            if let Some(event) = xinclude_event(&tree) {
                self.report(event);
            }
        }
        Ok(self.keep(tree, uri))
    }

    fn keep(&self, tree: Tree, uri: Option<&str>) -> NodeRef {
        let root = tree.root();
        if let Some(uri) = uri {
            self.trees().insert(uri.to_string(), tree);
        }
        root
    }

    fn trees(&self) -> std::sync::MutexGuard<'_, HashMap<String, Tree>> {
        self.0.trees.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `is_counted` makes the tree a part of the memory that the stylesheet may use.
    fn parse(
        &self,
        text: &str,
        uri: Option<&str>,
        entities: &mut Entities<'_>,
        is_counted: bool,
    ) -> Result<Tree, Unusable> {
        let mut options = ParseOptions::default()
            .record_source_positions(true)
            .counted(is_counted)
            .read_external_subset(true);
        if let Some(uri) = uri {
            options = options.document_uri(uri);
        }
        Tree::parse_str_with_resolver(text, options, entities).map_err(|error| {
            let position = error.position();
            match entities.refused.take() {
                Some(entity) => Unusable::Refused(entity, position.as_ref().and_then(location_of)),
                None => Unusable::NotXml(
                    ResourceError::not_well_formed(uri.unwrap_or_default(), &error),
                    std::mem::take(&mut entities.left_out),
                ),
            }
        })
    }

    /// Whether the stylesheet has not loaded a file with this content before
    fn is_new(&self, bytes: &[u8]) -> bool {
        let mut hasher = DefaultHasher::new();
        bytes.hash(&mut hasher);
        let mut contents = (self.0.contents.lock()).unwrap_or_else(PoisonError::into_inner);
        contents.insert(hasher.finish())
    }

    fn document_of_kind(&self, uri: &str, kind: ResourceKind) -> Result<NodeRef, ResourceError> {
        let (uri, _) = uri.split_once('#').unwrap_or((uri, ""));
        if let Some(tree) = self.trees().get(uri) {
            return Ok(tree.root());
        }
        // Not under the lock, because entities of the document may come from here too.
        let bytes = self.fetch(uri, kind)?;
        // The XML document can contain one with entities as a `data:` URI. If a stylesheet
        // loads the XML document itself again, that has been parsed before without them.
        let is_data = Uri::parse(uri).is_ok_and(|uri| uri.scheme() == "data");
        let author = if is_data {
            Author::Input
        } else {
            Author::Caller
        };
        let mut entities = Entities::new(self, author);
        // There are only so many files, but any number of `data:` URIs and of names for a file,
        // such as `a.xml?1` and `a.xml?2`, and each one has a tree of its own.
        let is_counted = is_data || !self.is_new(&bytes);
        let text = decode_xml(&bytes)?;
        let tree = match self.parse(&text, Some(uri), &mut entities, is_counted) {
            Ok(tree) => tree,
            Err(Unusable::NotXml(error, _)) => return Err(error),
            Err(Unusable::Refused(entity, _)) => {
                return Err(ResourceError::refused(format!(
                    "its external entity &{}; ({}) is not allowed{ACCESS_NEEDED}",
                    entity.name, entity.system_id
                )))
            }
        };
        // Asking twice for a document gives the same nodes.
        let mut trees = self.trees();
        Ok(trees.entry(uri.to_string()).or_insert(tree).root())
    }

    fn fetch(&self, uri: &str, kind: ResourceKind) -> Result<Arc<[u8]>, Failure> {
        use fop_resources::ResourceError as Reason;

        let refused = |reason: &dyn fmt::Display| ResourceError::refused(reason.to_string());
        if self.0.is_abandoned.load(Ordering::Relaxed) {
            return Err(refused(&"the job has ended").into());
        }
        self.0.ctx.checkpoint().map_err(|stop| refused(&stop))?;
        let failed = |message: String| ResourceError::Unreadable { message };
        let uri = Uri::parse(uri).map_err(|error| failed(error.to_string()))?;
        let request = ResourceRequest {
            uri: &uri,
            kind,
            max_bytes: (self.0.ctx.limits().max_resource_bytes).unwrap_or(u64::MAX),
        };
        let data = match self.0.resolver.resolve(&request) {
            Ok(data) => data,
            Err(Reason::Denied) => return Err(Failure::Denied),
            Err(Reason::NotFound) => return Err(ResourceError::NotFound.into()),
            Err(error @ (Reason::TooLarge { .. } | Reason::UnsupportedScheme(_))) => {
                return Err(refused(&error).into())
            }
            Err(error) => return Err(failed(error.to_string()).into()),
        };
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
        decode_text(&self.fetch(uri, ResourceKind::Entity)?, encoding)
    }

    /// For a text that `parse-xml()` parses, or that `transform()` has as `stylesheet-text`.
    /// It can be from the XML document, so its entities need the same permission.
    fn external_entity(
        &self,
        entity: &ExternalEntity<'_>,
    ) -> Result<Option<String>, ResourceError> {
        (Entities::new(self, Author::Input).read(entity)).map_err(ResourceError::refused)
    }

    /// The catalogs come in here, so that what a file refers to in turn is relative to
    /// the place at which it is found.
    fn resolve_uri(&self, href: &str, base: Option<&str>) -> String {
        let base = base.map(|base| uri_of_drive(base).unwrap_or_else(|| base.to_string()));
        let uri = resolve_uri(href, base.as_deref());
        let uri = uri_of_drive(&uri).unwrap_or(uri);
        let catalogs = self.0.catalogs.as_ref();
        let found = catalogs.and_then(|catalogs| catalogs.uri(&self.0.ctx, &uri));
        found.map_or(uri, |found| uri_of_drive(&found).unwrap_or(found))
    }
}

/// The `file:` URI for a path such as `C:\styles\a.xsl`. The XSLT processor takes the backslashes
/// for a mistake, so nothing could be relative to such a file.
fn uri_of_drive(text: &str) -> Option<String> {
    if text.chars().nth(1) != Some(':') {
        return None;
    }
    let uri = Uri::parse(text).ok()?;
    (uri.scheme() == "file").then(|| uri.to_string())
}

/// The parts of a document that are in other files, and whether they may be read
struct Entities<'a> {
    loader: &'a Loader,
    author: Author,
    /// The reference that nothing allows
    refused: Option<RefusedEntity>,
    /// What was said of each document type definition that was not read
    left_out: Vec<String>,
    /// Whether one that was read may have an `xi:include`
    has_include: bool,
}

/// An external entity of the XML document, by its name and its file as the document has them
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RefusedEntity {
    pub name: String,
    pub system_id: String,
}

/// Added to an answer that depends on what the caller allows
const ACCESS_NEEDED: &str =
    "; it is read if the option allow has a place that contains it, or an XML catalog leads to it";

impl<'a> Entities<'a> {
    fn new(loader: &'a Loader, author: Author) -> Self {
        Self {
            loader,
            author,
            refused: None,
            left_out: Vec::new(),
            has_include: false,
        }
    }

    /// Where the entity is, and for whom it is read. A catalog is from the caller, and so are
    /// the files that it leads to.
    fn find(&self, entity: &ExternalEntity<'_>) -> (String, ResourceKind) {
        let Loader(inner) = self.loader;
        // Its file can be named by a path with a drive, or be named in such a file.
        let base = entity.base_uri.and_then(uri_of_drive);
        let location = match base {
            Some(base) => resolve_uri(entity.system_id, Some(&base)),
            None => entity.location(),
        };
        let location = uri_of_drive(&location).unwrap_or(location);
        let catalogs = inner.catalogs.as_ref();
        let found =
            catalogs.and_then(|catalogs| catalogs.entity(&inner.ctx, entity.public_id, &location));
        let own = match self.author {
            Author::Caller => ResourceKind::Entity,
            Author::Input => ResourceKind::InputEntity,
        };
        match found {
            Some(uri) if climbs(&uri) => (uri, own),
            Some(uri) => (uri, ResourceKind::Entity),
            None => (location, own),
        }
    }

    /// The text of an entity, `None` for a definition that is left out, or why the document
    /// cannot be used.
    fn read(&mut self, entity: &ExternalEntity<'_>) -> Result<Option<String>, String> {
        let (uri, kind) = self.find(entity);
        let result = self.loader.fetch(&uri, kind);
        let is_denied = matches!(result, Err(Failure::Denied));
        let text = match result {
            Ok(bytes) => decode_xml(&bytes).map_err(|error| error.to_string()),
            Err(Failure::Denied) => Err(fop_resources::ResourceError::Denied.to_string()),
            Err(Failure::Other(error)) => Err(error.to_string()),
        };
        let error = match text {
            Ok(text) => {
                self.has_include |= text.contains(INCLUDE);
                return Ok(Some(text));
            }
            Err(error) => error,
        };
        let access = if is_denied { ACCESS_NEEDED } else { "" };
        // Without its document type, a document can still be used, as XML allows it for
        // processors that do not validate. The text of an entity is a part of it.
        if entity.name == EXTERNAL_SUBSET_NAME || entity.name.starts_with('%') {
            let message = format!(
                "the document type definition {} is left out, with its entities and default \
                 attributes: {error}{access}",
                self.loader.names().of(&uri),
            );
            self.left_out.push(message.clone());
            self.loader.report(
                Event::new(events::DTD_NOT_READ, Severity::Warning, message)
                    .with_param("uri", uri)
                    .with_param("reason", error),
            );
            return Ok(None);
        }
        if is_denied {
            self.refused.get_or_insert(RefusedEntity {
                name: entity.name.to_string(),
                system_id: entity.system_id.to_string(),
            });
        }
        Err(format!("{error}{access}"))
    }
}

/// Whether the path of a URI has an encoded `..`. An entry of a catalog for a prefix gives a
/// place below a directory, and with this the document could leave it.
fn climbs(uri: &str) -> bool {
    let path = uri.split(['?', '#']).next().unwrap_or(uri);
    path.to_ascii_lowercase()
        .replace("%2e", ".")
        .replace("%2f", "/")
        .split(['/', '\\'])
        .any(|segment| segment == "..")
}

impl ExternalEntityResolver for Entities<'_> {
    fn resolve(
        &mut self,
        entity: &ExternalEntity<'_>,
    ) -> Result<Option<String>, ExternalEntityError> {
        self.read(entity).map_err(|error| ExternalEntityError::Io {
            system_id: entity.system_id.to_string(),
            source: std::io::Error::other(error),
        })
    }
}

const XINCLUDE: &str = "http://www.w3.org/2001/XInclude";
const INCLUDE: &str = "include";

/// Tells that `xi:include` has no effect, so that nobody misses a chapter in the output only.
fn xinclude_event(tree: &Tree) -> Option<Event> {
    let mut number = 0_usize;
    let mut first = None;
    let mut open = vec![tree.root()];
    while let Some(node) = open.pop() {
        let is_include = node
            .node_name()
            .is_some_and(|name| name.namespace() == Some(XINCLUDE) && name.local_name() == INCLUDE);
        if is_include {
            number += 1;
            first.get_or_insert(node);
            continue;
        }
        open.extend(node.children().into_iter().rev());
    }
    let first = first?;
    let href = first
        .attributes()
        .into_iter()
        .find(|attribute| (attribute.node_name()).is_some_and(|name| name.local_name() == "href"));
    let href = href.map(|href| href.string_value());
    let what = match (&href, number) {
        (Some(href), 1) => href.clone(),
        (Some(href), _) => format!("{href} and {} more", number - 1),
        (None, _) => format!("{number} parts"),
    };
    let message = format!(
        "XInclude is not supported: the stylesheet gets the document without {what}; external \
         entities can take its place, or a program that includes the files before"
    );
    let place = first.source_position().as_ref().and_then(location_of);
    let event = Event::new(events::XINCLUDE_NOT_READ, Severity::Warning, message)
        .at(place.unwrap_or_else(Location::unknown))
        .with_param("number", number.to_string());
    Some(match href {
        Some(href) => event.with_param("href", href),
        None => event,
    })
}

pub(crate) fn location_of(position: &SourcePosition) -> Option<Location> {
    let line = usize::try_from(position.line).ok()?;
    Some(Location::new(line, usize::try_from(position.column).ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_paths_with_a_drive_become_uris() {
        for (text, expected) in [
            (r"C:\a b\x.xsl", Some("file:///C:/a%20b/x.xsl")),
            ("c:/x.xsl", Some("file:///c:/x.xsl")),
            ("c:x.xsl", None),
            ("x.xsl", None),
            ("file:///C:/x.xsl", None),
            ("", None),
        ] {
            assert_eq!(uri_of_drive(text).as_deref(), expected, "{text}");
        }
    }

    #[test]
    fn encoded_dots_leave_a_directory() {
        for uri in ["file:///a/../b", "file:///a/%2e%2E/b", "file:///a/.%2e%2fb"] {
            assert!(climbs(uri), "{uri}");
        }
        for uri in ["file:///a/b..c/d", "file:///a/.b", "urn:x?../b"] {
            assert!(!climbs(uri), "{uri}");
        }
    }
}
