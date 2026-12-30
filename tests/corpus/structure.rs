//! Tagged PDF: a reader finds the text of a document in the order of the document.
//!
//! What a file has is read by `PdfValidator`, which compares the marked content, the elements
//! and the parent tree. What it should have is found out here from the tree of formatting
//! objects alone, without layout.

use crate::containers::{self, Random};
use crate::runner::{conversion_of, documents, parse, source_of, tree_of};
use crate::together;
use fop_core::style::{LinefeedTreatment, TextTransform, Visibility};
use fop_core::tree::RetrievePositionWithinTable;
use fop_core::{FoNode, FoNodeData, FoTree, NodeId};
use fop_render::{
    PdfALevel, PdfCompliance, PdfRenderer, PdfValidator, TaggedContent, TaggedElement,
    ValidationResult,
};

/// Stands for a number that only the layout knows.
const NUMBER: char = '\u{1}';

/// A tagged file of a document
fn tagged(fo: &str, tree: &FoTree) -> Vec<u8> {
    let conversion = conversion_of(fo);
    let renderer = PdfRenderer::for_conversion(&conversion);
    let mut settings = renderer.document(tree);
    settings.accessible = true;
    settings.compress = false;
    let pdf = renderer.convert_with(settings, tree);
    pdf.expect("test: a tagged file")
}

fn is_block(kind: &str) -> bool {
    !matches!(
        kind,
        "Span" | "Quote" | "Reference" | "Code" | "Link" | "Annot" | "Figure"
    )
}

/// The text of elements. Blocks have white space around them.
fn read(elements: &[TaggedElement], text: &mut String) {
    for element in elements {
        read_element(element, text);
    }
}

fn read_element(element: &TaggedElement, text: &mut String) {
    // The letters in a picture are no text of the document.
    if element.kind == "Figure" {
        return;
    }
    if is_block(&element.kind) {
        text.push(' ');
    }
    for content in &element.content {
        match content {
            TaggedContent::Element(element) => read_element(element, text),
            TaggedContent::Text(part) => text.push_str(part),
            TaggedContent::Annotation => {}
        }
    }
    if is_block(&element.kind) {
        text.push(' ');
    }
}

/// All text of a tagged file in the order of its structure
pub fn text_in_order(fo: &str, tree: &FoTree) -> (Vec<u8>, String) {
    let pdf = tagged(fo, tree);
    let mut text = String::new();
    read(&PdfValidator::new().structure(&pdf), &mut text);
    (pdf, text)
}

/// How many marked contents are in one that has a number. ISO 32000-1, 14.6.1, allows that,
/// but poppler takes the end of the inner one for that of the outer one, and does not find the
/// text after it.
fn nested_marks(pdf: &[u8]) -> usize {
    let mut open: Vec<bool> = Vec::new();
    let mut count = 0;
    for line in pdf.split(|byte| *byte == b'\n') {
        if line.ends_with(b" BDC") || line.ends_with(b" BMC") {
            count += usize::from(open.contains(&true));
            open.push(line.windows(6).any(|part| part == b"/MCID "));
        } else if line == b"EMC" {
            open.pop();
        }
    }
    count
}

/// The text that a document should have
fn text_of(fo: &FoTree) -> String {
    let mut text = String::new();
    if let Some((root, _)) = fo.root() {
        write_text(fo, root, &mut text);
    }
    text
}

