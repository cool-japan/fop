//! Turning a document into the bytes of a file

use fop_types::{FopError, Length, Result};
use std::io::Write;

use super::info::{is_language_tag, reproducible, Metadata};
use super::object::{ObjectRef, ObjectWriter, PdfDict, PdfValue, StreamData};
use super::outline::write_outline;
use super::pdfa::PageFacts;
use super::types::{LinkAnnotation, LinkDestination, PdfDocument, Targets};
use super::xmp::{self, Packet};
use crate::pdf::compliance::srgb_icc_profile;
use crate::pdf::font::FontObjects;
use crate::pdf::security::{digest_file_id, random_file_id, EncryptionAlgorithm, EncryptionDict};

/// What the pages need, found out before anything is written
pub(super) struct Prepared {
    pub fonts: Vec<FontObjects>,
    pub pages: Vec<PageFacts>,
    pub packet: Option<Packet>,
    pub metadata: Metadata,
}

/// An object that several pages refer to: resource category, resource name and object
pub(super) type SharedObject = (&'static str, String, ObjectRef);

/// What the end of a file needs besides the document
pub(super) struct Ending<'a> {
    pub catalog: ObjectRef,
    pub page_tree: ObjectRef,
    /// The outline, if there is one
    pub outline: Option<ObjectRef>,
    pub pages: &'a [ObjectRef],
    pub packet: Option<&'a Packet>,
    pub metadata: &'a Metadata,
    pub encryption: Option<EncryptionDict>,
    pub file_id: Option<Vec<u8>>,
    /// The version in the header, and the one that the file needs
    pub versions: [(u32, u32); 2],
}

/// The name under which pages refer to a font of the font manager
pub(super) fn managed_font_name(index: usize) -> String {
    format!("F{}", index + 2)
}

impl PdfDocument {
    /// Checks what can be checked before the pages and reads the metadata.
    pub(super) fn prepare(&self) -> Result<(Option<Packet>, Metadata)> {
        // `set_compliance` refuses it, but the field is public.
        if self.compliance.requires_pdfua() {
            return Err(FopError::Generic(
                "PDF/UA-1 tagged-PDF output is not yet implemented: \
                 ISO 14289-1 requires a complete structure tree with marked-content \
                 operators; a future release will add this feature"
                    .to_string(),
            ));
        }
        let packet = self
            .xmp_metadata
            .as_deref()
            .map(Packet::parse)
            .transpose()?
            .filter(|packet| {
                // `fo:declarations` may have elements of any namespace (XSL-FO 1.1, 6.4.3).
                if !packet.is_xmp() {
                    log::warn!(
                        "PDF: the metadata is left out, because its root element is neither \
                         x:xmpmeta (adobe:ns:meta/) nor rdf:RDF"
                    );
                }
                packet.is_xmp()
            });
        let fields = packet.as_ref().map(Packet::fields).unwrap_or_default();
        let metadata = Metadata::new(&self.info, &fields)?;
        Ok((packet, metadata))
    }

    /// The encryption, and the file identifier unless it can be made at the end of the
    /// file. `content` gives bytes that depend on the content, for reproducible files.
    pub(super) fn encryption_and_id(
        &self,
        content: impl FnOnce() -> Result<Vec<u8>>,
    ) -> Result<(Option<EncryptionDict>, Option<Vec<u8>>)> {
        Ok(match (&self.security, &self.encryption) {
            (Some(security), _) => {
                let file_id = match &self.file_id {
                    Some(file_id) => file_id.clone(),
                    None if reproducible() && security.algorithm == EncryptionAlgorithm::Rc4128 => {
                        // The passwords keep the public identifier from confirming a
                        // guess of the content.
                        digest_file_id(&[
                            security.owner_password.as_bytes(),
                            b"\0",
                            security.user_password.as_bytes(),
                            b"\0",
                            &content()?,
                        ])
                    }
                    None => random_file_id()?,
                };
                (
                    Some(security.compute_encryption_dict(&file_id)?),
                    Some(file_id),
                )
            }
            (None, Some(encryption)) => {
                if self.file_id.is_none() {
                    return Err(FopError::Generic(
                        "the encryption was computed for a file identifier that is not set"
                            .to_string(),
                    ));
                }
                (Some(encryption.clone()), self.file_id.clone())
            }
            (None, None) => (None, self.file_id.clone()),
        })
    }

