//! From an XML document and a stylesheet to XSL-FO

use crate::error::{code_of_limit, place_of, Cause, Error, ErrorContext, ErrorKind, Result};
use crate::input::{Input, Stylesheet};
use crate::{uri_of_file, Job};
use fop_context::Resource;
use fop_core::xml::ParseLimits;
use fop_core::FoTree;
use fop_resources::{AccessPolicy, PolicyResolver};
use fop_types::FopError;
use fop_xslt::{Catalogs, FoResult, Origins, Source, Transformation, XsltError};
use log::debug;
use std::path::PathBuf;
use std::sync::Arc;

/// The XSL-FO document that a stylesheet has made
#[derive(Debug)]
pub struct Transformed(FoResult);

impl Transformed {
    /// The document as a file in UTF-8
    #[must_use]
    pub fn to_xml(&self) -> Vec<u8> {
        self.0.to_xml().into_bytes()
    }

    /// The stylesheets that have made what is at the places of the tree
    #[must_use]
    pub fn origins(&self) -> Origins {
        self.0.origins()
    }

    pub(crate) fn fo_tree(&self, limits: ParseLimits, job: &Job) -> Result<FoTree> {
        let failed = || "The result of the stylesheet cannot be used".to_string();
        let tree = self.0.fo_tree(limits);
        tree.map_err(|error| failure(error, job, failed))
    }
}

/// See [`Job::transform`]. The input has a stylesheet.
pub(crate) fn transform(
    job: &Job,
    input: Input<'_>,
    stylesheet: Stylesheet<'_>,
) -> Result<Transformed> {
    let base = job.context().base(job.configuration());
    let uri = input.document.uri(base)?;
    let name = input.document.name();
    let document = input.document.read(job, "input file:")?;

    let Stylesheet { source, parameters } = stylesheet;
    let stylesheet_name = source.name().unwrap_or_else(|| "stylesheet".into());
    let stylesheet_uri = source.uri(None)?;
    let stylesheet = source.read(job, "the stylesheet")?;
    job.charge(Resource::ResourceBytes, stylesheet.len())?;

    let bytes = stylesheet.to_xml_bytes();
    let mut source = Source::new(&stylesheet_name, &bytes);
    if let Some(uri) = &stylesheet_uri {
        source = source.with_uri(uri);
    }
    let resolver = job.context().resolver();
    let mut transformation = Transformation::new(source).with_resolver(resolver);
    let files = job.context().catalogs();
    if !files.is_empty() {
        transformation = transformation.with_catalogs(catalogs(files, job)?);
    }
    for (name, value) in parameters {
        debug!("XSLT parameter {name} = {value}");
        transformation = transformation.with_parameter(name, value);
    }
    let bytes = document.to_xml_bytes();
    let mut document = Source::new(name.as_deref().unwrap_or("document"), &bytes);
    if let Some(uri) = &uri {
        document = document.with_uri(uri);
    }
    let result = transformation.run(job.services(), document);
    let failed = || "The XSLT transformation failed".into();
    let result = result.map_err(|error| failure(error, job, failed))?;
    job.set_stylesheets(result.origins());
    Ok(Transformed(result))
}

/// Reads the catalogs. The user has named them, so the access policy is not about them, but
/// only about the files that they lead to.
fn catalogs(files: &[PathBuf], job: &Job) -> Result<Catalogs> {
    let resolver = PolicyResolver::new(&AccessPolicy::any_local_file(), [])
        .or_error(ErrorKind::Io, || "XML catalogs cannot be read".into())?;
    let mut catalogs = Catalogs::new(Arc::new(resolver));
    for file in files {
        let uri = uri_of_file(file)?;
        let result = catalogs.add(job.services(), &uri);
        let name = file.display().to_string();
        let result = result.or_error(ErrorKind::Io, || {
            format!("Failed to read the XML catalog {name}")
        });
        result.map_err(|error| error.in_file(Some(name)))?;
    }
    Ok(catalogs)
}

fn of_source(is_stylesheet: bool) -> ErrorKind {
    match is_stylesheet {
        true => ErrorKind::Stylesheet,
        false => ErrorKind::Document,
    }
}

fn failure(error: XsltError, job: &Job, message: impl FnOnce() -> String) -> Error {
    // The causes are written one after the other, and the first says everything.
    let cause = Cause(error.to_string());
    let (kind, file, location, code) = match error {
        XsltError::Stopped(reason) => return job.stopped(reason),
        XsltError::NotXml {
            file,
            is_stylesheet,
            location,
            ..
        } => (of_source(is_stylesheet), Some(file), Some(location), None),
        XsltError::EntityRefused {
            file,
            is_stylesheet,
            location,
            ..
        } => (
            of_source(is_stylesheet),
            Some(file),
            Some(location),
            Some(Error::EXTERNAL_ENTITY.to_string()),
        ),
        XsltError::Stylesheet {
            file,
            location,
            code,
            ..
        } => (
            ErrorKind::Stylesheet,
            Some(file),
            Some(location),
            Some(code),
        ),
        XsltError::Terminated { file, location, .. } => {
            (ErrorKind::Stylesheet, Some(file), Some(location), None)
        }
        XsltError::NotFo { source, file } => {
            let (kind, code) = match source {
                FopError::LimitExceeded { limit, .. } => (ErrorKind::Limit, code_of_limit(limit)),
                _ => (ErrorKind::Stylesheet, None),
            };
            (kind, file, place_of(&source), code.map(str::to_string))
        }
        XsltError::TooManySteps { .. } | XsltError::TooLarge { .. } => {
            (ErrorKind::Limit, None, None, None)
        }
        XsltError::NoThread(_) | XsltError::NoClock => (ErrorKind::Conversion, None, None, None),
        _ => (ErrorKind::Stylesheet, None, None, None),
    };
    let error = Error::new(kind, message()).because(cause);
    let error = error.at(location).in_file(file);
    match code {
        Some(code) => error.with_code(code),
        None => error,
    }
}
