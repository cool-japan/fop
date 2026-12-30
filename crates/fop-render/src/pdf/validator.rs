//! Checks whether a file is a correct PDF (ISO 32000-1)
//!
//! The validator reads the file the way a strict parser does, without repairing
//! anything: the cross-reference table has to point at the objects, streams have to
//! have the length they say, compressed data has to decompress, the page tree has to be
//! consistent, and content streams may only use operators and resources that exist.

mod content;
mod file;
mod pdfa;
mod structure;
mod ua;

pub use structure::{TaggedContent, TaggedElement};

use std::collections::HashSet;

use crate::pdf::compliance::PdfALevel;
use crate::pdf::document::object::{ObjectRef, PdfDict, PdfValue};
use crate::pdf::document::xmp::Packet;
use crate::pdf::font::TrueTypeProgram;
use file::{Object, PdfFile};

/// Depth of the page tree and of the outline beyond which a file is refused
const MAX_DEPTH: usize = 100;

/// Most issues of a kind that are reported
const MAX_ISSUES: usize = 100;

/// PDF validator for checking structural integrity and quality
#[derive(Debug, Clone, Default)]
pub struct PdfValidator {
    /// Strict mode (fail on warnings)
    strict: bool,
    password: Option<String>,
    pdfa: Option<PdfALevel>,
    is_ua: bool,
}

/// Validation result
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValidationResult {
    /// PDF is valid with no issues
    Valid,
    /// PDF is valid but has warnings
    Warning(Vec<String>),
    /// PDF is invalid with errors
    Error(Vec<String>),
}

impl ValidationResult {
    /// Check if validation passed (valid or warning only)
    pub fn is_ok(&self) -> bool {
        matches!(self, ValidationResult::Valid | ValidationResult::Warning(_))
    }

    /// Check if there are errors
    pub fn has_errors(&self) -> bool {
        matches!(self, ValidationResult::Error(_))
    }

    /// Get all issues (warnings or errors)
    pub fn issues(&self) -> Vec<String> {
        match self {
            ValidationResult::Valid => Vec::new(),
            ValidationResult::Warning(warnings) => warnings.clone(),
            ValidationResult::Error(errors) => errors.clone(),
        }
    }
}

/// What was found so far
#[derive(Debug, Default)]
struct Issues {
    errors: Vec<String>,
    warnings: Vec<String>,
}

impl Issues {
    /// Something that violates ISO 32000
    fn error(&mut self, message: impl Into<String>) {
        self.errors.push(message.into());
    }

    /// Something allowed that is probably a mistake
    fn warning(&mut self, message: impl Into<String>) {
        self.warnings.push(message.into());
    }
}

/// Leave out repetitions and what is too much to read
fn shorten(messages: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut messages: Vec<_> = (messages.into_iter())
        .filter(|message| seen.insert(message.clone()))
        .collect();
    let more = messages.len().saturating_sub(MAX_ISSUES);
    if more > 0 {
        messages.truncate(MAX_ISSUES);
        messages.push(format!("and {more} more"));
    }
    messages
}

impl PdfValidator {
    /// Create a new PDF validator
    pub fn new() -> Self {
        Self::default()
    }

    /// Create a new strict PDF validator (warnings are treated as errors)
    pub fn new_strict() -> Self {
        Self {
            strict: true,
            ..Self::default()
        }
    }

    /// Open encrypted files with a password.
    ///
    /// Without the right password the contents of an encrypted file cannot be checked.
    #[must_use]
    pub fn with_password(mut self, password: impl Into<String>) -> Self {
        self.password = Some(password.into());
        self
    }

    /// Check the rules of a level of PDF/A, too.
    ///
    /// They are those of ISO 19005 for everything that this crate can write. It is not a
    /// replacement for an independent validator: forms, signatures, simple fonts with an
    /// embedded program, CMaps in the file and optional content are not examined.
    #[must_use]
    pub fn with_pdfa(mut self, level: PdfALevel) -> Self {
        self.pdfa = Some(level);
        self
    }

