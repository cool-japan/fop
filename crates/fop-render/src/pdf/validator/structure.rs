//! Checks the structure of a tagged document (ISO 32000-1, 14.7 and 14.8; ISO 14289-1)
//!
//! The content streams say which marked content there is, the elements say which of it they
//! have, and the parent tree says the same from the other side. All three have to agree.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::file::{Object, PdfFile};
use super::pdfa::unicode_map;
use super::{reference, type_of};
use crate::paint::win_ansi_char;
use crate::pdf::document::object::{decode_text_string, ObjectRef, PdfDict, PdfValue};
use crate::pdf::document::parse::{ContentItem, SyntaxReader};
use crate::pdf::document::structure::STANDARD_TYPES;

/// Depth of elements and of forms beyond which nothing is read
const MAX_DEPTH: usize = 500;

/// An element of a tagged document as a reader finds it
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TaggedElement {
    /// The standard type, such as `P` or `TD`; for a type of the author what the role map says
    pub kind: String,
    /// The type as the element gives it
    pub role: String,
    /// `/Lang`, if the element has it
    pub language: Option<String>,
    /// `/Alt`
    pub alternative_text: Option<String>,
    /// `/E`
    pub expansion: Option<String>,
    /// Entries of the attributes, such as `Scope` and `Column`
    pub attributes: Vec<(String, String)>,
    /// What is in it, in the order of reading
    pub content: Vec<TaggedContent>,
}

/// A part of a [`TaggedElement`]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaggedContent {
    /// Another element
    Element(TaggedElement),
    /// The text of a marked content on a page
    Text(String),
    /// An annotation, such as a link
    Annotation,
}

/// What is wrong with a structure
#[derive(Debug, Default)]
pub(super) struct Findings {
    /// What is against ISO 32000
    pub broken: Vec<String>,
    /// What a reader can live with, but what a tagged document should not have
    pub unclear: Vec<String>,
    /// What only PDF/UA forbids: a link in the header of a page can be without an element.
    pub accessible: Vec<String>,
}

/// What was read
#[derive(Debug, Default)]
pub(super) struct Structure {
    pub elements: Vec<TaggedElement>,
    pub findings: Findings,
}

/// Marked content by the page or form that it is in
type Place = (ObjectRef, i64);

/// Reads the structure of a document, if it has one.
pub(super) fn read(file: &PdfFile, catalog: &PdfDict, pages: &[ObjectRef]) -> Option<Structure> {
    let root = file.dict(catalog, "StructTreeRoot")?;
    let mut findings = Findings::default();
    let is_marked = file.dict(catalog, "MarkInfo").is_some_and(|info| {
        file.get(info, "Marked") == Some(&PdfValue::Boolean(true))
            && file.get(info, "Suspects") != Some(&PdfValue::Boolean(true))
    });
    if !is_marked {
        let message = "/MarkInfo does not say that the document is tagged (table 321)";
        findings.broken.push(message.to_string());
    }
    if type_of(root) != Some("StructTreeRoot") {
        let message = "the root of the structure is not of the type /StructTreeRoot (table 322)";
        findings.broken.push(message.to_string());
    }
    let mut contents = Contents {
        file,
        marks: BTreeMap::new(),
        plain: HashMap::new(),
        painted: HashSet::new(),
        maps: HashMap::new(),
        findings: &mut findings,
    };
    for page in pages {
        contents.read_page(*page);
    }
    let marks = std::mem::take(&mut contents.marks);
    let mut tree = Tree {
        file,
        roles: file.dict(root, "RoleMap"),
        marks,
        owners: BTreeMap::new(),
        annotations: HashMap::new(),
        seen: HashSet::new(),
        findings: &mut findings,
    };
    let root_target = catalog.get("StructTreeRoot").and_then(reference);
    let elements = tree.kids(root, root_target, None, "StructTreeRoot", 0);
    let elements = elements.into_iter().filter_map(|content| match content {
        TaggedContent::Element(element) => Some(element),
        _ => None,
    });
    let elements = elements.collect();
    tree.check_parents(root, pages);
    Some(Structure { elements, findings })
}

