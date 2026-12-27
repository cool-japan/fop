//! Turning a document into the bytes of a file

use fop_types::{FopError, Result};

use super::gradient;
use super::info::{is_language_tag, reproducible, Metadata};
use super::object::{escape_name, ObjectRef, ObjectWriter, PdfDict, PdfValue, StreamData};
use super::outline::{count_outline_objects, write_outline_objects};
use super::parse::{parse_value, ContentUse, SyntaxReader};
use super::pdfa;
use super::types::{LinkAnnotation, LinkDestination, PdfDocument, PdfOutline};
use super::xmp::{self, Packet};
use crate::pdf::cidfont::generate_cidtogidmap_stream;
use crate::pdf::compliance::srgb_icc_profile;
use crate::pdf::font::{
    generate_cidfont_dict, generate_font_descriptor, generate_font_dictionary,
    generate_to_unicode_cmap, PdfFont,
};
use crate::pdf::security::{digest_file_id, random_file_id, EncryptionAlgorithm, EncryptionDict};
use crate::pdf::simple::BuiltinFont;

/// What the pages need, found out before anything is written
pub(super) struct Prepared {
    pub fonts: Vec<PdfFont>,
    /// For each page; `None` when its content could not be read
    pub content: Vec<Option<ContentUse>>,
    pub packet: Option<Packet>,
    pub metadata: Metadata,
}

impl Prepared {
    /// Whether a page uses a resource, or may use it because it could not be read
    fn uses(&self, name: &str) -> bool {
        let names = |content: &ContentUse| content.names.contains(name);
        (self.content.iter()).any(|content| content.as_ref().is_none_or(names))
    }
}

/// Objects that several pages refer to
struct SharedObjects {
    /// Resource category, resource name and object
    resources: Vec<(&'static str, String, ObjectRef)>,
}

/// The name under which pages refer to an embedded font
pub(super) fn embedded_font_name(index: usize) -> String {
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
        let prepared = Prepared {
            // The object numbers in the result are not used.
            fonts: (self.font_manager.generate_font_objects(1)?.into_iter())
                .map(|(.., font)| font)
                .collect(),
            content: (self.pages.iter())
                .map(|page| ContentUse::of(&page.content))
                .collect(),
            metadata: Metadata::new(&self.info, &fields)?,
            packet,
        };
        if self.compliance.requires_pdfa() {
            pdfa::check(self, &prepared)?;
        }

        let (encryption, file_id) = match (&self.security, &self.encryption) {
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
                            &self.write(&prepared, None, None)?,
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
        };
        self.write(&prepared, encryption, file_id)
    }

    /// The version of the file: the one asked for, unless encryption needs a later one
    fn effective_version(&self, encryption: Option<&EncryptionDict>) -> Result<(u32, u32)> {
        let asked = self
            .version
            .split_once('.')
            .and_then(|(major, minor)| Some((major.parse().ok()?, minor.parse().ok()?)))
            .filter(|version| matches!(version, (1, 0..=7) | (2, 0)))
            .ok_or_else(|| {
                FopError::Generic(format!("\"{}\" is not a version of PDF", self.version))
            })?;
        Ok(encryption.map_or(asked, |encryption| {
            asked.max(encryption.algorithm.required_version())
        }))
    }

