//! PDF structure parser
//!
//! Parses the PDF object model: indirect objects, cross-reference table,
//! page tree, and resource dictionaries.

mod lexer;
mod xref;

pub(crate) use lexer::{
    decode_name, find, read_hex_string, read_literal_string, regular_len,
    skip_whitespace_and_comments, RawParser,
};

use crate::diagnostics::{Diagnostic, DiagnosticKind, Diagnostics};
use crate::error::{PdfRenderError, Result};
use crate::filters::{FilterSpec, ImageCodec, Predictor};
use crate::limits::Limits;
use std::collections::{HashMap, HashSet};
use xref::{WorkBudget, XrefEntry};

// ---------------------------------------------------------------------------
// PDF Object model
// ---------------------------------------------------------------------------

/// A PDF object
#[derive(Debug, Clone)]
pub enum PdfObject {
    Null,
    Boolean(bool),
    Integer(i64),
    Real(f64),
    String(Vec<u8>),
    Name(String),
    Array(Vec<PdfObject>),
    Dictionary(PdfDictionary),
    Stream(PdfDictionary, Vec<u8>),
    /// Indirect reference: (object_number, generation)
    Reference(u32, u16),
}

impl PdfObject {
    pub fn as_integer(&self) -> Option<i64> {
        match self {
            PdfObject::Integer(n) => Some(*n),
            PdfObject::Real(f) => Some(*f as i64),
            _ => None,
        }
    }

    pub fn as_real(&self) -> Option<f64> {
        match self {
            PdfObject::Real(f) => Some(*f),
            PdfObject::Integer(n) => Some(*n as f64),
            _ => None,
        }
    }

