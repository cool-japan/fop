//! The structure of a tagged document (ISO 32000-1, 14.7 and 14.8)
//!
//! The content of a page is in marked-content sequences, and each belongs to one element or is
//! an artifact. The elements are written at the end, because each can go on on any later page.
//! They are sorted by the place in the document that they come from, not by the page.

use super::names;
use super::object::{encode_text_string, ObjectRef, ObjectWriter, PdfDict, PdfValue};
use super::serialize::references;
use fop_types::Result;
use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::sync::Arc;

/// An element by its number
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(in crate::pdf) struct ElementId(u32);

/// Where something belongs among the children of its element: a rank that comes before
/// everything else, the number of its object in the document and a place in that
pub(in crate::pdf) type Order = (u8, u32, u32);

/// The structure types that ISO 32000-1 defines (14.8.4)
pub(in crate::pdf) const STANDARD_TYPES: [&str; 49] = [
    "Document",
    "Part",
    "Art",
    "Sect",
    "Div",
    "BlockQuote",
    "Caption",
    "TOC",
    "TOCI",
    "Index",
    "NonStruct",
    "Private",
    "P",
    "H",
    "H1",
    "H2",
    "H3",
    "H4",
    "H5",
    "H6",
    "L",
    "LI",
    "Lbl",
    "LBody",
    "Table",
    "TR",
    "TH",
    "TD",
    "THead",
    "TBody",
    "TFoot",
    "Span",
    "Quote",
    "Note",
    "Reference",
    "BibEntry",
    "Code",
    "Link",
    "Annot",
    "Ruby",
    "RB",
    "RT",
    "RP",
    "Warichu",
    "WT",
    "WP",
    "Figure",
    "Formula",
    "Form",
];

/// Those that PDF 1.4 does not have
pub(in crate::pdf) const LATER_TYPES: [&str; 11] = [
    "THead", "TBody", "TFoot", "Annot", "Ruby", "RB", "RT", "RP", "Warichu", "WT", "WP",
];

/// Which types can be directly in which (14.8.4.3)
pub(in crate::pdf) fn fits(outer: &str, inner: &str) -> bool {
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
            "TR" | "THead" | "TBody" | "TFoot" | "LI" => false,
            _ => true,
        },
    }
}

/// Whether text and the like can be directly in an element. Tables and lists have it in their
/// cells and items.
pub(in crate::pdf) fn holds_content(kind: &str) -> bool {
    !matches!(
        kind,
        "Table" | "THead" | "TBody" | "TFoot" | "TR" | "L" | "LI" | "TOC"
    )
}

/// The headers for which a header cell is one
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::pdf) enum Scope {
    Row,
    Column,
}

/// What an element says besides its type and its content. Most have nothing of it.
#[derive(Debug, Clone, Default)]
pub(in crate::pdf) struct Details {
    /// A type of the author, which the role map leads to the standard type
    pub role: Option<Arc<str>>,
    /// The language, if it is another one than that around the element
    pub language: Option<Arc<str>>,
    pub alternative_text: Option<String>,
    pub expansion: Option<String>,
    /// Whether it gets an identifier, as a note has to in PDF/UA
    pub has_id: bool,
    pub scope: Option<Scope>,
    /// How many rows and columns a cell has
    pub spans: Option<[u32; 2]>,
    pub list_numbering: Option<&'static str>,
    /// The rectangle around an illustration on its page
    pub bounds: Option<[f64; 4]>,
}

#[derive(Debug, Clone)]
enum Child {
    Element(ElementId),
    /// A marked-content sequence on a page, or in a form that is painted there
    Content {
        page: ObjectRef,
        form: Option<ObjectRef>,
        number: u32,
    },
    /// An annotation of a page
    Annotation {
        page: ObjectRef,
        object: ObjectRef,
    },
}

#[derive(Debug, Clone)]
struct Element {
    object: ObjectRef,
    parent: Option<ElementId>,
    /// The standard type
    kind: &'static str,
    details: Option<Box<Details>>,
    /// The one that it has or gets from its parent
    language: Option<Arc<str>>,
    children: Vec<(Order, Child)>,
}

/// A marked-content sequence by its element and its place in that
pub(in crate::pdf) type Mark = (ElementId, Order);

/// The elements of a document
#[derive(Debug, Default)]
pub(in crate::pdf) struct Structure {
    elements: Vec<Element>,
    /// What has an entry in the parent tree: a page or form, for which this is an array of
    /// elements, or an annotation
    parents: Vec<ObjectRef>,
    /// The longest array of children or of parents
    longest: usize,
}

