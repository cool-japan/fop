//! Writing a document page by page
//!
//! Every object goes to the output as soon as it is known. What stays in memory are the
//! fonts, which are written at the end because later pages can add glyphs, one number for
//! each object, and the links to places that are not known yet.

use fop_types::{Length, Result};
use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::sync::Arc;

use super::attachment::{self, WrittenFile};
use super::info::Metadata;
use super::labels::PageLabels;
use super::object::{ObjectRef, ObjectWriter, PdfDict, PdfValue, StreamData};
use super::parse::ContentUse;
use super::pdfa::{self, PageFacts};
use super::pdfua;
use super::serialize::{
    graphics_state, helvetica, link_annotation, managed_font_name, page_dict, references,
    resources, Ending, Prepared, SharedObject,
};
use super::structure::{Details, ElementId, Mark, Structure};
use super::types::{LinkAnnotation, LinkDestination, PdfDocument, Targets, TransparentImages};
use super::vector::is_transparency;
use super::xmp::Packet;
use crate::pdf::compliance::{PdfALevel, PdfCompliance};
use crate::pdf::font::FontObjects;
use crate::pdf::image::ImageXObject;
use crate::pdf::security::EncryptionDict;

/// A file that is being written
pub(in crate::pdf) struct DocumentStream<W> {
    /// The settings of the caller, and the fonts, the places of the ids and what is known
    /// of the images.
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
    /// Nodes of the page tree below its root
    page_nodes: Vec<ObjectRef>,
    pages: Vec<ObjectRef>,
    labels: PageLabels,
    files: Vec<WrittenFile>,
    /// Fonts, images and graphics states
    pub(super) shared: Vec<SharedObject>,
    /// The names in `shared` with their places there
    pub(super) names: HashMap<String, usize>,
    profiles: HashMap<Arc<[u8]>, ObjectRef>,
    /// The pages with links to places on later pages
    waiting: Vec<WaitingPage>,
    /// The elements of a tagged document
    pub structure: Option<Structure>,
    /// Collected only if the document has to conform to PDF/A or PDF/UA
    ///
    /// They are by the numbers of the pages, which can end in another order.
    facts: BTreeMap<usize, PageFacts>,
}

/// A page with links whose places are not known yet: they can be on later pages or on none.
/// The array of its annotations is an object of its own, which is written at the end.
struct WaitingPage {
    page: ObjectRef,
    annotations: ObjectRef,
    /// In their order. Those that lead to a known place are written.
    links: Vec<PageLink>,
}

enum PageLink {
    Written(ObjectRef),
    Waiting(LinkAnnotation),
}

/// Pages in a node of the page tree in PDF/A-1, where an array has at most 8191 elements (ISO
/// 19005-1, 6.1.12). Everywhere else, all pages are below the root.
pub(super) const PAGES_IN_NODE: usize = 4000;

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
    /// The marked-content sequences of a tagged document by their numbers
    pub marks: Vec<Mark>,
    /// Whether anything on it is put together before it is painted
    pub(super) has_groups: bool,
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

    /// Notes what the next part of the content uses. `open` is the number of `q` before it that
    /// have no `Q`.
    pub fn read(&mut self, content: &[u8], open: usize) {
        if !content.is_empty() {
            self.uses(ContentUse::part(content, open));
        }
    }
}

