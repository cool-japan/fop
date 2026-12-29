//! Core PDF type definitions
//!
//! Defines the fundamental data structures used throughout the PDF document module.

use std::collections::HashMap;
use std::time::SystemTime;

use super::attachment::{PdfAttachment, WrittenFile};
use super::object::{ObjectRef, PdfValue};
use super::structure::Mark;
use super::viewer::ViewerSettings;
use crate::pdf::compliance::PdfCompliance;
use crate::pdf::font::FontManager;
use crate::pdf::image::ImageXObject;
use crate::pdf::security::{EncryptionDict, PdfSecurity};
use fop_context::Event;
use fop_types::Color;

/// PDF outline (bookmarks) structure
#[derive(Debug, Clone)]
pub struct PdfOutline {
    /// Top-level outline items
    pub items: Vec<PdfOutlineItem>,
}

/// PDF outline item (bookmark)
#[derive(Debug, Clone, Default)]
pub struct PdfOutlineItem {
    /// Bookmark title
    pub title: String,

    /// Page to open at its upper edge, unless there is another destination
    pub page_index: Option<usize>,

    /// The `id` that the bookmark leads to
    pub internal_destination: Option<String>,

    /// External destination URL; that of a PDF file on the same computer opens it there
    pub external_destination: Option<String>,

    /// Whether the children are hidden until the reader opens the item
    pub is_closed: bool,

    /// The colour of the title; black without one. It is opaque.
    pub color: Option<Color>,

    /// Whether the title is bold
    pub is_bold: bool,

    /// Whether the title is italic
    pub is_italic: bool,

    /// Nested child bookmarks
    pub children: Vec<PdfOutlineItem>,
}

/// A place in the document that links and bookmarks can lead to
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Destination {
    /// Index of the page
    pub page_index: usize,
    /// Distance from the left edge of the page in points
    pub left: f64,
    /// Distance from the lower edge of the page in points
    pub top: f64,
}

/// Where links and bookmarks can lead to when the file is written
pub(super) struct Targets<'a> {
    pub pages: &'a [ObjectRef],
    pub files: &'a [WrittenFile],
    /// Places by the `id` of their element
    pub destinations: &'a HashMap<String, Destination>,
}

impl Targets<'_> {
    /// The place of an `id`, if there is such an element
    pub fn place(&self, id: &str) -> Option<PdfValue> {
        let place = self.destinations.get(id)?;
        let page = *self.pages.get(place.page_index)?;
        Some(PdfValue::Array(vec![
            page.into(),
            PdfValue::name("XYZ"),
            place.left.into(),
            place.top.into(),
            PdfValue::Null,
        ]))
    }

    /// The value of `/Dest` for an `id`: an explicit destination that keeps the zoom
    /// factor of the reader (ISO 32000-1, 12.3.2.2).
    ///
    /// For an unknown `id` there is none: a name would have to be in the name tree (12.3.2.3).
    /// Layout has reported such a reference. `what` is the source.
    pub fn destination(&self, id: &str, what: &str) -> Option<PdfValue> {
        let place = self.place(id);
        if place.is_none() {
            log::debug!("{what} leads to the unknown id \"{id}\"");
        }
        place
    }
}

/// Link annotation (hyperlink)
#[derive(Debug, Clone)]
pub struct LinkAnnotation {
    /// The left, lower, right and upper edge of the clickable area
    pub rect: [f64; 4],

    /// Link destination
    pub destination: LinkDestination,

    /// What a reader says about it, in a tagged document
    pub description: Option<String>,

    /// The element that it belongs to, in a tagged document
    pub(in crate::pdf) mark: Option<Mark>,
}

/// Where a reader opens another PDF file
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WindowUse {
    /// As the reader likes, which is usually the same window
    #[default]
    AsUsual,
    /// In a new window
    New,
}

/// How a picture with transparent parts gets into a file of PDF/A-1, which must not have any
/// transparency
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TransparentImages {
    /// The conversion fails and says which images they are. That is the default, because the
    /// document would look different otherwise wherever something is behind the picture.
    #[default]
    Refuse,
    /// They are mixed with white. SVG images with transparent parts become pixels.
    Flatten,
}