    /// The version of [`Self::version`]
    pub(super) fn asked_version(&self) -> Result<(u32, u32)> {
        self.version
            .split_once('.')
            .and_then(|(major, minor)| Some((major.parse().ok()?, minor.parse().ok()?)))
            .filter(|version| matches!(version, (1, 0..=7) | (2, 0)))
            .ok_or_else(|| {
                FopError::Generic(format!("\"{}\" is not a version of PDF", self.version))
            })
    }

    /// Writes everything after the pages and what they refer to.
    pub(super) fn write_ending<W: Write>(
        &self,
        mut writer: ObjectWriter<W>,
        ending: Ending<'_>,
    ) -> Result<W> {
        writer.write_dict(
            ending.page_tree,
            PdfDict::of_type("Pages")
                .with("Kids", references(ending.pages))
                .with("Count", ending.pages.len() as i64),
        )?;

        let mut root = PdfDict::of_type("Catalog").with("Pages", ending.page_tree);
        let [in_header, needed] = ending.versions;
        if needed > in_header {
            // 7.5.2: the later one of header and catalog counts.
            let version = format!("{}.{}", needed.0, needed.1);
            root.insert("Version", PdfValue::name(version));
        }
        if let Some((outline, target)) = self.outline.as_ref().zip(ending.outline) {
            let targets = Targets {
                pages: ending.pages,
                destinations: &self.destinations,
            };
            write_outline(&mut writer, outline, target, &targets)?;
            root.insert("Outlines", target);
            root.insert("PageMode", PdfValue::name("UseOutlines"));
        }
        let metadata = writer.allocate();
        let packet = xmp::build(ending.packet, ending.metadata, self.compliance)?;
        writer.write_stream(
            metadata,
            PdfDict::of_type("Metadata").with("Subtype", PdfValue::name("XML")),
            packet.as_bytes(),
            StreamData::Verbatim,
        )?;
        root.insert("Metadata", metadata);
        if self.compliance.requires_pdfa() {
            let intent = write_output_intent(&mut writer)?;
            root.insert("OutputIntents", vec![intent.into()]);
        }
        if let Some(lang) = &self.info.lang {
            if is_language_tag(lang) {
                root.insert("Lang", PdfValue::text(lang));
            } else {
                log::warn!("PDF: \"{lang}\" is not a language tag; /Lang is left out");
            }
        }
        let algorithm = ending.encryption.as_ref().map(|e| e.algorithm);
        if needed.0 == 1 && algorithm.is_some_and(|algorithm| algorithm.needs_extension()) {
            let extension = PdfDict::new()
                .with("BaseVersion", PdfValue::name("1.7"))
                .with("ExtensionLevel", 8);
            root.insert("Extensions", PdfDict::new().with("ADBE", extension));
        }
        writer.write_dict(ending.catalog, root)?;

        let info = writer.allocate();
        writer.write_dict(info, ending.metadata.to_dict())?;
        let mut trailer = PdfDict::new()
            .with("Root", ending.catalog)
            .with("Info", info);
        if let Some(encryption) = &ending.encryption {
            let encrypt = writer.allocate();
            writer.write_encryption_dict(encrypt, encryption.to_dict())?;
            trailer.insert("Encrypt", encrypt);
        }
        let file_id = PdfValue::Bytes(ending.file_id.unwrap_or_else(|| writer.file_id()));
        trailer.insert("ID", vec![file_id.clone(), file_id]);
        writer.finish(trailer)
    }
}