    pub fn as_name(&self) -> Option<&str> {
        match self {
            PdfObject::Name(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_str_bytes(&self) -> Option<&[u8]> {
        match self {
            PdfObject::String(b) => Some(b.as_slice()),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[PdfObject]> {
        match self {
            PdfObject::Array(a) => Some(a.as_slice()),
            _ => None,
        }
    }

    pub fn as_dict(&self) -> Option<&PdfDictionary> {
        match self {
            PdfObject::Dictionary(d) => Some(d),
            PdfObject::Stream(d, _) => Some(d),
            _ => None,
        }
    }

    pub fn as_reference(&self) -> Option<(u32, u16)> {
        match self {
            PdfObject::Reference(n, g) => Some((*n, *g)),
            _ => None,
        }
    }
}

/// A PDF dictionary mapping names to objects
#[derive(Debug, Clone, Default)]
pub struct PdfDictionary(pub HashMap<String, PdfObject>);

impl PdfDictionary {
    pub fn get(&self, key: &str) -> Option<&PdfObject> {
        self.0.get(key)
    }

    pub fn get_integer(&self, key: &str) -> Option<i64> {
        self.get(key)?.as_integer()
    }

    pub fn get_real(&self, key: &str) -> Option<f64> {
        self.get(key)?.as_real()
    }

    pub fn get_name(&self, key: &str) -> Option<&str> {
        self.get(key)?.as_name()
    }

    pub fn get_array(&self, key: &str) -> Option<&[PdfObject]> {
        self.get(key)?.as_array()
    }
}

// ---------------------------------------------------------------------------
// Object table
// ---------------------------------------------------------------------------

/// Longest chain of references to references that is followed
const MAX_REFERENCE_HOPS: usize = 32;

/// Repeated or dangling references that a damaged page tree may have
const MAX_SURPLUS_KIDS: usize = 10_000;

/// The indirect objects of a document.
///
/// Any value in a PDF may be an indirect reference (ISO 32000-1 §7.3.10), so
/// dictionary entries are read through these accessors, not directly.
#[derive(Debug, Default)]
pub(crate) struct Objects(HashMap<u32, PdfObject>);

impl Objects {
    /// Follow references. `None` if one leads to a missing object or a loop.
    pub(crate) fn resolve<'a>(&'a self, object: &'a PdfObject) -> Option<&'a PdfObject> {
        let mut current = object;
        for _ in 0..MAX_REFERENCE_HOPS {
            match current {
                PdfObject::Reference(number, _) => current = self.0.get(number)?,
                other => return Some(other),
            }
        }
        None
    }

    /// Number of the object that a reference finally leads to
    fn target_number(&self, object: &PdfObject) -> Option<u32> {
        let mut current = object;
        let mut target = None;
        for _ in 0..MAX_REFERENCE_HOPS {
            let PdfObject::Reference(number, _) = current else {
                return target;
            };
            target = Some(*number);
            current = self.0.get(number)?;
        }
        None
    }

    /// Resolved entry of a dictionary; a null entry counts as absent.
    pub(crate) fn get<'a>(&'a self, dict: &'a PdfDictionary, key: &str) -> Option<&'a PdfObject> {
        self.resolve(dict.get(key)?)
            .filter(|object| !matches!(object, PdfObject::Null))
    }

    pub(crate) fn dict<'a>(
        &'a self,
        dict: &'a PdfDictionary,
        key: &str,
    ) -> Option<&'a PdfDictionary> {
        self.get(dict, key)?.as_dict()
    }

    pub(crate) fn array<'a>(
        &'a self,
        dict: &'a PdfDictionary,
        key: &str,
    ) -> Option<&'a [PdfObject]> {
        self.get(dict, key)?.as_array()
    }

    pub(crate) fn name<'a>(&'a self, dict: &'a PdfDictionary, key: &str) -> Option<&'a str> {
        self.get(dict, key)?.as_name()
    }

    pub(crate) fn integer(&self, dict: &PdfDictionary, key: &str) -> Option<i64> {
        self.get(dict, key)?.as_integer()
    }

    pub(crate) fn real(&self, dict: &PdfDictionary, key: &str) -> Option<f64> {
        self.get(dict, key)?.as_real()
    }

    /// The filter pipeline described by `/Filter` and `/DecodeParms`
    pub(crate) fn filter_specs(&self, dict: &PdfDictionary) -> Result<Vec<FilterSpec>> {
        let malformed = || PdfRenderError::Parse("malformed stream /Filter".to_string());
        if self.get(dict, "F").is_some() {
            return Err(PdfRenderError::Unsupported(
                "stream data in an external file".to_string(),
            ));
        }
        let names: Vec<&str> = match dict.get("Filter") {
            None | Some(PdfObject::Null) => return Ok(Vec::new()),
            Some(filter) => match self.resolve(filter) {
                Some(PdfObject::Name(name)) => vec![name.as_str()],
                Some(PdfObject::Array(filters)) => filters
                    .iter()
                    .map(|f| self.resolve(f).and_then(PdfObject::as_name))
                    .collect::<Option<_>>()
                    .ok_or_else(malformed)?,
                _ => return Err(malformed()),
            },
        };
        let parms = self
            .get(dict, "DecodeParms")
            .or_else(|| self.get(dict, "DP"));
        names
            .iter()
            .enumerate()
            .map(|(i, name)| {
                let parms = match parms {
                    Some(PdfObject::Array(list)) => list.get(i).and_then(|p| self.resolve(p)),
                    // A single dictionary belongs to a single filter.
                    Some(other) if i == 0 => Some(other),
                    _ => None,
                };
                let mut predictor = Predictor::default();
                if let Some(parms) = parms.and_then(PdfObject::as_dict) {
                    for (key, field) in [
                        ("Predictor", &mut predictor.predictor),
                        ("Colors", &mut predictor.colors),
                        ("BitsPerComponent", &mut predictor.bits_per_component),
                        ("Columns", &mut predictor.columns),
                    ] {
                        if let Some(value) = self.integer(parms, key) {
                            *field = value;
                        }
                    }
                }
                Ok(FilterSpec {
                    name: (*name).to_string(),
                    predictor,
                })
            })
            .collect()
    }
}

// ---------------------------------------------------------------------------
// PDF document structure
// ---------------------------------------------------------------------------

/// A parsed PDF page
#[derive(Debug, Clone)]
pub struct PdfPage {
    /// Page number (0-indexed)
    pub index: usize,
    /// Media box in default user space: lower-left x, lower-left y,
    /// upper-right x, upper-right y
    pub media_box: [f64; 4],
    /// Visible region: the crop box, limited to the media box
    pub crop_box: [f64; 4],
    /// Clockwise rotation for display: 0, 90, 180 or 270 degrees
    pub rotate: u16,
    /// Size of a default user space unit in 1/72 inch
    pub user_unit: f64,
    /// Raw content stream bytes (decompressed)
    pub content: Vec<u8>,
    /// Resources dictionary
    pub resources: PdfDictionary,
    /// Problems found while the page was read
    pub diagnostics: Vec<Diagnostic>,
}

/// A page tree leaf. The attributes that a page inherits (ISO 32000-1
/// §7.7.3.4) are recorded as the number of the node that supplies them.
#[derive(Debug, Clone, Copy)]
struct PageNode {
    number: u32,
    media_box: Option<u32>,
    crop_box: Option<u32>,
    resources: Option<u32>,
    rotate: Option<u32>,
}

/// An embedded font program
#[derive(Debug)]
pub(crate) enum FontFile {
    /// TrueType or OpenType data
    Sfnt(Vec<u8>),
    /// A format that is not supported
    Unsupported(String),
}

/// Parsed PDF document
pub struct PdfDocument {
    /// All indirect objects: key = object_number
    objects: Objects,
    /// Object number of the document catalog
    catalog: u32,
    /// Pages in document order
    pages: Vec<PageNode>,
    limits: Limits,
    /// Problems found while the document was parsed
    diagnostics: Vec<Diagnostic>,
}

impl PdfDocument {
    /// Parse a PDF from bytes, with default [`Limits`]
    pub fn from_bytes(data: &[u8]) -> Result<Self> {
        Self::from_bytes_with_limits(data, Limits::default())
    }

