//! The configuration file of Apache FOP (`fop.xconf`), as far as this program has the
//! settings.
//!
//! Nothing in the file is passed over: what is unknown, or known without having an
//! effect here, is a [finding](Configuration::findings) with its place. With
//! `<strict-configuration>` it is an error.

#[cfg(feature = "config")]
mod element;
#[cfg(feature = "config")]
mod reader;
#[cfg(feature = "config")]
mod renderer;
#[cfg(all(test, feature = "config"))]
mod tests;

use crate::{EncryptionOptions, PdfVersion};
use fop_context::{Event, EventId};
use fop_fonts::{FontSource, FontTriplet};
use fop_layout::hyphenation::PatternFiles;
use fop_render::PdfALevel;
use fop_resources::{ResourceResolver, Uri};
use fop_types::Length;
use std::fmt;
use std::path::PathBuf;

/// A setting that this program does not have, or cannot use
pub(crate) const NO_EFFECT: EventId = EventId::new("config.no-effect");

/// A configuration file whose content the caller has already
#[derive(Clone, Copy)]
pub struct ConfigurationText<'a> {
    /// The content, in the encoding that it declares
    pub document: &'a [u8],
    /// The name for messages
    pub name: &'a str,
    /// What references in it are relative to
    pub uri: &'a Uri,
    /// What loads the fonts that it names, except those with `file:` URIs
    pub resolver: &'a dyn ResourceResolver,
    /// The greatest size of a font
    pub max_font_bytes: u64,
}

impl fmt::Debug for ConfigurationText<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConfigurationText")
            .field("name", &self.name)
            .field("uri", &self.uri)
            .finish_non_exhaustive()
    }
}

/// What a configuration file says about one format. The default is that of a file without
/// content.
#[derive(Debug, Default)]
pub struct Configuration {
    /// What relative references in the document are relative to
    pub base: Option<Uri>,
    /// The resolution of pictures that have none
    pub source_resolution: Option<f64>,
    /// The resolution of images that are written
    pub target_resolution: Option<u32>,
    /// Width and height of pages without a size
    pub page_size: (Option<Length>, Option<Length>),
    /// Whether an entry without effect is an error
    pub is_strict: bool,
    /// Whether documents with certain mistakes are refused
    pub strict_validation: bool,
    /// The fonts for the output format, if the file says something about them
    pub fonts: Option<FontsConfiguration>,
    /// Whether PDF files are tagged
    pub is_accessible: bool,
    /// Family, and the one to use in its place
    pub substitutions: Vec<(String, String)>,
    /// The settings for PDF
    pub pdf: PdfConfiguration,
    /// Files with patterns for hyphenation
    pub patterns: PatternFiles,
    /// What has no effect
    pub findings: Vec<Event>,
}

/// The fonts of a renderer
#[derive(Debug, Default, PartialEq)]
pub struct FontsConfiguration {
    /// The fonts that are named one by one
    pub files: Vec<FontFile>,
    /// Directory, and whether those in it count too
    pub directories: Vec<(PathBuf, bool)>,
    /// Whether to use the fonts of the system
    pub auto_detect: bool,
}

/// A font file and the names that it gets. Without any, it keeps its own.
#[derive(Debug, PartialEq)]
pub struct FontFile {
    /// The path or the URI, for messages
    pub name: String,
    /// The file, or its content if the resolver of a [`ConfigurationText`] has it
    pub source: FontSource,
    /// The name of the font to take from a collection, instead of the first one
    pub sub_font: Option<String>,
    /// Family, weight and style, for each name
    pub triplets: Vec<FontTriplet>,
}

/// The settings for PDF, `None` or `false` if the file does not have them
#[derive(Debug, Default, PartialEq, Eq)]
pub struct PdfConfiguration {
    /// Whether page contents and fonts are compressed
    pub compress: Option<bool>,
    /// The version of PDF
    pub version: Option<PdfVersion>,
    /// The profile of PDF/A
    pub pdfa: Option<PdfALevel>,
    /// Whether the file has to conform to PDF/UA-1
    pub is_ua: bool,
    /// Passwords and restrictions
    pub encryption: EncryptionOptions,
}
