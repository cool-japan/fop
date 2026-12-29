//! Rules about metadata (part 1, 6.7; parts 2 and 3, 6.6)

use super::{Checker, Rule};
use crate::pdf::document::info::PdfDate;
use crate::pdf::document::object::{decode_text_string, PdfDict, PdfValue};
use crate::pdf::document::xmp::{Packet, PropertyView};

const DC: &str = "http://purl.org/dc/elements/1.1/";
const XMP: &str = "http://ns.adobe.com/xap/1.0/";
const PDF: &str = "http://ns.adobe.com/pdf/1.3/";
const PDFA_ID: &str = "http://www.aiim.org/pdfa/ns/id/";
const EXTENSION: &str = "http://www.aiim.org/pdfa/ns/extension/";

/// The type of a property
#[derive(Clone, Copy, PartialEq, Eq)]
enum Type {
    Text,
    Integer,
    Date,
    /// An `rdf:Alt` whose texts have languages
    Languages,
    Bag,
    Seq,
    Alt,
    /// `rdf:Seq` of dates
    Dates,
}

/// The schemas for Dublin Core, basic XMP, PDF and PDF/A, with the types of the XMP
/// specification
const PROPERTIES: [(&str, &[(&str, Type)]); 4] = [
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
];

/// What the XMP specification of 2005 and part 2 have in addition
const LATER_PROPERTIES: [(&str, &str, Type); 3] = [
    (XMP, "Label", Type::Text),
    (XMP, "Rating", Type::Text),
    (PDFA_ID, "corr", Type::Text),
];

/// More schemas of the specification, whose properties are not looked at
const OTHER_SCHEMAS: [&str; 7] = [
    "http://ns.adobe.com/xap/1.0/rights/",
    "http://ns.adobe.com/xap/1.0/mm/",
    "http://ns.adobe.com/xap/1.0/bj/",
    "http://ns.adobe.com/xap/1.0/t/pg/",
    "http://ns.adobe.com/photoshop/1.0/",
    "http://ns.adobe.com/tiff/1.0/",
    "http://ns.adobe.com/exif/1.0/",
];

/// The entries of the document information and the properties for them (part 1, table 1)
const PAIRS: [(&str, &str, &str); 8] = [
    ("Title", DC, "title"),
    ("Author", DC, "creator"),
    ("Subject", DC, "description"),
    ("Keywords", PDF, "Keywords"),
    ("Creator", XMP, "CreatorTool"),
    ("Producer", PDF, "Producer"),
    ("CreationDate", XMP, "CreateDate"),
    ("ModDate", XMP, "ModifyDate"),
];

impl Type {
    fn fits(self, property: &PropertyView) -> bool {
        let container = match self {
            Self::Text | Self::Integer | Self::Date => None,
            Self::Languages | Self::Alt => Some("Alt"),
            Self::Bag => Some("Bag"),
            Self::Seq | Self::Dates => Some("Seq"),
        };
        property.container == container
            && property.values.iter().all(|(language, value)| match self {
                Self::Integer => value.trim().parse::<u32>().is_ok(),
                Self::Date | Self::Dates => PdfDate::parse_xmp(value.trim()).is_some(),
                Self::Languages => language.is_some(),
                _ => true,
            })
    }
}

impl<'a> Checker<'a> {
    pub(super) fn check_metadata(&mut self, catalog: &'a PdfDict) {
        let file = self.file;
        let stream = catalog.get("Metadata").and_then(|m| file.stream(m));
        let Some(stream) = stream else {
            self.found
                .add(Rule::Metadata, "the catalog has no metadata stream");
            return;
        };
        if self.level.part() == 1 && stream.dict.get("Filter").is_some() {
            self.found
                .add(Rule::Metadata, "the metadata stream has a filter");
        }
        let text = file.decode(stream).ok().flatten();
        let text = text.and_then(|text| String::from_utf8(text).ok());
        let packet = text.as_deref().and_then(|text| Packet::parse(text).ok());
        let (Some(text), Some(packet)) = (text, packet.filter(Packet::is_xmp)) else {
            self.found
                .add(Rule::Metadata, "the metadata stream has no XMP packet");
            return;
        };
        let header = text.split_once("<?xpacket").and_then(|(_, rest)| {
            let (header, _) = rest.split_once("?>")?;
            Some(header.to_string())
        });
        let header = header.unwrap_or_default();
        if ["bytes=", "encoding="]
            .iter()
            .any(|key| header.contains(key))
        {
            self.found.add(
                Rule::PacketHeader,
                "the header of the XMP packet has bytes or encoding",
            );
        }
        let properties = packet.properties();
        self.check_identification(&properties);
        self.check_properties(&packet, &properties);
        if self.level.part() == 1 {
            self.check_information(&properties);
        }
    }