/// The values of a tree of numbers (7.9.7)
fn numbers<'a>(file: &'a PdfFile, root: &'a PdfDict) -> BTreeMap<i64, &'a PdfValue> {
    let mut found = BTreeMap::new();
    let mut open = vec![root];
    // A node cannot be in more nodes than there are objects.
    for _ in 0..=file.objects.len() {
        let Some(node) = open.pop() else {
            break;
        };
        let array = |key| file.get(node, key).and_then(PdfValue::as_array);
        for pair in array("Nums").unwrap_or_default().chunks_exact(2) {
            if let Some(key) = file.resolve(&pair[0]).and_then(PdfValue::as_integer) {
                found.insert(key, &pair[1]);
            }
        }
        for kid in array("Kids").unwrap_or_default() {
            open.extend(file.resolve(kid).and_then(PdfValue::as_dict));
        }
    }
    found
}

fn text_of(value: &PdfValue) -> Option<String> {
    value.as_bytes().map(decode_text_string)
}

/// Reads the marked content of pages and forms.
struct Contents<'a, 'b> {
    file: &'a PdfFile,
    /// The text of each marked content with a number
    marks: BTreeMap<Place, String>,
    /// The texts of forms without marked content of their own, by whether they were painted
    /// in marked content
    plain: HashMap<(ObjectRef, bool), String>,
    /// The forms with such content
    painted: HashSet<ObjectRef>,
    /// The texts of codes by the font
    maps: HashMap<*const PdfDict, BTreeMap<u32, String>>,
    findings: &'b mut Findings,
}

/// A marked content that is open
struct Sequence {
    kind: SequenceKind,
    /// What is said instead of the text in it
    replacement: Option<String>,
    text: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SequenceKind {
    Artifact,
    Numbered(i64),
    Other,
}

/// The stream that is read
#[derive(Clone, Copy)]
struct Around<'a> {
    /// The page or form that has the numbers
    owner: ObjectRef,
    resources: &'a PdfDict,
    /// Whether the stream is painted in marked content
    is_inside: bool,
    depth: usize,
}