impl Structure {
    /// Adds an element to another one. The root has no parent.
    pub fn add<W: Write>(
        &mut self,
        writer: &mut ObjectWriter<W>,
        parent: Option<(ElementId, Order)>,
        kind: &'static str,
        details: Option<Box<Details>>,
    ) -> ElementId {
        // Objects of a file have numbers of 32 bits as well.
        let id = ElementId(u32::try_from(self.elements.len()).unwrap_or(u32::MAX));
        let own = details
            .as_ref()
            .and_then(|details| details.language.clone());
        let around = || self.language(parent?.0);
        let language = own.or_else(around);
        self.elements.push(Element {
            object: writer.allocate(),
            parent: parent.map(|(parent, _)| parent),
            kind,
            details,
            language,
            children: Vec::new(),
        });
        if let Some((parent, order)) = parent {
            self.push(parent, order, Child::Element(id));
        }
        id
    }

    fn get(&self, id: ElementId) -> Option<&Element> {
        self.elements.get(id.0 as usize)
    }

    fn push(&mut self, id: ElementId, order: Order, child: Child) {
        if let Some(element) = self.elements.get_mut(id.0 as usize) {
            element.children.push((order, child));
        }
    }

    /// The standard type of an element
    pub fn kind(&self, id: ElementId) -> &'static str {
        self.get(id).map_or("NonStruct", |element| element.kind)
    }

    pub fn set_kind(&mut self, id: ElementId, kind: &'static str) {
        if let Some(element) = self.elements.get_mut(id.0 as usize) {
            element.kind = kind;
        }
    }

    /// The language of its text, unless that is the one of the document
    pub fn language(&self, id: ElementId) -> Option<Arc<str>> {
        self.get(id)?.language.clone()
    }

    pub fn parent(&self, id: ElementId) -> Option<ElementId> {
        self.get(id)?.parent
    }

    /// Puts the cells of a row at the places of their columns.
    pub fn order_cells(&mut self, row: ElementId, columns: &HashMap<ElementId, u32>) {
        let Some(element) = self.elements.get_mut(row.0 as usize) else {
            return;
        };
        for (order, child) in &mut element.children {
            if let Child::Element(cell) = child {
                if let Some(column) = columns.get(cell) {
                    *order = (0, *column, 0);
                }
            }
        }
    }

    /// What of an element is where it must not be: the type around it, or what in it has no
    /// place there
    pub fn misplaced(&self, id: ElementId) -> Option<String> {
        let element = self.get(id)?;
        let kind = element.kind;
        let around = element.parent.map(|parent| self.kind(parent));
        if let Some(around) = around.filter(|around| !fits(around, kind)) {
            return Some(format!("{kind} is directly in {around}"));
        }
        let has = |wanted: fn(&Child) -> bool| element.children.iter().any(|(_, c)| wanted(c));
        if !holds_content(kind) && has(|child| matches!(child, Child::Content { .. })) {
            return Some(format!("text or an image is directly in {kind}"));
        }
        // A file has an annotation of its own kind.
        if !matches!(kind, "Link" | "Annot") && has(|c| matches!(c, Child::Annotation { .. })) {
            return Some(format!("a link has the role {kind} instead of Link"));
        }
        None
    }

    pub fn details(&self, id: ElementId) -> Option<&Details> {
        self.get(id)?.details.as_deref()
    }

    pub fn details_mut(&mut self, id: ElementId) -> Option<&mut Details> {
        let element = self.elements.get_mut(id.0 as usize)?;
        Some(element.details.get_or_insert_with(Box::default))
    }

    /// The elements in the order of reading, each with how deep it is
    pub fn in_order(&self) -> Vec<ElementId> {
        let mut found = Vec::with_capacity(self.elements.len());
        let mut open: Vec<ElementId> = Vec::new();
        let roots = (0u32..).zip(&self.elements);
        open.extend(
            roots
                .filter(|(_, element)| element.parent.is_none())
                .map(|(number, _)| ElementId(number)),
        );
        open.reverse();
        while let Some(id) = open.pop() {
            found.push(id);
            let Some(element) = self.get(id) else {
                continue;
            };
            let mut children: Vec<(Order, ElementId)> = Vec::new();
            for (order, child) in &element.children {
                if let Child::Element(child) = child {
                    children.push((*order, *child));
                }
            }
            children.sort_by_key(|(order, _)| *order);
            open.extend(children.iter().rev().map(|(_, child)| *child));
        }
        found
    }

    /// A key of the parent tree for a page, a form or an annotation. What it leads to follows
    /// with [`Self::write_marks`] or is an element.
    fn new_key(&mut self, value: ObjectRef) -> i64 {
        self.parents.push(value);
        (self.parents.len() - 1) as i64
    }

    /// Writes which elements the marked-content sequences of a page or form belong to, and
    /// returns the key for that.
    pub fn write_marks<W: Write>(
        &mut self,
        writer: &mut ObjectWriter<W>,
        page: ObjectRef,
        form: Option<ObjectRef>,
        marks: &[Mark],
    ) -> Result<Option<i64>> {
        if marks.is_empty() {
            return Ok(None);
        }
        let mut parents = Vec::with_capacity(marks.len());
        for (number, (id, order)) in (0u32..).zip(marks) {
            parents.push(self.get(*id).map_or(PdfValue::Null, |e| e.object.into()));
            let child = Child::Content { page, form, number };
            self.push(*id, *order, child);
        }
        self.longest = self.longest.max(parents.len());
        let target = writer.allocate();
        writer.write(target, &PdfValue::Array(parents))?;
        Ok(Some(self.new_key(target)))
    }

    /// Adds an annotation to an element and returns its key.
    pub fn add_annotation(
        &mut self,
        (id, order): Mark,
        page: ObjectRef,
        object: ObjectRef,
    ) -> Option<i64> {
        let owner = self.get(id)?.object;
        self.push(id, order, Child::Annotation { page, object });
        Some(self.new_key(owner))
    }

    /// The longest array that the structure needs
    pub fn longest_array(&self) -> usize {
        let children = self.elements.iter().map(|element| element.children.len());
        children.max().unwrap_or(0).max(self.longest)
    }

    /// Writes all elements and returns the root of the structure.
    pub fn write<W: Write>(mut self, writer: &mut ObjectWriter<W>) -> Result<ObjectRef> {
        let root = writer.allocate();
        let mut roles: BTreeMap<Arc<str>, &'static str> = BTreeMap::new();
        let mut ids = Vec::new();
        let objects: Vec<ObjectRef> = self.elements.iter().map(|e| e.object).collect();
        let object = |id: ElementId| objects.get(id.0 as usize).copied();
        for (number, element) in self.elements.iter_mut().enumerate() {
            let details = element.details.take();
            let mut name = element.kind.to_string();
            if let Some(role) = details.as_ref().and_then(|details| details.role.clone()) {
                name = role_name(&mut roles, role, element.kind);
            }
            let parent = element.parent.and_then(object).unwrap_or(root);
            let mut dict = PdfDict::of_type("StructElem")
                .with("S", PdfValue::name(name))
                .with("P", parent);
            element.children.sort_by_key(|(order, _)| *order);
            put_children(&mut dict, &element.children, object);
            element.children = Vec::new();
            if let Some(details) = details {
                if details.has_id {
                    let id = PdfValue::Bytes(format!("note{number:08}").into_bytes());
                    dict.insert("ID", id.clone());
                    ids.push((id, element.object.into()));
                }
                put_details(&mut dict, *details);
            }
            writer.write_dict(element.object, dict)?;
        }
        let tops = self.elements.iter().filter(|e| e.parent.is_none());
        let tops: Vec<ObjectRef> = tops.map(|element| element.object).collect();
        let keys = self.parents.len() as i64;
        let parents = (0i64..).zip(self.parents);
        let parents = parents.map(|(key, value)| (key.into(), value.into()));
        let parents = names::tree(writer, "Nums", parents.collect())?;
        let parent_tree = writer.allocate();
        writer.write_dict(parent_tree, parents)?;
        let mut dict = PdfDict::of_type("StructTreeRoot")
            .with("K", references(&tops))
            .with("ParentTree", parent_tree)
            .with("ParentTreeNextKey", keys);
        if !roles.is_empty() {
            let mut map = PdfDict::new();
            for (role, kind) in roles {
                map.insert(&*role, PdfValue::name(kind));
            }
            dict.insert("RoleMap", map);
        }
        if !ids.is_empty() {
            let ids = names::tree(writer, "Names", ids)?;
            dict.insert("IDTree", ids);
        }
        writer.write_dict(root, dict)?;
        Ok(root)
    }
}