fn write_text(fo: &FoTree, id: NodeId, text: &mut String) {
    let node = fo.get(id).expect("test: a node");
    let role = node.style.semantics.role.as_deref();
    if role == Some("artifact") {
        // Words on both sides are still two if there was white space in it.
        let mut inside = match &node.data {
            FoNodeData::Text(part) => part.to_string(),
            _ => String::new(),
        };
        for child in fo.children(id) {
            write_text(fo, child, &mut inside);
        }
        text.extend(inside.chars().filter(|c| c.is_whitespace()));
        return;
    }
    let is_visible = node.style.stacking.visibility == Visibility::Visible;
    match &node.data {
        FoNodeData::Text(part) => {
            let around = node.parent().and_then(|parent| fo.get(parent));
            let is_visible =
                around.is_none_or(|n| n.style.stacking.visibility == Visibility::Visible);
            if is_visible {
                write_words(node, part, text);
            } else {
                text.extend(part.chars().filter(|c| c.is_whitespace()));
            }
            return;
        }
        FoNodeData::Character { character } if is_visible => {
            write_words(node, &character.to_string(), text);
            return;
        }
        // Content that is repeated or shown somewhere else, and descriptions
        FoNodeData::StaticContent { .. }
        | FoNodeData::Marker { .. }
        | FoNodeData::Title
        // They are a part of the page numbers.
        | FoNodeData::FolioPrefix
        | FoNodeData::FolioSuffix
        | FoNodeData::Declarations
        | FoNodeData::LayoutMasterSet
        | FoNodeData::BookmarkTree => return,
        FoNodeData::Leader => {
            text.push(' ');
            return;
        }
        FoNodeData::PageNumber
        | FoNodeData::PageNumberCitation { .. }
        | FoNodeData::PageNumberCitationLast { .. } => {
            if is_visible {
                text.push(NUMBER);
            }
            return;
        }
        FoNodeData::ExternalGraphic { .. } | FoNodeData::InstreamForeignObject { .. } => return,
        _ => {}
    }
    let is_inline = matches!(
        node.data,
        FoNodeData::Inline
            | FoNodeData::BasicLink { .. }
            | FoNodeData::Wrapper
            | FoNodeData::BidiOverride
            | FoNodeData::Footnote
    );
    if let FoNodeData::RetrieveTableMarker {
        retrieve_class_name,
        retrieve_position,
        ..
    } = &node.data
    {
        // A reader hears the header of the first part of a table and the footer of the last one.
        // Which markers these get is known without layout for these positions (6.13.7).
        let markers: Vec<NodeId> = fo
            .iter()
            .filter(|(_, node)| {
                matches!(&node.data, FoNodeData::Marker { marker_class_name }
                    if marker_class_name == retrieve_class_name)
            })
            .map(|(id, _)| id)
            .collect();
        let marker = match retrieve_position {
            RetrievePositionWithinTable::FirstStarting => markers.first(),
            RetrievePositionWithinTable::LastStarting | RetrievePositionWithinTable::LastEnding => {
                markers.last()
            }
            other => panic!("test: only the layout knows {other:?}"),
        };
        for child in marker.into_iter().flat_map(|marker| fo.children(*marker)) {
            write_text(fo, child, text);
        }
        return;
    }
    if !is_inline {
        text.push(' ');
    }
    let is_footer = |id: &NodeId| {
        let node = fo.get(*id);
        node.is_some_and(|node| matches!(node.data, FoNodeData::TableFooter))
    };
    // The footer of a table is before its bodies in the document, but not for a reader.
    let children: Vec<NodeId> = fo.children(id).collect();
    let (footers, others): (Vec<_>, Vec<_>) = children.into_iter().partition(is_footer);
    for child in others.into_iter().chain(footers) {
        write_text(fo, child, text);
    }
    if !is_inline {
        text.push(' ');
    }
}

fn write_words(node: &FoNode, part: &str, text: &mut String) {
    let style = &node.style.text;
    let part = match style.linefeed_treatment {
        LinefeedTreatment::Ignore => part.replace('\n', ""),
        LinefeedTreatment::TreatAsZeroWidthSpace => part.replace('\n', "\u{200B}"),
        _ => part.to_string(),
    };
    match style.transform {
        TextTransform::Uppercase => text.push_str(&part.to_uppercase()),
        TextTransform::Lowercase => text.push_str(&part.to_lowercase()),
        _ => text.push_str(&part),
    }
}

/// Words, without characters that nobody sees
fn words(text: &str) -> Vec<String> {
    let is_seen = |c: &char| !matches!(c, '\u{AD}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}');
    let words = text.split_whitespace();
    let words = words.map(|word| word.chars().filter(is_seen).collect::<String>());
    words.filter(|word| !word.is_empty()).collect()
}

/// Whether a word is the expected one, in which numbers can be any
fn is_word(expected: &str, found: &str) -> bool {
    let mut parts = expected.split(NUMBER);
    let first = parts.next().unwrap_or_default();
    let Some(mut rest) = found.strip_prefix(first) else {
        return false;
    };
    let mut parts = parts.peekable();
    if parts.peek().is_none() {
        return rest.is_empty();
    }
    while let Some(part) = parts.next() {
        if parts.peek().is_none() {
            return rest.ends_with(part);
        }
        let Some(at) = rest.find(part) else {
            return false;
        };
        rest = &rest[at + part.len()..];
    }
    true
}