    /// Parse a PDF from bytes
    pub fn from_bytes_with_limits(data: &[u8], limits: Limits) -> Result<Self> {
        if !data.starts_with(b"%PDF-") {
            return Err(PdfRenderError::Parse("Not a PDF file".to_string()));
        }
        let diagnostics = Diagnostics::default();
        let mut budget = WorkBudget::for_file(data.len());
        let xref = xref::read(data, &limits, &mut budget)?;
        for issue in &xref.issues {
            diagnostics.malformed(issue.clone());
        }

        let objects = load_objects(data, &xref.entries, &limits, &mut budget, &diagnostics)?;
        let has_compressed = xref.entries.values().any(|e| *e == XrefEntry::Compressed);
        // Objects missing from the table are most likely in object streams.
        let explain = |error: PdfRenderError| {
            if has_compressed {
                PdfRenderError::Unsupported(format!("object streams ({error})"))
            } else {
                error
            }
        };
        let catalog = find_catalog(&objects, &xref.trailer, &diagnostics).map_err(explain)?;
        let pages = collect_pages(&objects, catalog, &diagnostics).map_err(explain)?;

        Ok(PdfDocument {
            objects,
            catalog,
            pages,
            limits,
            diagnostics: diagnostics.into_vec(),
        })
    }

    /// Problems found while the document was parsed
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    /// The limits in effect
    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    pub(crate) fn objects(&self) -> &Objects {
        &self.objects
    }

    /// Number of pages in the document
    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    /// Get a parsed page by 0-based index
    pub fn get_page(&self, index: usize) -> Result<PdfPage> {
        let node = self
            .pages
            .get(index)
            .ok_or(PdfRenderError::PageNotFound(index, self.pages.len()))?;
        let page_dict = self.node_dict(node.number)?;
        let diagnostics = Diagnostics::default();

        let media_box = match node.media_box {
            Some(number) => self.get_rectangle(self.node_dict(number)?, "MediaBox")?,
            None => return Err(PdfRenderError::Parse("Page missing MediaBox".to_string())),
        };
        let crop_box = match node.crop_box {
            Some(number) => {
                let crop = self.get_rectangle(self.node_dict(number)?, "CropBox")?;
                intersect(media_box, crop).unwrap_or_else(|| {
                    diagnostics.malformed("the CropBox is outside of the MediaBox");
                    media_box
                })
            }
            None => media_box,
        };
        let rotate = match node.rotate {
            Some(number) => {
                let angle = self.objects.integer(self.node_dict(number)?, "Rotate");
                match angle.map(|a| a.rem_euclid(360)) {
                    Some(a @ (0 | 90 | 180 | 270)) => a as u16,
                    _ => {
                        diagnostics.malformed("/Rotate is not a multiple of 90");
                        0
                    }
                }
            }
            None => 0,
        };
        let user_unit = match self.objects.get(page_dict, "UserUnit") {
            None => 1.0,
            Some(value) => match value.as_real() {
                Some(unit) if unit > 0.0 => unit,
                _ => {
                    diagnostics.malformed("/UserUnit is not a positive number");
                    1.0
                }
            },
        };
        let resources = match node.resources {
            Some(number) => {
                let dict = self.objects.dict(self.node_dict(number)?, "Resources");
                if dict.is_none() {
                    diagnostics.malformed("/Resources is not a dictionary");
                }
                dict.cloned().unwrap_or_default()
            }
            None => PdfDictionary::default(),
        };
        if self.has_annotation_appearance(page_dict) {
            diagnostics.unsupported("annotation appearance streams are not drawn");
        }
        let content = self.get_page_content(page_dict, &diagnostics)?;

        Ok(PdfPage {
            index,
            media_box,
            crop_box,
            rotate,
            user_unit,
            content,
            resources,
            diagnostics: diagnostics.into_vec(),
        })
    }

