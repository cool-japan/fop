//! Writing a document page by page
//!
//! Every object goes to the output as soon as it is known. What stays in memory are the
//! fonts, which are written at the end because later pages can add glyphs, one number for
//! each object, and the links to places that are not known yet.

use fop_types::{FopError, Length, Result};
use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::sync::Arc;

use super::info::Metadata;
use super::object::{ObjectRef, ObjectWriter, PdfDict, PdfValue, StreamData};
use super::parse::ContentUse;
use super::pdfa::{self, PageFacts};
use super::serialize::{
    graphics_state, link_annotation, managed_font_name, page_dict, references, resources,
    standard_font, Ending, Prepared, SharedObject,
};
use super::types::{LinkAnnotation, LinkDestination, PdfDocument, Targets};
use super::xmp::Packet;
use crate::pdf::image::ImageXObject;
use crate::pdf::security::EncryptionDict;
use crate::pdf::simple::BuiltinFont;

/// A file that is being written
pub(in crate::pdf) struct DocumentStream<W> {
    /// The settings of the caller, and the fonts, the places of the ids and what is known
    /// of the images. It has no pages.
    pub(super) document: PdfDocument,
    pub(super) writer: ObjectWriter<W>,
    packet: Option<Packet>,
    metadata: Metadata,
    encryption: Option<EncryptionDict>,
    file_id: Option<Vec<u8>>,
    /// The one in the header, and the one that the file needs
    versions: [(u32, u32); 2],
    catalog: ObjectRef,
    page_tree: ObjectRef,
    pages: Vec<ObjectRef>,
    /// Fonts, images and graphics states
    pub(super) shared: Vec<SharedObject>,
    /// The names in `shared` with their places there
    pub(super) names: HashMap<String, usize>,
    profiles: HashMap<Arc<[u8]>, ObjectRef>,
    /// Links to places on later pages, with their object and that of their page
    waiting: Vec<(ObjectRef, ObjectRef, LinkAnnotation)>,
    /// Collected only if the document has to conform to PDF/A
    ///
    /// They are by the numbers of the pages, which can end in another order.
    facts: BTreeMap<usize, PageFacts>,
}

/// How the content of a form is painted (ISO 32000-1, 11.6.6)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::pdf) enum FormKind {
    /// As if it were in the place of the form
    Plain,
    /// Put together first
    Group,
    /// The same, without what is below
    Isolated,
    /// Only how light it is counts.
    Mask,
}

/// A page whose parts are written, but not its dictionary
#[derive(Debug)]
pub(in crate::pdf) struct PageParts {
    /// Number of pages before it
    index: usize,
    pub target: ObjectRef,
    pub size: (Length, Length),
    /// The streams with the content in their order
    pub contents: Vec<ObjectRef>,
    /// What the content uses; `None` if it cannot be read
    pub content_use: Option<ContentUse>,
    pub links: Vec<LinkAnnotation>,
    /// Patterns and forms, which only this page has
    pub own: Vec<SharedObject>,
}

impl PageParts {
    /// Adds what a part of the content uses.
    pub(super) fn uses(&mut self, used: Option<ContentUse>) {
        match (&mut self.content_use, used) {
            (Some(known), Some(new)) => known.add(new),
            (known, _) => *known = None,
        }
    }

    /// Writes a part of the content, and returns nothing if it is empty. `open` is the
    /// number of `q` before it that have no `Q`.
    pub fn content<W: Write>(
        &mut self,
        stream: &mut DocumentStream<W>,
        content: &[u8],
        open: usize,
    ) -> Result<Option<ObjectRef>> {
        if content.is_empty() {
            return Ok(None);
        }
        self.uses(ContentUse::part(content, open));
        let target = stream.writer.allocate();
        let dict = PdfDict::new();
        let kind = StreamData::Compressible;
        (stream.writer).write_stream(target, dict, content, kind)?;
        Ok(Some(target))
    }
}