/// Link destination type
#[derive(Debug, Clone)]
pub enum LinkDestination {
    /// External URL. That of a PDF file on the same computer opens it there, in a new
    /// window if that is asked for.
    External(String, WindowUse),

    /// A file of [`PdfDocument::attachments`] by its name
    Attachment(String),

    /// Internal destination (element ID)
    Internal(String),
}

/// PDF document information
#[derive(Debug, Clone, Default)]
pub struct PdfInfo {
    /// Document title
    pub title: Option<String>,

    /// Document author
    pub author: Option<String>,

    /// Document subject
    pub subject: Option<String>,

    /// Keywords
    pub keywords: Option<String>,

    /// Software that made the original document (`/Creator`).
    ///
    /// The name and version of this crate when it is not set.
    pub creator: Option<String>,

    /// Software that made the PDF (`/Producer`).
    ///
    /// The name and version of this crate when it is not set.
    pub producer: Option<String>,

    /// Creation date, such as `D:20260220120000+09'00'`.
    ///
    /// When it is not set, that of the XMP packet, or else [`Self::produced_at`].
    pub creation_date: Option<String>,

    /// The time that the file is made at.
    ///
    /// When it is not set, the time given by the environment variable
    /// `SOURCE_DATE_EPOCH`, or else the current time. `wasm32-unknown-unknown` has
    /// neither, so a file has no date there without this.
    pub produced_at: Option<SystemTime>,

    /// Date of the last modification, in the same form; left out when it is not set
    pub modification_date: Option<String>,

    /// Whether the document is prepared for printing on several plates: `True`, `False` or
    /// `Unknown`
    pub trapped: Option<String>,

    /// Entries with names of the user. Those that the standard has are ignored here.
    pub custom: Vec<(String, String)>,

    /// Document language (BCP 47 language tag, e.g. "en", "ja")
    /// Written as /Lang in the PDF catalog
    pub lang: Option<String>,
}

/// What a PDF file says about itself, and how it is written
///
/// The pages come from the layout; see [`PdfRenderer::stream`](crate::PdfRenderer::stream).
#[derive(Debug, Clone)]
pub struct PdfDocument {
    /// PDF version (e.g., "1.4")
    pub version: String,

    /// Document info
    pub info: PdfInfo,

    /// The images of the pages
    pub(super) images: Vec<ImageXObject>,

    /// The opacities on the pages, each with a graphics state
    pub(super) opacities: Vec<f64>,

    /// Document outline (bookmarks)
    pub outline: Option<PdfOutline>,

    /// Where the elements with an `id` are
    pub(crate) destinations: HashMap<String, Destination>,

    /// The fonts of the pages
    pub(crate) font_manager: FontManager,

    /// Encryption dictionary that was computed in advance for [`Self::file_id`]; see
    /// `PdfDocument::set_encryption`
    pub(crate) encryption: Option<EncryptionDict>,

    /// Encryption settings; see `PdfDocument::encrypt`
    pub(crate) security: Option<PdfSecurity>,

    /// File identifier for the `/ID` entry of the trailer.
    ///
    /// When it is not set, it is made from the content of the file, or, for an
    /// encrypted file, from random numbers.
    pub file_id: Option<Vec<u8>>,

    /// Whether streams are compressed (`FlateDecode`); on by default
    pub compress: bool,

    /// PDF compliance mode
    pub compliance: PdfCompliance,

    /// Whether the file has the structure of the document (tagged PDF; ISO 32000-1, 14.8), so
    /// that it can be read aloud or in another form. PDF/UA and the levels A of PDF/A have it
    /// in any case.
    pub accessible: bool,

    /// XMP packet of the user.
    ///
    /// The packet in the file is made from it, with the properties that `/Info` also
    /// has made equal to those of [`Self::info`]. Without it the packet has only them.
    pub xmp_metadata: Option<String>,

    /// How a reader shows the document at first
    pub viewer: ViewerSettings,

    /// Files that become a part of this one
    pub attachments: Vec<PdfAttachment>,

    /// The ids of elements that other files can refer to by their name
    pub named_destinations: Vec<String>,

    /// What happens to transparent images in PDF/A-1; without effect otherwise
    pub transparent_images: TransparentImages,

    /// What was wrong in the document that these settings come from
    pub(crate) problems: Vec<Event>,
}