    /// Resolve an indirect reference to an object
    pub fn resolve<'a>(&'a self, obj: &'a PdfObject) -> Option<&'a PdfObject> {
        self.objects.resolve(obj)
    }

    fn node_dict(&self, number: u32) -> Result<&PdfDictionary> {
        self.objects
            .0
            .get(&number)
            .and_then(PdfObject::as_dict)
            .ok_or_else(|| PdfRenderError::Parse(format!("Object {number} is not a dictionary")))
    }

    /// Read a rectangle, given by any two diagonally opposite corners
    /// (ISO 32000-1 §7.9.5)
    fn get_rectangle(&self, dict: &PdfDictionary, key: &str) -> Result<[f64; 4]> {
        let malformed = || PdfRenderError::Parse(format!("malformed /{key}"));
        let array = self.objects.array(dict, key).ok_or_else(malformed)?;
        let mut corners = [0.0f64; 4];
        for (i, corner) in corners.iter_mut().enumerate() {
            *corner = array
                .get(i)
                .and_then(|value| self.resolve(value))
                .and_then(PdfObject::as_real)
                .ok_or_else(malformed)?;
        }
        let [x0, y0, x1, y1] = corners;
        if x0 == x1 || y0 == y1 {
            return Err(PdfRenderError::Parse(format!("/{key} is empty")));
        }
        Ok([x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)])
    }

    fn has_annotation_appearance(&self, page_dict: &PdfDictionary) -> bool {
        const HIDDEN: i64 = 1 << 1;
        self.objects
            .array(page_dict, "Annots")
            .unwrap_or(&[])
            .iter()
            .filter_map(|annotation| self.resolve(annotation)?.as_dict())
            .any(|annotation| {
                self.objects.get(annotation, "AP").is_some()
                    && self.objects.integer(annotation, "F").unwrap_or(0) & HIDDEN == 0
            })
    }

    /// Decode and concatenate the content streams of a page
    fn get_page_content(
        &self,
        page_dict: &PdfDictionary,
        diagnostics: &Diagnostics,
    ) -> Result<Vec<u8>> {
        let limit = self.limits.max_decoded_stream_bytes;
        let parts = match page_dict.get("Contents") {
            None | Some(PdfObject::Null) => return Ok(Vec::new()),
            Some(contents) => match self.resolve(contents) {
                Some(PdfObject::Array(parts)) => parts.as_slice(),
                Some(PdfObject::Stream(dict, raw)) => return self.decode_stream_data(dict, raw),
                _ => {
                    return Err(PdfRenderError::Parse(
                        "page /Contents is not a stream".to_string(),
                    ))
                }
            },
        };
        let mut combined = Vec::new();
        // A stream may be listed again, also through references to references;
        // it is decoded only once.
        let mut decoded: HashMap<u32, std::ops::Range<usize>> = HashMap::new();
        for part in parts {
            let number = self.objects.target_number(part);
            let start = combined.len();
            if let Some(range) = number.and_then(|n| decoded.get(&n)).cloned() {
                combined.extend_from_within(range);
            } else if let Some(PdfObject::Stream(dict, raw)) = self.resolve(part) {
                combined.append(&mut self.decode_stream_data(dict, raw)?);
                if let Some(number) = number {
                    decoded.insert(number, start..combined.len());
                }
            } else {
                diagnostics.malformed("an element of /Contents is not a stream");
            }
            // Tokens do not continue across streams (§7.8.2).
            combined.push(b' ');
            if combined.len() > limit {
                return Err(PdfRenderError::LimitExceeded(format!(
                    "page content is larger than {limit} bytes"
                )));
            }
        }
        Ok(combined)
    }