/// The name for a type of the author. One that stands for two standard types gets another name
/// for the second of them.
fn role_name(
    roles: &mut BTreeMap<Arc<str>, &'static str>,
    role: Arc<str>,
    kind: &'static str,
) -> String {
    let mut name = role;
    loop {
        match roles.get(&name) {
            Some(known) if *known == kind => return name.to_string(),
            Some(_) => name = format!("{name}-{kind}").into(),
            None => {
                roles.insert(Arc::clone(&name), kind);
                return name.to_string();
            }
        }
    }
}

fn put_children(
    dict: &mut PdfDict,
    children: &[(Order, Child)],
    object: impl Fn(ElementId) -> Option<ObjectRef>,
) {
    // What is on this page needs no page of its own.
    let page = children.iter().find_map(|(_, child)| match child {
        Child::Content { page, .. } => Some(*page),
        _ => None,
    });
    let mut kids: Vec<PdfValue> = Vec::with_capacity(children.len());
    for (_, child) in children {
        let kid = match child {
            Child::Element(id) => match object(*id) {
                Some(object) => object.into(),
                None => continue,
            },
            Child::Content {
                page: on,
                form: None,
                number,
            } if Some(*on) == page => i64::from(*number).into(),
            Child::Content {
                page: on,
                form,
                number,
            } => {
                let mut dict = PdfDict::of_type("MCR").with("Pg", *on);
                if let Some(form) = form {
                    dict.insert("Stm", *form);
                }
                dict.with("MCID", i64::from(*number)).into()
            }
            Child::Annotation { page, object } => PdfDict::of_type("OBJR")
                .with("Pg", *page)
                .with("Obj", *object)
                .into(),
        };
        kids.push(kid);
    }
    if let Some(page) = page {
        dict.insert("Pg", page);
    }
    match <[PdfValue; 1]>::try_from(kids) {
        Ok([kid]) => dict.insert("K", kid),
        Err(kids) if kids.is_empty() => {}
        Err(kids) => dict.insert("K", kids),
    }
}

