//! XSLT transformation of the input

use fop_context::{Location as Place, Resource};
use fop_core::xml::ParseLimits;
use fop_core::FoTree;
use fop_resources::{AccessPolicy, PolicyResolver, Uri};
use fop_xslt::{Catalogs, FoResult, Source, Transformation, XsltError};
use log::debug;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::error::{CliError, CliResult, ErrorContext, ErrorKind};
use crate::job::Job;
use crate::session::Session;
use crate::settings::uri_of_file;

/// The XSL-FO document that a stylesheet has made
pub struct Transformed(FoResult);

/// The stylesheet and what goes with it, see [`Input`](crate::job::Input)
pub struct Request<'a> {
    /// The XML document
    pub xml: &'a [u8],
    /// Its name for messages
    pub name: &'a str,
    /// Its path, unless it comes from stdin
    pub file: Option<&'a Path>,
    pub stylesheet: &'a Path,
    pub parameters: &'a [(String, String)],
    pub catalogs: &'a [PathBuf],
}

pub fn transform(request: &Request<'_>, job: &Job, session: &Session) -> CliResult<Transformed> {
    let stylesheet = request.stylesheet;
    let stylesheet_name = stylesheet.display().to_string();
    let bytes = std::fs::read(stylesheet).or_error(ErrorKind::Io, || {
        format!("Failed to read the stylesheet {stylesheet_name}")
    })?;
    session.charge(Resource::ResourceBytes, bytes.len())?;
    let stylesheet_uri = uri_of_file(stylesheet)?;
    // A document from stdin is where --base-uri says.
    let uri = match request.file {
        Some(file) => Some(uri_of_file(file)?),
        None => job.resources.base.clone(),
    };

    let mut transformation =
        Transformation::new(Source::new(&stylesheet_name, &bytes).with_uri(&stylesheet_uri))
            .with_resolver(Arc::new(job.resources.resolver.clone()));
    if !request.catalogs.is_empty() {
        transformation = transformation.with_catalogs(catalogs(request.catalogs, session)?);
    }
    for (name, value) in request.parameters {
        debug!("XSLT parameter {name} = {value}");
        transformation = transformation.with_parameter(name, value);
    }
    let mut document = Source::new(request.name, request.xml);
    if let Some(uri) = &uri {
        document = document.with_uri(uri);
    }
    transformation
        .run(&session.context, document)
        .map(Transformed)
        .map_err(|error| failure(error, session, || "The XSLT transformation failed".into()))
}

/// Reads the catalogs. The user has named them, so --allow is not about them, but only
/// about the files that they lead to.
fn catalogs(files: &[PathBuf], session: &Session) -> CliResult<Catalogs> {
    let resolver = PolicyResolver::new(&AccessPolicy::any_local_file(), [])
        .or_error(ErrorKind::Io, || "XML catalogs cannot be read".into())?;
    let mut catalogs = Catalogs::new(Arc::new(resolver));
    for file in files {
        let uri: Uri = uri_of_file(file)?;
        let result = catalogs.add(&session.context, &uri);
        result.or_error(ErrorKind::Io, || {
            format!("Failed to read the XML catalog {}", file.display())
        })?;
    }
    Ok(catalogs)
}

impl Transformed {
    pub fn to_xml(&self) -> Vec<u8> {
        self.0.to_xml().into_bytes()
    }

    pub fn fo_tree(&self, limits: ParseLimits, session: &Session) -> CliResult<FoTree> {
        let failed = || "The result of the stylesheet cannot be used".to_string();
        self.0
            .fo_tree(limits)
            .map_err(|error| failure(error, session, failed))
    }

    /// The stylesheet that has made what is at a place of the tree
    pub fn file_at(&self, place: Place) -> Option<String> {
        self.0.file_at(place)
    }
}

fn failure(error: XsltError, session: &Session, message: impl FnOnce() -> String) -> CliError {
    match error {
        XsltError::Stopped(reason) => session.stopped(reason),
        error => {
            // The causes are written one after the other, and the first says everything.
            CliError::new(
                session.failure,
                anyhow::anyhow!(error.to_string()).context(message()),
            )
        }
    }
}