    /// Check what a program can check of PDF/UA-1, too.
    ///
    /// These are the rules of ISO 14289-1 about the metadata, the fonts and the structure. Whether
    /// the structure has the right meaning, and whether the texts for images say what is in
    /// them, only a reader can tell. This is not a replacement for an independent validator.
    #[must_use]
    pub fn with_pdfua(mut self) -> Self {
        self.is_ua = true;
        self
    }

    /// Reads the structure of a tagged document with its text in the order of reading.
    ///
    /// The result is empty if the document is not tagged or cannot be read.
    pub fn structure(&self, pdf_bytes: &[u8]) -> Vec<TaggedElement> {
        let mut issues = Issues::default();
        let file = PdfFile::load(pdf_bytes, self.password.as_deref(), &mut issues);
        let mut read = || {
            let file = file.as_ref()?;
            let catalog = file.dict(&file.trailer, "Root")?;
            let mut checker = Checker::new(file, &mut issues);
            checker.check_pages(catalog);
            structure::read(file, catalog, &checker.pages)
        };
        read().unwrap_or_default().elements
    }

    /// Validate a PDF document
    ///
    /// Errors violate ISO 32000, or ISO 19005 after [`Self::with_pdfa`] and ISO 14289-1 after
    /// [`Self::with_pdfua`]. Warnings are about things that are allowed but probably a mistake,
    /// such as a reference to an object that does not exist.
    /// Entries that ISO 32000 calls optional may be missing without either.
    pub fn validate_pdf(&self, pdf_bytes: &[u8]) -> ValidationResult {
        let mut issues = Issues::default();
        if let Some(file) = PdfFile::load(pdf_bytes, self.password.as_deref(), &mut issues) {
            let pages = Checker::new(&file, &mut issues).check();
            let catalog = file.dict(&file.trailer, "Root").filter(|_| !file.locked);
            if let Some(catalog) = catalog {
                self.check_structure(&file, pdf_bytes, catalog, &pages, &mut issues);
            }
            if let Some(level) = self.pdfa {
                let violations = pdfa::check(&file, pdf_bytes, level);
                issues.errors.extend(violations.messages());
            }
        }
        let Issues { errors, warnings } = issues;
        if !errors.is_empty() {
            ValidationResult::Error(shorten(errors))
        } else if warnings.is_empty() {
            ValidationResult::Valid
        } else if self.strict {
            ValidationResult::Error(shorten(warnings))
        } else {
            ValidationResult::Warning(shorten(warnings))
        }
    }
}

impl PdfValidator {
    /// The marked content, the elements and the parent tree have to agree.
    fn check_structure(
        &self,
        file: &PdfFile,
        data: &[u8],
        catalog: &PdfDict,
        pages: &[ObjectRef],
        issues: &mut Issues,
    ) {
        let found = structure::read(file, catalog, pages);
        let level = self.pdfa.filter(|level| level.conformance() == "A");
        if let Some(level) = level {
            let clause = level.of_part("6.8", "6.7");
            let mut add = |message: &str| {
                issues.error(format!("{message} ({}, {clause})", level.standard()));
            };
            match &found {
                None => add("the document has no structure"),
                Some(found) => found.findings.unclear.iter().for_each(|text| add(text)),
            }
        }
        if self.is_ua {
            let found = ua::check(file, data, catalog, found.as_ref());
            issues.errors.extend(found);
        }
        if let Some(found) = found {
            issues.errors.extend(found.findings.broken);
            if level.is_none() && !self.is_ua {
                issues.warnings.extend(found.findings.unclear);
            }
        }
    }
}

/// Attributes that a page inherits from the nodes above it (table 30)
#[derive(Clone, Copy, Default)]
struct Inherited<'a> {
    resources: Option<&'a PdfDict>,
    media_box: Option<&'a PdfValue>,
}