    fn write(
        &self,
        prepared: &Prepared,
        encryption: Option<EncryptionDict>,
        file_id: Option<Vec<u8>>,
    ) -> Result<Vec<u8>> {
        let version = self.effective_version(encryption.as_ref())?;
        let encrypt_dict = encryption.as_ref().map(EncryptionDict::to_dict);
        let needs_extension =
            version.0 == 1 && (encryption.as_ref()).is_some_and(|e| e.algorithm.needs_extension());
        let mut writer = ObjectWriter::new(
            &format!("{}.{}", version.0, version.1),
            self.compress,
            encryption,
        );

        let catalog = writer.allocate();
        let page_tree = writer.allocate();
        // Helvetica is there even when no page uses it, but not in PDF/A, which has no
        // place for a font that is not embedded.
        let has_helvetica = !self.compliance.requires_pdfa() || prepared.uses("F1");
        let helvetica = has_helvetica.then(|| writer.allocate());
        let outline_objects =
            writer.allocate_many(self.outline.as_ref().map_or(0, count_outline_objects));
        let page_refs = {
            let mut shared = SharedObjects {
                resources: Vec::new(),
            };
            if let Some(helvetica) = helvetica {
                writer.write_dict(helvetica, standard_font(BuiltinFont::Helvetica))?;
                (shared.resources).push(("Font", "F1".to_string(), helvetica));
            }
            self.write_shared(&mut writer, prepared, &mut shared)?;
            self.write_pages(&mut writer, prepared, page_tree, &shared)?
        };
        writer.write_dict(
            page_tree,
            PdfDict::of_type("Pages")
                .with("Kids", references(&page_refs))
                .with("Count", page_refs.len() as i64),
        )?;

        let mut root = PdfDict::of_type("Catalog").with("Pages", page_tree);
        if let Some(outline) = &self.outline {
            let outline = write_outline(&mut writer, outline, &outline_objects, &page_refs)?;
            root.insert("Outlines", outline);
        }
        let metadata = writer.allocate();
        let packet = xmp::build(
            prepared.packet.as_ref(),
            &prepared.metadata,
            self.compliance,
        )?;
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
        if needs_extension {
            let extension = PdfDict::new()
                .with("BaseVersion", PdfValue::name("1.7"))
                .with("ExtensionLevel", 8);
            root.insert("Extensions", PdfDict::new().with("ADBE", extension));
        }
        writer.write_dict(catalog, root)?;

        let info = writer.allocate();
        writer.write_dict(info, prepared.metadata.to_dict())?;
        let mut trailer = PdfDict::new().with("Root", catalog).with("Info", info);
        if let Some(dict) = encrypt_dict {
            let encrypt = writer.allocate();
            writer.write_encryption_dict(encrypt, dict)?;
            trailer.insert("Encrypt", encrypt);
        }
        let file_id =
            PdfValue::Bytes(file_id.unwrap_or_else(|| digest_file_id(&[writer.written()])));
        trailer.insert("ID", vec![file_id.clone(), file_id]);
        writer.finish(trailer)
    }

    /// Write the fonts, images, gradients and graphics states that pages use
    fn write_shared(
        &self,
        writer: &mut ObjectWriter,
        prepared: &Prepared,
        shared: &mut SharedObjects,
    ) -> Result<()> {
        for &font in &self.standard_fonts {
            let name = font.resource_name().to_string();
            if !prepared.uses(&name) {
                continue;
            }
            let target = writer.allocate();
            writer.write_dict(target, standard_font(font))?;
            shared.resources.push(("Font", name, target));
        }
        for (index, font) in prepared.fonts.iter().enumerate() {
            if !prepared.uses(&embedded_font_name(index)) {
                continue;
            }
            let target = write_embedded_font(writer, font, self.compliance.requires_pdfa())?;
            shared
                .resources
                .push(("Font", embedded_font_name(index), target));
        }
        for (index, image) in self.image_xobjects.iter().enumerate() {
            if !prepared.uses(&format!("Im{index}")) {
                continue;
            }
            let target = writer.allocate();
            let dict = PdfDict::of_type("XObject")
                .with("Subtype", PdfValue::name("Image"))
                .with("Width", i64::from(image.width))
                .with("Height", i64::from(image.height))
                .with("ColorSpace", PdfValue::name(&image.color_space))
                .with("BitsPerComponent", i64::from(image.bits_per_component))
                .with("Filter", PdfValue::name(&image.filter));
            writer.write_stream(target, dict, image.stream_data(), StreamData::Verbatim)?;
            shared
                .resources
                .push(("XObject", format!("Im{index}"), target));
        }
        for (index, item) in self.gradients.iter().enumerate() {
            if !prepared.uses(&format!("Sh{index}")) {
                continue;
            }
            let function = writer.allocate();
            writer.write_dict(function, gradient::function(&item.gradient)?)?;
            let target = writer.allocate();
            writer.write_dict(target, gradient::shading(&item.gradient, function))?;
            shared
                .resources
                .push(("Shading", format!("Sh{index}"), target));
        }
        for (index, state) in self.ext_g_states.iter().enumerate() {
            if !prepared.uses(&format!("GS{index}")) {
                continue;
            }
            let target = writer.allocate();
            writer.write_dict(
                target,
                PdfDict::of_type("ExtGState")
                    .with("ca", state.fill_opacity)
                    .with("CA", state.stroke_opacity),
            )?;
            shared
                .resources
                .push(("ExtGState", format!("GS{index}"), target));
        }
        Ok(())
    }