impl<W: Write> DocumentStream<W> {
    /// Starts a file with the settings and the metadata of `document`. `seed` gives bytes
    /// that depend on the content.
    pub fn new(
        mut document: PdfDocument,
        output: W,
        seed: impl FnOnce() -> Vec<u8>,
    ) -> Result<Self> {
        if document.compliance.requires_pdfua() {
            document.viewer.show_title();
        }
        let (packet, metadata) = document.prepare()?;
        // The key of RC4 is made of the passwords and the identifier. It must not be the same
        // for another document, or both could be read by comparing them.
        let content = || Ok([format!("{metadata:?}").into_bytes(), seed()].concat());
        let (encryption, file_id) = document.encryption_and_id(content)?;
        let algorithm = encryption.as_ref().map(|encryption| encryption.algorithm);
        let of_encryption = algorithm.map(|algorithm| algorithm.required_version());
        let asked = document.asked_version()?;
        let version = asked.max(of_encryption.unwrap_or_default());
        document.check_attachments()?;
        let mut needed = version.max(document.viewer.required_version());
        if document.is_tagged() && document.compliance.pdfa().is_none() {
            // Some of the types of elements are not in PDF 1.4.
            needed = needed.max((1, 5));
        }
        let structure = document.is_tagged().then(Structure::default);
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
            versions: [version, needed],
            catalog,
            page_tree,
            page_nodes: Vec::new(),
            pages: Vec::new(),
            labels: PageLabels::default(),
            files: Vec::new(),
            shared: Vec::new(),
            names: HashMap::new(),
            profiles: HashMap::new(),
            waiting: Vec::new(),
            structure,
            facts: BTreeMap::new(),
        };
        if stream.document.compliance != PdfCompliance::Standard {
            // What can be known now should not be found out after a thousand pages.
            stream.check_conformance(false)?;
        }
        stream.write_attachments()?;
        Ok(stream)
    }

    /// Writes the embedded files, which are not needed any more then.
    fn write_attachments(&mut self) -> Result<()> {
        let level = self.document.compliance.pdfa();
        let needs_relationship = level.is_some_and(|level| level.part() == 3);
        for file in std::mem::take(&mut self.document.attachments) {
            let writer = &mut self.writer;
            let written = attachment::write(writer, &file, &self.metadata, needs_relationship)?;
            self.files.push(written);
        }
        Ok(())
    }

    /// Whether there is an embedded file with this name
    pub fn has_attachment(&self, name: &str) -> bool {
        self.files.iter().any(|file| file.name == name)
    }

    pub fn pdfa(&self) -> Option<PdfALevel> {
        self.document.compliance.pdfa()
    }

    /// The language of the document
    pub fn language(&self) -> Option<&str> {
        self.document.info.lang.as_deref()
    }

    pub fn requires_pdfua(&self) -> bool {
        self.document.compliance.requires_pdfua()
    }

    /// Whether images must not have transparent parts
    pub fn flattens_images(&self) -> bool {
        self.document
            .compliance
            .pdfa()
            .is_some_and(|level| level.part() == 1)
            && self.document.transparent_images == TransparentImages::Flatten
    }

    /// Tells what the next page has as its number.
    pub fn label(&mut self, label: &str) {
        self.labels.add(label);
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
        let level = self.document.compliance.pdfa();
        let is_part_1 = level.is_some_and(|level| level.part() == 1);
        if is_part_1 && index >= PAGES_IN_NODE && index.is_multiple_of(PAGES_IN_NODE) {
            self.page_nodes.push(self.writer.allocate());
        }
        self.pages.push(target);
        PageParts {
            index,
            target,
            size,
            contents: Vec::new(),
            content_use: Some(ContentUse::default()),
            links: Vec::new(),
            marks: Vec::new(),
            has_groups: false,
            own: Vec::new(),
        }
    }

    /// Writes a part of the content of a page, which has been [read](PageParts::read) before.
    pub fn content(&mut self, content: &[u8]) -> Result<ObjectRef> {
        let target = self.writer.allocate();
        let kind = StreamData::Compressible;
        (self.writer).write_stream(target, PdfDict::new(), content, kind)?;
        Ok(target)
    }

    pub(super) fn share(&mut self, category: &'static str, name: String, object: ObjectRef) {
        self.names.insert(name.clone(), self.shared.len());
        self.shared.push((category, name, object));
    }

    fn helvetica(&mut self) -> Result<()> {
        let target = self.writer.allocate();
        self.writer.write_dict(target, helvetica())?;
        self.share("Font", "F1".to_string(), target);
        Ok(())
    }

    /// The name of the graphics state for an opacity
    pub fn opacity(&mut self, opacity: f64) -> Result<String> {
        let index = self.document.opacity(opacity);
        let name = format!("GS{index}");
        if !self.names.contains_key(&name) {
            let target = self.writer.allocate();
            self.writer.write_dict(target, graphics_state(opacity))?;
            self.share("ExtGState", name.clone(), target);
        }
        Ok(name)
    }

    /// Writes an image and returns its index.
    pub fn image(&mut self, mut image: ImageXObject) -> Result<usize> {
        let pdf_a = self.document.compliance.pdfa();
        if pdf_a.is_none() {
            self.versions[1] = self.versions[1].max(image.required_version());
        }
        let target = image.write(&mut self.writer, &mut self.profiles, pdf_a)?;
        // Only what the check for PDF/A looks at stays.
        image.data = Vec::new();
        image.palette = None;
        image.soft_mask = image.soft_mask.map(|_| Vec::new());
        let index = self.document.images.len();
        self.document.images.push(image);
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
        marks: &[Mark],
    ) -> Result<()> {
        let used = ContentUse::of(content);
        let resources = self.resources(used.as_ref(), &page.own)?;
        page.uses(used);
        let mut dict = PdfDict::of_type("XObject")
            .with("Subtype", PdfValue::name("Form"))
            .with("BBox", PdfValue::numbers(&bounds))
            .with("Resources", resources);
        page.has_groups |= kind != FormKind::Plain;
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
        if let Some(structure) = &mut self.structure {
            let form = Some(target);
            let key = structure.write_marks(&mut self.writer, page.target, form, marks)?;
            if let Some(key) = key {
                dict.insert("StructParents", key);
            }
        }
        let kind = StreamData::Compressible;
        self.writer.write_stream(target, dict, content, kind)
    }

    /// Adds an element to the structure. `None` if the document has none.
    pub fn element(
        &mut self,
        parent: Option<Mark>,
        kind: &'static str,
        details: Option<Box<Details>>,
    ) -> Option<ElementId> {
        let structure = self.structure.as_mut()?;
        Some(structure.add(&mut self.writer, parent, kind, details))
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
        let contents = match page.contents.as_slice() {
            [content] => (*content).into(),
            contents => PdfValue::Array(references(contents)),
        };
        let (target, compliance) = (page.target, self.document.compliance);
        let is_pdfa = compliance.requires_pdfa();
        let mut key = None;
        if let Some(structure) = &mut self.structure {
            key = structure.write_marks(&mut self.writer, target, None, &page.marks)?;
        }
        let is_transparent = is_pdfa && self.is_transparent(&page);
        let size = page.size;
        // The first pages are below the root itself.
        let node = (page.index / PAGES_IN_NODE).checked_sub(1);
        let node = node.and_then(|node| self.page_nodes.get(node)).copied();
        let has_links = !page.links.is_empty();
        let facts = (compliance != PdfCompliance::Standard)
            .then(|| PageFacts::new(page.content_use, size, &page.links, page.has_groups));
        let annotations = self.write_links(target, std::mem::take(&mut page.links))?;
        let mut dict = page_dict(
            node.unwrap_or(self.page_tree),
            size,
            dict,
            contents,
            annotations,
            is_transparent,
        );
        if let Some(key) = key {
            dict.insert("StructParents", key);
        }
        if self.structure.is_some() && has_links {
            // The order of the structure is that of the keyboard as well.
            dict.insert("Tabs", PdfValue::name("S"));
        }
        self.writer.write_dict(page.target, dict)?;
        if let Some(facts) = facts {
            self.facts.insert(page.index, facts);
        }
        Ok(())
    }

    /// Writes the links of a page that lead to a known place. The result is the value of
    /// `/Annots`, if there are any links.
    fn write_links(
        &mut self,
        page: ObjectRef,
        links: Vec<LinkAnnotation>,
    ) -> Result<Option<PdfValue>> {
        if links.is_empty() {
            return Ok(None);
        }
        let mut found = Vec::with_capacity(links.len());
        for link in links {
            found.push(if self.is_lost(&link) {
                PageLink::Waiting(link)
            } else {
                PageLink::Written(self.write_link(page, &link)?)
            });
        }
        let written = found.iter().map(|link| match link {
            PageLink::Written(annotation) => Some(*annotation),
            PageLink::Waiting(_) => None,
        });
        if let Some(written) = written.collect::<Option<Vec<_>>>() {
            return Ok(Some(PdfValue::Array(references(&written))));
        }
        let annotations = self.writer.allocate();
        self.waiting.push(WaitingPage {
            page,
            annotations,
            links: found,
        });
        Ok(Some(annotations.into()))
    }

    /// Whether a link leads to an object that has been on no page so far
    fn is_lost(&self, link: &LinkAnnotation) -> bool {
        match &link.destination {
            LinkDestination::Internal(id) => !self.document.destinations.contains_key(id),
            LinkDestination::External(..) | LinkDestination::Attachment(_) => false,
        }
    }

    /// Writes the links that have waited for their places. One to an object that is on no
    /// page is left out, because it would do nothing.
    fn write_waiting(&mut self) -> Result<()> {
        for waiting in std::mem::take(&mut self.waiting) {
            let mut written = Vec::with_capacity(waiting.links.len());
            for link in waiting.links {
                match link {
                    PageLink::Written(annotation) => written.push(annotation),
                    PageLink::Waiting(link) if self.is_lost(&link) => {
                        // A link needs an annotation (ISO 14289-1, 7.18.5).
                        if let Some((structure, (element, _))) =
                            self.structure.as_mut().zip(link.mark)
                        {
                            if structure.kind(element) == "Link" {
                                structure.set_kind(element, "Span");
                            }
                        }
                    }
                    PageLink::Waiting(link) => written.push(self.write_link(waiting.page, &link)?),
                }
            }
            let annotations = PdfValue::Array(references(&written));
            self.writer.write(waiting.annotations, &annotations)?;
        }
        Ok(())
    }

    /// Whether colours are mixed on a page (ISO 32000-1, 11.6)
    fn is_transparent(&self, page: &PageParts) -> bool {
        let document = &self.document;
        let is_mixed = |name: &String| {
            let index = |prefix| name.strip_prefix(prefix)?.parse::<usize>().ok();
            let opacity = index("GS").and_then(|index| document.opacities.get(index));
            let image = index("Im").and_then(|index| document.images.get(index));
            is_transparency(name)
                || opacity.is_some_and(|opacity| *opacity < 1.0)
                || image.is_some_and(|image| image.soft_mask.is_some())
        };
        let content = page.content_use.as_ref();
        page.has_groups || content.is_some_and(|content| content.names.iter().any(is_mixed))
    }

    /// Writes a link and returns its object.
    fn write_link(&mut self, page: ObjectRef, link: &LinkAnnotation) -> Result<ObjectRef> {
        let annotation = self.writer.allocate();
        let key = link.mark.zip(self.structure.as_mut());
        let key = key.and_then(|(mark, all)| all.add_annotation(mark, page, annotation));
        // ISO 19005-3, 6.3.3: every other annotation than a link has an appearance.
        let appearance = match &link.destination {
            LinkDestination::Attachment(_) => {
                let form = self.writer.allocate();
                let [left, lower, right, upper] = link.rect;
                let bounds = [0.0, 0.0, right - left, upper - lower];
                let dict = PdfDict::of_type("XObject")
                    .with("Subtype", PdfValue::name("Form"))
                    .with("BBox", PdfValue::numbers(&bounds))
                    .with("Resources", PdfDict::new());
                let kind = StreamData::Verbatim;
                self.writer.write_stream(form, dict, &[], kind)?;
                Some(form)
            }
            _ => None,
        };
        let targets = Targets {
            pages: &self.pages,
            files: &self.files,
            destinations: &self.document.destinations,
        };
        let mut dict = link_annotation(link, page, &targets, appearance);
        if let Some(key) = key {
            dict.insert("StructParent", key);
        }
        self.writer.write_dict(annotation, dict)?;
        Ok(annotation)
    }

    /// Fails if the document cannot conform to what it has to.
    fn check_conformance(&mut self, is_written: bool) -> Result<Prepared> {
        let prepared = Prepared {
            fonts: self.document.font_manager.font_objects()?,
            pages: std::mem::take(&mut self.facts).into_values().collect(),
            packet: self.packet.take(),
            metadata: self.metadata.clone(),
        };
        let level = self.document.compliance.pdfa();
        let structure = self.structure.as_ref().filter(|_| is_written);
        let mut found = Vec::new();
        if let Some(level) = level {
            let obstacles = pdfa::obstacles(level, &self.document, &prepared, structure);
            found.push((level.name(), level.standard(), obstacles));
        }
        if self.document.compliance.requires_pdfua() {
            let obstacles = pdfua::obstacles(&self.document, &prepared, structure);
            found.push(("PDF/UA-1", "ISO 14289-1", obstacles));
        }
        pdfa::refuse(found, is_written)?;
        self.packet.clone_from(&prepared.packet);
        Ok(prepared)
    }

    /// Writes the rest of the file and returns the output.
    pub fn finish(mut self) -> Result<W> {
        self.write_waiting()?;
        let level = self.document.compliance.pdfa();
        let compliance = self.document.compliance;
        let fonts = if compliance != PdfCompliance::Standard {
            let mut fonts = self.check_conformance(true)?.fonts;
            if compliance.needs_unicode() {
                fonts.iter_mut().for_each(FontObjects::say_all_texts);
            }
            fonts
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
            let cid_set = level.and_then(|_| pdfa::cid_set(font));
            font.write(&mut self.writer, Some(target), cid_set.as_deref())?;
        }
        let structure = self.structure.take();
        let structure = structure.map(|structure| structure.write(&mut self.writer));
        let outline = self.document.outline.as_ref();
        let outline = outline.map(|_| self.writer.allocate());
        let ending = Ending {
            catalog: self.catalog,
            page_tree: self.page_tree,
            outline,
            pages: &self.pages,
            page_nodes: &self.page_nodes,
            labels: self.labels,
            files: &self.files,
            packet: self.packet.as_ref(),
            metadata: &self.metadata,
            structure: structure.transpose()?,
            encryption: self.encryption,
            file_id: self.file_id,
            versions: self.versions,
        };
        self.document.write_ending(self.writer, ending)
    }
}
