//! Core PDF type definitions
//!
//! Defines the fundamental data structures used throughout the PDF document module.

use std::collections::HashMap;

use super::object::{ObjectRef, PdfValue};
use crate::pdf::compliance::PdfCompliance;
use crate::pdf::font::FontManager;
use crate::pdf::image::ImageXObject;
use crate::pdf::security::{EncryptionDict, PdfSecurity};

/// PDF outline (bookmarks) structure
#[derive(Debug, Clone)]
pub struct PdfOutline {
    /// Top-level outline items
    pub items: Vec<PdfOutlineItem>,
}

/// PDF outline item (bookmark)
#[derive(Debug, Clone)]
pub struct PdfOutlineItem {
    /// Bookmark title
    pub title: String,

    /// Page to open at its upper edge, unless there is another destination
    pub page_index: Option<usize>,

    /// The `id` that the bookmark leads to
    pub internal_destination: Option<String>,

    /// External destination URL
    pub external_destination: Option<String>,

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
    /// Places by the `id` of their element
    pub destinations: &'a HashMap<String, Destination>,
}

impl Targets<'_> {
    /// The value of `/Dest` for an `id`: an explicit destination that keeps the zoom
    /// factor of the reader (ISO 32000-1, 12.3.2.2).
    ///
    /// For an unknown `id` it is a name that leads nowhere, which
    /// [`PdfValidator`](crate::pdf::PdfValidator) reports. `what` is the source.
    pub fn destination(&self, id: &str, what: &str) -> PdfValue {
        let place = self.destinations.get(id);
        match place.and_then(|place| Some((place, self.pages.get(place.page_index)?))) {
            Some((place, &page)) => PdfValue::Array(vec![
                page.into(),
                PdfValue::name("XYZ"),
                place.left.into(),
                place.top.into(),
                PdfValue::Null,
            ]),
            None => {
                log::warn!("{what} leads to the unknown id \"{id}\"");
                PdfValue::Bytes(id.as_bytes().to_vec())
            }
        }
    }
}

/// Link annotation (hyperlink)
#[derive(Debug, Clone)]
pub struct LinkAnnotation {
    /// The left, lower, right and upper edge of the clickable area
    pub rect: [f64; 4],

    /// Link destination
    pub destination: LinkDestination,
}

/// Link destination type
#[derive(Debug, Clone)]
pub enum LinkDestination {
    /// External URL
    External(String),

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
    /// When it is not set, the time given by the environment variable
    /// `SOURCE_DATE_EPOCH`, or else the current time.
    pub creation_date: Option<String>,

    /// Date of the last modification, in the same form; left out when it is not set
    pub modification_date: Option<String>,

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

    /// PDF compliance mode (standard or PDF/A-1b; PDF/UA-1 is refused)
    pub compliance: PdfCompliance,

    /// XMP packet of the user.
    ///
    /// The packet in the file is made from it, with the properties that `/Info` also
    /// has made equal to those of [`Self::info`]. Without it the packet has only them.
    pub xmp_metadata: Option<String>,
}