/// Compares a tagged file with its document.
fn compare(name: &str, fo: &str, tree: &FoTree) {
    let pdf = tagged(fo, tree);
    let result = PdfValidator::new().validate_pdf(&pdf);
    assert!(!result.has_errors(), "{name}: {:?}", result.issues());
    // What is unclear without the structure is unclear with it, and nothing else.
    let conversion = conversion_of(fo);
    let untagged = PdfRenderer::for_conversion(&conversion).convert(tree);
    let untagged = PdfValidator::new().validate_pdf(&untagged.expect("test: a file"));
    let count = |result: &ValidationResult| result.issues().len();
    assert_eq!(
        count(&result),
        count(&untagged),
        "{name}: {:?}",
        result.issues()
    );
    assert_eq!(nested_marks(&pdf), 0, "{name}");
    let elements = PdfValidator::new().structure(&pdf);
    // Among them is that every row of a table has the same columns.
    let accessible = PdfValidator::new().with_pdfua().validate_pdf(&pdf);
    let irregular = accessible.issues().into_iter();
    let irregular: Vec<String> = irregular.filter(|i| i.contains("7.5)")).collect();
    assert_eq!(irregular, [""; 0], "{name}");
    let mut found = String::new();
    read(&elements, &mut found);
    let (found, expected) = (words(&found), words(&text_of(tree)));
    for (at, pair) in expected.iter().zip(&found).enumerate() {
        let near = |words: &[String]| words[at.saturating_sub(4)..].join(" ");
        let near = |words: &[String]| near(words).chars().take(200).collect::<String>();
        assert!(
            is_word(pair.0, pair.1),
            "{name}: word {at} is {:?} instead of {:?}\nfound    {}\nexpected {}",
            pair.1,
            pair.0,
            near(&found),
            near(&expected),
        );
    }
    let count = (found.len(), expected.len());
    assert_eq!(count.0, count.1, "{name}: words");
}

#[test]
fn all_documents_have_their_text_in_order() {
    let mut count = 0;
    for name in documents() {
        if let Some(tree) = tree_of(&name) {
            compare(&name, &source_of(&name), &tree);
            count += 1;
        }
    }
    assert!(count > 60, "{count}");
}

#[test]
fn random_documents_have_their_text_in_order() {
    for seed in 1..=40 {
        for (kind, fo) in [
            ("together", together::random_document(seed)),
            ("containers", containers::random_document(seed)),
        ] {
            let tree = parse(&fo).expect("test: a valid document");
            compare(&format!("{kind} {seed}"), &fo, &tree);
        }
    }
}

/// Words of several scripts, with characters that nobody sees
const WORDS: [&str; 14] = [
    "word",
    "another",
    "\u{5D0}\u{5D1}\u{5D2}",
    "\u{5E9}\u{5DC}\u{5D5}\u{5DD}",
    "\u{645}\u{631}\u{62D}\u{628}\u{627}",
    "日本語の文書",
    "Kind\u{AD}er\u{AD}gar\u{AD}ten",
    "12,5",
    "(a-b)",
    "e\u{301}te\u{301}",
    "fifteenfifteenfifteenfifteenfifteen",
    "zero\u{200B}width",
    "\u{E000}private",
    "end.",
];

/// Documents for all that can be around a text: roles, languages, wrappers, both directions,
/// lists and tables in each other, footnotes, floats and leaders, in one to three columns
struct Mixed {
    random: Random,
    fo: String,
    count: usize,
    is_in_cell: bool,
    /// In a list in a cell
    is_narrow: bool,
}

impl Mixed {
    fn document(seed: u64) -> String {
        let mut mixed = Self {
            random: Random(seed * 0x9e37_79b9 + 3),
            fo: String::new(),
            count: 0,
            is_in_cell: false,
            is_narrow: false,
        };
        for _ in 0..3 + mixed.random.below(8) {
            mixed.block(3, true);
        }
        let columns = 1 + mixed.random.below(3);
        format!(
            r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"
  xmlns:fox="http://xmlgraphics.apache.org/fop/extensions" xml:lang="en">
<fo:layout-master-set><fo:simple-page-master master-name="p" page-width="400pt"
  page-height="300pt" margin="20pt"><fo:region-body column-count="{columns}" margin="20pt"/>
  <fo:region-before extent="15pt"/></fo:simple-page-master></fo:layout-master-set>
<fo:page-sequence master-reference="p"><fo:static-content flow-name="xsl-region-before">
  <fo:block>Header <fo:page-number/><fo:retrieve-marker retrieve-class-name="m"/></fo:block>
</fo:static-content><fo:flow flow-name="xsl-region-body">{}</fo:flow></fo:page-sequence>
</fo:root>"#,
            mixed.fo
        )
    }