    /// Decode stream data that is not an image
    pub(crate) fn decode_stream_data(&self, dict: &PdfDictionary, raw: &[u8]) -> Result<Vec<u8>> {
        self.decode_counted(dict, raw, &mut 0)
    }

    fn decode_counted(
        &self,
        dict: &PdfDictionary,
        raw: &[u8],
        work: &mut usize,
    ) -> Result<Vec<u8>> {
        match self.decode_image_data(dict, raw, work)? {
            (data, None) => Ok(data),
            (_, Some(ImageCodec::Jpeg)) => Err(PdfRenderError::Unsupported(
                "DCTDecode on a stream that is not an image".to_string(),
            )),
        }
    }

    /// Decode stream data up to an image format, if the pipeline ends with one.
    /// The bytes read and written are added to `work`, also in case of an error.
    pub(crate) fn decode_image_data(
        &self,
        dict: &PdfDictionary,
        raw: &[u8],
        work: &mut usize,
    ) -> Result<(Vec<u8>, Option<ImageCodec>)> {
        let specs = self.objects.filter_specs(dict)?;
        let decoded =
            crate::filters::decode(&specs, raw, self.limits.max_decoded_stream_bytes, work)?;
        Ok((decoded.data, decoded.codec))
    }

    /// Decode (decompress) a stream object
    pub fn decode_stream(&self, obj_num: u32) -> Result<Vec<u8>> {
        match self.resolve(&PdfObject::Reference(obj_num, 0)) {
            Some(PdfObject::Stream(dict, raw)) => self.decode_stream_data(dict, raw),
            _ => Err(PdfRenderError::Parse(format!(
                "Object {} is not a stream",
                obj_num
            ))),
        }
    }

    /// Decode the stream in a dictionary entry; `None` if there is no stream.
    /// The effort is added to `work`.
    pub(crate) fn decode_stream_entry(
        &self,
        dict: &PdfDictionary,
        key: &str,
        work: &mut usize,
    ) -> Option<Result<Vec<u8>>> {
        match self.objects.get(dict, key)? {
            PdfObject::Stream(dict, raw) => Some(self.decode_counted(dict, raw, work)),
            _ => None,
        }
    }

    /// Retrieve and decode the PDF catalog's `/Metadata` stream, if present.
    ///
    /// Returns the raw (decoded) bytes of the XMP metadata stream, or `None`
    /// if the catalog has no `/Metadata` entry or the referenced stream cannot
    /// be decoded.
    pub fn get_metadata_stream(&self) -> Option<Vec<u8>> {
        let catalog = self.node_dict(self.catalog).ok()?;
        self.decode_stream_entry(catalog, "Metadata", &mut 0)?
            .map_err(|e| log::warn!("PDF renderer: the /Metadata stream cannot be read: {e}"))
            .ok()
    }

    /// Look up a font resource by name
    pub fn get_font(&self, resources: &PdfDictionary, name: &str) -> Option<PdfDictionary> {
        self.font_dict(resources, name).cloned()
    }

