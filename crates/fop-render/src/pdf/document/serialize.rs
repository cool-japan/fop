//! Turning a document into the bytes of a file

use fop_types::{FopError, Length, Result};
use std::collections::HashMap;
use std::io::Write;

use super::gradient;
use super::info::{is_language_tag, reproducible, Metadata};
use super::object::{ObjectRef, ObjectWriter, PdfDict, PdfValue, StreamData};
use super::outline::write_outline;
use super::parse::ContentUse;
use super::pdfa::{self, PageFacts};
use super::types::{LinkAnnotation, LinkDestination, PdfDocument, PdfExtGState, Targets};
use super::xmp::{self, Packet};
use crate::pdf::compliance::srgb_icc_profile;
use crate::pdf::font::FontObjects;
use crate::pdf::image::ImageXObject;
use crate::pdf::security::{digest_file_id, random_file_id, EncryptionAlgorithm, EncryptionDict};
use crate::pdf::simple::BuiltinFont;

/// What the pages need, found out before anything is written
pub(super) struct Prepared {
    pub fonts: Vec<FontObjects>,
    pub pages: Vec<PageFacts>,
    pub packet: Option<Packet>,
    pub metadata: Metadata,
}

impl Prepared {
    /// Whether a page uses a resource, or may use it because it could not be read
    fn uses(&self, name: &str) -> bool {
        let names = |content: &ContentUse| content.names.contains(name);
        (self.pages.iter()).any(|page| page.content.as_ref().is_none_or(names))
    }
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
    /// Generate the bytes of the PDF file.
    ///
    /// Without a creation date in [`PdfInfo`](super::PdfInfo) the output depends on the
    /// clock; set the environment variable `SOURCE_DATE_EPOCH` for output that can be
    /// reproduced. Output encrypted with AES is never the same twice, because
    /// initialisation vectors have to be random.
    ///
    /// # Errors
    ///
    /// When the document cannot be written as it was asked for: PDF/A-1b with content
    /// that does not conform (all obstacles are listed), PDF/UA-1, an XMP packet that is
    /// not well-formed, a malformed date, or no random numbers for encryption.
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let (packet, metadata) = self.prepare()?;
        let prepared = Prepared {
            fonts: self.font_manager.font_objects()?,
            pages: self.pages.iter().map(PageFacts::of).collect(),
            metadata,
            packet,
        };
        if self.compliance.requires_pdfa() {
            pdfa::check(self, &prepared, false)?;
        }

