//! Tagged PDF, PDF/UA-1 and the levels A of PDF/A
//!
//! The elements that are expected are those of Apache FOP for the same formatting objects,
//! unless a comment says something else; their places follow ISO 32000-1, 14.8.4.

use super::pdf_fonts::build_font::FontBuilder;
use fop_context::{CollectSink, Context, Event};
use fop_core::FoTreeBuilder;
use fop_fonts::{FontPolicy, FontSetBuilder, StandardFonts};
use fop_render::{
    Engine, PdfALevel, PdfCompliance, PdfRenderer, PdfValidator, TaggedContent, TaggedElement,
    ValidationResult,
};
use std::fmt::Write as _;
use std::sync::Arc;

const PIXEL: &str = "data:image/gif;base64,R0lGODlhAQABAIAAAP8AAAAAACwAAAAAAQABAAACAkQBADs=";

/// Letters, Hebrew letters, and what else the documents here have
fn fonts() -> FontSetBuilder {
    let letters: String = (' '..='~').collect();
    let font = FontBuilder::new("Own")
        .chars(&letters, 500)
        .chars("אבג•\u{AD}", 500);
    FontSetBuilder::new().add_bytes(font.build().into())
}

/// Pages of 200pt by 100pt with a header of 20pt and lines of 10pt, so that six are on a page
fn document(attributes: &str, flow: &str) -> String {
    format!(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"
             xmlns:fox="http://xmlgraphics.apache.org/fop/extensions"
             font-family="Own" font-size="10pt" line-height="10pt" {attributes}>
             <fo:layout-master-set>
               <fo:simple-page-master master-name="p" page-width="200pt" page-height="100pt">
                 <fo:region-body margin="20pt"/>
                 <fo:region-before extent="20pt"/>
                 <fo:region-after extent="20pt"/>
               </fo:simple-page-master>
             </fo:layout-master-set>
             <fo:page-sequence master-reference="p">
               <fo:static-content flow-name="xsl-region-before">
                 <fo:block>Header <fo:page-number/></fo:block>
               </fo:static-content>
               <fo:static-content flow-name="xsl-region-after">
                 <fo:block background-color="red">Footer</fo:block>
               </fo:static-content>
               <fo:flow flow-name="xsl-region-body">{flow}</fo:flow>
             </fo:page-sequence>
           </fo:root>"#
    )
}

struct Written {
    pdf: Vec<u8>,
    events: Vec<Event>,
}

/// Writes a document, whose title is "Title", in a mode or only tagged.
fn write(fo: &str, mode: PdfCompliance) -> fop_types::Result<Written> {
    write_in(fonts(), fo, mode)
}

fn write_in(fonts: FontSetBuilder, fo: &str, mode: PdfCompliance) -> fop_types::Result<Written> {
    let fonts = fonts.build(&Context::default()).expect("test: fonts");
    let engine = Engine::new(fonts);
    let sink = Arc::new(CollectSink::default());
    let context = engine.context().sink(Arc::<CollectSink>::clone(&sink));
    let policy = FontPolicy {
        need_embedding: true,
        standard_fonts: StandardFonts::MustEmbed,
    };
    let conversion = engine.conversion(context.build().expect("test: context"), policy);
    let tree = FoTreeBuilder::new().parse_str(fo)?;
    let renderer = PdfRenderer::for_conversion(&conversion);
    let mut settings = renderer.document(&tree);
    settings.set_compliance(mode)?;
    settings.info.title = Some("Title".into());
    settings.accessible = true;
    settings.compress = false;
    let pdf = renderer.convert_with(settings, &tree)?;
    let events = sink.take();
    Ok(Written { pdf, events })
}

fn tagged(flow: &str) -> Written {
    let written = write(&document("", flow), PdfCompliance::Standard);
    let written = written.expect("test: written");
    assert_eq!(
        PdfValidator::new_strict().validate_pdf(&written.pdf),
        ValidationResult::Valid
    );
    written
}

/// An element as `Kind(…)`, with its texts in quotes and `@` for a link
fn outline(element: &TaggedElement, out: &mut String) {
    out.push_str(&element.kind);
    if element.role != element.kind {
        write!(out, "={}", element.role).expect("test: written");
    }
    if let Some(text) = &element.alternative_text {
        write!(out, "[{text}]").expect("test: written");
    }
    if let Some(text) = &element.expansion {
        write!(out, "<{text}>").expect("test: written");
    }
    if let Some(language) = &element.language {
        write!(out, ":{language}").expect("test: written");
    }
    out.push('(');
    let mut last = None;
    for content in &element.content {
        match content {
            TaggedContent::Element(element) => {
                if last.is_some() {
                    out.push(' ');
                }
                outline(element, out);
            }
            TaggedContent::Text(text) => {
                if last.is_some() {
                    out.push(' ');
                }
                write!(out, "'{text}'").expect("test: written");
            }
            TaggedContent::Annotation => out.push_str(" @"),
        }
        last = Some(());
    }
    out.push(')');
}

/// What is in the flow
fn flow_of(pdf: &[u8]) -> String {
    let elements = PdfValidator::new().structure(pdf);
    if elements.is_empty() {
        // Nothing but artifacts
        return String::new();
    }
    let [document] = &elements[..] else {
        panic!("{elements:?}");
    };
    let mut out = String::new();
    outline(document, &mut out);
    let inner = out.strip_prefix("Document(Part(Sect(");
    let inner = inner.and_then(|inner| inner.strip_suffix(")))"));
    inner.unwrap_or_else(|| panic!("{out}")).to_string()
}

fn find<'e>(element: &'e TaggedElement, kind: &str, found: &mut Vec<&'e TaggedElement>) {
    if element.kind == kind {
        found.push(element);
    }
    for content in &element.content {
        if let TaggedContent::Element(element) = content {
            find(element, kind, found);
        }
    }
}

/// The attributes of all elements of a type
fn attributes(pdf: &[u8], kind: &str) -> Vec<String> {
    let elements = PdfValidator::new().structure(pdf);
    let mut found = Vec::new();
    find(&elements[0], kind, &mut found);
    let joined = |element: &&TaggedElement| {
        let all = element.attributes.iter();
        let all: Vec<String> = all.map(|(key, value)| format!("{key} {value}")).collect();
        all.join(", ")
    };
    found.iter().map(joined).collect()
}