impl<'a> Contents<'a, '_> {
    fn read_page(&mut self, target: ObjectRef) {
        let file = self.file;
        let Some(Object::Value(PdfValue::Dictionary(page))) = file.object(target) else {
            return;
        };
        let (Some(resources), Some(value)) = (self.resources(page), page.get("Contents")) else {
            return;
        };
        let parts = match file.resolve(value) {
            Some(PdfValue::Array(parts)) => parts.as_slice(),
            _ => std::slice::from_ref(value),
        };
        let mut content = Vec::new();
        for part in parts {
            let data = file.stream(part).map(|stream| file.decode(stream));
            // What is wrong with a stream is reported elsewhere.
            if let Some(Ok(Some(data))) = data {
                content.extend_from_slice(&data);
                content.push(b'\n');
            }
        }
        let around = Around {
            owner: target,
            resources,
            is_inside: false,
            depth: 0,
        };
        self.read(&content, around);
    }

    /// The resources of a page or of a node above it
    fn resources(&self, page: &'a PdfDict) -> Option<&'a PdfDict> {
        let mut node = page;
        for _ in 0..MAX_DEPTH {
            if let Some(resources) = self.file.dict(node, "Resources") {
                return Some(resources);
            }
            node = self.file.dict(node, "Parent")?;
        }
        None
    }

    /// Reads a stream and returns the text that is in no numbered marked content.
    fn read(&mut self, content: &[u8], around: Around<'a>) -> String {
        let name = format!("object {}", around.owner.number());
        let mut open: Vec<Sequence> = Vec::new();
        let mut loose = String::new();
        let mut fonts: Vec<Option<&'a PdfDict>> = vec![None];
        let mut operands: Vec<PdfValue> = Vec::new();
        let mut reader = SyntaxReader::new(content, 0);
        let mut is_reported = false;
        while let Ok(Some(item)) = reader.content_item() {
            let operator = match item {
                ContentItem::Operand(operand) => {
                    operands.push(operand);
                    continue;
                }
                ContentItem::Operator(operator) => operator,
            };
            let used = std::mem::take(&mut operands);
            let is_known = around.is_inside
                || (open.iter()).any(|sequence| sequence.kind != SequenceKind::Other);
            let mut text = String::new();
            let mut paints = false;
            match operator.as_str() {
                "q" => fonts.push(fonts.last().copied().flatten()),
                "Q" if fonts.len() > 1 => {
                    fonts.pop();
                }
                "Tf" => {
                    let font = self.resource(around.resources, "Font", used.first());
                    let font = font.and_then(PdfValue::as_dict);
                    if let Some(now) = fonts.last_mut() {
                        *now = font;
                    }
                }
                "BMC" | "BDC" => {
                    let sequence = self.sequence(&used, around, &name);
                    let is_tagged = sequence.kind != SequenceKind::Other;
                    if is_tagged && is_known {
                        self.findings.unclear.push(format!(
                            "{name}: marked content of an element or an artifact is in another \
                             one (ISO 14289-1, 7.1)"
                        ));
                    }
                    open.push(sequence);
                }
                "EMC" => {
                    if let Some(sequence) = open.pop() {
                        let text = sequence.replacement.unwrap_or(sequence.text);
                        match sequence.kind {
                            SequenceKind::Artifact => {}
                            SequenceKind::Other => match open.last_mut() {
                                Some(outer) => outer.text.push_str(&text),
                                None => loose.push_str(&text),
                            },
                            SequenceKind::Numbered(number) => {
                                let place = (around.owner, number);
                                if self.marks.insert(place, text).is_some() {
                                    self.findings.broken.push(format!(
                                        "{name}: two marked contents have the number {number} \
                                         (14.7.4.2)"
                                    ));
                                }
                            }
                        }
                    }
                }
                "Tj" | "'" | "\"" => {
                    let font = fonts.last().copied().flatten();
                    text = self.shown(font, used.last());
                    paints = true;
                }
                "TJ" => {
                    let font = fonts.last().copied().flatten();
                    let parts = used.first().and_then(PdfValue::as_array);
                    for part in parts.unwrap_or_default() {
                        text.push_str(&self.shown(font, Some(part)));
                    }
                    paints = true;
                }
                "Do" => (text, paints) = self.paint(&used, around, is_known),
                "f" | "F" | "f*" | "S" | "s" | "B" | "B*" | "b" | "b*" | "sh" | "BI" | "EI" => {
                    paints = true;
                }
                _ => {}
            }
            if paints && !is_known && !std::mem::replace(&mut is_reported, true) {
                self.findings.unclear.push(format!(
                    "{name}: {operator} paints something that is neither of an element nor an \
                     artifact (ISO 14289-1, 7.1)"
                ));
            }
            match open.last_mut() {
                Some(sequence) => sequence.text.push_str(&text),
                None => loose.push_str(&text),
            }
        }
        loose
    }

    fn resource(
        &self,
        resources: &'a PdfDict,
        category: &str,
        name: Option<&PdfValue>,
    ) -> Option<&'a PdfValue> {
        let category = self.file.dict(resources, category)?;
        self.file.resolve(category.get(name?.as_name()?)?)
    }

    fn sequence(&mut self, used: &[PdfValue], around: Around<'a>, name: &str) -> Sequence {
        let tag = used.first().and_then(PdfValue::as_name);
        let properties = match used.get(1) {
            Some(PdfValue::Dictionary(dict)) => Some(dict),
            Some(PdfValue::Name(_)) => {
                let found = self.resource(around.resources, "Properties", used.get(1));
                found.and_then(PdfValue::as_dict)
            }
            _ => None,
        };
        let number = properties.and_then(|dict| dict.get("MCID")?.as_integer());
        let kind = match (tag, number) {
            (Some("Artifact"), None) => SequenceKind::Artifact,
            (Some("Artifact"), Some(_)) => {
                let message = format!("{name}: an artifact has a number, as if it had an element");
                self.findings.unclear.push(message);
                SequenceKind::Artifact
            }
            (_, Some(number)) => SequenceKind::Numbered(number),
            (_, None) => SequenceKind::Other,
        };
        let replacement = properties.and_then(|dict| dict.get("ActualText"));
        Sequence {
            kind,
            replacement: replacement.and_then(text_of),
            text: String::new(),
        }
    }

    /// The text of a string in a font
    fn shown(&mut self, font: Option<&'a PdfDict>, value: Option<&PdfValue>) -> String {
        let (Some(font), Some(bytes)) = (font, value.and_then(PdfValue::as_bytes)) else {
            return String::new();
        };
        let file = self.file;
        let has_map = font.get("ToUnicode").is_some();
        let map = self
            .maps
            .entry(std::ptr::from_ref(font))
            .or_insert_with(|| {
                let stream = font.get("ToUnicode").and_then(|map| file.stream(map));
                match stream.map(|stream| file.decode(stream)) {
                    Some(Ok(Some(map))) => unicode_map(&map),
                    _ => BTreeMap::new(),
                }
            });
        let is_composite = file.get(font, "Subtype").and_then(PdfValue::as_name) == Some("Type0");
        let width = if is_composite { 2 } else { 1 };
        let mut text = String::new();
        for code in bytes.chunks(width) {
            let code = code.iter().fold(0_u32, |n, b| n << 8 | u32::from(*b));
            match map.get(&code) {
                Some(known) => text.push_str(known),
                None => {
                    let plain = u8::try_from(code).ok().filter(|_| !has_map);
                    text.push(plain.and_then(win_ansi_char).unwrap_or('\u{FFFD}'));
                }
            }
        }
        text
    }

    /// Reads a form that is painted. Returns its text, and whether something is painted that
    /// has to be in marked content of the stream around it.
    fn paint(&mut self, used: &[PdfValue], around: Around<'a>, is_known: bool) -> (String, bool) {
        let file = self.file;
        let nothing = (String::new(), false);
        let objects = file.dict(around.resources, "XObject");
        let name = used.first().and_then(PdfValue::as_name);
        let Some(value) = objects.zip(name).and_then(|(all, name)| all.get(name)) else {
            return nothing;
        };
        let (Some(target), Some(form)) = (reference(value), file.stream(value)) else {
            return nothing;
        };
        if file.get(&form.dict, "Subtype").and_then(PdfValue::as_name) != Some("Form") {
            return (String::new(), true);
        }
        let has_marks = form.dict.get("StructParents").is_some();
        if has_marks && !self.painted.insert(target) {
            self.findings.broken.push(format!(
                "the form {} has content of elements and is painted twice (14.7.4.3)",
                target.number()
            ));
            return nothing;
        }
        if let Some(text) = self.plain.get(&(target, is_known)) {
            return (text.clone(), false);
        }
        if around.depth >= MAX_DEPTH {
            return nothing;
        }
        // A form in itself finds this.
        self.plain.insert((target, is_known), String::new());
        let Ok(Some(content)) = file.decode(form) else {
            return nothing;
        };
        let inner = Around {
            owner: target,
            resources: file
                .dict(&form.dict, "Resources")
                .unwrap_or(around.resources),
            is_inside: is_known,
            depth: around.depth + 1,
        };
        let text = self.read(&content, inner);
        self.plain.insert((target, is_known), text.clone());
        (text, false)
    }
}