/// The resources with the names in use, so that a page can be taken out of the file without
/// all the fonts and images of the document
pub(super) fn resources<'o>(
    shared: impl IntoIterator<Item = &'o SharedObject, IntoIter: Clone>,
    uses: impl Fn(&str) -> bool,
) -> PdfDict {
    let shared = shared.into_iter();
    let mut resources = PdfDict::new();
    for category in ["Font", "XObject", "Shading", "Pattern", "ExtGState"] {
        let mut entries = PdfDict::new();
        for (_, name, object) in shared.clone().filter(|shared| shared.0 == category) {
            if uses(name) {
                entries.insert(name, *object);
            }
        }
        if !entries.is_empty() {
            resources.insert(category, entries);
        }
    }
    resources
}

pub(super) fn page_dict(
    parent: ObjectRef,
    (width, height): (Length, Length),
    resources: PdfDict,
    contents: PdfValue,
    annotations: &[ObjectRef],
) -> PdfDict {
    let media_box = PdfValue::numbers(&[0.0, 0.0, width.to_pt(), height.to_pt()]);
    let mut dict = PdfDict::of_type("Page")
        .with("Parent", parent)
        .with("MediaBox", media_box)
        .with("Resources", resources)
        .with("Contents", contents);
    if !annotations.is_empty() {
        dict.insert("Annots", references(annotations));
    }
    dict
}

pub(super) fn graphics_state(opacity: f64) -> PdfDict {
    PdfDict::of_type("ExtGState")
        .with("ca", opacity)
        .with("CA", opacity)
}

pub(super) fn references(objects: &[ObjectRef]) -> Vec<PdfValue> {
    objects.iter().copied().map(PdfValue::from).collect()
}

/// The font that is `/F1` of every page that uses it
pub(super) fn helvetica() -> PdfDict {
    PdfDict::of_type("Font")
        .with("Subtype", PdfValue::name("Type1"))
        .with("BaseFont", PdfValue::name("Helvetica"))
        .with("Encoding", PdfValue::name("WinAnsiEncoding"))
}

fn write_output_intent(writer: &mut ObjectWriter<impl Write>) -> Result<ObjectRef> {
    let intent = writer.allocate();
    let profile = writer.allocate();
    writer.write_dict(
        intent,
        PdfDict::of_type("OutputIntent")
            .with("S", PdfValue::name("GTS_PDFA1"))
            .with(
                "OutputConditionIdentifier",
                PdfValue::text("sRGB IEC61966-2.1"),
            )
            .with("Info", PdfValue::text("sRGB IEC61966-2.1"))
            .with("RegistryName", PdfValue::text("http://www.color.org"))
            .with("DestOutputProfile", profile),
    )?;
    writer.write_stream(
        profile,
        PdfDict::new().with("N", 3),
        srgb_icc_profile(),
        StreamData::Compressible,
    )?;
    Ok(intent)
}

pub(super) fn link_annotation(
    link: &LinkAnnotation,
    page: ObjectRef,
    targets: &Targets,
) -> PdfDict {
    let dict = PdfDict::of_type("Annot")
        .with("Subtype", PdfValue::name("Link"))
        .with("Rect", PdfValue::numbers(&link.rect))
        .with("P", page)
        // Printed when the page is, which PDF/A requires (ISO 19005-1, 6.5.3)
        .with("F", 4)
        .with("Border", vec![0.into(), 0.into(), 0.into()]);
    match &link.destination {
        LinkDestination::External(uri) => dict.with(
            "A",
            PdfDict::new()
                .with("S", PdfValue::name("URI"))
                .with("URI", PdfValue::Bytes(ascii_uri(uri))),
        ),
        LinkDestination::Internal(id) => dict.with("Dest", targets.destination(id, "a link")),
    }
}

/// A URI in ASCII, as `/URI` requires (12.6.4.7); everything else is percent-encoded
pub(super) fn ascii_uri(uri: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(uri.len());
    for byte in uri.trim().bytes() {
        if matches!(byte, 0x21..=0x7E) {
            out.push(byte);
        } else {
            out.extend_from_slice(format!("%{byte:02X}").as_bytes());
        }
    }
    out
}