struct Checker<'a, 'b> {
    file: &'a PdfFile,
    issues: &'b mut Issues,
    /// The pages in order
    pages: Vec<ObjectRef>,
    /// The names of the destinations
    names: HashSet<&'a [u8]>,
}

impl<'a, 'b> Checker<'a, 'b> {
    fn new(file: &'a PdfFile, issues: &'b mut Issues) -> Self {
        Self {
            file,
            issues,
            pages: Vec::new(),
            names: HashSet::new(),
        }
    }

    /// Checks everything and returns the pages.
    fn check(mut self) -> Vec<ObjectRef> {
        let file = self.file;
        self.check_references();
        self.check_streams();
        let catalog = file.dict(&file.trailer, "Root");
        let Some(catalog) = catalog.filter(|_| is_reference(&file.trailer, "Root")) else {
            self.issues
                .error("/Root of the trailer does not refer to a dictionary");
            return Vec::new();
        };
        if type_of(catalog) != Some("Catalog") {
            self.issues.error("the catalog is not of the type /Catalog");
        }
        if file.trailer.get("Info").is_some()
            && (file.dict(&file.trailer, "Info").is_none() || !is_reference(&file.trailer, "Info"))
        {
            self.issues
                .error("/Info of the trailer does not refer to an indirect dictionary (table 15)");
        }
        self.check_pages(catalog);
        self.names = self.destination_names(catalog);
        self.check_links(catalog);
        self.check_outline(catalog);
        if let Some(metadata) = catalog.get("Metadata") {
            self.check_metadata(metadata);
        }
        self.pages
    }

    /// References to objects that do not exist mean null (7.3.10)
    fn check_references(&mut self) {
        let mut missing = HashSet::new();
        for object in self.file.objects.values() {
            match object {
                Object::Value(value) => self.collect_missing(value, &mut missing),
                Object::Stream(stream) => {
                    for (_, value) in stream.dict.iter() {
                        self.collect_missing(value, &mut missing);
                    }
                }
            }
        }
        for (_, value) in self.file.trailer.iter() {
            self.collect_missing(value, &mut missing);
        }
        let mut missing: Vec<_> = missing.into_iter().collect();
        missing.sort_unstable();
        for target in missing {
            self.issues.warning(format!(
                "there is a reference to object {} {}, which does not exist",
                target.number(),
                target.generation()
            ));
        }
    }

    fn collect_missing(&self, value: &PdfValue, missing: &mut HashSet<ObjectRef>) {
        match value {
            PdfValue::Reference(target) if !self.file.exists(*target) => {
                missing.insert(*target);
            }
            PdfValue::Array(items) => {
                for item in items {
                    self.collect_missing(item, missing);
                }
            }
            PdfValue::Dictionary(dict) => {
                for (_, item) in dict.iter() {
                    self.collect_missing(item, missing);
                }
            }
            _ => {}
        }
    }

    fn check_streams(&mut self) {
        if self.file.locked {
            return;
        }
        for (number, object) in &self.file.objects {
            let Object::Stream(stream) = object else {
                continue;
            };
            let decoded = match self.file.decode(stream) {
                Ok(decoded) => decoded,
                Err(message) => {
                    self.issues
                        .error(format!("the stream of object {number}: {message}"));
                    continue;
                }
            };
            let is_image = stream.dict.get("Subtype").and_then(PdfValue::as_name) == Some("Image");
            if is_image {
                self.check_image(*number, &stream.dict, &stream.data, decoded.as_deref());
            }
        }
    }