/// Reads the elements.
struct Tree<'a, 'b> {
    file: &'a PdfFile,
    roles: Option<&'a PdfDict>,
    marks: BTreeMap<Place, String>,
    /// The element that each marked content belongs to
    owners: BTreeMap<Place, ObjectRef>,
    /// The same for annotations, with the type of the element
    annotations: HashMap<ObjectRef, (ObjectRef, String)>,
    seen: HashSet<ObjectRef>,
    findings: &'b mut Findings,
}

/// Which types can be directly in which (14.8.4.3)
fn fits(outer: &str, inner: &str) -> bool {
    match inner {
        "TR" => matches!(outer, "Table" | "THead" | "TBody" | "TFoot"),
        "THead" | "TBody" | "TFoot" => outer == "Table",
        "TH" | "TD" => outer == "TR",
        "LI" => outer == "L",
        "Lbl" => matches!(outer, "LI" | "TOCI" | "Note" | "Reference" | "BibEntry"),
        "LBody" => outer == "LI",
        "TOCI" => outer == "TOC",
        _ => match outer {
            "Table" => inner == "Caption",
            "L" | "TOC" => inner == "Caption" || inner == outer,
            "TR" | "THead" | "TBody" | "TFoot" => false,
            _ => true,
        },
    }
}

impl<'a> Tree<'a, '_> {
    /// What is in an element or in the root of the structure
    fn kids(
        &mut self,
        node: &'a PdfDict,
        target: Option<ObjectRef>,
        page: Option<ObjectRef>,
        kind: &str,
        depth: usize,
    ) -> Vec<TaggedContent> {
        let Some(kids) = node.get("K") else {
            return Vec::new();
        };
        let kids = match self.file.resolve(kids) {
            Some(PdfValue::Array(kids)) => kids.as_slice(),
            _ => std::slice::from_ref(kids),
        };
        let mut found = Vec::new();
        for kid in kids {
            let dict = match self.file.resolve(kid) {
                Some(PdfValue::Integer(number)) => {
                    found.extend(self.content(target, page, *number));
                    continue;
                }
                Some(PdfValue::Dictionary(dict)) => dict,
                _ => {
                    let message = "a child in the structure is neither an element nor content";
                    self.findings.broken.push(message.to_string());
                    continue;
                }
            };
            let of = dict.get("Pg").and_then(reference).or(page);
            match type_of(dict) {
                Some("MCR") => {
                    let place = dict.get("Stm").and_then(reference).or(of);
                    let number = self.file.get(dict, "MCID").and_then(PdfValue::as_integer);
                    if let Some(number) = number {
                        found.extend(self.content(target, place, number));
                    }
                }
                Some("OBJR") => {
                    let object = dict.get("Obj").and_then(reference);
                    if let (Some(object), Some(target)) = (object, target) {
                        let owner = (target, kind.to_string());
                        if self.annotations.insert(object, owner).is_some() {
                            self.findings.broken.push(format!(
                                "the annotation {} belongs to two elements",
                                object.number()
                            ));
                        }
                        found.push(TaggedContent::Annotation);
                    }
                }
                _ => found.extend(self.element(kid, dict, target, kind, depth)),
            }
        }
        found
    }

    fn content(
        &mut self,
        target: Option<ObjectRef>,
        place: Option<ObjectRef>,
        number: i64,
    ) -> Option<TaggedContent> {
        let (target, place) = (target?, (place?, number));
        let (element, owner) = (target.number(), place.0.number());
        if self.owners.insert(place, target).is_some() {
            self.findings.broken.push(format!(
                "the marked content {number} of object {owner} belongs to two elements"
            ));
            return None;
        }
        let Some(text) = self.marks.get(&place) else {
            self.findings.broken.push(format!(
                "the element {element} has the marked content {number} of object {owner}, which \
                 does not exist"
            ));
            return None;
        };
        Some(TaggedContent::Text(text.clone()))
    }

    fn element(
        &mut self,
        value: &PdfValue,
        dict: &'a PdfDict,
        parent: Option<ObjectRef>,
        kind_around: &str,
        depth: usize,
    ) -> Option<TaggedContent> {
        let target = reference(value);
        let number = target.map_or(0, ObjectRef::number);
        let name = format!("the element {number}");
        if depth >= MAX_DEPTH || target.is_some_and(|target| !self.seen.insert(target)) {
            let message = format!("{name} is in the structure twice or too deep");
            self.findings.broken.push(message);
            return None;
        }
        if dict.get("P").and_then(reference) != parent {
            let message = format!("/P of {name} is not the element around it (table 323)");
            self.findings.broken.push(message);
        }
        let role = self.file.get(dict, "S").and_then(PdfValue::as_name);
        let Some(role) = role else {
            let message = format!("{name} has no type (table 323)");
            self.findings.broken.push(message);
            return None;
        };
        let kind = self.standard(role);
        if kind.is_none() {
            self.findings.unclear.push(format!(
                "{name} has the type {role}, which the role map does not lead to a standard type \
                 (ISO 14289-1, 7.1)"
            ));
        }
        let kind = kind.unwrap_or(role);
        if !fits(kind_around, kind) {
            self.findings.unclear.push(format!(
                "{name} of the type {kind} is directly in one of the type {kind_around} (14.8.4.3)"
            ));
        }
        let page = dict.get("Pg").and_then(reference);
        let content = self.kids(dict, target, page, kind, depth + 1);
        let string = |key: &str| self.file.get(dict, key).and_then(text_of);
        Some(TaggedContent::Element(TaggedElement {
            kind: kind.to_string(),
            role: role.to_string(),
            language: string("Lang"),
            alternative_text: string("Alt"),
            expansion: string("E"),
            attributes: self.attributes(dict),
            content,
        }))
    }

    /// The standard type that a type stands for
    fn standard(&self, role: &'a str) -> Option<&'a str> {
        let mut name = role;
        for _ in 0..STANDARD_TYPES.len() {
            if STANDARD_TYPES.contains(&name) {
                return Some(name);
            }
            name = self.file.get(self.roles?, name)?.as_name()?;
        }
        None
    }

    fn attributes(&self, dict: &'a PdfDict) -> Vec<(String, String)> {
        let Some(value) = self.file.get(dict, "A") else {
            return Vec::new();
        };
        let all = match value {
            PdfValue::Array(all) => all.as_slice(),
            _ => std::slice::from_ref(value),
        };
        let mut found = Vec::new();
        for value in all {
            let Some(of) = self.file.resolve(value).and_then(PdfValue::as_dict) else {
                continue;
            };
            for (key, value) in of.iter().filter(|(key, _)| *key != "O") {
                let value = match self.file.resolve(value) {
                    Some(PdfValue::Name(name)) => name.to_string(),
                    Some(PdfValue::Integer(number)) => number.to_string(),
                    _ => String::new(),
                };
                found.push((key.to_string(), value));
            }
        }
        found
    }

    /// Compares the parent tree with the elements, and looks for content without element.
    fn check_parents(&mut self, root: &'a PdfDict, pages: &[ObjectRef]) {
        let file = self.file;
        let parents = file.dict(root, "ParentTree");
        let parents = parents.map(|tree| numbers(file, tree)).unwrap_or_default();
        for (owner, number) in self.marks.keys() {
            if !self.owners.contains_key(&(*owner, *number)) {
                self.findings.broken.push(format!(
                    "the marked content {number} of object {} belongs to no element",
                    owner.number()
                ));
            }
        }
        let streams: Vec<ObjectRef> = {
            let mut streams: Vec<_> = self.owners.keys().map(|(owner, _)| *owner).collect();
            streams.dedup();
            streams
        };
        for owner in streams {
            let dict = match file.object(owner) {
                Some(Object::Value(PdfValue::Dictionary(dict))) => dict,
                Some(Object::Stream(stream)) => &stream.dict,
                _ => continue,
            };
            let number = owner.number();
            let key = file.get(dict, "StructParents");
            let entry = key.and_then(|key| parents.get(&key.as_integer()?));
            let entry = entry.and_then(|entry| file.resolve(entry)?.as_array());
            let Some(entry) = entry else {
                self.findings.broken.push(format!(
                    "/StructParents of object {number} leads to no entry of the parent tree \
                     (14.7.4.4)"
                ));
                continue;
            };
            let known: HashMap<i64, ObjectRef> = self
                .owners
                .range((owner, i64::MIN)..=(owner, i64::MAX))
                .map(|((_, mark), element)| (*mark, *element))
                .collect();
            let listed = (0_i64..).zip(entry);
            let listed = listed.filter_map(|(mark, value)| Some((mark, reference(value)?)));
            let listed: HashMap<i64, ObjectRef> = listed.collect();
            if known != listed {
                self.findings.broken.push(format!(
                    "the parent tree has other elements for the content of object {number} than \
                     the structure (14.7.4.4)"
                ));
            }
        }
        for page in pages {
            self.check_annotations(*page, &parents);
        }
    }

    fn check_annotations(&mut self, page: ObjectRef, parents: &BTreeMap<i64, &PdfValue>) {
        let file = self.file;
        let Some(Object::Value(PdfValue::Dictionary(page))) = file.object(page) else {
            return;
        };
        let annotations = file.get(page, "Annots").and_then(PdfValue::as_array);
        for value in annotations.unwrap_or_default() {
            let (Some(target), Some(dict)) = (
                reference(value),
                file.resolve(value).and_then(PdfValue::as_dict),
            ) else {
                continue;
            };
            let number = target.number();
            let subtype = file.get(dict, "Subtype").and_then(PdfValue::as_name);
            let key = file
                .get(dict, "StructParent")
                .and_then(PdfValue::as_integer);
            let listed = key.and_then(|key| parents.get(&key).copied());
            let owner = self.annotations.get(&target);
            if listed.and_then(reference) != owner.map(|(owner, _)| *owner) {
                self.findings.broken.push(format!(
                    "the parent tree has another element for the annotation {number} than the \
                     structure (14.7.4.4)"
                ));
            }
            let is_link = subtype == Some("Link");
            let is_right = match owner {
                Some((_, kind)) => kind == if is_link { "Link" } else { "Annot" },
                None => false,
            };
            if !is_right {
                self.findings.accessible.push(format!(
                    "the annotation {number} is not in an element of its kind (ISO 14289-1, 7.18.1)"
                ));
            }
            if file.get(dict, "Contents").is_none() {
                self.findings.accessible.push(format!(
                    "the annotation {number} has no /Contents (ISO 14289-1, 7.18.1)"
                ));
            }
        }
        if annotations.is_some_and(|all| !all.is_empty())
            && file.get(page, "Tabs").and_then(PdfValue::as_name) != Some("S")
        {
            let message = "a page with annotations has another order of tabs than that of the \
                           structure (ISO 14289-1, 7.18.3)";
            self.findings.accessible.push(message.to_string());
        }
    }
}