fn ids(written: &Written) -> Vec<&str> {
    let events = written.events.iter();
    events.map(|event| event.id.as_str()).collect()
}

#[test]
fn objects_become_elements() {
    for (flow, expected) in [
        ("<fo:block>a</fo:block>", "P('a')"),
        (
            "<fo:block>a <fo:inline>b</fo:inline> c</fo:block>",
            "P('a ' Span('b') ' c')",
        ),
        // Apache FOP makes a Span of each wrapper, which would say nothing.
        (
            r#"<fo:block>a<fo:wrapper color="red">b</fo:wrapper></fo:block>"#,
            "P('a' 'b')",
        ),
        (
            "<fo:block-container><fo:block>a</fo:block></fo:block-container>",
            "Div(P('a'))",
        ),
        (
            r#"<fo:block><fo:basic-link external-destination="url(http://a.b/)">go</fo:basic-link></fo:block>"#,
            "P(Link('go' @))",
        ),
        (
            r#"<fo:block>a<fo:footnote><fo:inline>1</fo:inline><fo:footnote-body><fo:block>n</fo:block></fo:footnote-body></fo:footnote>b</fo:block>"#,
            "P('a' Reference('1') Note(P('n')) 'b')",
        ),
        // A rule and dots are decorations, but words on both sides are two words.
        (
            r#"<fo:block>a<fo:leader leader-pattern="dots" leader-length="20pt"/>b</fo:block>"#,
            "P('a ' 'b')",
        ),
        (
            r#"<fo:block>a<fo:leader leader-pattern="rule" leader-length="20pt"/>b</fo:block>"#,
            "P('a ' 'b')",
        ),
        // The space at the end of the first line is not on the page.
        (
            "<fo:block>aaaaaaaaaaaaaaaaaaaaaaaaaaaa bbbbbbbbbbbbbbbbbbbb</fo:block>",
            "P('aaaaaaaaaaaaaaaaaaaaaaaaaaaa bbbbbbbbbbbbbbbbbbbb')",
        ),
        // A hyphen that is only there because of the line end is U+00AD (14.8.2.2.3).
        (
            "<fo:block>aaaaaaaaaaaaaaaaaaaaaaaaaaaa&#xAD;bbbbbbbbbbbbbbbbbbbb</fo:block>",
            "P('aaaaaaaaaaaaaaaaaaaaaaaaaaaa\u{AD}bbbbbbbbbbbbbbbbbbbb')",
        ),
        // The text is in the order of reading, whatever its direction.
        (
            "<fo:block>a &#x5D0;&#x5D1; &#x5D2;1 b</fo:block>",
            "P('a \u{5D0}\u{5D1} \u{5D2}1 b')",
        ),
        (
            r#"<fo:block border="1pt solid" background-color="red"/>"#,
            "",
        ),
    ] {
        assert_eq!(flow_of(&tagged(flow).pdf), expected, "{flow}");
    }
}