impl<W: Write> DocumentStream<W> {
    /// Starts a file with the settings and the metadata of `document`. `seed` gives bytes
    /// that depend on the content.
    pub fn new(document: PdfDocument, output: W, seed: impl FnOnce() -> Vec<u8>) -> Result<Self> {
        if !document.pages.is_empty() {
            return Err(FopError::Generic(
                "a document that is written page by page cannot have pages before".to_string(),
            ));
        }
        let (packet, metadata) = document.prepare()?;
        // The key of RC4 is made of the passwords and the identifier. It must not be the same
        // for another document, or both could be read by comparing them.
        let content = || Ok([format!("{metadata:?}").into_bytes(), seed()].concat());
        let (encryption, file_id) = document.encryption_and_id(content)?;
        let algorithm = encryption.as_ref().map(|encryption| encryption.algorithm);
        let of_encryption = algorithm.map(|algorithm| algorithm.required_version());
        let version = document
            .asked_version()?
            .max(of_encryption.unwrap_or_default());
        let mut writer = ObjectWriter::new(
            output,
            &format!("{}.{}", version.0, version.1),
            document.compress,
            encryption.clone(),
        )?;
        let (catalog, page_tree) = (writer.allocate(), writer.allocate());
        let mut stream = Self {
            document,
            writer,
            packet,
            metadata,
            encryption,
            file_id,
            versions: [version; 2],
            catalog,
            page_tree,
            pages: Vec::new(),
            shared: Vec::new(),
            names: HashMap::new(),
            profiles: HashMap::new(),
            waiting: Vec::new(),
            facts: BTreeMap::new(),
        };
        if stream.document.compliance.requires_pdfa() {
            // What can be known now should not be found out after a thousand pages.
            stream.check_pdfa(false)?;
        } else {
            stream.helvetica()?;
        }
        Ok(stream)
    }

    pub fn document_mut(&mut self) -> &mut PdfDocument {
        &mut self.document
    }

    /// Number of pages that have begun
    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    pub fn begin_page(&mut self, size: (Length, Length)) -> PageParts {
        let target = self.writer.allocate();
        let index = self.pages.len();
        self.pages.push(target);
        PageParts {
            index,
            target,
            size,
            contents: Vec::new(),
            content_use: Some(ContentUse::default()),
            links: Vec::new(),
            own: Vec::new(),
        }
    }

    pub(super) fn share(&mut self, category: &'static str, name: String, object: ObjectRef) {
        self.names.insert(name.clone(), self.shared.len());
        self.shared.push((category, name, object));
    }

    fn helvetica(&mut self) -> Result<()> {
        let target = self.writer.allocate();
        let font = BuiltinFont::Helvetica;
        self.writer.write_dict(target, standard_font(font))?;
        self.share("Font", font.resource_name().to_string(), target);
        Ok(())
    }

    /// The name of the graphics state for an opacity
    pub fn opacity(&mut self, opacity: f64) -> Result<String> {
        let index = self.document.add_ext_g_state(opacity, opacity);
        let name = format!("GS{index}");
        if !self.names.contains_key(&name) {
            let target = self.writer.allocate();
            if let Some(state) = self.document.ext_g_states.get(index) {
                self.writer.write_dict(target, graphics_state(state))?;
            }
            self.share("ExtGState", name.clone(), target);
        }
        Ok(name)
    }

    /// Writes an image and returns its index.
    pub fn image(&mut self, mut image: ImageXObject) -> Result<usize> {
        let pdf_a = self.document.compliance.requires_pdfa();
        if !pdf_a {
            self.versions[1] = self.versions[1].max(image.required_version());
        }
        let target = image.write(&mut self.writer, &mut self.profiles, pdf_a)?;
        // Only what the check for PDF/A looks at stays.
        image.data = Vec::new();
        image.palette = None;
        image.soft_mask = image.soft_mask.map(|_| Vec::new());
        let index = self.document.add_image_xobject(image);
        self.share("XObject", format!("Im{index}"), target);
        Ok(index)
    }