    fn check_image(&mut self, number: u32, dict: &PdfDict, data: &[u8], decoded: Option<&[u8]>) {
        let integer = |key: &str| {
            (self.file.get(dict, key))
                .and_then(PdfValue::as_integer)
                .and_then(|n| u64::try_from(n).ok())
                .filter(|n| *n > 0)
        };
        let (Some(width), Some(height)) = (integer("Width"), integer("Height")) else {
            self.issues.error(format!(
                "image {number} has no /Width and /Height above zero (table 89)"
            ));
            return;
        };
        let filter = self.file.get(dict, "Filter").and_then(PdfValue::as_name);
        if filter == Some("DCTDecode") && !data.starts_with(&[0xFF, 0xD8]) {
            self.issues.error(format!(
                "image {number} is not JPEG data as /DCTDecode says"
            ));
        }
        let mask = self.file.get(dict, "ImageMask") == Some(&PdfValue::Boolean(true));
        let space = self
            .file
            .get(dict, "ColorSpace")
            .and_then(PdfValue::as_name);
        let components = match space {
            _ if mask => 1,
            Some("DeviceGray") => 1,
            Some("DeviceRGB") => 3,
            Some("DeviceCMYK") => 4,
            _ => return,
        };
        let bits = if mask {
            Some(1)
        } else {
            integer("BitsPerComponent")
        };
        if let Some(bits) = bits.filter(|bits| !matches!(bits, 1 | 2 | 4 | 8 | 16)) {
            self.issues.error(format!(
                "image {number} has /BitsPerComponent {bits} instead of 1, 2, 4, 8 or 16 \
                 (table 89)"
            ));
            return;
        }
        if let (Some(bits), Some(decoded)) = (bits, decoded) {
            let row = width.saturating_mul(components * bits).div_ceil(8);
            let needed = row.saturating_mul(height);
            if (decoded.len() as u64) < needed {
                self.issues.error(format!(
                    "image {number} has {} bytes of samples instead of {needed}",
                    decoded.len()
                ));
            }
        }
    }

    fn check_pages(&mut self, catalog: &'a PdfDict) {
        let Some(root) = catalog.get("Pages").and_then(reference) else {
            self.issues
                .error("/Pages of the catalog is not a reference (table 28)");
            return;
        };
        let mut seen = HashSet::new();
        self.check_page_node(root, None, Inherited::default(), 0, &mut seen);
        if self.pages.is_empty() {
            self.issues.warning("the document has no pages");
        }
    }

    /// Check a node of the page tree and return the number of pages in it
    fn check_page_node(
        &mut self,
        target: ObjectRef,
        parent: Option<ObjectRef>,
        mut inherited: Inherited<'a>,
        depth: usize,
        seen: &mut HashSet<ObjectRef>,
    ) -> i64 {
        let file = self.file;
        let number = target.number();
        if !seen.insert(target) {
            self.issues
                .error(format!("object {number} occurs twice in the page tree"));
            return 0;
        }
        if depth > MAX_DEPTH {
            self.issues.error("the page tree is nested too deeply");
            return 0;
        }
        let Some(Object::Value(PdfValue::Dictionary(node))) = file.object(target) else {
            self.issues.error(format!(
                "object {number} of the page tree is not a dictionary"
            ));
            return 0;
        };
        if node.get("Parent").and_then(reference) != parent {
            self.issues.error(format!(
                "/Parent of object {number} is not the node of the page tree above it"
            ));
        }
        if let Some(resources) = file.dict(node, "Resources") {
            inherited.resources = Some(resources);
        }
        if let Some(media_box) = file.get(node, "MediaBox") {
            inherited.media_box = Some(media_box);
        }
        match type_of(node) {
            Some("Page") => {
                self.pages.push(target);
                self.check_page(number, node, inherited);
                1
            }
            Some("Pages") => {
                let Some(kids) = file.get(node, "Kids").and_then(PdfValue::as_array) else {
                    self.issues
                        .error(format!("object {number} of the page tree has no /Kids"));
                    return 0;
                };
                let mut count = 0;
                for kid in kids {
                    match reference(kid) {
                        Some(kid) => {
                            count +=
                                self.check_page_node(kid, Some(target), inherited, depth + 1, seen);
                        }
                        None => self.issues.error(format!(
                            "/Kids of object {number} has an element that is not a reference"
                        )),
                    }
                }
                if file.get(node, "Count").and_then(PdfValue::as_integer) != Some(count) {
                    self.issues.error(format!(
                        "/Count of object {number} is not the number of its pages, {count}"
                    ));
                }
                count
            }
            _ => {
                self.issues.error(format!(
                    "object {number} of the page tree has neither the type /Pages nor /Page"
                ));
                0
            }
        }
    }