    /// Like [`Self::get_font`], without copying the dictionary, which can be
    /// large
    pub(crate) fn font_dict<'a>(
        &'a self,
        resources: &'a PdfDictionary,
        name: &str,
    ) -> Option<&'a PdfDictionary> {
        let fonts = self.objects.dict(resources, "Font")?;
        self.objects.dict(fonts, name)
    }

    /// Get the dictionary and the encoded data of an XObject by resource name
    pub(crate) fn get_xobject<'a>(
        &'a self,
        resources: &'a PdfDictionary,
        name: &str,
    ) -> Option<(&'a PdfDictionary, &'a [u8])> {
        let xobjects = self.objects.dict(resources, "XObject")?;
        match self.objects.get(xobjects, name)? {
            PdfObject::Stream(dict, raw) => Some((dict, raw)),
            _ => None,
        }
    }

    /// Get the embedded font program, if there is one. The effort is added to
    /// `work`.
    pub(crate) fn get_font_file(
        &self,
        descriptor: &PdfDictionary,
        work: &mut usize,
    ) -> Result<Option<FontFile>> {
        if let Some(data) = self.decode_stream_entry(descriptor, "FontFile2", work) {
            return data.map(|data| Some(FontFile::Sfnt(data)));
        }
        if let Some(PdfObject::Stream(dict, raw)) = self.objects.get(descriptor, "FontFile3") {
            return match self.objects.name(dict, "Subtype") {
                Some("OpenType") => {
                    let data = self.decode_counted(dict, raw, work)?;
                    Ok(Some(FontFile::Sfnt(data)))
                }
                subtype => Ok(Some(FontFile::Unsupported(format!(
                    "embedded font program of type {}",
                    crate::diagnostics::printable(subtype.unwrap_or("unknown"))
                )))),
            };
        }
        if self.objects.get(descriptor, "FontFile").is_some() {
            return Ok(Some(FontFile::Unsupported(
                "embedded Type 1 font program".to_string(),
            )));
        }
        Ok(None)
    }

    /// Resolve a descendant font dictionary (for Type0 / composite fonts)
    pub fn get_descendant_font(&self, font_dict: &PdfDictionary) -> Option<PdfDictionary> {
        self.descendant_font_dict(font_dict).cloned()
    }

    /// Like [`Self::get_descendant_font`], without copying
    pub(crate) fn descendant_font_dict<'a>(
        &'a self,
        font_dict: &'a PdfDictionary,
    ) -> Option<&'a PdfDictionary> {
        let first = self.objects.array(font_dict, "DescendantFonts")?.first()?;
        self.resolve(first)?.as_dict()
    }

    /// Get FontDescriptor from a font dict
    pub fn get_font_descriptor(&self, font_dict: &PdfDictionary) -> Option<PdfDictionary> {
        self.objects.dict(font_dict, "FontDescriptor").cloned()
    }
}

/// Parse every object that the cross-reference table lists
fn load_objects(
    data: &[u8],
    entries: &HashMap<u32, XrefEntry>,
    limits: &Limits,
    budget: &mut WorkBudget,
    diagnostics: &Diagnostics,
) -> Result<Objects> {
    let mut numbers: Vec<u32> = entries.keys().copied().collect();
    numbers.sort_unstable();

    let mut objects = HashMap::new();
    let mut values_left = limits.max_object_values;
    for number in numbers {
        let offset = match entries.get(&number) {
            Some(XrefEntry::InUse(offset)) => *offset,
            Some(XrefEntry::Compressed) => {
                diagnostics.unsupported("objects stored in object streams are not read");
                continue;
            }
            _ => continue,
        };
        if offset >= data.len() {
            diagnostics.malformed(format!("object {number}: its offset is beyond the file"));
            continue;
        }
        let mut parser = RawParser::new(data, limits)
            .at(offset)
            .with_entries(entries)
            .with_value_budget(values_left);
        let parsed = parser.parse_indirect_object();
        budget.spend(parser.pos().saturating_sub(offset) + parser.scanned())?;
        values_left = parser.values_left();
        for issue in parser.take_issues() {
            diagnostics.malformed(format!("object {number}: {issue}"));
        }
        match parsed {
            Ok((found, object)) if found == i64::from(number) => {
                objects.insert(number, object);
            }
            Ok((found, _)) => diagnostics.malformed(format!(
                "object {number}: the cross-reference entry points to object {found}"
            )),
            Err(e @ PdfRenderError::LimitExceeded(_)) => return Err(e),
            Err(e) => diagnostics.malformed(format!("object {number}: {e}")),
        }
    }
    Ok(Objects(objects))
}