    /// Writes a pattern that repeats an image, and returns its name on the page. `matrix`
    /// leads from its coordinates to those of the page.
    pub fn pattern(
        &mut self,
        page: &mut PageParts,
        image: usize,
        (width, height): (f64, f64),
        matrix: [f64; 6],
        content: &[u8],
    ) -> Result<String> {
        let used = format!("Im{image}");
        let shared = self.names.get(&used).and_then(|at| self.shared.get(*at));
        let dict = PdfDict::of_type("Pattern")
            .with("PatternType", 1)
            .with("PaintType", 1)
            // Without distortion; the room between two images can differ by a pixel.
            .with("TilingType", 2)
            .with("BBox", PdfValue::numbers(&[0.0, 0.0, width, height]))
            .with("XStep", width)
            .with("YStep", height)
            .with("Matrix", PdfValue::numbers(&matrix))
            .with("Resources", resources(shared, |_| true));
        let target = self.writer.allocate();
        let kind = StreamData::Compressible;
        self.writer.write_stream(target, dict, content, kind)?;
        let name = format!("P{}", page.own.len());
        page.own.push(("Pattern", name.clone(), target));
        // The image is on the page, although its content does not name it.
        if let Some(content) = &mut page.content_use {
            content.names.insert(used);
        }
        Ok(name)
    }

    /// The resources for a content that uses these names, among which can be objects that
    /// only its page has
    pub(super) fn resources(
        &mut self,
        used: Option<&ContentUse>,
        own: &[SharedObject],
    ) -> Result<PdfDict> {
        // Embedded fonts get their object now and are written at the end.
        let fonts = self.document.font_manager.font_count();
        let uses = |name: &str| used.is_none_or(|content| content.names.contains(name));
        if uses("F1") && !self.names.contains_key("F1") {
            self.helvetica()?;
        }
        for name in (0..fonts).map(managed_font_name) {
            if uses(&name) && !self.names.contains_key(&name) {
                let target = self.writer.allocate();
                self.share("Font", name, target);
            }
        }
        let own = own.iter().filter(|(_, name, _)| uses(name));
        // A look at everything that is shared would take longer for each page.
        let mut places: Vec<usize> = match used {
            Some(content) => {
                let names = content.names.iter();
                names
                    .filter_map(|name| self.names.get(name).copied())
                    .collect()
            }
            None => (0..self.shared.len()).collect(),
        };
        places.sort_unstable();
        let shared = places.iter().filter_map(|at| self.shared.get(*at));
        Ok(resources(shared.chain(own), |_| true))
    }

    /// Gives a form a place in the file and a name on the page. Its content follows with
    /// [`Self::write_form`].
    pub fn form(&mut self, page: &mut PageParts) -> (ObjectRef, String) {
        let target = self.writer.allocate();
        let name = format!("Fm{}", page.own.len());
        page.own.push(("XObject", name.clone(), target));
        (target, name)
    }

    /// Writes a form, whose coordinates are those of the place where it is painted.
    pub fn write_form(
        &mut self,
        page: &mut PageParts,
        target: ObjectRef,
        bounds: [f64; 4],
        content: &[u8],
        kind: FormKind,
    ) -> Result<()> {
        let used = ContentUse::of(content);
        let resources = self.resources(used.as_ref(), &page.own)?;
        page.uses(used);
        let mut dict = PdfDict::of_type("XObject")
            .with("Subtype", PdfValue::name("Form"))
            .with("BBox", PdfValue::numbers(&bounds))
            .with("Resources", resources);
        let group = || PdfDict::of_type("Group").with("S", PdfValue::name("Transparency"));
        match kind {
            FormKind::Plain => {}
            FormKind::Group => dict.insert("Group", group()),
            FormKind::Isolated => dict.insert("Group", group().with("I", true)),
            FormKind::Mask => {
                let group = group().with("I", true);
                dict.insert("Group", group.with("CS", PdfValue::name("DeviceRGB")));
            }
        }
        let kind = StreamData::Compressible;
        self.writer.write_stream(target, dict, content, kind)
    }

