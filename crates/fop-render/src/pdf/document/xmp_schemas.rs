//! The properties that PDF/A allows without an extension schema (ISO 19005-1, 6.7.8, which refers
//! to the XMP specification of January 2004; ISO 19005-2 and -3, 6.6.2.3, which refer to that of
//! September 2005), and the types of their values

use super::info::PdfDate;
use super::xmp::PropertyView;
use crate::pdf::compliance::PdfALevel;

const DC: &str = "http://purl.org/dc/elements/1.1/";
const XMP: &str = "http://ns.adobe.com/xap/1.0/";
const PDF: &str = "http://ns.adobe.com/pdf/1.3/";
const PDFA_ID: &str = "http://www.aiim.org/pdfa/ns/id/";
const RIGHTS: &str = "http://ns.adobe.com/xap/1.0/rights/";
const MEDIA: &str = "http://ns.adobe.com/xap/1.0/mm/";
const JOB: &str = "http://ns.adobe.com/xap/1.0/bj/";
const PAGED_TEXT: &str = "http://ns.adobe.com/xap/1.0/t/pg/";
const PHOTOSHOP: &str = "http://ns.adobe.com/photoshop/1.0/";
const EXTENSION: &str = "http://www.aiim.org/pdfa/ns/extension/";

/// Predefined schemas for photographs, whose properties are not looked at one by one.
///
/// The schemas for camera raw data and for additional EXIF properties are not here, because
/// they are not in the first edition of ISO 19005 for certain.
const OTHER_SCHEMAS: [&str; 2] = [
    "http://ns.adobe.com/tiff/1.0/",
    "http://ns.adobe.com/exif/1.0/",
];

/// The type of a property
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Type {
    Text,
    Integer,
    Boolean,
    Date,
    /// An `rdf:Alt` whose texts have languages
    Languages,
    Bag,
    Seq,
    Alt,
    /// `rdf:Seq` of dates
    Dates,
    /// A structure or something else that is not looked at
    Other,
}

type Schema = (&'static str, &'static [(&'static str, Type)]);

const PROPERTIES: [Schema; 9] = [
    (
        DC,
        &[
            ("contributor", Type::Bag),
            ("coverage", Type::Text),
            ("creator", Type::Seq),
            ("date", Type::Dates),
            ("description", Type::Languages),
            ("format", Type::Text),
            ("identifier", Type::Text),
            ("language", Type::Bag),
            ("publisher", Type::Bag),
            ("relation", Type::Bag),
            ("rights", Type::Languages),
            ("source", Type::Text),
            ("subject", Type::Bag),
            ("title", Type::Languages),
            ("type", Type::Bag),
        ],
    ),
    (
        XMP,
        &[
            ("Advisory", Type::Bag),
            ("BaseURL", Type::Text),
            ("CreateDate", Type::Date),
            ("CreatorTool", Type::Text),
            ("Identifier", Type::Bag),
            ("MetadataDate", Type::Date),
            ("ModifyDate", Type::Date),
            ("Nickname", Type::Text),
            ("Thumbnails", Type::Alt),
        ],
    ),
    (
        PDF,
        &[
            ("Keywords", Type::Text),
            ("PDFVersion", Type::Text),
            ("Producer", Type::Text),
        ],
    ),
    (
        PDFA_ID,
        &[
            ("part", Type::Integer),
            ("conformance", Type::Text),
            ("amd", Type::Text),
        ],
    ),
    (
        RIGHTS,
        &[
            ("Certificate", Type::Text),
            ("Marked", Type::Boolean),
            ("Owner", Type::Bag),
            ("UsageTerms", Type::Languages),
            ("WebStatement", Type::Text),
        ],
    ),
    (
        MEDIA,
        &[
            ("DerivedFrom", Type::Other),
            ("DocumentID", Type::Text),
            ("History", Type::Seq),
            ("LastURL", Type::Text),
            ("ManageTo", Type::Text),
            ("ManageUI", Type::Text),
            ("ManagedFrom", Type::Other),
            ("Manager", Type::Text),
            ("ManagerVariant", Type::Text),
            ("RenditionClass", Type::Text),
            ("RenditionOf", Type::Other),
            ("RenditionParams", Type::Text),
            ("SaveID", Type::Integer),
            ("VersionID", Type::Text),
            ("Versions", Type::Seq),
        ],
    ),
    (JOB, &[("JobRef", Type::Bag)]),
    (
        PAGED_TEXT,
        &[("MaxPageSize", Type::Other), ("NPages", Type::Integer)],
    ),
    (
        PHOTOSHOP,
        &[
            ("AuthorsPosition", Type::Text),
            ("CaptionWriter", Type::Text),
            ("Category", Type::Text),
            ("City", Type::Text),
            ("Country", Type::Text),
            ("Credit", Type::Text),
            ("DateCreated", Type::Date),
            ("Headline", Type::Text),
            ("Instructions", Type::Text),
            ("Source", Type::Text),
            ("State", Type::Text),
            ("SupplementalCategories", Type::Other),
            ("TransmissionReference", Type::Text),
            ("Urgency", Type::Integer),
        ],
    ),
];

/// What the specification of 2005 and parts 2 and 3 have in addition
const LATER_PROPERTIES: [Schema; 4] = [
    (XMP, &[("Label", Type::Text), ("Rating", Type::Text)]),
    (PDFA_ID, &[("corr", Type::Text)]),
    (MEDIA, &[("InstanceID", Type::Text)]),
    (
        PAGED_TEXT,
        &[
            ("Colorants", Type::Seq),
            ("Fonts", Type::Bag),
            ("PlateNames", Type::Seq),
        ],
    ),
];

impl Type {
    /// The type of a predefined property for a level of PDF/A, `None` if there is no such
    /// property
    pub fn of(namespace: &str, name: &str, level: PdfALevel) -> Option<Self> {
        if OTHER_SCHEMAS.contains(&namespace) || (namespace, name) == (EXTENSION, "schemas") {
            return Some(Self::Other);
        }
        let later = level.of_part(&[][..], &LATER_PROPERTIES[..]);
        let schemas = PROPERTIES.iter().chain(later);
        let mut known = schemas
            .filter(|(uri, _)| *uri == namespace)
            .flat_map(|(_, known)| known.iter());
        known
            .find(|(known, _)| *known == name)
            .map(|(_, kind)| *kind)
    }

    /// Whether the value of a property is of this type
    pub fn fits(self, property: &PropertyView) -> bool {
        let container = match self {
            Self::Other => return true,
            Self::Text | Self::Integer | Self::Boolean | Self::Date => None,
            Self::Languages | Self::Alt => Some("Alt"),
            Self::Bag => Some("Bag"),
            Self::Seq | Self::Dates => Some("Seq"),
        };
        property.container == container
            && property.values.iter().all(|(language, value)| match self {
                Self::Integer => value.trim().parse::<i64>().is_ok(),
                Self::Boolean => matches!(value.trim(), "True" | "False"),
                Self::Date | Self::Dates => PdfDate::parse_xmp(value.trim()).is_some(),
                Self::Languages => language.is_some(),
                _ => true,
            })
    }
}