/// Find the document catalog: `/Root` of the trailer, or else the first object
/// of type Catalog.
fn find_catalog(
    objects: &Objects,
    trailer: &PdfDictionary,
    diagnostics: &Diagnostics,
) -> Result<u32> {
    let root = trailer.get("Root").and_then(PdfObject::as_reference);
    if let Some((number, _)) = root {
        let is_dictionary = objects
            .0
            .get(&number)
            .is_some_and(|object| object.as_dict().is_some());
        if is_dictionary {
            return Ok(number);
        }
    }
    let found = objects
        .0
        .iter()
        .filter(|(_, object)| {
            object
                .as_dict()
                .is_some_and(|dict| objects.name(dict, "Type") == Some("Catalog"))
        })
        .map(|(number, _)| *number)
        .min()
        .ok_or_else(|| PdfRenderError::Parse("Catalog not found".to_string()))?;
    diagnostics.malformed("the trailer does not lead to the document catalog");
    Ok(found)
}

/// Walk the page tree in document order
fn collect_pages(
    objects: &Objects,
    catalog: u32,
    diagnostics: &Diagnostics,
) -> Result<Vec<PageNode>> {
    let missing = || PdfRenderError::Parse("Catalog missing Pages".to_string());
    let catalog = objects
        .0
        .get(&catalog)
        .and_then(PdfObject::as_dict)
        .ok_or_else(missing)?;
    let (root, _) = catalog
        .get("Pages")
        .and_then(PdfObject::as_reference)
        .ok_or_else(missing)?;

    let mut pages = Vec::new();
    let mut visited = HashSet::new();
    let mut declared_count = 0;
    // In a tree, each node has one parent. Nodes that share a /Kids array would
    // otherwise add its elements again and again.
    let mut kids_left = objects.0.len().saturating_add(MAX_SURPLUS_KIDS);
    // An explicit stack: the depth of the tree is up to the file.
    let mut pending = vec![PageNode {
        number: root,
        media_box: None,
        crop_box: None,
        resources: None,
        rotate: None,
    }];
    while let Some(mut node) = pending.pop() {
        let number = node.number;
        if !visited.insert(number) {
            diagnostics.malformed(format!("object {number} occurs twice in the page tree"));
            continue;
        }
        let Some(dict) = objects.0.get(&number).and_then(PdfObject::as_dict) else {
            diagnostics.malformed(format!("page tree node {number} is missing"));
            continue;
        };
        for (key, source) in [
            ("MediaBox", &mut node.media_box),
            ("CropBox", &mut node.crop_box),
            ("Resources", &mut node.resources),
            ("Rotate", &mut node.rotate),
        ] {
            if objects.get(dict, key).is_some() {
                *source = Some(number);
            }
        }
        if number == root {
            declared_count = objects.integer(dict, "Count").unwrap_or(0);
        }
        let kids = objects.array(dict, "Kids");
        let is_page = match objects.name(dict, "Type") {
            Some("Page") => true,
            Some("Pages") => false,
            _ => kids.is_none(),
        };
        if is_page {
            pages.push(node);
            continue;
        }
        let Some(kids) = kids else {
            diagnostics.malformed(format!("page tree node {number} has no /Kids"));
            continue;
        };
        kids_left = kids_left.checked_sub(kids.len()).ok_or_else(|| {
            PdfRenderError::LimitExceeded(
                "the page tree has far more references than the document has objects".to_string(),
            )
        })?;
        for kid in kids.iter().rev() {
            match kid.as_reference() {
                Some((number, _)) => pending.push(PageNode { number, ..node }),
                None => diagnostics.malformed("a page tree kid is not a reference"),
            }
        }
    }

    if pages.is_empty() && declared_count > 0 {
        return Err(PdfRenderError::Parse(format!(
            "the page tree declares {declared_count} page(s) but none can be read"
        )));
    }
    if pages.is_empty() {
        diagnostics.malformed("the document has no pages");
    } else if usize::try_from(declared_count) != Ok(pages.len()) {
        diagnostics.add(Diagnostic::new(
            DiagnosticKind::Malformed,
            format!(
                "the page tree declares {declared_count} page(s) but {} can be read",
                pages.len()
            ),
        ));
    }
    Ok(pages)
}

fn intersect(a: [f64; 4], b: [f64; 4]) -> Option<[f64; 4]> {
    let [x0, y0, x1, y1] = [
        a[0].max(b[0]),
        a[1].max(b[1]),
        a[2].min(b[2]),
        a[3].min(b[3]),
    ];
    (x0 < x1 && y0 < y1).then_some([x0, y0, x1, y1])
}

#[cfg(test)]
mod tests;