    fn check_page(&mut self, number: u32, page: &'a PdfDict, inherited: Inherited<'a>) {
        let file = self.file;
        let corners: Option<Vec<f64>> =
            inherited
                .media_box
                .and_then(PdfValue::as_array)
                .and_then(|array| {
                    (array.iter())
                        .map(|n| file.resolve(n).and_then(PdfValue::as_number))
                        .collect()
                });
        match corners.as_deref() {
            Some([x0, y0, x1, y1]) if x0 != x1 && y0 != y1 => {}
            _ => self.issues.error(format!(
                "page object {number} has no /MediaBox with an area (table 30)"
            )),
        }
        let Some(resources) = inherited.resources else {
            self.issues
                .error(format!("page object {number} has no /Resources (table 30)"));
            return;
        };
        if file.locked {
            return;
        }
        self.check_fonts(number, resources);
        match self.page_content(page) {
            Ok(Some(content)) => {
                for problem in content::check(&content, file, resources) {
                    self.issues
                        .error(format!("the content of page object {number}: {problem}"));
                }
            }
            Ok(None) => {}
            Err(message) => self
                .issues
                .error(format!("the content of page object {number}: {message}")),
        }
    }

    /// The content streams of a page as one, or `None` when there is none to check
    fn page_content(&self, page: &PdfDict) -> Result<Option<Vec<u8>>, String> {
        let Some(contents) = page.get("Contents") else {
            return Ok(None);
        };
        let parts = match self.file.resolve(contents) {
            Some(PdfValue::Array(parts)) => parts.as_slice(),
            _ => std::slice::from_ref(contents),
        };
        let mut content = Vec::new();
        for part in parts {
            let stream = self
                .file
                .stream(part)
                .ok_or("/Contents does not refer to a stream")?;
            match self.file.decode(stream) {
                Ok(Some(data)) => {
                    content.extend_from_slice(&data);
                    // Tokens do not go on in the next stream (7.8.2).
                    content.push(b'\n');
                }
                // The filter is not known here.
                Ok(None) => return Ok(None),
                // This was reported with the stream.
                Err(_) => return Ok(None),
            }
        }
        Ok(Some(content))
    }

    fn check_fonts(&mut self, page: u32, resources: &'a PdfDict) {
        let file = self.file;
        let Some(fonts) = file.dict(resources, "Font") else {
            return;
        };
        for (name, value) in fonts.iter() {
            let Some(font) = file.resolve(value).and_then(PdfValue::as_dict) else {
                self.issues.error(format!(
                    "the font /{name} of page object {page} is not a dictionary"
                ));
                continue;
            };
            if let Err(message) = self.check_font(font) {
                self.issues
                    .error(format!("the font /{name} of page object {page}: {message}"));
            }
        }
    }

    fn check_font(&self, font: &PdfDict) -> Result<(), String> {
        let file = self.file;
        if type_of(font) != Some("Font") {
            return Err("its type is not /Font".to_string());
        }
        let subtype = file
            .get(font, "Subtype")
            .and_then(PdfValue::as_name)
            .ok_or("it has no /Subtype")?;
        let described = if subtype == "Type0" {
            let descendant = file
                .get(font, "DescendantFonts")
                .and_then(PdfValue::as_array)
                .and_then(|fonts| file.resolve(fonts.first()?)?.as_dict())
                .ok_or("/DescendantFonts has no font")?;
            if file.dict(descendant, "CIDSystemInfo").is_none() {
                return Err("its descendant has no /CIDSystemInfo".to_string());
            }
            if file.dict(descendant, "FontDescriptor").is_none() {
                return Err("its descendant has no /FontDescriptor".to_string());
            }
            descendant
        } else {
            font
        };
        let Some(descriptor) = file.dict(described, "FontDescriptor") else {
            return Ok(());
        };
        let Some(program) = descriptor.get("FontFile2") else {
            return Ok(());
        };
        let stream = file
            .stream(program)
            .ok_or("/FontFile2 does not refer to a stream")?;
        if let Ok(Some(data)) = file.decode(stream) {
            TrueTypeProgram::parse(&data)
                .map_err(|error| format!("the embedded font file is damaged: {error}"))?;
        }
        Ok(())
    }

