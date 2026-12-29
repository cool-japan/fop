//! The fonts of the options and of the configuration file, as one set

use crate::configuration::{Configuration, FontFile, FontsConfiguration, NO_EFFECT};
use crate::error::{Error, ErrorKind, Result};
use crate::{events, Job};
use fop_context::{Event, Severity};
use fop_fonts::{FontSet, FontSetBuilder, FontSource, Origin};
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

/// Where fonts come from, besides the standard ones
#[derive(Clone, Default)]
pub(crate) struct FontOptions {
    pub files: Vec<PathBuf>,
    pub bytes: Vec<Arc<[u8]>>,
    pub directories: Vec<PathBuf>,
    pub system: bool,
    /// Takes the place of all others
    pub set: Option<Arc<FontSet>>,
}

impl fmt::Debug for FontOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FontOptions")
            .field("files", &self.files)
            .field("in_memory", &self.bytes.len())
            .field("directories", &self.directories)
            .field("system", &self.system)
            .finish_non_exhaustive()
    }
}

/// As in Apache FOP, a configuration of fonts has to ask for those of the system.
pub(crate) fn uses_system(options: &FontOptions, configuration: &Configuration) -> bool {
    let configured = configuration.fonts.as_ref();
    options.system && configured.is_none_or(|fonts| fonts.auto_detect)
}

/// Reads them. Those of the options precede those of the configuration.
pub(crate) fn load(
    job: &Job,
    options: &FontOptions,
    configuration: &Configuration,
) -> Result<Arc<FontSet>> {
    let nothing = FontsConfiguration::default();
    let configured = configuration.fonts.as_ref().unwrap_or(&nothing);
    let mut fonts = FontSetBuilder::new();
    for file in &options.files {
        fonts = fonts.add_file(file);
    }
    for bytes in &options.bytes {
        fonts = fonts.add_bytes(Arc::clone(bytes));
    }
    for font in &configured.files {
        if let FontSource::Memory(bytes) = &font.source {
            fonts = fonts.name_bytes(Arc::clone(bytes), &font.name);
        }
        if font.triplets.is_empty() {
            fonts = with_source(fonts, &font.source);
            continue;
        }
        let index = match &font.sub_font {
            Some(name) => index_in_collection(font, name, configuration.is_strict, job)?,
            None => 0,
        };
        for triplet in &font.triplets {
            fonts = fonts.map_face(triplet.clone(), font.source.clone(), index);
        }
    }
    #[cfg(feature = "system-fonts")]
    {
        fonts = fonts.system_fonts(uses_system(options, configuration));
        for directory in &options.directories {
            fonts = fonts.add_directory(directory, true);
        }
        for (directory, recursive) in &configured.directories {
            fonts = fonts.add_directory(directory, *recursive);
        }
    }
    for (family, target) in &configuration.substitutions {
        fonts = fonts.alias(family, target);
    }
    let fonts = build(fonts, job, job.services())?;
    let is_own = |origin| origin == Origin::Directory;
    if !options.directories.is_empty() && !fonts.faces().any(|(_, face)| is_own(face.origin)) {
        let directories = options.directories.iter();
        let directories: Vec<_> = directories.map(|d| d.display().to_string()).collect();
        let directories = directories.join(", ");
        let message = "There are no TrueType or OpenType fonts in the directories for fonts";
        let event = Event::new(events::NO_FONTS, Severity::Warning, message);
        job.report(event.with_param("path", directories))?;
    }
    Ok(fonts)
}

fn build(
    fonts: FontSetBuilder,
    job: &Job,
    services: &fop_context::Context,
) -> Result<Arc<FontSet>> {
    // Only a job that has to stop has no fonts.
    fonts.build(services).map_err(|reason| job.stopped(reason))
}

fn with_source(fonts: FontSetBuilder, source: &FontSource) -> FontSetBuilder {
    match source {
        FontSource::File(path) => fonts.add_file(path),
        FontSource::Memory(bytes) => fonts.add_bytes(Arc::clone(bytes)),
    }
}

/// The position of the font with this name in a collection
fn index_in_collection(file: &FontFile, name: &str, is_strict: bool, job: &Job) -> Result<u32> {
    // Problems with the file are reported when it is added.
    let fonts = with_source(FontSetBuilder::new(), &file.source);
    let fonts = build(fonts, job, &job.services().without_events())?;
    let is_name = |given: &str| given.eq_ignore_ascii_case(name);
    let found = fonts.faces().map(|(_, face)| face).find(|face| {
        let names = face.full_names.iter().chain(&face.families);
        face.origin == Origin::Explicit && names.into_iter().any(|given| is_name(given))
    });
    if let Some(face) = found {
        return Ok(face.index);
    }
    let message = format!("configuration: there is no font '{name}' in the file");
    if is_strict {
        let message = format!("{message} {}", file.name);
        return Err(Error::new(ErrorKind::Options, message));
    }
    let message = format!("{message}; the first one is used");
    job.report(
        Event::new(NO_EFFECT, Severity::Warning, message)
            .with_param("sub-font", name)
            .with_param("path", &file.name),
    )?;
    Ok(0)
}