    /// Writes the dictionary of a page and its links.
    pub fn end_page(&mut self, mut page: PageParts) -> Result<()> {
        if page.contents.is_empty() {
            let target = self.writer.allocate();
            let kind = StreamData::Verbatim;
            (self.writer).write_stream(target, PdfDict::new(), &[], kind)?;
            page.contents.push(target);
        }
        let dict = self.resources(page.content_use.as_ref(), &page.own)?;
        let annotations = self.writer.allocate_many(page.links.len());
        let contents = match page.contents.as_slice() {
            [content] => (*content).into(),
            contents => PdfValue::Array(references(contents)),
        };
        let dict = page_dict(self.page_tree, page.size, dict, contents, &annotations);
        self.writer.write_dict(page.target, dict)?;
        if self.document.compliance.requires_pdfa() {
            let facts = PageFacts::new(page.content_use, page.size, &page.links);
            self.facts.insert(page.index, facts);
        }
        for (annotation, link) in annotations.into_iter().zip(page.links) {
            let waits = match &link.destination {
                LinkDestination::Internal(id) => !self.document.destinations.contains_key(id),
                LinkDestination::External(_) => false,
            };
            if waits {
                self.waiting.push((annotation, page.target, link));
            } else {
                self.write_link(annotation, page.target, &link)?;
            }
        }
        Ok(())
    }

    fn write_link(
        &mut self,
        annotation: ObjectRef,
        page: ObjectRef,
        link: &LinkAnnotation,
    ) -> Result<()> {
        let targets = Targets {
            pages: &self.pages,
            destinations: &self.document.destinations,
        };
        let dict = link_annotation(link, page, &targets);
        self.writer.write_dict(annotation, dict)
    }

    fn check_pdfa(&mut self, is_written: bool) -> Result<Prepared> {
        let prepared = Prepared {
            fonts: self.document.font_manager.font_objects()?,
            pages: std::mem::take(&mut self.facts).into_values().collect(),
            packet: self.packet.take(),
            metadata: self.metadata.clone(),
        };
        pdfa::check(&self.document, &prepared, is_written)?;
        self.packet.clone_from(&prepared.packet);
        Ok(prepared)
    }

    /// Writes the rest of the file and returns the output.
    pub fn finish(mut self) -> Result<W> {
        for (annotation, page, link) in std::mem::take(&mut self.waiting) {
            self.write_link(annotation, page, &link)?;
        }
        let pdf_a = self.document.compliance.requires_pdfa();
        let fonts = if pdf_a {
            self.check_pdfa(true)?.fonts
        } else {
            self.document.font_manager.font_objects()?
        };
        for (index, font) in fonts.iter().enumerate() {
            let name = managed_font_name(index);
            let known = self.shared.iter().find(|(_, known, _)| *known == name);
            // No page uses the others.
            let Some(&(_, _, target)) = known else {
                continue;
            };
            let cid_set = if pdf_a { pdfa::cid_set(font) } else { None };
            font.write(&mut self.writer, Some(target), cid_set.as_deref())?;
        }
        let outline = self.document.outline.as_ref();
        let outline = outline.map(|_| self.writer.allocate());
        let ending = Ending {
            catalog: self.catalog,
            page_tree: self.page_tree,
            outline,
            pages: &self.pages,
            packet: self.packet.as_ref(),
            metadata: &self.metadata,
            encryption: self.encryption,
            file_id: self.file_id,
            versions: self.versions,
        };
        self.document.write_ending(self.writer, ending)
    }
}