    fn check_links(&mut self, catalog: &'a PdfDict) {
        let file = self.file;
        for page in self.pages.clone() {
            let Some(Object::Value(PdfValue::Dictionary(dict))) = file.object(page) else {
                continue;
            };
            let Some(annotations) = dict.get("Annots") else {
                continue;
            };
            let number = page.number();
            let Some(annotations) = file.resolve(annotations).and_then(PdfValue::as_array) else {
                self.issues
                    .error(format!("/Annots of page object {number} is not an array"));
                continue;
            };
            for annotation in annotations {
                let Some(annotation) = file.resolve(annotation).and_then(PdfValue::as_dict) else {
                    self.issues.error(format!(
                        "an annotation of page object {number} is not a dictionary"
                    ));
                    continue;
                };
                if file.get(annotation, "Subtype").is_none() {
                    self.issues.error(format!(
                        "an annotation of page object {number} has no /Subtype (table 164)"
                    ));
                }
                let corners = file.get(annotation, "Rect").and_then(PdfValue::as_array);
                if corners.is_none_or(|c| c.len() != 4) {
                    self.issues.error(format!(
                        "an annotation of page object {number} has no /Rect (table 164)"
                    ));
                }
                if let Some(destination) = annotation.get("Dest") {
                    let what = format!("a link on page object {number}");
                    self.check_destination(destination, catalog, &what);
                } else if annotation.get("A").is_none()
                    && file.get(annotation, "Subtype") == Some(&PdfValue::name("Link"))
                {
                    self.issues
                        .warning(format!("a link on page object {number} has no destination"));
                }
            }
        }
    }

    fn check_destination(&mut self, destination: &'a PdfValue, catalog: &'a PdfDict, what: &str) {
        let file = self.file;
        if file.locked {
            return;
        }
        match file.resolve(destination) {
            Some(PdfValue::Array(items)) => {
                let page = items.first().and_then(reference);
                if page.is_none_or(|page| !self.pages.contains(&page)) {
                    self.issues
                        .error(format!("{what} leads to something that is not a page"));
                }
            }
            Some(PdfValue::Bytes(name)) => {
                if !self.names.contains(name.as_slice()) {
                    self.issues.warning(format!(
                        "{what} leads to \"{}\", a destination that does not exist",
                        String::from_utf8_lossy(name)
                    ));
                }
            }
            Some(PdfValue::Name(name)) => {
                let found = file
                    .dict(catalog, "Dests")
                    .is_some_and(|dests| dests.get(name).is_some());
                if !found {
                    self.issues.warning(format!(
                        "{what} leads to /{name}, a destination that does not exist"
                    ));
                }
            }
            _ => self
                .issues
                .error(format!("{what} has a /Dest that is not a destination")),
        }
    }

