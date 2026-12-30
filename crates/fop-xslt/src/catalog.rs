//! XML catalogs: other places for what documents and stylesheets name

use crate::events;
use crate::text::decode_xml;
use fop_context::{Context, Event, Severity};
use fop_resources::{ResourceError, ResourceKind, ResourceRequest, ResourceResolver, Uri};
use oxixml_catalog::{Catalog, CatalogLoader, UnusableCatalog};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use thiserror::Error;

/// XML catalogs ([OASIS XML Catalogs 1.1][spec]), which say where the files are that
/// stylesheets and document types name by public or remote identifiers
///
/// They only change the address. Whether the file at the new one may be read is up to
/// the resolver of the job.
///
/// [spec]: https://www.oasis-open.org/committees/download.php/14809/xml-catalogs.html
#[derive(Clone)]
pub struct Catalogs {
    catalogs: Vec<Catalog>,
    /// Reads catalogs, for the entries that name another one
    resolver: Arc<dyn ResourceResolver>,
    found: Arc<Found>,
}

/// What has been found out already
#[derive(Default)]
struct Found {
    /// The catalogs that are named in another one and cannot be used, by their URIs. The
    /// library asks for them again for every address.
    unusable: Mutex<HashSet<String>>,
    /// The new address, if there is one, by public and other identifier
    addresses: Mutex<HashMap<Identifiers, Option<String>>>,
}

/// So many addresses are kept, and only such short ones. A stylesheet can ask for any number.
const MAX_ADDRESSES: usize = 10_000;
const MAX_ADDRESS_LENGTH: usize = 4096;

type Identifiers = (Kind, Option<String>, String);

/// Catalogs have entries of their own for each.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Kind {
    Uri,
    Entity,
}

/// A catalog cannot be used
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CatalogError {
    /// It cannot be read
    #[error("{0}")]
    Unreadable(#[from] ResourceError),
    /// It is not an XML catalog
    #[error("{0}")]
    Invalid(String),
}

impl fmt::Debug for Catalogs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Catalogs")
            .field("catalogs", &self.catalogs.len())
            .finish_non_exhaustive()
    }
}

impl Catalogs {
    /// No catalogs. `resolver` reads those that are [added](Self::add), and those that
    /// they name; it does not need to be that of the job.
    #[must_use]
    pub fn new(resolver: Arc<dyn ResourceResolver>) -> Self {
        Self {
            catalogs: Vec::new(),
            resolver,
            found: Arc::default(),
        }
    }

    /// Read a catalog, which is asked after those before it.
    ///
    /// # Errors
    ///
    /// It cannot be read, or is not a catalog.
    pub fn add(&mut self, ctx: &Context, uri: &Uri) -> Result<(), CatalogError> {
        let text = self.read(ctx, uri)?;
        let catalog = parse(&text, uri.as_str())?;
        self.catalogs.push(catalog);
        Ok(())
    }

    /// The same catalogs for one transformation, which reports itself what it cannot use
    pub(crate) fn for_one_run(mut self) -> Self {
        self.found = Arc::default();
        for catalog in &self.catalogs {
            catalog.forget_loaded();
        }
        self
    }

    fn read(&self, ctx: &Context, uri: &Uri) -> Result<String, CatalogError> {
        let data = self.resolver.resolve(&ResourceRequest {
            uri,
            kind: ResourceKind::Entity,
            max_bytes: ctx.limits().max_resource_bytes.unwrap_or(u64::MAX),
        })?;
        decode_xml(&data.bytes).map_err(|error| CatalogError::Invalid(error.to_string()))
    }

    /// Where the catalogs say that `uri` is
    pub(crate) fn uri(&self, ctx: &Context, uri: &str) -> Option<String> {
        self.find((Kind::Uri, None, uri.to_string()), |catalog| {
            catalog.resolve_uri_with(uri, Some(&self.next(ctx)))
        })
    }

    /// Where the catalogs say that an entity is. The system identifier is absolute.
    pub(crate) fn entity(
        &self,
        ctx: &Context,
        public_id: Option<&str>,
        system_id: &str,
    ) -> Option<String> {
        let identifiers = (
            Kind::Entity,
            public_id.map(str::to_string),
            system_id.to_string(),
        );
        self.find(identifiers, |catalog| {
            let next = self.next(ctx);
            match public_id {
                Some(public_id) => {
                    catalog.resolve_public_with(public_id, Some(system_id), Some(&next))
                }
                None => catalog.resolve_system_with(system_id, Some(&next)),
            }
        })
    }

    fn find(
        &self,
        identifiers: Identifiers,
        ask: impl Fn(&Catalog) -> Option<String>,
    ) -> Option<String> {
        if let Some(found) = lock(&self.found.addresses).get(&identifiers) {
            return found.clone();
        }
        let found = self.catalogs.iter().find_map(ask);
        let mut addresses = lock(&self.found.addresses);
        let (_, public_id, uri) = &identifiers;
        let length = uri.len() + public_id.as_ref().map_or(0, String::len);
        if addresses.len() < MAX_ADDRESSES && length <= MAX_ADDRESS_LENGTH {
            addresses.insert(identifiers, found.clone());
        }
        found
    }

    fn next<'a>(&'a self, ctx: &'a Context) -> NextCatalogs<'a> {
        NextCatalogs {
            catalogs: self,
            ctx,
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Reads the catalogs that are named in others.
struct NextCatalogs<'a> {
    catalogs: &'a Catalogs,
    ctx: &'a Context,
}

impl CatalogLoader for NextCatalogs<'_> {
    fn load(&self, uri: &str) -> Option<String> {
        if lock(&self.catalogs.found.unusable).contains(uri) {
            return None;
        }
        let result = Uri::parse(uri)
            .map_err(|error| CatalogError::Unreadable(error.into()))
            .and_then(|uri| self.catalogs.read(self.ctx, &uri));
        result.map_err(|error| self.leave_out(uri, &error)).ok()
    }

    fn unusable(&self, uri: &str, reason: &UnusableCatalog) {
        match reason {
            // `load` has said why.
            UnusableCatalog::Unavailable => {}
            UnusableCatalog::Malformed(error) => self.leave_out(uri, error),
            reason => self.leave_out(uri, reason),
        }
    }
}

impl NextCatalogs<'_> {
    /// Says once why a catalog has no effect.
    fn leave_out(&self, uri: &str, reason: &dyn fmt::Display) {
        if !lock(&self.catalogs.found.unusable).insert(uri.to_string()) {
            return;
        }
        let name = uri.rsplit('/').next().unwrap_or(uri);
        let message = format!("the XML catalog {name} is left out: {reason}");
        let event =
            Event::new(events::CATALOG_NOT_READ, Severity::Warning, message).with_param("uri", uri);
        // If this ends the job, that is noticed at the next step.
        let _ = self.ctx.report(event);
    }
}

fn parse(text: &str, uri: &str) -> Result<Catalog, CatalogError> {
    Catalog::parse(text, uri).map_err(|error| CatalogError::Invalid(error.to_string()))
}