        let content = || self.write(&prepared, None, None);
        let (encryption, file_id) = self.encryption_and_id(content)?;
        self.write(&prepared, encryption, file_id)
    }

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

    /// The images that pages use, with their names
    fn used_images<'a>(
        &'a self,
        prepared: &'a Prepared,
    ) -> impl Iterator<Item = (String, &'a ImageXObject)> {
        let images = self.image_xobjects.iter().enumerate();
        images
            .map(|(index, image)| (format!("Im{index}"), image))
            .filter(|(name, _)| prepared.uses(name))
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

    /// The version of the file: the one asked for, unless encryption or an image needs
    /// a later one
    fn effective_version(
        &self,
        prepared: &Prepared,
        encryption: Option<&EncryptionDict>,
    ) -> Result<(u32, u32)> {
        let asked = self.asked_version()?;
        let of_encryption = encryption.map(|encryption| encryption.algorithm.required_version());
        let of_images = self
            .used_images(prepared)
            .map(|(_, image)| image.required_version());
        // PDF/A-1 is PDF 1.4, and `pdfa` has refused what that does not have.
        let of_images = of_images.filter(|_| !self.compliance.requires_pdfa()).max();
        Ok(asked
            .max(of_encryption.unwrap_or_default())
            .max(of_images.unwrap_or_default()))
    }

    fn write(
        &self,
        prepared: &Prepared,
        encryption: Option<EncryptionDict>,
        file_id: Option<Vec<u8>>,
    ) -> Result<Vec<u8>> {
        let version = self.effective_version(prepared, encryption.as_ref())?;
        let mut writer = ObjectWriter::new(
            Vec::new(),
            &format!("{}.{}", version.0, version.1),
            self.compress,
            encryption.clone(),
        )?;

        let catalog = writer.allocate();
        let page_tree = writer.allocate();
        // Helvetica is there even when no page uses it, but not in PDF/A, which has no
        // place for a font that is not embedded.
        let has_helvetica = !self.compliance.requires_pdfa() || prepared.uses("F1");
        let helvetica = has_helvetica.then(|| writer.allocate());
        let outline = self.outline.as_ref().map(|_| writer.allocate());
        let pages = {
            let mut shared = Vec::new();
            if let Some(helvetica) = helvetica {
                writer.write_dict(helvetica, standard_font(BuiltinFont::Helvetica))?;
                shared.push(("Font", "F1".to_string(), helvetica));
            }
            self.write_shared(&mut writer, prepared, &mut shared)?;
            self.write_pages(&mut writer, prepared, page_tree, &shared)?
        };
        let ending = Ending {
            catalog,
            page_tree,
            outline,
            pages: &pages,
            packet: prepared.packet.as_ref(),
            metadata: &prepared.metadata,
            encryption,
            file_id,
            versions: [version; 2],
        };
        self.write_ending(writer, ending)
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

    /// Write the fonts, images, gradients and graphics states that pages use
    fn write_shared(
        &self,
        writer: &mut ObjectWriter<impl Write>,
        prepared: &Prepared,
        shared: &mut Vec<SharedObject>,
    ) -> Result<()> {
        for &font in &self.standard_fonts {
            let name = font.resource_name().to_string();
            if !prepared.uses(&name) {
                continue;
            }
            let target = writer.allocate();
            writer.write_dict(target, standard_font(font))?;
            shared.push(("Font", name, target));
        }
        for (index, font) in prepared.fonts.iter().enumerate() {
            if !prepared.uses(&managed_font_name(index)) {
                continue;
            }
            let cid_set = if self.compliance.requires_pdfa() {
                pdfa::cid_set(font)
            } else {
                None
            };
            let target = font.write(writer, None, cid_set.as_deref())?;
            shared.push(("Font", managed_font_name(index), target));
        }
        let mut profiles = HashMap::new();
        for (name, image) in self.used_images(prepared) {
            let target = image.write(writer, &mut profiles, self.compliance.requires_pdfa())?;
            shared.push(("XObject", name, target));
        }
        for (index, item) in self.gradients.iter().enumerate() {
            if !prepared.uses(&format!("Sh{index}")) {
                continue;
            }
            let function = writer.allocate();
            writer.write_dict(function, gradient::function(&item.gradient)?)?;
            let target = writer.allocate();
            writer.write_dict(target, gradient::shading(&item.gradient, function))?;
            shared.push(("Shading", format!("Sh{index}"), target));
        }
        for (index, state) in self.ext_g_states.iter().enumerate() {
            if !prepared.uses(&format!("GS{index}")) {
                continue;
            }
            let target = writer.allocate();
            writer.write_dict(target, graphics_state(state))?;
            shared.push(("ExtGState", format!("GS{index}"), target));
        }
        Ok(())
    }

    fn write_pages(
        &self,
        writer: &mut ObjectWriter<impl Write>,
        prepared: &Prepared,
        parent: ObjectRef,
        shared: &[SharedObject],
    ) -> Result<Vec<ObjectRef>> {
        // Links lead to any page, also to later ones.
        let pages = writer.allocate_many(self.pages.len());
        let targets = Targets {
            pages: &pages,
            destinations: &self.destinations,
        };
        for ((page, facts), &target) in self.pages.iter().zip(&prepared.pages).zip(&pages) {
            let content = writer.allocate();
            let annotations = writer.allocate_many(page.link_annotations.len());

            let uses = |name: &str| {
                let content = facts.content.as_ref();
                content.is_none_or(|content| content.names.contains(name))
            };
            let resources = resources(shared, uses);
            let size = (page.width, page.height);
            let dict = page_dict(parent, size, resources, content.into(), &annotations);
            writer.write_dict(target, dict)?;
            writer.write_stream(
                content,
                PdfDict::new(),
                &page.content,
                StreamData::Compressible,
            )?;
            for (annotation, link) in annotations.iter().zip(&page.link_annotations) {
                writer.write_dict(*annotation, link_annotation(link, target, &targets))?;
            }
        }
        Ok(pages)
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

pub(super) fn graphics_state(state: &PdfExtGState) -> PdfDict {
    PdfDict::of_type("ExtGState")
        .with("ca", state.fill_opacity)
        .with("CA", state.stroke_opacity)
}

pub(super) fn references(objects: &[ObjectRef]) -> Vec<PdfValue> {
    objects.iter().copied().map(PdfValue::from).collect()
}

pub(super) fn standard_font(font: BuiltinFont) -> PdfDict {
    let mut dict = PdfDict::of_type("Font")
        .with("Subtype", PdfValue::name("Type1"))
        .with("BaseFont", PdfValue::name(font.base_font_name()));
    if font.uses_win_ansi() {
        dict.insert("Encoding", PdfValue::name("WinAnsiEncoding"));
    }
    dict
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
