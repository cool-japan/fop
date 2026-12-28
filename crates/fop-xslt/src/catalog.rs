//! XML catalogs: other places for what documents and stylesheets name

use crate::events;
use crate::text::decode_xml;
use fop_context::{Context, Event, Severity};
use fop_resources::{ResourceError, ResourceKind, ResourceRequest, ResourceResolver, Uri};
use oxixml_catalog::{Catalog, CatalogLoader};
use std::fmt;
use std::sync::Arc;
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
        }
    }

    /// Read a catalog, which is asked after those before it.
    ///
    /// # Errors
    ///
    /// It cannot be read, or is not a catalog.
    pub fn add(&mut self, ctx: &Context, uri: &Uri) -> Result<(), CatalogError> {
        let text = self.read(ctx, uri)?;
        let catalog = Catalog::parse(&text, uri.as_str())
            .map_err(|error| CatalogError::Invalid(error.to_string()))?;
        self.catalogs.push(catalog);
        Ok(())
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
        let next = NextCatalogs {
            catalogs: self,
            ctx,
        };
        self.catalogs
            .iter()
            .find_map(|catalog| catalog.resolve_uri_with(uri, Some(&next)))
    }

    /// Where the catalogs say that an entity is. The system identifier is absolute.
    pub(crate) fn entity(
        &self,
        ctx: &Context,
        public_id: Option<&str>,
        system_id: &str,
    ) -> Option<String> {
        let next = NextCatalogs {
            catalogs: self,
            ctx,
        };
        self.catalogs.iter().find_map(|catalog| match public_id {
            Some(public_id) => catalog.resolve_public_with(public_id, Some(system_id), Some(&next)),
            None => catalog.resolve_system_with(system_id, Some(&next)),
        })
    }
}

/// Reads the catalogs that are named in others.
struct NextCatalogs<'a> {
    catalogs: &'a Catalogs,
    ctx: &'a Context,
}

impl CatalogLoader for NextCatalogs<'_> {
    fn load(&self, uri: &str) -> Option<String> {
        let result = Uri::parse(uri)
            .map_err(|error| CatalogError::Unreadable(error.into()))
            .and_then(|uri| self.catalogs.read(self.ctx, &uri));
        match result {
            Ok(text) => Some(text),
            Err(error) => {
                let name = uri.rsplit('/').next().unwrap_or(uri);
                let message = format!("the XML catalog {name} is left out: {error}");
                let event = Event::new(events::CATALOG_NOT_READ, Severity::Warning, message)
                    .with_param("uri", uri);
                // If this ends the job, that is noticed at the next step.
                let _ = self.ctx.report(event);
                None
            }
        }
    }
}