#[test]
fn roles_languages_and_texts_of_the_author() {
    for (flow, expected) in [
        (r#"<fo:block role="H1">a</fo:block>"#, "H1('a')"),
        // Another name keeps its meaning by the role map (14.8.4.1).
        (r#"<fo:block role="Chapter">a</fo:block>"#, "P=Chapter('a')"),
        (
            r#"<fo:wrapper role="Art"><fo:block>a</fo:block></fo:wrapper>"#,
            "Art(P('a'))",
        ),
        (
            r#"<fo:block>a<fo:wrapper role="Quote">b</fo:wrapper></fo:block>"#,
            "P('a' Quote('b'))",
        ),
        // One name for two types gets a second name.
        (
            r#"<fo:block role="x">a<fo:inline role="x">b</fo:inline></fo:block>"#,
            "P=x('a' Span=x-Span('b'))",
        ),
        (r#"<fo:block role="artifact">a</fo:block>"#, ""),
        (
            r#"<fo:block xml:lang="de">a<fo:inline xml:lang="de">b</fo:inline><fo:inline xml:lang="fr-CA">c</fo:inline></fo:block>"#,
            "P:de('a' Span('b') Span:fr-CA('c'))",
        ),
        (
            r#"<fo:block>a<fo:wrapper xml:lang="ja">b</fo:wrapper></fo:block>"#,
            "P('a' Span:ja('b'))",
        ),
        (
            r#"<fo:block><fo:inline fox:abbreviation="for example">e.g.</fo:inline></fo:block>"#,
            "P(Span<for example>('e.g.'))",
        ),
    ] {
        assert_eq!(flow_of(&tagged(flow).pdf), expected, "{flow}");
    }
    let written = tagged(r#"<fo:block role="url(http://a.b/)">a</fo:block>"#);
    assert_eq!(flow_of(&written.pdf), "P('a')");
    assert_eq!(ids(&written), ["render.role-ignored"]);
}

/// The languages are written as they are, also with variants and those for private use (BCP 47,
/// 2.1 and 2.2.7). What is no tag has a warning, once for each.
#[test]
fn languages_that_say_more_than_the_properties() {
    let block = |lang: &str| format!(r#"<fo:block xml:lang="{lang}">a</fo:block>"#);
    let written = tagged(
        &["de-1996", "x-klingon", "sl-rozaj", "none"]
            .map(block)
            .concat(),
    );
    let expected = "P:de-1996('a') P:x-klingon('a') P:sl-rozaj('a') P('a')";
    assert_eq!(flow_of(&written.pdf), expected);
    assert_eq!(ids(&written), [""; 0]);

    // A property takes the place of a part, and the rest of the tag is not known to fit.
    let flow = r#"<fo:block xml:lang="de-1996">a<fo:inline country="AT">b</fo:inline>
        <fo:inline xml:lang="en">c<fo:inline>d</fo:inline></fo:inline></fo:block>"#;
    let expected = "P:de-1996('a' Span:de-AT('b') ' ' Span:en('c' Span('d')))";
    assert_eq!(flow_of(&tagged(flow).pdf), expected);

    let written = tagged(&["en_US", "en_US", "a b"].map(block).concat());
    assert_eq!(flow_of(&written.pdf), "P('a') P('a') P('a')");
    assert_eq!(ids(&written), ["render.language-ignored"; 2]);
    let messages: Vec<&str> = written.events.iter().map(|e| e.message.as_str()).collect();
    assert!(messages[0].contains("\"en_US\" is not a language tag"));
    assert!(messages[1].contains("\"a b\" is not a language tag"));
}

/// Thai SARA AM is one character with two glyphs, so its text is stated (ISO 32000-1, 14.9.4).
/// That is marked content with a number of its own: some readers lose the text behind one that
/// is nested. The text of each glyph is a part of the character (Unicode, NFKD).
#[test]
fn stated_texts_are_not_nested() {
    let font = FontBuilder::new("Thai").chars("\u{E01}\u{E17}\u{E32}\u{E33}\u{E4D}", 500);
    let written = write_in(
        FontSetBuilder::new().add_bytes(font.build().into()),
        &document(
            "",
            "<fo:block font-family=\"Thai\">\u{E01}\u{E33}\u{E17}</fo:block>",
        )
        .replace("Header <fo:page-number/>", "")
        .replace("Footer", ""),
        PdfCompliance::Standard,
    );
    let written = written.expect("test: written");
    assert_eq!(flow_of(&written.pdf), "P('\u{E01}' '\u{E33}' '\u{E17}')");
    let text = String::from_utf8_lossy(&written.pdf);
    let marks = text
        .lines()
        .filter(|line| line.contains("MCID ") || *line == "EMC");
    let marks: Vec<&str> = marks.collect();
    let expected = [
        "/P <</MCID 0>> BDC",
        "EMC",
        "/Span <</MCID 1 /ActualText <FEFF0E33>>> BDC",
        "EMC",
        "/P <</MCID 2>> BDC",
        "EMC",
    ];
    assert!(marks.windows(6).any(|part| part == expected), "{marks:?}");
    for part in ["0E4D", "0E32"] {
        assert!(text.contains(&format!("<{part}>")), "{part}");
    }
}

#[test]
fn images_have_texts() {
    let image = |attributes: &str| {
        format!(r#"<fo:block><fo:external-graphic src="{PIXEL}" {attributes}/></fo:block>"#)
    };
    let written = tagged(&image(r#"fox:alt-text="A red dot""#));
    assert_eq!(flow_of(&written.pdf), "P(Figure[A red dot](''))");
    assert_eq!(ids(&written), [""; 0]);
    let written = tagged(&image(""));
    assert_eq!(flow_of(&written.pdf), "P(Figure(''))");
    assert_eq!(ids(&written), ["render.missing-alternative-text"]);
    let written = tagged(&image(r#"role="artifact""#));
    assert_eq!(flow_of(&written.pdf), "");
    assert_eq!(ids(&written), [""; 0]);
}

/// What is again on the second page is an artifact, and the footer comes last (14.8.4.3.4).
#[test]
fn a_table_over_two_pages_is_one() {
    let row = |text: &str| {
        format!("<fo:table-row><fo:table-cell><fo:block>{text}</fo:block></fo:table-cell></fo:table-row>")
    };
    let rows: String = (1..=6).map(|n| row(&n.to_string())).collect();
    let flow = format!(
        "<fo:table table-layout=\"fixed\" width=\"100%\"><fo:table-header>{}</fo:table-header>\
         <fo:table-footer>{}</fo:table-footer><fo:table-body>{rows}</fo:table-body></fo:table>",
        row("h"),
        row("f"),
    );
    let written = tagged(&flow);
    let text = String::from_utf8_lossy(&written.pdf);
    assert_eq!(text.matches("/Type /Page\n").count(), 2);
    let cells: Vec<String> = (1..=6).map(|n| format!("TR(TD(P('{n}')))")).collect();
    assert_eq!(
        flow_of(&written.pdf),
        format!(
            "Table(THead(TR(TH(P('h')))) TBody({}) TFoot(TR(TD(P('f')))))",
            cells.join(" ")
        )
    );
    assert_eq!(attributes(&written.pdf, "TH"), ["Scope Column"]);
}

#[test]
fn cells_have_their_headers_and_spans() {
    let written = tagged(
        r#"<fo:table table-layout="fixed" width="100%">
             <fo:table-column fox:header="true"/><fo:table-column number-columns-repeated="2"/>
             <fo:table-body>
               <fo:table-cell starts-row="true" number-rows-spanned="2"><fo:block>a</fo:block></fo:table-cell>
               <fo:table-cell ends-row="true" number-columns-spanned="2"><fo:block>b</fo:block></fo:table-cell>
               <fo:table-cell starts-row="true"><fo:block>c</fo:block></fo:table-cell>
               <fo:table-cell ends-row="true"><fo:block/></fo:table-cell>
             </fo:table-body>
           </fo:table>"#,
    );
    assert_eq!(
        flow_of(&written.pdf),
        "Table(TBody(TR(TH(P('a')) TD(P('b'))) TR(TD(P('c')) TD())))"
    );
    assert_eq!(attributes(&written.pdf, "TH"), ["Scope Row, RowSpan 2"]);
    assert_eq!(attributes(&written.pdf, "TD"), ["ColSpan 2", "", ""]);
}

/// An explicit role wins (XSL-FO 1.1, 7.5.1), also for the empty corner of a header. A header
/// cell outside of the header is that of its row (ISO 32000-1, table 349).
#[test]
fn cells_can_have_a_role() {
    let cell = |role: &str, text: &str| {
        format!("<fo:table-cell {role}><fo:block>{text}</fo:block></fo:table-cell>")
    };
    let written = tagged(&format!(
        "<fo:table><fo:table-header><fo:table-row>{}{}</fo:table-row></fo:table-header>\
         <fo:table-body><fo:table-row>{}{}</fo:table-row></fo:table-body></fo:table>",
        cell("role='TD'", "a"),
        cell("", "b"),
        cell("role='TH'", "c"),
        cell("", "d"),
    ));
    assert_eq!(
        flow_of(&written.pdf),
        "Table(THead(TR(TD(P('a')) TH(P('b')))) TBody(TR(TH(P('c')) TD(P('d')))))"
    );
    assert_eq!(
        attributes(&written.pdf, "TH"),
        ["Scope Column", "Scope Row"]
    );
}

/// ISO 32000-1, 12.3.2.3: a name that no name tree has is no destination, so there is no
/// annotation, and the text is that of the document.
#[test]
fn links_to_nothing_are_text() {
    let flow = "<fo:block><fo:basic-link internal-destination='none'>a</fo:basic-link> \
                <fo:basic-link internal-destination='b'>b</fo:basic-link></fo:block>\
                <fo:block id='b'>c</fo:block>";
    let document = document("xml:lang='en'", flow);
    let written = write(&document, PdfCompliance::PdfUA1).expect("test: written");
    assert_eq!(ids(&written), ["layout.unresolved-reference"]);
    assert_eq!(flow_of(&written.pdf), "P(Span('a') ' ' Link('b' @)) P('c')");
    let result = PdfValidator::new_strict().validate_pdf(&written.pdf);
    assert_eq!(result, ValidationResult::Valid);
}

/// A reader counts the cells of a row to find the header of one (ISO 14289-1, 7.5). So they are
/// in the order of the columns, and there is one for every place that the document leaves out.
#[test]
fn every_row_has_a_cell_for_every_column() {
    let cell = |text: &str, attributes: &str| {
        format!("<fo:table-cell {attributes}><fo:block>{text}</fo:block></fo:table-cell>")
    };
    let row = |cells: &[String]| format!("<fo:table-row>{}</fo:table-row>", cells.concat());
    let header = row(&[cell("p", ""), cell("q", ""), cell("r", "")]);
    let head = "TR(TH(P('p')) TH(P('q')) TH(P('r')))";
    for (body, expected, spans) in [
        // Another order in the document than on the page
        (
            row(&[
                cell("3", "column-number=\"3\""),
                cell("1", "column-number=\"1\""),
                cell("2", "column-number=\"2\""),
            ]),
            "TR(TD(P('1')) TD(P('2')) TD(P('3')))",
            vec!["", "", ""],
        ),
        // Missing at the end, at the beginning and in between
        (
            row(&[cell("1", "")]),
            "TR(TD(P('1')) TD())",
            vec!["", "ColSpan 2"],
        ),
        (
            row(&[cell("3", "column-number=\"3\"")]),
            "TR(TD() TD(P('3')))",
            vec!["ColSpan 2", ""],
        ),
        (
            row(&[cell("1", ""), cell("3", "column-number=\"3\"")]),
            "TR(TD(P('1')) TD() TD(P('3')))",
            vec!["", "", ""],
        ),
        // The second row has the place that the cell of the first one leaves.
        (
            row(&[
                cell("1", "number-rows-spanned=\"2\""),
                cell("2", "number-columns-spanned=\"2\""),
            ]) + &row(&[cell("4", "column-number=\"3\"")]),
            "TR(TD(P('1')) TD(P('2'))) TR(TD() TD(P('4')))",
            vec!["RowSpan 2", "ColSpan 2", "", ""],
        ),
        // A row without cells is one all the same, or the cells above would span too many.
        (
            row(&[cell(
                "1",
                "number-rows-spanned=\"2\" number-columns-spanned=\"3\"",
            )]) + "<fo:table-row/>",
            "TR(TD(P('1'))) TR()",
            vec!["RowSpan 2, ColSpan 3"],
        ),
        // A cell whose place is taken moves on, as on the page.
        (
            row(&[
                cell("1", "number-columns-spanned=\"2\""),
                cell("3", "column-number=\"2\""),
            ]),
            "TR(TD(P('1')) TD(P('3')))",
            vec!["ColSpan 2", ""],
        ),
    ] {
        // Wrappers are no part of a table.
        for (before, after) in [("", ""), ("<fo:wrapper color=\"red\">", "</fo:wrapper>")] {
            let flow = format!(
                "<fo:table table-layout=\"fixed\" width=\"100%\">\
                 <fo:table-header>{before}{header}{after}</fo:table-header>\
                 <fo:table-body>{before}{body}{after}</fo:table-body></fo:table>"
            );
            let written = write(&document("xml:lang=\"en\"", &flow), PdfCompliance::PdfUA1);
            let pdf = written.expect("test: written").pdf;
            let expected = format!("Table(THead({head}) TBody({expected}))");
            assert_eq!(flow_of(&pdf), expected, "{body}");
            assert_eq!(attributes(&pdf, "TD"), spans, "{body}");
            assert_eq!(attributes(&pdf, "TH"), ["Scope Column"; 3], "{body}");
            assert_eq!(
                PdfValidator::new_strict().with_pdfua().validate_pdf(&pdf),
                ValidationResult::Valid,
                "{body}"
            );
        }
    }
}

/// Rows with `visibility="collapse"` are not on the pages (XSL-FO 1.1, 7.30.17), and a reader
/// does not hear of empty rows.
#[test]
fn rows_that_are_left_out_have_no_element() {
    let row = |attributes: &str, cells: &str| {
        format!("<fo:table-row {attributes}>{cells}</fo:table-row>")
    };
    let cell = |text: &str, attributes: &str| {
        format!("<fo:table-cell {attributes}><fo:block>{text}</fo:block></fo:table-cell>")
    };
    let gone = r#"visibility="collapse""#;
    let two = |a: &str, b: &str| cell(a, "") + &cell(b, "");
    for (rows, expected, spans) in [
        (
            row("", &two("1", "2")) + &row(gone, &two("3", "4")) + &row("", &two("5", "6")),
            "TR(TD(P('1')) TD(P('2'))) TR(TD(P('5')) TD(P('6')))",
            vec!["", "", "", ""],
        ),
        // A cell over a row that is gone has one row less.
        (
            row(
                "",
                &(cell("1", r#"number-rows-spanned="3""#) + &cell("2", "")),
            ) + &row(gone, &cell("4", ""))
                + &row("", &cell("6", "")),
            "TR(TD(P('1')) TD(P('2'))) TR(TD(P('6')))",
            vec!["RowSpan 2", "", ""],
        ),
        (
            row(
                "",
                &(cell("1", r#"number-rows-spanned="2""#) + &cell("2", "")),
            ) + &row(gone, &cell("4", ""))
                + &row("", &two("5", "6")),
            "TR(TD(P('1')) TD(P('2'))) TR(TD(P('5')) TD(P('6')))",
            vec!["", "", "", ""],
        ),
    ] {
        let flow = format!(
            r#"<fo:table table-layout="fixed" width="100%"><fo:table-body>{rows}</fo:table-body></fo:table>"#
        );
        let written = write(&document("xml:lang=\"en\"", &flow), PdfCompliance::PdfUA1);
        let pdf = written.expect("test: written").pdf;
        assert_eq!(flow_of(&pdf), format!("Table(TBody({expected}))"), "{rows}");
        assert_eq!(attributes(&pdf, "TD"), spans, "{rows}");
        assert_eq!(
            PdfValidator::new_strict().with_pdfua().validate_pdf(&pdf),
            ValidationResult::Valid,
            "{rows}"
        );
    }
}

/// The same for columns: what is left is numbered as it is on the pages, and a cell over a
/// column that is gone has one column less.
#[test]
fn columns_that_are_left_out_have_no_element() {
    let cell = |text: &str, attributes: &str| {
        format!("<fo:table-cell {attributes}><fo:block>{text}</fo:block></fo:table-cell>")
    };
    let row = |cells: &[String]| format!("<fo:table-row>{}</fo:table-row>", cells.concat());
    let wide = r#"number-columns-spanned="3""#;
    let columns = r#"<fo:table-column column-width="20pt"/>
           <fo:table-column column-width="20pt" visibility="collapse"/>
           <fo:table-column column-width="20pt" fox:header="true"/>
           <fo:table-column column-width="20pt"/>"#;
    let rows = row(&[cell("1", ""), cell("2", ""), cell("3", ""), cell("4", "")])
        + &row(&[cell("5", wide), cell("6", "")])
        // Nothing but the place that is left for the reader.
        + &row(&[cell("7", r#"column-number="2""#)]);
    let flow = format!(
        r#"<fo:table table-layout="fixed" width="100%">{columns}<fo:table-body>{rows}</fo:table-body></fo:table>"#
    );
    let written = write(&document("xml:lang=\"en\"", &flow), PdfCompliance::PdfUA1);
    let pdf = written.expect("test: written").pdf;
    let expected = "Table(TBody(TR(TD(P('1')) TH(P('3')) TD(P('4'))) TR(TD(P('5')) TD(P('6'))) \
                    TR(TD())))";
    assert_eq!(flow_of(&pdf), expected);
    let spans = ["", "", "ColSpan 2", "", "ColSpan 3"];
    assert_eq!(attributes(&pdf, "TD"), spans);
    assert_eq!(
        PdfValidator::new_strict().with_pdfua().validate_pdf(&pdf),
        ValidationResult::Valid
    );
}

/// XSL-FO 1.1, 6.7.3, allows one header and one footer, and so does ISO 32000-1, 14.8.4.3.4.
/// The rows of others are on the page like those of a body, where they are in the document.
#[test]
fn a_table_has_one_header_and_one_footer() {
    let part = |name: &str, text: &str| {
        format!(
            "<fo:table-{name}><fo:table-row><fo:table-cell><fo:block>{text}</fo:block>\
             </fo:table-cell></fo:table-row></fo:table-{name}>"
        )
    };
    let parts = part("header", "h")
        + &part("header", "i")
        + &part("footer", "f")
        + &part("footer", "g")
        + &part("body", "b");
    let flow = format!(
        r#"<fo:table table-layout="fixed" width="100%"><fo:table-column/>{parts}</fo:table>"#
    );
    let written = write(&document("xml:lang=\"en\"", &flow), PdfCompliance::PdfUA1);
    let pdf = written.expect("test: written").pdf;
    let expected = "Table(THead(TR(TH(P('h')))) TBody(TR(TH(P('i')))) TBody(TR(TD(P('g')))) \
                    TBody(TR(TD(P('b')))) TFoot(TR(TD(P('f')))))";
    assert_eq!(flow_of(&pdf), expected);
    assert_eq!(
        PdfValidator::new_strict().with_pdfua().validate_pdf(&pdf),
        ValidationResult::Valid
    );
}

/// A reader hears the table once. The header is that of its beginning. A footer with sums is
/// that of its end, or the total would be the first subtotal. The other ones only come again
/// for the eye.
#[test]
fn sums_in_repeated_headers_and_footers_are_heard_once() {
    let retrieve = |class: &str, position: &str| {
        format!(
            r#"<fo:retrieve-table-marker retrieve-class-name="{class}"
                 retrieve-position-within-table="{position}"/>"#
        )
    };
    let row = |number: i32| {
        format!(
            r#"<fo:table-row><fo:marker marker-class-name="sum">{number}0</fo:marker>
               <fo:marker marker-class-name="name"><fo:inline font-weight="bold">{}</fo:inline></fo:marker>
               <fo:table-cell><fo:block>r{number}</fo:block></fo:table-cell></fo:table-row>"#,
            if number == 9 { "Total" } else { "Subtotal" }
        )
    };
    // Six lines are on a page, so the table has three parts with three rows in each. The
    // border is there at every break: it does not tell where the table ends.
    for border in [
        "",
        r#"border-after-style="solid" border-after-width="1mpt" border-after-width.conditionality="retain""#,
    ] {
        let flow = format!(
            r#"<fo:table table-layout="fixed" width="100%" {border}>
                 <fo:table-header><fo:table-cell><fo:block>From {}</fo:block></fo:table-cell></fo:table-header>
                 <fo:table-footer><fo:table-cell><fo:block>{} {}</fo:block></fo:table-cell></fo:table-footer>
                 <fo:table-body>{}</fo:table-body></fo:table><fo:block>after</fo:block>"#,
            retrieve("sum", "first-starting"),
            retrieve("name", "last-ending"),
            retrieve("sum", "last-ending"),
            (1..=9).map(row).collect::<String>()
        );
        let rows: Vec<String> = (1..=9).map(|n| format!("TR(TD(P('r{n}')))")).collect();
        let expected = format!(
            "Table(THead(TR(TH(P('From ' '10')))) TBody({}) TFoot(TR(TD(P(Span('Total') ' ' '90'))))) \
             P('after')",
            rows.join(" ")
        );
        for mode in [
            PdfCompliance::Standard,
            PdfCompliance::PdfUA1,
            PdfCompliance::PdfAUA1(PdfALevel::A2a),
        ] {
            let written = write(&document("xml:lang=\"en\"", &flow), mode);
            let pdf = written.expect("test: written").pdf;
            assert_eq!(flow_of(&pdf), expected, "{border} {mode:?}");
            let mut validator = PdfValidator::new_strict();
            if mode != PdfCompliance::Standard {
                validator = validator.with_pdfua();
            }
            assert_eq!(validator.validate_pdf(&pdf), ValidationResult::Valid);
            // What is not heard is on the pages.
            let text: String = pdf.iter().map(|byte| char::from(*byte)).collect();
            assert!(text.matches("/Artifact <</Type /Pagination>> BDC").count() >= 4);
        }
    }
}

/// What is retrieved is read where the object is that retrieves it, in the elements around that.
#[test]
fn retrieved_content_is_read_in_its_place() {
    let retrieve =
        |class: &str| format!(r#"<fo:retrieve-table-marker retrieve-class-name="{class}"/>"#);
    let (a, b) = (retrieve("a"), retrieve("b"));
    let flow = format!(
        r#"<fo:table table-layout="fixed" width="100%"><fo:table-header><fo:table-row><fo:table-cell>
             <fo:block>one {a} two <fo:inline role="Quote">three {a}</fo:inline> four</fo:block>
             {b}
             <fo:block>five</fo:block>
           </fo:table-cell></fo:table-row></fo:table-header>
           <fo:table-body><fo:table-row>
             <fo:marker marker-class-name="a">A<fo:inline color="red">B</fo:inline>C</fo:marker>
             <fo:marker marker-class-name="b"><fo:block>D</fo:block><fo:block>E</fo:block></fo:marker>
             <fo:table-cell><fo:block>body</fo:block></fo:table-cell></fo:table-row></fo:table-body></fo:table>"#
    );
    let mode = PdfCompliance::PdfAUA1(PdfALevel::A2a);
    let written = write(&document("xml:lang=\"en\"", &flow), mode).expect("test: written");
    assert_eq!(
        flow_of(&written.pdf),
        "Table(THead(TR(TH(\
         P('one ' 'A' Span('B') 'C' ' two ' Quote('three ' 'A' Span('B') 'C') ' four') \
         P('D') P('E') P('five')))) TBody(TR(TD(P('body')))))"
    );
}

/// The styles of a first line, hyphens and the text of both are in the order of the document.
#[test]
fn first_lines_and_hyphens_keep_the_order() {
    // 32 letters are in a line of 160pt, or 16 in the first one.
    let written = tagged(
        r#"<fo:block language="en" hyphenate="true"><fo:initial-property-set font-size="20pt" line-height="20pt"/>one <fo:inline
             color="red">two three four five</fo:inline> documentation and hyphenation of documentation</fo:block>"#,
    );
    let words: String = flow_of(&written.pdf).replace('\u{AD}', "");
    assert_eq!(
        words,
        "P:en('one ' Span('two three four five') ' documentation and hyphenation of documentation')"
    );
}

/// The validator counts the cells itself.
#[test]
fn irregular_tables_are_found() {
    let table = r#"<fo:table table-layout="fixed" width="100%"><fo:table-body>
        <fo:table-row><fo:table-cell number-columns-spanned="2"><fo:block>a</fo:block></fo:table-cell></fo:table-row>
        <fo:table-row><fo:table-cell number-rows-spanned="2"><fo:block>b</fo:block></fo:table-cell><fo:table-cell><fo:block>c</fo:block></fo:table-cell></fo:table-row>
        <fo:table-row><fo:table-cell><fo:block>d</fo:block></fo:table-cell></fo:table-row>
        </fo:table-body></fo:table>"#;
    let written = write(&document("xml:lang=\"en\"", table), PdfCompliance::PdfUA1);
    let pdf = written.expect("test: written").pdf;
    let text: String = pdf.iter().map(|byte| char::from(*byte)).collect();
    let issues = |text: &str| {
        let pdf: Vec<u8> = text.chars().map(|c| c as u8).collect();
        PdfValidator::new().with_pdfua().validate_pdf(&pdf).issues()
    };
    assert_eq!(issues(&text), [""; 0]);
    for (from, to) in [
        ("/ColSpan 2", "/ColSpan 1"),
        ("/ColSpan 2", "/ColSpan 3"),
        ("/RowSpan 2", "/RowSpan 1"),
        ("/RowSpan 2", "/RowSpan 3"),
    ] {
        assert_eq!(text.matches(from).count(), 1, "{from}");
        let issues = issues(&text.replace(from, to));
        assert!(
            issues.iter().any(|i| i.contains("(ISO 14289-1, 7.5)")),
            "{to}: {issues:?}"
        );
    }
}

#[test]
fn lists_have_labels_and_bodies() {
    let list = |labels: [&str; 2], inner: &str| {
        let items = labels.map(|label| {
            format!(
                r#"<fo:list-item><fo:list-item-label end-indent="label-end()"><fo:block>{label}</fo:block></fo:list-item-label>
                   <fo:list-item-body start-indent="body-start()"><fo:block>x{inner}</fo:block></fo:list-item-body></fo:list-item>"#
            )
        });
        format!("<fo:list-block>{}</fo:list-block>", items.concat())
    };
    for (labels, numbering) in [
        (["1.", "2."], "ListNumbering Decimal"),
        (["(a)", "(b)"], "ListNumbering LowerAlpha"),
        (["I", "II"], "ListNumbering UpperRoman"),
        (["•", "•"], "ListNumbering Disc"),
        (["Fee:", "Tax:"], ""),
    ] {
        let written = tagged(&list(labels, ""));
        let items = labels.map(|label| format!("LI(Lbl(P('{label}')) LBody(P('x')))"));
        assert_eq!(
            flow_of(&written.pdf),
            format!("L({})", items.join(" ")),
            "{labels:?}"
        );
        assert_eq!(attributes(&written.pdf, "L"), [numbering], "{labels:?}");
    }
    let inner = list(["-", "-"], "");
    let written = tagged(&list(["1.", "2."], &inner));
    let inside = "L(LI(Lbl(P('-')) LBody(P('x'))) LI(Lbl(P('-')) LBody(P('x'))))";
    let items = ["1.", "2."].map(|n| format!("LI(Lbl(P('{n}')) LBody(P('x' {inside})))"));
    assert_eq!(flow_of(&written.pdf), format!("L({})", items.join(" ")));
}

/// A document with all that PDF/UA has rules for
const COMPLETE: &str = r#"
  <fo:block role="H1">First &#x5D0;&#x5D1;</fo:block>
  <fo:block>Some words <fo:footnote><fo:inline>1</fo:inline><fo:footnote-body><fo:block>note</fo:block></fo:footnote-body></fo:footnote>
    and <fo:basic-link external-destination="url(http://a.b/)">a link</fo:basic-link> on several lines of
    a <fo:inline color="blue" opacity="0.999">text</fo:inline>, as in books.</fo:block>
  <fo:block role="H2">Second</fo:block>
  <fo:table table-layout="fixed" width="100%" border="1pt solid"><fo:table-header><fo:table-cell><fo:block>head</fo:block></fo:table-cell></fo:table-header>
    <fo:table-body><fo:table-cell><fo:block>body</fo:block></fo:table-cell></fo:table-body></fo:table>
  <fo:list-block><fo:list-item><fo:list-item-label end-indent="label-end()"><fo:block>1.</fo:block></fo:list-item-label>
    <fo:list-item-body start-indent="body-start()"><fo:block>item</fo:block></fo:list-item-body></fo:list-item></fo:list-block>
  <fo:block><fo:instream-foreign-object fox:alt-text="A square"><svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="9" height="9" fill="red"/></svg></fo:instream-foreign-object></fo:block>
"#;

#[test]
fn all_modes_conform_to_what_the_validator_knows() {
    let plain = COMPLETE.replace(r#" opacity="0.999""#, "");
    let mut trees = Vec::new();
    for (level, is_ua) in [
        (None, true),
        (Some(PdfALevel::A1a), false),
        (Some(PdfALevel::A1a), true),
        (Some(PdfALevel::A2a), false),
        (Some(PdfALevel::A2a), true),
        (Some(PdfALevel::A3a), false),
        (Some(PdfALevel::A3a), true),
        (Some(PdfALevel::A2b), true),
    ] {
        let mode = PdfCompliance::new(level, is_ua);
        // PDF/A-1 has no transparency.
        let is_old = level == Some(PdfALevel::A1a);
        let flow = if is_old { &plain } else { COMPLETE };
        let written = write(&document("xml:lang=\"en\"", flow), mode);
        let written = written.unwrap_or_else(|error| panic!("{mode:?}: {error}"));
        assert_eq!(ids(&written), [""; 0], "{mode:?}");
        let mut validator = PdfValidator::new_strict();
        if let Some(level) = level {
            validator = validator.with_pdfa(level);
        }
        if is_ua {
            validator = validator.with_pdfua();
        }
        let result = validator.validate_pdf(&written.pdf);
        assert_eq!(result, ValidationResult::Valid, "{mode:?}");
        let text = String::from_utf8_lossy(&written.pdf);
        assert_eq!(text.contains("<pdfuaid:part>1</pdfuaid:part>"), is_ua);
        // PDF/A knows that property only if the file describes it (ISO 19005-2, 6.6.2.3).
        let describes = text.contains("<pdfaSchema:prefix>pdfuaid</pdfaSchema:prefix>");
        assert_eq!(describes, is_ua && level.is_some(), "{mode:?}");
        // PDF 1.4 has no groups of rows.
        assert_eq!(text.contains("/THead"), !is_old, "{mode:?}");
        if !is_old {
            trees.push(flow_of(&written.pdf));
        }
    }
    assert!(trees.windows(2).all(|pair| pair[0] == pair[1]), "{trees:?}");
}

/// Every reason is an error of its own, and there is no file.
#[test]
fn pdfua_is_refused_with_the_reasons() {
    let dot = format!(r#"<fo:block><fo:external-graphic src="{PIXEL}"/></fo:block>"#);
    let text = "<fo:block>a</fo:block>";
    for (attributes, flow, reason) in [
        ("", text, "its language is not known (7.2)"),
        (
            "xml:lang=\"en\"",
            &dot,
            "an image has no alternative text (7.3)",
        ),
        (
            "xml:lang=\"en\"",
            r#"<fo:block role="H2">a</fo:block>"#,
            "the first heading has the level 2 instead of 1 (7.4.2)",
        ),
        (
            "xml:lang=\"en\"",
            r#"<fo:block role="H1">a</fo:block><fo:block role="H3">a</fo:block>"#,
            "a heading of the level 3 follows one of the level 1 (7.4.2)",
        ),
        (
            "xml:lang=\"en\"",
            r#"<fo:block role="H">a</fo:block><fo:block role="H1">a</fo:block>"#,
            "headings with the role H and others with H1 to H6 (7.4.4)",
        ),
        // Roles that do not fit into each other (ISO 32000-1, 14.8.4)
        (
            "xml:lang=\"en\"",
            r#"<fo:block role="L"><fo:block>a</fo:block></fo:block>"#,
            "P is directly in L",
        ),
        (
            "xml:lang=\"en\"",
            r#"<fo:block role="Table">a</fo:block>"#,
            "text or an image is directly in Table",
        ),
        (
            "xml:lang=\"en\"",
            r#"<fo:block><fo:basic-link role="Quote" external-destination="url(http://a.b/)">a</fo:basic-link></fo:block>"#,
            "a link has the role Quote instead of Link",
        ),
        (
            "xml:lang=\"en\"",
            r#"<fo:list-block role="Table"><fo:list-item role="TR"><fo:list-item-label role="TH"><fo:block>a</fo:block></fo:list-item-label><fo:list-item-body role="TD"><fo:block>b</fo:block></fo:list-item-body></fo:list-item></fo:list-block>"#,
            "the role TH of something else than a cell",
        ),
    ] {
        let error = write(&document(attributes, flow), PdfCompliance::PdfUA1);
        let error = error.err().expect("test: refused").to_string();
        assert!(error.contains(reason), "{reason}: {error}");
        assert_eq!(error.matches("\n  - ").count(), 1, "{error}");
    }
    let artifact = dot.replace("/></", r#" role="artifact"/></"#);
    let written = write(
        &document("xml:lang=\"en\"", &artifact),
        PdfCompliance::PdfUA1,
    );
    assert!(written.is_ok());
}

/// Links in what comes again on other pages are in no element, where PDF/UA has none.
#[test]
fn links_in_headers() {
    let link = r#"<fo:basic-link external-destination="url(http://a.b/)">x</fo:basic-link>"#;
    let fo = document("xml:lang=\"en\"", "<fo:block>a</fo:block>");
    let fo = fo.replace("Header ", link);
    let count = |written: &Written| {
        let text = String::from_utf8_lossy(&written.pdf);
        text.matches("/Subtype /Link").count()
    };
    let written = write(&fo, PdfCompliance::Standard).expect("test: written");
    assert_eq!((count(&written), ids(&written)), (1, vec![]));
    let written = write(&fo, PdfCompliance::PdfUA1).expect("test: written");
    let left_out = vec!["render.link-left-out"];
    assert_eq!((count(&written), ids(&written)), (0, left_out));
}

/// The validator finds what does not fit together.
#[test]
fn damaged_structures_are_found() {
    let flow = r#"<fo:block>a<fo:inline>b</fo:inline></fo:block>"#;
    let pdf = tagged(flow).pdf;
    let text: String = pdf.iter().map(|byte| char::from(*byte)).collect();
    // The replacements are as long as what they replace.
    for (from, to, message) in [
        (
            "/Span <</MCID 1>> BDC",
            "/Span <</MCID 0>> BDC",
            "have the number 0",
        ),
        (
            "/Span <</MCID 1>> BDC",
            "/Span <</MCID 7>> BDC",
            "belongs to no element",
        ),
        (
            "/Span <</MCID 1>> BDC",
            "/Span <</MCIX 1>> BDC",
            "does not exist",
        ),
        (
            "/StructParents 0",
            "/StructParents 9",
            "leads to no entry of the parent tree",
        ),
        (
            "/S /Span\n",
            "/S /Spam\n",
            "does not lead to a standard type",
        ),
        ("/S /P\n", "/S /L\n", "is directly in one of the type L"),
        ("/Marked true", "/Marxed true", "/MarkInfo does not say"),
        (
            "/Artifact <</Type /Pagination",
            "/Artifakt <</Type /Pagination",
            "neither of an element nor an artifact",
        ),
    ] {
        assert!(text.contains(from), "{from}");
        let damaged: Vec<u8> = text.replace(from, to).chars().map(|c| c as u8).collect();
        let result = PdfValidator::new_strict().validate_pdf(&damaged);
        let issues = result.issues();
        assert!(
            issues.iter().any(|issue| issue.contains(message)),
            "{to}: {issues:?}"
        );
    }
    // A file without structure is none of PDF/UA and of the levels A.
    let fo = document("", flow);
    let tree = FoTreeBuilder::new().parse_str(&fo).expect("test: a tree");
    let plain = PdfRenderer::new().convert(&tree).expect("test: a file");
    for (validator, message) in [
        (
            PdfValidator::new().with_pdfua(),
            "has no structure (ISO 14289-1, 7.1)",
        ),
        (
            PdfValidator::new().with_pdfa(PdfALevel::A2a),
            "has no structure (ISO 19005-2, 6.7)",
        ),
    ] {
        let issues = validator.validate_pdf(&plain).issues();
        assert!(
            issues.iter().any(|issue| issue.contains(message)),
            "{message}: {issues:?}"
        );
    }
}

/// No number in a file of PDF 1.4 is larger than 32767 (ISO 19005-1, 6.1.12). The first letter of
/// a full line from right to left is 158pt from its left end: 39.5 times the size of 4pt.
#[test]
fn long_ways_in_a_line_are_divided() {
    let line = "אבגב".repeat(20);
    let flow = format!(r#"<fo:block font-size="4pt" xml:lang="he">{line}</fo:block>"#);
    let mode = PdfCompliance::new(Some(PdfALevel::A1a), false);
    let written = write(&document("xml:lang=\"en\"", &flow), mode);
    let written = written.unwrap_or_else(|error| panic!("test: {error}"));
    let text = String::from_utf8_lossy(&written.pdf);
    assert!(text.contains("[-32000  -7500 <"), "{text}");
    let validator = PdfValidator::new_strict().with_pdfa(PdfALevel::A1a);
    assert_eq!(
        validator.validate_pdf(&written.pdf),
        ValidationResult::Valid
    );
}

/// PDF/UA needs a language, which the properties give as well as `xml:lang`.
#[test]
fn pdfua_with_the_property_language() {
    for (attributes, expected) in [
        ("language=\"en\"", "/Lang (en)"),
        ("language=\"en\" country=\"US\"", "/Lang (en-US)"),
    ] {
        let fo = document(attributes, "<fo:block>a</fo:block>");
        let written = write(&fo, PdfCompliance::PdfUA1).expect("test: conforms");
        let text = String::from_utf8_lossy(&written.pdf);
        assert_eq!(text.matches("/Lang (").count(), 1);
        assert!(text.contains(expected), "{attributes}");
        assert_eq!(ids(&written), [""; 0]);
    }
}