    /// The keys of the name tree of destinations (7.9.6 and 12.3.2.3)
    fn destination_names(&self, catalog: &'a PdfDict) -> HashSet<&'a [u8]> {
        let file = self.file;
        let mut names = HashSet::new();
        let mut seen = HashSet::new();
        let mut pending: Vec<&PdfValue> = (file.dict(catalog, "Names"))
            .and_then(|names| names.get("Dests"))
            .into_iter()
            .collect();
        while let Some(value) = pending.pop() {
            // A node that occurs twice, perhaps within itself, has nothing new to say.
            if reference(value).is_some_and(|node| !seen.insert(node)) {
                continue;
            }
            let Some(node) = file.resolve(value).and_then(PdfValue::as_dict) else {
                continue;
            };
            let array = |key| file.get(node, key).and_then(PdfValue::as_array);
            let pairs = array("Names").unwrap_or_default().chunks(2);
            names.extend(
                pairs
                    .filter_map(|pair| file.resolve(&pair[0]))
                    .filter_map(PdfValue::as_bytes),
            );
            pending.extend(array("Kids").unwrap_or_default());
        }
        names
    }

    fn check_outline(&mut self, catalog: &'a PdfDict) {
        let Some(value) = catalog.get("Outlines") else {
            return;
        };
        let Some(root) = reference(value) else {
            self.issues
                .error("/Outlines of the catalog is not a reference (table 28)");
            return;
        };
        self.check_outline_level(root, catalog, 0, &mut HashSet::new());
    }

    fn check_outline_level(
        &mut self,
        parent: ObjectRef,
        catalog: &'a PdfDict,
        depth: usize,
        seen: &mut HashSet<ObjectRef>,
    ) {
        let file = self.file;
        let node = |target| match file.object(target) {
            Some(Object::Value(PdfValue::Dictionary(dict))) => Some(dict),
            _ => None,
        };
        let Some(dict) = node(parent) else {
            self.issues.error(format!(
                "object {} of the outline is not a dictionary",
                parent.number()
            ));
            return;
        };
        let (first, last) = (
            dict.get("First").and_then(reference),
            dict.get("Last").and_then(reference),
        );
        let mut previous = None;
        let mut next = first;
        while let Some(target) = next {
            let number = target.number();
            if !seen.insert(target) {
                self.issues
                    .error(format!("object {number} occurs twice in the outline"));
                return;
            }
            if depth > MAX_DEPTH {
                self.issues.error("the outline is nested too deeply");
                return;
            }
            let Some(item) = node(target) else {
                self.issues.error(format!(
                    "object {number} of the outline is not a dictionary"
                ));
                return;
            };
            if file
                .get(item, "Title")
                .and_then(PdfValue::as_bytes)
                .is_none()
            {
                self.issues.error(format!(
                    "the outline item {number} has no /Title (table 153)"
                ));
            }
            for (key, expected) in [("Parent", Some(parent)), ("Prev", previous)] {
                if item.get(key).and_then(reference) != expected {
                    self.issues.error(format!(
                        "/{key} of the outline item {number} does not fit its place"
                    ));
                }
            }
            if let Some(destination) = item.get("Dest") {
                let what = format!("the outline item {number}");
                self.check_destination(destination, catalog, &what);
            }
            if item.get("First").is_some() {
                self.check_outline_level(target, catalog, depth + 1, seen);
            }
            previous = Some(target);
            next = item.get("Next").and_then(reference);
        }
        if previous != last {
            self.issues.error(format!(
                "/Last of object {} is not the last of its outline items",
                parent.number()
            ));
        }
    }

    fn check_metadata(&mut self, metadata: &PdfValue) {
        let Some(stream) = self.file.stream(metadata) else {
            self.issues
                .error("/Metadata of the catalog does not refer to a stream");
            return;
        };
        if self.file.locked {
            return;
        }
        if let Ok(Some(packet)) = self.file.decode(stream) {
            let checked = String::from_utf8(packet)
                .map_err(|error| error.to_string())
                .and_then(|text| Packet::parse(&text).map_err(|error| error.to_string()));
            if let Err(message) = checked {
                self.issues
                    .error(format!("the metadata of the document: {message}"));
            }
        }
    }
}

fn reference(value: &PdfValue) -> Option<ObjectRef> {
    match value {
        PdfValue::Reference(target) => Some(*target),
        _ => None,
    }
}

fn is_reference(dict: &PdfDict, key: &str) -> bool {
    dict.get(key).and_then(reference).is_some()
}

fn type_of(dict: &PdfDict) -> Option<&str> {
    dict.get("Type").and_then(PdfValue::as_name)
}

#[cfg(test)]
mod tests;