    fn write_pages(
        &self,
        writer: &mut ObjectWriter,
        prepared: &Prepared,
        parent: ObjectRef,
        shared: &SharedObjects,
    ) -> Result<Vec<ObjectRef>> {
        let mut pages = Vec::with_capacity(self.pages.len());
        for (page, content_use) in self.pages.iter().zip(&prepared.content) {
            let target = writer.allocate();
            let content = writer.allocate();
            let annotations = writer.allocate_many(page.link_annotations.len());

            let mut resources = PdfDict::new();
            for category in ["Font", "XObject", "Shading", "ExtGState"] {
                let mut entries = PdfDict::new();
                for (_, name, object) in shared.resources.iter().filter(|r| r.0 == category) {
                    // Only what the page uses, so that a page can be taken out of the
                    // file without all the fonts and images of the document.
                    let used = content_use.as_ref().is_none_or(|c| c.names.contains(name));
                    if used {
                        entries.insert(name, *object);
                    }
                }
                if !entries.is_empty() {
                    resources.insert(category, entries);
                }
            }
            let mut dict = PdfDict::of_type("Page")
                .with("Parent", parent)
                .with(
                    "MediaBox",
                    PdfValue::numbers(&[0.0, 0.0, page.width.to_pt(), page.height.to_pt()]),
                )
                .with("Resources", resources)
                .with("Contents", content);
            if !annotations.is_empty() {
                dict.insert("Annots", references(&annotations));
            }
            writer.write_dict(target, dict)?;
            writer.write_stream(
                content,
                PdfDict::new(),
                &page.content,
                StreamData::Compressible,
            )?;
            for (annotation, link) in annotations.iter().zip(&page.link_annotations) {
                writer.write_dict(*annotation, link_annotation(link, target))?;
            }
            pages.push(target);
        }
        Ok(pages)
    }
}

fn references(objects: &[ObjectRef]) -> Vec<PdfValue> {
    objects.iter().copied().map(PdfValue::from).collect()
}

fn standard_font(font: BuiltinFont) -> PdfDict {
    let mut dict = PdfDict::of_type("Font")
        .with("Subtype", PdfValue::name("Type1"))
        .with("BaseFont", PdfValue::name(font.base_font_name()));
    if font.uses_win_ansi() {
        dict.insert("Encoding", PdfValue::name("WinAnsiEncoding"));
    }
    dict
}

/// Read a dictionary that the font module gives as text
pub(super) fn font_dict(text: &str) -> Result<PdfDict> {
    match parse_value(text.as_bytes()) {
        Ok(PdfValue::Dictionary(dict)) => Ok(dict),
        Ok(_) => Err(FopError::Generic(
            "a font object is not a dictionary".to_string(),
        )),
        Err(error) => Err(FopError::Generic(format!("a font dictionary: {error}"))),
    }
}

