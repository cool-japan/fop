//! Core PDF type definitions
//!
//! Defines the fundamental data structures used throughout the PDF document module.

use fop_types::{Gradient, Length};

use crate::pdf::compliance::PdfCompliance;
use crate::pdf::font::FontManager;
use crate::pdf::image::ImageXObject;
use crate::pdf::security::{EncryptionDict, PdfSecurity};
use crate::pdf::simple::BuiltinFont;

/// PDF gradient shading object
#[derive(Clone)]
pub struct PdfGradient {
    /// Gradient definition
    pub gradient: Gradient,
    /// PDF object ID (assigned during document generation)
    pub object_id: usize,
}

/// PDF Extended Graphics State (ExtGState) for transparency
#[derive(Clone, Debug)]
pub struct PdfExtGState {
    /// Fill opacity (0.0 = transparent, 1.0 = opaque)
    pub fill_opacity: f64,
    /// Stroke opacity (0.0 = transparent, 1.0 = opaque)
    pub stroke_opacity: f64,
    /// PDF object ID (assigned during document generation)
    pub object_id: usize,
}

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

    /// Internal destination (page index for now)
    pub page_index: Option<usize>,

    /// External destination URL
    pub external_destination: Option<String>,

    /// Nested child bookmarks
    pub children: Vec<PdfOutlineItem>,
}

/// Link annotation (hyperlink)
#[derive(Debug, Clone)]
pub struct LinkAnnotation {
    /// Rectangle of the clickable area (in PDF coordinates: bottom-left origin)
    pub rect: [f64; 4], // [x, y, width, height]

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

/// PDF page
pub struct PdfPage {
    /// Page width
    pub width: Length,

    /// Page height
    pub height: Length,

    /// Page content stream
    pub content: Vec<u8>,

    /// Link annotations on this page
    pub link_annotations: Vec<LinkAnnotation>,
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

/// PDF document structure
pub struct PdfDocument {
    /// PDF version (e.g., "1.4")
    pub version: String,

    /// Page tree
    pub pages: Vec<PdfPage>,

    /// Document info
    pub info: PdfInfo,

    /// Image XObjects (shared resources)
    pub image_xobjects: Vec<ImageXObject>,

    /// Gradient shading patterns (shared resources)
    pub gradients: Vec<PdfGradient>,

    /// Extended Graphics States for transparency
    pub ext_g_states: Vec<PdfExtGState>,

    /// Document outline (bookmarks)
    pub outline: Option<PdfOutline>,

    /// Font manager for embedded fonts
    pub font_manager: FontManager,

    /// Standard fonts that pages use, besides Helvetica, which is always there
    pub(crate) standard_fonts: Vec<BuiltinFont>,

    /// Encryption dictionary that was computed in advance for [`Self::file_id`]; see
    /// `PdfDocument::set_encryption`
    pub encryption: Option<EncryptionDict>,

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