fn put_details(dict: &mut PdfDict, details: Details) {
    let mut attributes = Vec::new();
    let of = |owner: &str| PdfDict::new().with("O", PdfValue::name(owner));
    if details.scope.is_some() || details.spans.is_some() {
        let mut table = of("Table");
        if let Some(scope) = details.scope {
            let scope = match scope {
                Scope::Row => "Row",
                Scope::Column => "Column",
            };
            table.insert("Scope", PdfValue::name(scope));
        }
        for (key, count) in ["RowSpan", "ColSpan"]
            .iter()
            .zip(details.spans.unwrap_or([1; 2]))
        {
            if count > 1 {
                table.insert(*key, i64::from(count));
            }
        }
        attributes.push(PdfValue::from(table));
    }
    if let Some(numbering) = details.list_numbering {
        let list = of("List").with("ListNumbering", PdfValue::name(numbering));
        attributes.push(list.into());
    }
    if let Some(bounds) = details.bounds {
        attributes.push(of("Layout").with("BBox", PdfValue::numbers(&bounds)).into());
    }
    match <[PdfValue; 1]>::try_from(attributes) {
        Ok([only]) => dict.insert("A", only),
        Err(attributes) if attributes.is_empty() => {}
        Err(attributes) => dict.insert("A", attributes),
    }
    if let Some(language) = details.language {
        dict.insert("Lang", PdfValue::text(&*language));
    }
    if let Some(text) = details.alternative_text {
        dict.insert("Alt", PdfValue::text(text));
    }
    if let Some(text) = details.expansion {
        dict.insert("E", PdfValue::text(text));
    }
}

/// Bytes of the longest text of the structure, for the limits of PDF/A
impl Structure {
    pub fn longest_text(&self) -> usize {
        let details = self.elements.iter().filter_map(|e| e.details.as_ref());
        let texts = details.flat_map(|details| [&details.alternative_text, &details.expansion]);
        let lengths = texts.flatten().map(|text| encode_text_string(text).len());
        lengths.max().unwrap_or(0)
    }

    /// The longest name of a type of the author, in bytes
    pub fn longest_name(&self) -> usize {
        let details = self.elements.iter().filter_map(|e| e.details.as_ref());
        let names = details.filter_map(|details| details.role.as_ref());
        names.map(|name| name.len()).max().unwrap_or(0)
    }
}