    fn pick(&mut self, from: &[&'static str]) -> &'static str {
        from[self.random.below(from.len() as u64) as usize]
    }

    fn text(&mut self) {
        for _ in 0..=self.random.below(5) {
            let word = self.pick(&WORDS);
            self.count += 1;
            let number = self.count;
            let space = self.pick(&[" ", " ", " ", "\n  ", ""]);
            self.fo.push_str(&format!("{word}{number}{space}"));
        }
    }

    fn inline(&mut self, depth: u32, has_notes: bool) {
        for _ in 0..=self.random.below(3) {
            self.text();
            if depth == 0 {
                continue;
            }
            let (open, close) = match self.random.below(13) {
                0 => ("<fo:inline>", "</fo:inline>"),
                1 => (r#"<fo:wrapper role="Quote">"#, "</fo:wrapper>"),
                2 => (r#"<fo:wrapper color="red">"#, "</fo:wrapper>"),
                3 => (r#"<fo:inline xml:lang="he">"#, "</fo:inline>"),
                4 => (
                    r#"<fo:bidi-override direction="rtl" unicode-bidi="embed">"#,
                    "</fo:bidi-override>",
                ),
                5 => (
                    r#"<fo:basic-link external-destination="url(https://example.org/)">"#,
                    "</fo:basic-link>",
                ),
                6 => (r#"<fo:inline font-size="60%" role="tiny">"#, "</fo:inline>"),
                7 => (r#"<fo:inline visibility="hidden">"#, "</fo:inline>"),
                8 => (r#"<fo:inline role="artifact">"#, "</fo:inline>"),
                9 => (
                    r#"<fo:inline opacity="0.5" border="1pt solid">"#,
                    "</fo:inline>",
                ),
                10 => {
                    let leader = self.pick(&[
                        r#"<fo:leader leader-pattern="dots" leader-length="20pt"/>"#,
                        "<fo:leader/>",
                        r#"<fo:character character="&#x20;"/>"#,
                        r#"<fo:character character="c"/>"#,
                        "<fo:page-number/>",
                    ]);
                    self.fo.push_str(leader);
                    continue;
                }
                11 if has_notes => {
                    self.fo
                        .push_str("<fo:footnote><fo:inline>*</fo:inline><fo:footnote-body>");
                    self.block(1, false);
                    self.fo.push_str("</fo:footnote-body></fo:footnote>");
                    continue;
                }
                _ => continue,
            };
            self.fo.push_str(open);
            self.inline(depth - 1, has_notes);
            self.fo.push_str(close);
        }
    }

    fn block(&mut self, depth: u32, has_notes: bool) {
        match self.random.below(if depth == 0 { 6 } else { 11 }) {
            6 => self.table(depth - 1, has_notes),
            7 => self.list(depth - 1, has_notes),
            8 => {
                self.fo.push_str(r#"<fo:block-container role="Art">"#);
                self.block(depth - 1, has_notes);
                self.block(depth - 1, has_notes);
                self.fo.push_str("</fo:block-container>");
            }
            9 => {
                self.fo.push_str("<fo:wrapper xml:lang=\"fr\">");
                self.block(depth - 1, has_notes);
                self.fo.push_str("</fo:wrapper>");
            }
            10 if has_notes => {
                self.fo.push_str(r#"<fo:float float="before">"#);
                self.block(0, false);
                self.fo.push_str("</fo:float>");
            }
            _ => {
                let attributes = self.pick(&[
                    "",
                    r#"role="H1""#,
                    r#"role="intro" xml:lang="ja""#,
                    r#"text-align="justify" background-color="yellow""#,
                    r#"text-transform="uppercase""#,
                    r#"font-family="Courier" border="1pt solid" widows="1" orphans="1""#,
                    r#"hyphenate="true" language="en" fox:border-radius="4pt" border="1pt solid""#,
                ]);
                self.fo.push_str(&format!("<fo:block {attributes}>"));
                if self.random.one_in(5) {
                    self.fo
                        .push_str(r#"<fo:marker marker-class-name="m">shown above</fo:marker>"#);
                }
                if self.random.one_in(4) {
                    let set =
                        self.pick(&["font-size=\"150%\"", "font-weight=\"bold\" color=\"red\""]);
                    self.fo
                        .push_str(&format!("<fo:initial-property-set {set}/>"));
                }
                self.inline(2, has_notes);
                self.fo.push_str("</fo:block>");
            }
        }
    }

    fn cells(&mut self, depth: u32, has_notes: bool) {
        let is_wide = self.random.one_in(4);
        let widths: &[&str] = if is_wide {
            &[r#" number-columns-spanned="2""#]
        } else if self.random.one_in(4) {
            // Only one of the two columns has a cell.
            &[r#" column-number="2""#]
        } else {
            &["", ""]
        };
        for width in widths {
            self.fo.push_str(&format!("<fo:table-cell{width}>"));
            let was_in_cell = std::mem::replace(&mut self.is_in_cell, true);
            self.block(depth, has_notes);
            self.is_in_cell = was_in_cell;
            self.fo.push_str("</fo:table-cell>");
        }
    }

    /// A row of a header or footer with a marker of the table with this number
    fn sum(&mut self, part: &str, table: usize) {
        let position = if part == "header" {
            "first-starting"
        } else {
            self.pick(&["last-starting", "last-ending"])
        };
        self.fo.push_str(&format!(
            r#"<fo:table-row><fo:table-cell number-columns-spanned="2"><fo:block>Sum <fo:retrieve-table-marker
                 retrieve-class-name="sum{table}" retrieve-position-within-table="{position}"/> so far</fo:block></fo:table-cell></fo:table-row>"#
        ));
    }

    fn table(&mut self, depth: u32, has_notes: bool) {
        self.count += 1;
        let table = self.count;
        // A table in a list has only the room of the list item body. If the list is in a cell of
        // a column of the page, a header has a letter in each line and is as high as the page.
        let has_sums = self.random.one_in(2) && !self.is_narrow;
        self.fo
            .push_str(r#"<fo:table table-layout="fixed" width="100%">"#);
        for part in ["header", "footer", "body", "body"] {
            if part != "body" && self.random.one_in(2) {
                continue;
            }
            self.fo.push_str(&format!("<fo:table-{part}>"));
            // Some rows are cells side by side.
            // The first row of each part has to have a marker, or the header is empty there.
            let has_rows = self.random.below(3) > 0 || has_sums;
            if has_sums && part != "body" {
                // One that is as high as a page would retrieve nothing.
                self.sum(part, table);
                self.fo.push_str(&format!("</fo:table-{part}>"));
                continue;
            }
            for _ in 0..=self.random.below(3) {
                if has_rows && self.random.one_in(6) {
                    self.fo.push_str(r#"<fo:table-row visibility="collapse">"#);
                    self.cells(0, false);
                    self.fo.push_str("</fo:table-row>");
                } else if has_rows {
                    self.fo.push_str("<fo:table-row>");
                    if has_sums && part == "body" {
                        self.count += 1;
                        self.fo.push_str(&format!(
                            r#"<fo:marker marker-class-name="sum{table}">sum <fo:inline color="red">{}</fo:inline></fo:marker>"#,
                            self.count
                        ));
                    }
                    self.cells(depth, has_notes && part == "body");
                    self.fo.push_str("</fo:table-row>");
                } else {
                    self.fo.push_str(
                        r#"<fo:table-cell starts-row="true"><fo:block/></fo:table-cell>"#,
                    );
                    self.fo.push_str(r#"<fo:table-cell ends-row="true">"#);
                    self.block(0, false);
                    self.fo.push_str("</fo:table-cell>");
                }
            }
            self.fo.push_str(&format!("</fo:table-{part}>"));
        }
        self.fo.push_str("</fo:table>");
    }

    fn list(&mut self, depth: u32, has_notes: bool) {
        let was_narrow = self.is_narrow;
        self.is_narrow |= self.is_in_cell;
        self.fo
            .push_str(r#"<fo:list-block provisional-distance-between-starts="20pt">"#);
        for number in 1..=1 + self.random.below(3) {
            self.fo.push_str(&format!(
                r#"<fo:list-item><fo:list-item-label end-indent="label-end()"><fo:block>{number}.</fo:block></fo:list-item-label><fo:list-item-body start-indent="body-start()">"#
            ));
            self.block(depth, has_notes);
            self.fo.push_str("</fo:list-item-body></fo:list-item>");
        }
        self.fo.push_str("</fo:list-block>");
        self.is_narrow = was_narrow;
    }
}

#[test]
fn mixed_documents_have_their_text_in_order() {
    for seed in 1..=10 {
        let fo = Mixed::document(seed);
        let tree = parse(&fo).expect("test: a valid document");
        compare(&format!("mixed {seed}"), &fo, &tree);
    }
}

/// A reader of PDF/A-2a and of PDF/UA-1 finds the same structure.
#[test]
fn other_modes_have_the_same_structure() {
    let fo = source_of("notes/footnotes");
    let tree = tree_of("notes/footnotes").expect("test: a document");
    let plain = PdfValidator::new().structure(&tagged(&fo, &tree));
    assert_eq!(plain.len(), 1);
    let conversion = conversion_of(&fo);
    let renderer = PdfRenderer::for_conversion(&conversion);
    let mut settings = renderer.document(&tree);
    let mode = PdfCompliance::PdfAUA1(PdfALevel::A2a);
    settings.set_compliance(mode).expect("test: a mode");
    settings.info.title = Some("Notes".into());
    settings.info.lang = Some("en".into());
    let refused = renderer.convert_with(settings, &tree);
    // The standard fonts are not in the file.
    let refused = refused
        .expect_err("test: fonts are not embedded")
        .to_string();
    for part in [
        "PDF/A-2a (ISO 19005-2)",
        "PDF/UA-1 (ISO 14289-1)",
        "7.21.4.1",
    ] {
        assert!(refused.contains(part), "{part}: {refused}");
    }
    let untagged = renderer.convert(&tree).expect("test: a file");
    assert!(PdfValidator::new().structure(&untagged).is_empty());
    assert_eq!(
        PdfValidator::new().validate_pdf(&untagged),
        ValidationResult::Valid
    );
}

/// Of three links to objects of the document, one leads to a later page, one to static content
/// that no page shows, and one to an address. A `Link` needs an annotation (ISO 14289-1,
/// 7.18.5), so that the text of the lost one is a `Span`.
#[test]
fn a_link_to_an_object_on_no_page_is_text() {
    let fo = r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"><fo:layout-master-set>
<fo:simple-page-master master-name="a" page-width="200pt" page-height="100pt"><fo:region-body/>
</fo:simple-page-master></fo:layout-master-set><fo:page-sequence master-reference="a">
<fo:static-content flow-name="unused"><fo:block id="lost">nobody</fo:block></fo:static-content>
<fo:flow flow-name="xsl-region-body"><fo:block><fo:basic-link internal-destination="lost">one</fo:basic-link>
<fo:basic-link internal-destination="later">two</fo:basic-link>
<fo:basic-link external-destination="https://example.org/">three</fo:basic-link></fo:block>
<fo:block break-before="page" id="later">end</fo:block></fo:flow></fo:page-sequence></fo:root>"#;
    let tree = parse(fo).expect("test: a valid document");
    let pdf = tagged(fo, &tree);
    let strict = PdfValidator::new_strict().validate_pdf(&pdf);
    assert_eq!(strict, ValidationResult::Valid);
    fn inlines(elements: &[TaggedElement], found: &mut Vec<(String, String, usize)>) {
        for element in elements {
            if matches!(element.kind.as_str(), "Link" | "Span") {
                let mut text = String::new();
                read_element(element, &mut text);
                let annotations = element.content.iter();
                let annotations = annotations.filter(|c| matches!(c, TaggedContent::Annotation));
                found.push((element.kind.clone(), text, annotations.count()));
                continue;
            }
            for content in &element.content {
                if let TaggedContent::Element(child) = content {
                    inlines(std::slice::from_ref(child), found);
                }
            }
        }
    }
    let mut found = Vec::new();
    inlines(&PdfValidator::new().structure(&pdf), &mut found);
    let expected = [("Span", "one", 0), ("Link", "two", 1), ("Link", "three", 1)];
    let expected = expected.map(|(kind, text, count)| (kind.to_string(), text.to_string(), count));
    assert_eq!(found, expected);
}