    fn check_identification(&mut self, properties: &[PropertyView]) {
        let value = |name| {
            let property = find(properties, PDFA_ID, name)?;
            property
                .values
                .first()
                .map(|(_, value)| value.trim().to_string())
        };
        let (part, conformance) = (value("part"), value("conformance"));
        let wanted = (self.level.part().to_string(), self.level.conformance());
        if part.as_ref() != Some(&wanted.0) || conformance.as_deref() != Some(wanted.1) {
            let shown = |value: Option<String>| value.unwrap_or_else(|| "nothing".to_string());
            let message = format!(
                "the XMP packet has pdfaid:part {} and pdfaid:conformance {} instead of {} and {}",
                shown(part),
                shown(conformance),
                wanted.0,
                wanted.1
            );
            self.found.add(Rule::Identification, message);
        }
    }

    fn check_properties(&mut self, packet: &Packet, properties: &[PropertyView]) {
        for property in properties {
            let (namespace, name) = (property.namespace.as_str(), property.name.as_str());
            let known = (PROPERTIES.iter())
                .filter(|(uri, _)| *uri == namespace)
                .flat_map(|(_, known)| known.iter())
                .find(|(known, _)| *known == name)
                .map(|(_, kind)| *kind);
            let later = || {
                let later = LATER_PROPERTIES.iter().filter(|_| self.level.part() > 1);
                let mut later = later.filter(|(uri, known, _)| (*uri, *known) == (namespace, name));
                later.next().map(|(.., kind)| *kind)
            };
            match known.or_else(later) {
                Some(kind) if kind.fits(property) => {}
                Some(_) => {
                    let message = format!("the XMP property {name} has a value of another type");
                    self.found.add(Rule::PropertyType, message);
                }
                None => {
                    let is_described = OTHER_SCHEMAS.contains(&namespace)
                        || (namespace, name) == (EXTENSION, "schemas")
                        || packet.describes(namespace, name);
                    if !is_described {
                        let message =
                            format!("no schema describes the XMP property {name} of {namespace}");
                        self.found.add(Rule::ExtensionSchema, message);
                    }
                }
            }
        }
    }

    /// The document information says the same as the packet.
    fn check_information(&mut self, properties: &[PropertyView]) {
        let file = self.file;
        let Some(info) = file.dict(&file.trailer, "Info") else {
            return;
        };
        for (key, namespace, name) in PAIRS {
            let Some(entry) = file.get(info, key).and_then(PdfValue::as_bytes) else {
                continue;
            };
            let entry = decode_text_string(entry);
            let property = find(properties, namespace, name);
            let values = property.map_or(&[][..], |property| property.values.as_slice());
            let is_same = match values {
                [(_, value)] if key.ends_with("Date") => {
                    let dates = (PdfDate::parse_pdf(&entry), PdfDate::parse_xmp(value.trim()));
                    dates.0.is_some() && dates.0 == dates.1
                }
                // Several creators are not the same as one author.
                [(_, value)] => *value == entry,
                _ if name == "creator" => false,
                _ => (values.iter()).any(|(language, value)| {
                    language.as_deref() == Some("x-default") && *value == entry
                }),
            };
            if !is_same {
                let message = format!("/{key} and the XMP property {name} are not the same");
                self.found.add(Rule::InfoAgreement, message);
            }
        }
    }
}

fn find<'p>(
    properties: &'p [PropertyView],
    namespace: &str,
    name: &str,
) -> Option<&'p PropertyView> {
    let mut found = properties.iter();
    found.find(|property| property.namespace == namespace && property.name == name)
}