/// Write the objects of a composite font and return its Type 0 dictionary
fn write_embedded_font(
    writer: &mut ObjectWriter,
    font: &PdfFont,
    with_cid_set: bool,
) -> Result<ObjectRef> {
    let descriptor = writer.allocate();
    let file = writer.allocate();
    let descendant = writer.allocate();
    let composite = writer.allocate();
    let to_unicode = writer.allocate();
    let glyph_map = writer.allocate();
    let id = |object: ObjectRef| object.number() as usize;

    // The generators put the name into the dictionaries as it is.
    let escaped = escape_name(&font.font_name);
    let renamed;
    let font = if escaped == font.font_name {
        font
    } else {
        renamed = PdfFont {
            font_name: escaped,
            ..font.clone()
        };
        &renamed
    };

    let mut descriptor_dict = font_dict(&generate_font_descriptor(font, id(file)))?;
    if with_cid_set {
        let cid_set = writer.allocate();
        writer.write_stream(
            cid_set,
            PdfDict::new(),
            &pdfa::cid_set(font),
            StreamData::Compressible,
        )?;
        descriptor_dict.insert("CIDSet", cid_set);
    }
    writer.write_dict(descriptor, descriptor_dict)?;
    writer.write_stream(
        file,
        PdfDict::new().with("Length1", font.font_data.len() as i64),
        &font.font_data,
        StreamData::Compressible,
    )?;
    let dict = font_dict(&generate_cidfont_dict(font, id(descriptor), id(glyph_map)))?;
    writer.write_dict(descendant, dict)?;
    let dict = font_dict(&generate_font_dictionary(
        font,
        id(descendant),
        Some(id(to_unicode)),
    ))?;
    writer.write_dict(composite, dict)?;
    writer.write_stream(
        to_unicode,
        PdfDict::new(),
        generate_to_unicode_cmap(font).as_bytes(),
        StreamData::Compressible,
    )?;
    writer.write_stream(
        glyph_map,
        PdfDict::new(),
        &generate_cidtogidmap_stream(&font.char_to_glyph, &font.char_to_orig_glyph),
        StreamData::Compressible,
    )?;
    Ok(composite)
}

/// Write the outline and return its root.
///
/// The outline module numbers consecutive `objects` and writes them as text. The text is
/// read back, so that the titles are encoded and encrypted like all other strings.
fn write_outline(
    writer: &mut ObjectWriter,
    outline: &PdfOutline,
    objects: &[ObjectRef],
    pages: &[ObjectRef],
) -> Result<ObjectRef> {
    let malformed = |what: String| FopError::Generic(format!("the outline: {what}"));
    let root = objects
        .first()
        .copied()
        .ok_or_else(|| malformed("there is no root".to_string()))?;
    let page_ids: Vec<usize> = pages.iter().map(|page| page.number() as usize).collect();
    let mut text = Vec::new();
    let mut offsets = Vec::new();
    write_outline_objects(
        outline,
        &mut text,
        &mut offsets,
        root.number() as usize,
        &page_ids,
    );
    for offset in offsets {
        let mut reader = SyntaxReader::new(&text, offset);
        let (target, value) = reader
            .object_header()
            .and_then(|target| Ok((target, reader.value()?)))
            .map_err(|error| malformed(error.to_string()))?;
        let PdfValue::Dictionary(mut dict) = value else {
            return Err(malformed("an item is not a dictionary".to_string()));
        };
        if let Some(title) = dict.get("Title").and_then(PdfValue::as_bytes) {
            let title = String::from_utf8_lossy(title).into_owned();
            dict.insert("Title", PdfValue::Text(title));
        }
        writer.write_dict(target, dict)?;
    }
    Ok(root)
}

fn write_output_intent(writer: &mut ObjectWriter) -> Result<ObjectRef> {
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

fn link_annotation(link: &LinkAnnotation, page: ObjectRef) -> PdfDict {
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
        LinkDestination::Internal(id) => dict.with("Dest", PdfValue::Bytes(id.as_bytes().to_vec())),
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
