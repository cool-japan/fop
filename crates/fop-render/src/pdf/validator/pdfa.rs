//! The rules of PDF/A (ISO 19005-1, -2 and -3, levels B and U)
//!
//! They are written from the clauses of the standards and not from what this crate writes, so
//! that a mistake there is found here. Things that this crate never writes are not examined:
//! forms (AcroForm, XFA), signatures, simple fonts with an embedded program, Type 3 fonts, CMaps
//! in the file, halftones, optional content, and the limit for the number of objects.

mod bytes;
mod content;
mod fonts;
mod metadata;

use std::collections::{HashMap, HashSet};

use super::content::operand_count;
use super::file::{Object, PdfFile, Stream};
use crate::pdf::compliance::PdfALevel;
use crate::pdf::document::object::{ObjectRef, PdfDict, PdfValue};
pub(super) use fonts::unicode_map;
use fonts::FontUse;

/// Defines the rules with their clauses in parts 1, 2 and 3; an empty one is for a part that
/// has no such rule.
macro_rules! rules {
    ($($(#[$doc:meta])* $name:ident: $first:literal, $second:literal, $third:literal;)*) => {
        /// A rule of ISO 19005
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub(super) enum Rule { $($(#[$doc])* $name,)* }

        impl Rule {
            #[cfg(test)]
            pub(super) const ALL: &'static [Self] = &[$(Self::$name,)*];

            /// The clauses by part
            const fn clauses(self) -> [&'static str; 3] {
                match self { $(Self::$name => [$first, $second, $third],)* }
            }
        }
    };
}

rules! {
    /// The first line, and a comment with bytes above 127 after it
    Header: "6.1.2", "6.1.2", "6.1.2";
    /// `/ID` in the trailer
    FileId: "6.1.3", "6.1.3", "6.1.3";
    /// No encryption
    Encryption: "6.1.3", "6.1.3", "6.1.3";
    /// Nothing after the last `%%EOF`
    End: "6.1.3", "6.1.3", "6.1.3";
    /// No object streams and cross-reference streams, which PDF 1.4 does not have
    ObjectStream: "6.1.4", "", "";
    /// White space in the cross-reference table
    Table: "6.1.4", "6.1.4", "6.1.4";
    /// An even number of hexadecimal digits in a string
    HexString: "6.1.6", "6.1.6", "6.1.6";
    /// Line ends around the data of a stream
    StreamLayout: "6.1.7", "6.1.7.1", "6.1.7.1";
    /// No stream in another file
    StreamFile: "6.1.7", "6.1.7.1", "6.1.7.1";
    /// Line ends and spaces around an object
    ObjectLayout: "6.1.8", "6.1.9", "6.1.9";
    /// Only filters of the standard without LZW and encryption
    Filter: "6.1.10", "6.1.7.2", "6.1.7.2";
    /// The same for images in the content
    InlineFilter: "6.1.10", "6.1.10", "6.1.10";
    LongString: "6.1.12", "6.1.13", "6.1.13";
    LongName: "6.1.12", "6.1.13", "6.1.13";
    LongArray: "6.1.12", "", "";
    LargeDictionary: "6.1.12", "", "";
    LargeNumber: "6.1.12", "6.1.13", "6.1.13";
    NestedStates: "6.1.12", "6.1.13", "6.1.13";
    PageSize: "", "6.1.13", "6.1.13";
    /// No embedded files at all, or only files of PDF/A
    EmbeddedFile: "6.1.11", "6.8", "";
    /// `/F` and `/UF` for embedded files
    FileName: "", "6.8", "6.8";
    /// `/AFRelationship`
    FileRelationship: "", "", "6.8";
    /// The document or a part of it has the file in `/AF`.
    AssociatedFile: "", "", "6.8";
    /// The MIME type of an embedded file
    FileType: "", "", "6.8";
    OptionalContent: "6.1.13", "", "";
    /// The output intent with its profile
    OutputIntent: "6.2.2", "6.2.3", "6.2.3";
    /// ICC profiles of colour spaces
    Profile: "6.2.3.2", "6.2.4.2", "6.2.4.2";
    /// Device colours only of the kind of the output intent
    DeviceColor: "6.2.3.3", "6.2.4.3", "6.2.4.3";
    /// No alternates, no OPI, no interpolation
    ImageKeys: "6.2.4", "6.2.8", "6.2.8";
    /// 16 bits for a sample came with PDF 1.5.
    ImageBits: "5", "", "";
    /// No OPI and no PostScript in forms
    FormKeys: "6.2.5", "6.2.9", "6.2.9";
    /// No content from other files
    ReferenceForm: "6.2.6", "6.2.9", "6.2.9";
    PostScript: "6.2.7", "6.2.9", "6.2.9";
    /// No transfer functions
    TransferFunction: "6.2.8", "6.2.5", "6.2.5";
    RenderingIntent: "6.2.9", "6.2.6", "6.2.6";
    /// Only operators of the standard, even between `BX` and `EX`
    Operator: "6.2.10", "6.2.2", "6.2.2";
    FontDictionary: "6.3.2", "6.2.11.2", "6.2.11.2";
    CidSystem: "6.3.3.1", "6.2.11.3.1", "6.2.11.3.1";
    CidToGid: "6.3.3.2", "6.2.11.3.2", "6.2.11.3.2";
    CMap: "6.3.3.3", "6.2.11.3.3", "6.2.11.3.3";
    FontEmbedded: "6.3.4", "6.2.11.4.1", "6.2.11.4.1";
    /// The program has all glyphs that are used.
    Glyph: "6.3.5", "6.2.11.4.1", "6.2.11.4.1";
    CidSet: "6.3.5", "6.2.11.4.2", "6.2.11.4.2";
    Widths: "6.3.6", "6.2.11.5", "6.2.11.5";
    /// Every code has a text (levels A and U).
    Unicode: "6.3.8", "6.2.11.7.2", "6.2.11.7.2";
    Notdef: "", "6.2.11.8", "6.2.11.8";
    SoftMask: "6.4", "", "";
    Group: "6.4", "", "";
    /// None but `Normal`, or only those of ISO 32000-1
    BlendMode: "6.4", "6.2.10", "6.2.10";
    Opacity: "6.4", "", "";
    /// The space in which the colours of a page are mixed is known.
    BlendingSpace: "", "6.2.10", "6.2.10";
    AnnotationType: "6.5.2", "6.3.1", "6.3.1";
    /// Annotations are printed and not hidden.
    AnnotationFlags: "6.5.3", "6.3.2", "6.3.2";
    AnnotationOpacity: "6.5.3", "", "";
    Appearance: "6.5.3", "6.3.3", "6.3.3";
    Action: "6.6.1", "6.5.1", "6.5.1";
    /// No actions that an event starts
    Trigger: "6.6.2", "6.5.2", "6.5.2";
    /// The packet of the document, which part 1 wants without a filter
    Metadata: "6.7.2", "6.6.2.1", "6.6.2.1";
    InfoAgreement: "6.7.3", "", "";
    /// No `bytes` and `encoding` in the header of a packet
    PacketHeader: "6.7.5", "6.6.2.1", "6.6.2.1";
    /// Properties that no schema describes
    ExtensionSchema: "6.7.8", "6.6.2.3", "6.6.2.3";
    /// Values of the type that their schema says
    PropertyType: "6.7.9", "6.6.2.3", "6.6.2.3";
    Identification: "6.7.11", "6.6.4", "6.6.4";
    Presentation: "", "6.10", "6.10";
    Requirements: "", "6.11", "6.11";
}

impl Rule {
    /// The clause that has this rule for a level, if any does
    pub(super) fn clause(self, level: PdfALevel) -> Option<&'static str> {
        if self == Self::Unicode && !level.needs_unicode() {
            return None;
        }
        let clause = self.clauses()[usize::from(level.part()) - 1];
        (!clause.is_empty()).then_some(clause)
    }
}

/// What was found, with the rules that it is against
#[derive(Debug)]
pub(super) struct Violations {
    level: PdfALevel,
    pub found: Vec<(Rule, String)>,
}

impl Violations {
    fn add(&mut self, rule: Rule, message: impl Into<String>) {
        if rule.clause(self.level).is_some() {
            self.found.push((rule, message.into()));
        }
    }

    /// The messages with their clauses
    pub fn messages(self) -> impl Iterator<Item = String> {
        let level = self.level;
        self.found.into_iter().map(move |(rule, message)| {
            let clause = rule.clause(level).unwrap_or_default();
            format!("{message} ({}, {clause})", level.standard())
        })
    }
}

/// Checks whether a file conforms to a level. `data` is what it was read from.
pub(super) fn check(file: &PdfFile, data: &[u8], level: PdfALevel) -> Violations {
    check_embedded(file, data, level, 0)
}

/// The same for a file within `outer` others
fn check_embedded(file: &PdfFile, data: &[u8], level: PdfALevel, outer: usize) -> Violations {
    let mut checker = Checker {
        file,
        level,
        found: Violations {
            level,
            found: Vec::new(),
        },
        intent: None,
        fonts: HashMap::new(),
        seen: HashMap::new(),
        is_transparent: false,
        depth: 0,
        outer,
    };
    checker.check_bytes(data);
    if file.trailer.get("Encrypt").is_some() {
        checker.found.add(Rule::Encryption, "the file is encrypted");
        // Nothing else of it can be known.
        return checker.found;
    }
    checker.check_objects();
    if let Some(catalog) = file.dict(&file.trailer, "Root") {
        checker.check_catalog(catalog);
    }
    checker.found
}

struct Checker<'a> {
    file: &'a PdfFile,
    level: PdfALevel,
    found: Violations,
    /// The colour space of the output intent, such as `RGB `
    intent: Option<[u8; 4]>,
    /// The fonts by the addresses of their dictionaries
    fonts: HashMap<*const PdfDict, FontUse<'a>>,
    /// The content streams that were read, by the addresses of the stream and its resources,
    /// and whether they mix colours
    seen: HashMap<(*const Stream, *const PdfDict), bool>,
    /// Whether the page that is examined mixes colours
    is_transparent: bool,
    /// Number of forms and colour spaces around the one that is examined
    depth: usize,
    /// Number of files around this one
    outer: usize,
}

/// Forms and colour spaces that are deeper within others are not examined.
const MAX_DEPTH: usize = 64;

/// Files within that many others count as not conforming.
const MAX_FILES: usize = 3;

/// Actions that a file may have (part 1, 6.6.1; parts 2 and 3, 6.5.1)
const ACTIONS: [&str; 7] = [
    "GoTo",
    "GoToR",
    "GoToE",
    "Thread",
    "URI",
    "Named",
    "SubmitForm",
];

const NAMED_ACTIONS: [&str; 4] = ["NextPage", "PrevPage", "FirstPage", "LastPage"];

/// Annotations of PDF 1.4 without `FileAttachment`, `Sound` and `Movie` (part 1, 6.5.2)
const FIRST_ANNOTATIONS: [&str; 15] = [
    "Text",
    "Link",
    "FreeText",
    "Line",
    "Square",
    "Circle",
    "Highlight",
    "Underline",
    "Squiggly",
    "StrikeOut",
    "Stamp",
    "Ink",
    "Popup",
    "Widget",
    "PrinterMark",
];

/// The others that parts 2 and 3 allow: those of table 169 of ISO 32000-1 without `3D`,
/// `Sound`, `Screen` and `Movie` (6.3.1)
const LATER_ANNOTATIONS: [&str; 6] = [
    "Polygon",
    "PolyLine",
    "Caret",
    "FileAttachment",
    "TrapNet",
    "Watermark",
];

const INTENTS: [&str; 4] = [
    "RelativeColorimetric",
    "AbsoluteColorimetric",
    "Perceptual",
    "Saturation",
];

/// The modes of ISO 32000-1, 11.3.5, and the old name of `Normal`
const BLEND_MODES: [&str; 17] = [
    "Normal",
    "Compatible",
    "Multiply",
    "Screen",
    "Overlay",
    "Darken",
    "Lighten",
    "ColorDodge",
    "ColorBurn",
    "HardLight",
    "SoftLight",
    "Difference",
    "Exclusion",
    "Hue",
    "Saturation",
    "Color",
    "Luminosity",
];

/// The filters of table 6 of ISO 32000-1 but `LZWDecode` and `Crypt`
const FILTERS: [&str; 8] = [
    "ASCIIHexDecode",
    "ASCII85Decode",
    "FlateDecode",
    "RunLengthDecode",
    "CCITTFaxDecode",
    "JBIG2Decode",
    "DCTDecode",
    "JPXDecode",
];

/// A value that is needed as a list, although a single one may stand for itself
fn one_or_more(value: &PdfValue) -> &[PdfValue] {
    match value {
        PdfValue::Array(items) => items,
        single => std::slice::from_ref(single),
    }
}

impl<'a> Checker<'a> {
    fn name(&self, dict: &'a PdfDict, key: &str) -> Option<&'a str> {
        self.file.get(dict, key).and_then(PdfValue::as_name)
    }

    fn is_true(&self, dict: &'a PdfDict, key: &str) -> bool {
        self.file.get(dict, key) == Some(&PdfValue::Boolean(true))
    }

    /// What can be said about each object alone
    fn check_objects(&mut self) {
        let file = self.file;
        for (number, object) in &file.objects {
            let what = format!("object {number}");
            match object {
                Object::Value(value) => self.check_limits(value, &what),
                Object::Stream(stream) => {
                    for (key, value) in stream.dict.iter() {
                        self.check_name(key, &what);
                        self.check_limits(value, &what);
                    }
                    self.check_stream(&stream.dict, &what);
                }
            }
            if let Object::Value(value) = object {
                self.find_embedded_files(value, Some(ObjectRef::from_parts(*number, 0)));
            }
        }
    }

    fn check_name(&mut self, name: &str, what: &str) {
        if name.len() > 127 {
            let message = format!("{what} has a name of {} bytes", name.len());
            self.found.add(Rule::LongName, message);
        }
    }

    fn check_limits(&mut self, value: &PdfValue, what: &str) {
        let longest = self.level.of_part(65_535, 32_767);
        let largest = self.level.of_part(32_767.0, 3.403e38);
        match value {
            PdfValue::Bytes(bytes) if bytes.len() > longest => {
                let message = format!("{what} has a string of {} bytes", bytes.len());
                self.found.add(Rule::LongString, message);
            }
            PdfValue::Name(name) => self.check_name(name, what),
            PdfValue::Integer(number) if i32::try_from(*number).is_err() => {
                let message = format!("{what} has the integer {number}");
                self.found.add(Rule::LargeNumber, message);
            }
            PdfValue::Real(number) if number.abs() > largest => {
                let message = format!("{what} has the number {number}");
                self.found.add(Rule::LargeNumber, message);
            }
            PdfValue::Array(items) => {
                if items.len() > 8191 {
                    let message = format!("{what} has an array of {} elements", items.len());
                    self.found.add(Rule::LongArray, message);
                }
                for item in items {
                    self.check_limits(item, what);
                }
            }
            PdfValue::Dictionary(dict) => {
                let count = dict.iter().count();
                if count > 4095 {
                    let message = format!("{what} has a dictionary of {count} entries");
                    self.found.add(Rule::LargeDictionary, message);
                }
                for (key, value) in dict.iter() {
                    self.check_name(key, what);
                    self.check_limits(value, what);
                }
            }
            _ => {}
        }
    }

    fn check_stream(&mut self, dict: &'a PdfDict, what: &str) {
        let kind = dict.get("Type").and_then(PdfValue::as_name);
        if matches!(kind, Some("ObjStm" | "XRef")) {
            let message = format!("{what} is a stream of objects or references");
            self.found.add(Rule::ObjectStream, message);
        }
        for key in ["F", "FFilter", "FDecodeParms"] {
            if dict.get(key).is_some() {
                let message = format!("the stream of {what} has /{key}");
                self.found.add(Rule::StreamFile, message);
            }
        }
        if let Some(filters) = self.file.get(dict, "Filter") {
            for filter in one_or_more(filters) {
                let name = self.file.resolve(filter).and_then(PdfValue::as_name);
                let is_allowed = name.is_some_and(|name| FILTERS.contains(&name))
                    // It came with PDF 1.5.
                    && !(self.level.part() == 1 && name == Some("JPXDecode"));
                if !is_allowed {
                    let name = name.unwrap_or("?");
                    let message = format!("the stream of {what} has the filter {name}");
                    self.found.add(Rule::Filter, message);
                }
            }
        }
        match self.name(dict, "Subtype") {
            Some("Image") => self.check_image(dict, what),
            Some("Form") => self.check_form(dict, what),
            Some("PS") => {
                let message = format!("{what} is a program in PostScript");
                self.found.add(Rule::PostScript, message);
            }
            _ => {}
        }
    }

    fn check_image(&mut self, dict: &'a PdfDict, what: &str) {
        for key in ["Alternates", "OPI"] {
            if dict.get(key).is_some() {
                let message = format!("the image {what} has /{key}");
                self.found.add(Rule::ImageKeys, message);
            }
        }
        if self.is_true(dict, "Interpolate") {
            let message = format!("the image {what} is interpolated");
            self.found.add(Rule::ImageKeys, message);
        }
        self.check_intent(self.name(dict, "Intent"), what);
        let bits = self.file.get(dict, "BitsPerComponent");
        if bits.and_then(PdfValue::as_integer) == Some(16) {
            let message = format!("the image {what} has 16 bits for a sample");
            self.found.add(Rule::ImageBits, message);
        }
        if self.is_soft_mask(dict) {
            let message = format!("the image {what} has a soft mask");
            self.found.add(Rule::SoftMask, message);
        }
    }

    /// Whether `/SMask` of an image or a graphics state is a mask
    fn is_soft_mask(&self, dict: &'a PdfDict) -> bool {
        (dict.get("SMask")).is_some_and(|mask| mask.as_name() != Some("None"))
    }

    fn check_form(&mut self, dict: &'a PdfDict, what: &str) {
        if dict.get("OPI").is_some() {
            let message = format!("the form {what} has /OPI");
            self.found.add(Rule::FormKeys, message);
        }
        if dict.get("PS").is_some() || self.name(dict, "Subtype2") == Some("PS") {
            let message = format!("the form {what} has PostScript");
            self.found.add(Rule::PostScript, message);
        }
        if dict.get("Ref").is_some() {
            let message = format!("the form {what} is a reference to another file");
            self.found.add(Rule::ReferenceForm, message);
        }
        if self.is_transparency_group(dict) {
            let message = format!("the form {what} is a transparency group");
            self.found.add(Rule::Group, message);
        }
    }

    fn is_transparency_group(&self, dict: &'a PdfDict) -> bool {
        let group = self.file.dict(dict, "Group");
        group.is_some_and(|group| self.name(group, "S") == Some("Transparency"))
    }

    fn check_intent(&mut self, intent: Option<&str>, what: &str) {
        if let Some(intent) = intent.filter(|intent| !INTENTS.contains(intent)) {
            let message = format!("{what} has the rendering intent {intent}");
            self.found.add(Rule::RenderingIntent, message);
        }
    }

    /// Checks all file specifications with an embedded file. `target` is the object that the
    /// value is, `None` within others.
    fn find_embedded_files(&mut self, value: &'a PdfValue, target: Option<ObjectRef>) {
        match value {
            PdfValue::Array(items) => {
                items
                    .iter()
                    .for_each(|item| self.find_embedded_files(item, None));
            }
            PdfValue::Dictionary(dict) => {
                if dict.get("EF").is_some() {
                    self.check_file_specification(target, dict);
                }
                (dict.iter()).for_each(|(_, value)| self.find_embedded_files(value, None));
            }
            _ => {}
        }
    }

    fn check_file_specification(&mut self, target: Option<ObjectRef>, dict: &'a PdfDict) {
        let what = match target {
            Some(target) => format!("the embedded file of object {}", target.number()),
            None => "an embedded file".to_string(),
        };
        if self.level.part() == 1 {
            self.found
                .add(Rule::EmbeddedFile, format!("{what} is not allowed"));
            return;
        }
        for key in ["F", "UF"] {
            if (self.file.get(dict, key).and_then(PdfValue::as_bytes)).is_none() {
                self.found
                    .add(Rule::FileName, format!("{what} has no /{key}"));
            }
        }
        let relationship = self.name(dict, "AFRelationship");
        if relationship.is_none() {
            let message = format!("{what} has no /AFRelationship");
            self.found.add(Rule::FileRelationship, message);
        }
        if !target.is_some_and(|target| self.is_associated(target)) {
            let message = format!("{what} is in no /AF");
            self.found.add(Rule::AssociatedFile, message);
        }
        let streams = self.file.dict(dict, "EF");
        let stream = streams.and_then(|streams| self.file.stream(streams.get("F")?));
        let Some(stream) = stream else {
            self.found
                .add(Rule::FileName, format!("{what} has no stream /F in /EF"));
            return;
        };
        let is_type = |name: &str| {
            let parts = name.split_once('/');
            parts.is_some_and(|(kind, subtype)| !kind.is_empty() && !subtype.is_empty())
        };
        if !self.name(&stream.dict, "Subtype").is_some_and(is_type) {
            self.found
                .add(Rule::FileType, format!("{what} has no MIME type"));
        }
        if self.level.part() == 2 && !self.is_pdfa(stream) {
            let message = format!("{what} is no file of PDF/A-1 or PDF/A-2");
            self.found.add(Rule::EmbeddedFile, message);
        }
    }

    /// Whether a stream is a file that conforms itself, as part 2 wants it for embedded ones
    fn is_pdfa(&self, stream: &Stream) -> bool {
        if self.outer >= MAX_FILES {
            return false;
        }
        let Ok(Some(data)) = self.file.decode(stream) else {
            return false;
        };
        let mut issues = super::Issues::default();
        let Some(file) = PdfFile::load(&data, None, &mut issues) else {
            return false;
        };
        let levels = [PdfALevel::A1b, PdfALevel::A2b, PdfALevel::A2u].into_iter();
        issues.errors.is_empty()
            && (levels.into_iter()).any(|level| {
                let checked = check_embedded(&file, &data, level, self.outer + 1);
                checked.found.is_empty()
            })
    }

    /// Whether any dictionary has a file in its `/AF`
    fn is_associated(&self, target: ObjectRef) -> bool {
        self.file.objects.values().any(|object| {
            let dict = match object {
                Object::Value(PdfValue::Dictionary(dict)) => dict,
                Object::Stream(stream) => &stream.dict,
                Object::Value(_) => return false,
            };
            let files = self.file.get(dict, "AF").and_then(PdfValue::as_array);
            let wanted = PdfValue::Reference(target);
            files.is_some_and(|files| files.contains(&wanted))
        })
    }

    fn check_catalog(&mut self, catalog: &'a PdfDict) {
        let file = self.file;
        if catalog.get("OCProperties").is_some() {
            self.found
                .add(Rule::OptionalContent, "the document has optional content");
        }
        if catalog.get("Requirements").is_some() {
            self.found
                .add(Rule::Requirements, "the catalog has /Requirements");
        }
        let names = file.dict(catalog, "Names");
        if names.is_some_and(|names| names.get("AlternatePresentations").is_some()) {
            self.found.add(
                Rule::Presentation,
                "the document has alternate presentations",
            );
        }
        if names.is_some_and(|names| names.get("EmbeddedFiles").is_some()) && self.level.part() == 1
        {
            self.found
                .add(Rule::EmbeddedFile, "the document has embedded files");
        }
        self.check_triggers(catalog, "the catalog");
        if let Some(action) = file.dict(catalog, "OpenAction") {
            self.check_action(action, "the document");
        }
        self.check_metadata(catalog);
        self.intent = self.output_intent(catalog);
        if let Some(pages) = file.dict(catalog, "Pages") {
            self.check_pages(pages, None, None, 0);
        }
        if let Some(outline) = file.dict(catalog, "Outlines") {
            self.check_outline(outline);
        }
        let mut fonts: Vec<FontUse<'a>> = std::mem::take(&mut self.fonts).into_values().collect();
        fonts.sort_by_key(|font| font.order);
        for font in fonts {
            self.check_font(&font);
        }
    }

    /// The colour space of the output intent
    fn output_intent(&mut self, catalog: &'a PdfDict) -> Option<[u8; 4]> {
        let file = self.file;
        let intents = file.get(catalog, "OutputIntents")?.as_array()?;
        let intents = intents.iter().filter_map(|intent| {
            let intent = file.resolve(intent)?.as_dict()?;
            (self.name(intent, "S") == Some("GTS_PDFA1")).then_some(intent)
        });
        let intents: Vec<&PdfDict> = intents.collect();
        let first = *intents.first()?;
        for intent in &intents {
            if file.get(intent, "OutputConditionIdentifier").is_none() {
                self.found.add(
                    Rule::OutputIntent,
                    "the output intent has no /OutputConditionIdentifier",
                );
            }
            if intent.get("DestOutputProfile") != first.get("DestOutputProfile") {
                self.found.add(
                    Rule::OutputIntent,
                    "the output intents have different profiles",
                );
            }
        }
        let stream = first.get("DestOutputProfile").and_then(|p| file.stream(p));
        let profile = stream.and_then(|stream| {
            let components = file.get(&stream.dict, "N").and_then(PdfValue::as_integer);
            Some((components, file.decode(stream).ok()??))
        });
        let Some((components, profile)) = profile else {
            self.found
                .add(Rule::OutputIntent, "the output intent has no profile");
            return None;
        };
        match self.icc_space(&profile, components, &[b"mntr", b"prtr"]) {
            Ok(space) => Some(space),
            Err(why) => {
                let message = format!("the profile of the output intent {why}");
                self.found.add(Rule::OutputIntent, message);
                None
            }
        }
    }

    /// The colour space in the header of an ICC profile, or what is wrong with it
    fn icc_space(
        &self,
        profile: &[u8],
        components: Option<i64>,
        classes: &[&[u8; 4]],
    ) -> Result<[u8; 4], String> {
        let field = |at: usize| {
            profile
                .get(at..at + 4)
                .and_then(|b| <[u8; 4]>::try_from(b).ok())
        };
        let (Some(version), Some(class), Some(space)) = (field(8), field(12), field(16)) else {
            return Err("is too short".to_string());
        };
        if profile.len() < 128 || field(36) != Some(*b"acsp") {
            return Err("is no ICC profile".to_string());
        }
        if !classes.contains(&&class) {
            return Err(format!(
                "is of the class {}",
                String::from_utf8_lossy(&class)
            ));
        }
        // PDF 1.4 has profiles up to version 2, PDF 1.7 also those of version 4.
        if version[0] > self.level.of_part(2, 4) {
            return Err(format!("has the version {}", version[0]));
        }
        let count = match &space {
            b"GRAY" => 1,
            b"RGB " | b"Lab " => 3,
            b"CMYK" => 4,
            _ => 0,
        };
        if components != Some(count) {
            return Err("has another number of components than /N says".to_string());
        }
        Ok(space)
    }

    fn check_pages(
        &mut self,
        node: &'a PdfDict,
        resources: Option<&'a PdfDict>,
        media_box: Option<&'a PdfValue>,
        depth: usize,
    ) {
        let file = self.file;
        // The structure was checked before; this only keeps circles from having no end.
        if depth > super::MAX_DEPTH {
            return;
        }
        let resources = file.dict(node, "Resources").or(resources);
        let media_box = file.get(node, "MediaBox").or(media_box);
        if let Some(kids) = file.get(node, "Kids").and_then(PdfValue::as_array) {
            for kid in kids {
                if let Some(kid) = file.resolve(kid).and_then(PdfValue::as_dict) {
                    self.check_pages(kid, resources, media_box, depth + 1);
                }
            }
            return;
        }
        self.check_page(node, resources, media_box);
    }

    fn check_page(
        &mut self,
        page: &'a PdfDict,
        resources: Option<&'a PdfDict>,
        media_box: Option<&'a PdfValue>,
    ) {
        let file = self.file;
        let edges = media_box.and_then(PdfValue::as_array).unwrap_or_default();
        let edges = edges.iter().filter_map(|n| file.resolve(n)?.as_number());
        if let [left, lower, right, upper] = edges.collect::<Vec<_>>()[..] {
            for side in [(right - left).abs(), (upper - lower).abs()] {
                if !(3.0..=14_400.0).contains(&side) {
                    let message = format!("a page has a side of {side} units");
                    self.found.add(Rule::PageSize, message);
                }
            }
        }
        if page.get("PresSteps").is_some() {
            self.found
                .add(Rule::Presentation, "a page has steps of a presentation");
        }
        self.check_triggers(page, "a page");
        self.is_transparent = false;
        if self.is_transparency_group(page) {
            self.found
                .add(Rule::Group, "a page has a transparency group");
        }
        if let Some(resources) = resources {
            if let Some(content) = self.page_content(page) {
                self.check_content(&content, resources, "a page");
            }
        }
        let group = file.dict(page, "Group");
        let has_space = group.is_some_and(|group| file.get(group, "CS").is_some());
        if self.is_transparent && !has_space && self.intent.is_none() {
            self.found.add(
                Rule::BlendingSpace,
                "a page mixes colours, but neither its group nor an output intent says in which \
                 space",
            );
        }
        if let Some(space) = group.and_then(|group| group.get("CS")) {
            self.check_color_space(space, resources, "the group of a page");
        }
        let annotations = file.get(page, "Annots").and_then(PdfValue::as_array);
        for annotation in annotations.unwrap_or_default() {
            if let Some(annotation) = file.resolve(annotation).and_then(PdfValue::as_dict) {
                self.check_annotation(annotation);
            }
        }
    }

    fn page_content(&self, page: &'a PdfDict) -> Option<Vec<u8>> {
        let contents = page.get("Contents")?;
        let parts = match self.file.resolve(contents) {
            Some(PdfValue::Array(parts)) => parts.as_slice(),
            _ => std::slice::from_ref(contents),
        };
        let mut content = Vec::new();
        for part in parts {
            content.extend(self.file.decode(self.file.stream(part)?).ok()??);
            content.push(b'\n');
        }
        Some(content)
    }

    fn check_annotation(&mut self, annotation: &'a PdfDict) {
        let file = self.file;
        let part = self.level.part();
        let kind = self.name(annotation, "Subtype").unwrap_or("?");
        let is_allowed = FIRST_ANNOTATIONS.contains(&kind)
            || (part > 1 && LATER_ANNOTATIONS.contains(&kind))
            || (part == 1 && kind == "TrapNet");
        if !is_allowed {
            let message = format!("an annotation is of the type {kind}");
            self.found.add(Rule::AnnotationType, message);
        }
        if kind != "Popup" {
            let flags = file.get(annotation, "F").and_then(PdfValue::as_integer);
            let flags = flags.unwrap_or(0);
            // Table 165: Invisible, Hidden, NoView, and ToggleNoView
            let hiding = 1 | 1 << 1 | 1 << 5 | if part > 1 { 1 << 8 } else { 0 };
            if flags & hiding != 0 || flags & (1 << 2) == 0 {
                let message = format!("an annotation has the flags {flags}");
                self.found.add(Rule::AnnotationFlags, message);
            }
        }
        let opacity = file.get(annotation, "CA").and_then(PdfValue::as_number);
        if opacity.is_some_and(|opacity| opacity != 1.0) {
            self.found
                .add(Rule::AnnotationOpacity, "an annotation is translucent");
        }
        for key in ["C", "IC"] {
            if annotation.get(key).is_some() && self.intent != Some(*b"RGB ") && part == 1 {
                let message = format!("an annotation has /{key} without an RGB output intent");
                self.found.add(Rule::AnnotationFlags, message);
            }
        }
        let appearance = file.dict(annotation, "AP");
        if let Some(appearance) = appearance {
            let has_others = appearance.iter().any(|(key, _)| key != "N");
            let normal = appearance.get("N").and_then(|normal| file.stream(normal));
            if has_others || (normal.is_none() && kind != "Widget") {
                self.found.add(
                    Rule::Appearance,
                    "the appearance of an annotation is not one stream /N",
                );
            }
            if let Some(normal) = normal {
                let resources = file.dict(&normal.dict, "Resources");
                self.check_form_content(normal, resources, "an appearance");
            }
        } else if part > 1 && !matches!(kind, "Popup" | "Link") {
            let edges = file.get(annotation, "Rect").and_then(PdfValue::as_array);
            let edges = edges.unwrap_or_default().iter();
            let edges: Vec<f64> = edges.filter_map(|n| file.resolve(n)?.as_number()).collect();
            let is_empty = matches!(edges[..], [a, b, c, d] if a == c && b == d);
            if !is_empty {
                let message = format!("an annotation of the type {kind} has no appearance");
                self.found.add(Rule::Appearance, message);
            }
        }
        self.check_triggers(annotation, "an annotation");
        if let Some(action) = file.dict(annotation, "A") {
            self.check_action(action, "an annotation");
        }
    }

    fn check_triggers(&mut self, dict: &'a PdfDict, what: &str) {
        if dict.get("AA").is_some() {
            self.found
                .add(Rule::Trigger, format!("{what} has additional actions"));
        }
    }

    fn check_action(&mut self, action: &'a PdfDict, what: &str) {
        let file = self.file;
        let mut pending = vec![action];
        let mut seen: HashSet<*const PdfDict> = HashSet::new();
        while let Some(action) = pending.pop() {
            if !seen.insert(std::ptr::from_ref(action)) {
                continue;
            }
            let kind = self.name(action, "S").unwrap_or("?");
            let is_known = ACTIONS.contains(&kind) && !(kind == "GoToE" && self.level.part() == 1);
            if !is_known {
                let message = format!("{what} has an action of the type {kind}");
                self.found.add(Rule::Action, message);
            }
            let name = self.name(action, "N").unwrap_or("?");
            if kind == "Named" && !NAMED_ACTIONS.contains(&name) {
                let message = format!("{what} has the named action {name}");
                self.found.add(Rule::Action, message);
            }
            if let Some(next) = file.get(action, "Next") {
                let next = one_or_more(next).iter();
                pending.extend(next.filter_map(|next| file.resolve(next)?.as_dict()));
            }
        }
    }

    fn check_outline(&mut self, outline: &'a PdfDict) {
        let file = self.file;
        let mut pending = vec![outline];
        let mut seen: HashSet<*const PdfDict> = HashSet::new();
        while let Some(item) = pending.pop() {
            if !seen.insert(std::ptr::from_ref(item)) {
                continue;
            }
            if let Some(action) = file.dict(item, "A") {
                self.check_action(action, "a bookmark");
            }
            pending.extend(
                ["Next", "First"]
                    .map(|key| file.dict(item, key))
                    .into_iter()
                    .flatten(),
            );
        }
    }
}

#[cfg(test)]
mod tests;
