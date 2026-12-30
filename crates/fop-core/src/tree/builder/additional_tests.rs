//! Tests for the parent module

use super::*;
use std::io::Cursor;

fn make_minimal_fo(flow_content: &str) -> String {
    format!(
        r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <fo:layout-master-set>
        <fo:simple-page-master master-name="A4">
            <fo:region-body/>
        </fo:simple-page-master>
    </fo:layout-master-set>
    <fo:page-sequence master-reference="A4">
        <fo:flow flow-name="xsl-region-body">
            {}
        </fo:flow>
    </fo:page-sequence>
</fo:root>"#,
        flow_content
    )
}

#[test]
fn test_parse_block_with_all_font_properties() {
    let xml = make_minimal_fo(
        r#"<fo:block font-size="14pt" font-weight="bold" font-style="italic"
                font-family="Times New Roman" color="navy">Styled text</fo:block>"#,
    );
    let cursor = Cursor::new(xml);
    let result = FoTreeBuilder::new().parse(cursor);
    assert!(
        result.is_ok(),
        "Font properties should parse: {:?}",
        result.err()
    );
}

#[test]
fn test_parse_block_with_margin_properties() {
    let xml = make_minimal_fo(
        r#"<fo:block margin-top="10pt" margin-bottom="10pt"
                margin-left="20pt" margin-right="20pt">Margins</fo:block>"#,
    );
    let cursor = Cursor::new(xml);
    let result = FoTreeBuilder::new().parse(cursor);
    assert!(result.is_ok(), "Margin properties: {:?}", result.err());
}

#[test]
fn test_parse_block_with_padding_properties() {
    let xml = make_minimal_fo(
        r#"<fo:block padding-top="5pt" padding-bottom="5pt"
                padding-left="10pt" padding-right="10pt">Padding</fo:block>"#,
    );
    let cursor = Cursor::new(xml);
    let result = FoTreeBuilder::new().parse(cursor);
    assert!(result.is_ok(), "Padding properties: {:?}", result.err());
}

#[test]
fn test_parse_block_with_border_properties() {
    let xml = make_minimal_fo(
        r#"<fo:block border-top-style="solid" border-top-width="1pt"
                border-top-color="black">Border</fo:block>"#,
    );
    let cursor = Cursor::new(xml);
    let result = FoTreeBuilder::new().parse(cursor);
    assert!(result.is_ok(), "Border properties: {:?}", result.err());
}

#[test]
fn test_parse_inline_elements() {
    let xml = make_minimal_fo(
        r#"<fo:block>Text with <fo:inline font-weight="bold">bold</fo:inline> part</fo:block>"#,
    );
    let cursor = Cursor::new(xml);
    let result = FoTreeBuilder::new().parse(cursor);
    assert!(result.is_ok(), "Inline element: {:?}", result.err());
}

#[test]
fn test_parse_nested_blocks() {
    let xml = make_minimal_fo(
        r#"<fo:block>
                <fo:block>Inner block 1</fo:block>
                <fo:block>Inner block 2</fo:block>
                <fo:block>Inner block 3</fo:block>
            </fo:block>"#,
    );
    let cursor = Cursor::new(xml);
    let result = FoTreeBuilder::new().parse(cursor);
    assert!(result.is_ok(), "Nested blocks: {:?}", result.err());
}

#[test]
fn test_parse_table_structure() {
    let xml = make_minimal_fo(
        r#"<fo:table>
                <fo:table-column column-width="50pt"/>
                <fo:table-column column-width="50pt"/>
                <fo:table-body>
                    <fo:table-row>
                        <fo:table-cell><fo:block>Cell 1</fo:block></fo:table-cell>
                        <fo:table-cell><fo:block>Cell 2</fo:block></fo:table-cell>
                    </fo:table-row>
                </fo:table-body>
            </fo:table>"#,
    );
    let cursor = Cursor::new(xml);
    let result = FoTreeBuilder::new().parse(cursor);
    assert!(result.is_ok(), "Table structure: {:?}", result.err());
}

#[test]
fn test_parse_list_structure() {
    let xml = make_minimal_fo(
        r#"<fo:list-block>
                <fo:list-item>
                    <fo:list-item-label end-indent="label-end()">
                        <fo:block>1.</fo:block>
                    </fo:list-item-label>
                    <fo:list-item-body start-indent="body-start()">
                        <fo:block>First item</fo:block>
                    </fo:list-item-body>
                </fo:list-item>
            </fo:list-block>"#,
    );
    let cursor = Cursor::new(xml);
    let result = FoTreeBuilder::new().parse(cursor);
    assert!(result.is_ok(), "List structure: {:?}", result.err());
}

#[test]
fn test_parse_external_graphic() {
    let xml =
        make_minimal_fo(r#"<fo:block><fo:external-graphic src="url('image.png')"/></fo:block>"#);
    let cursor = Cursor::new(xml);
    let result = FoTreeBuilder::new().parse(cursor);
    assert!(result.is_ok(), "External graphic: {:?}", result.err());
}

#[test]
fn test_parse_basic_link_internal() {
    let xml = make_minimal_fo(
        r#"<fo:block>
                <fo:basic-link internal-destination="target">Link</fo:basic-link>
            </fo:block>"#,
    );
    let cursor = Cursor::new(xml);
    let result = FoTreeBuilder::new().parse(cursor);
    assert!(result.is_ok(), "Basic link internal: {:?}", result.err());
}

#[test]
fn test_parse_basic_link_external() {
    let xml = make_minimal_fo(
        r#"<fo:block>
                <fo:basic-link external-destination="url('https://example.com')">URL</fo:basic-link>
            </fo:block>"#,
    );
    let cursor = Cursor::new(xml);
    let result = FoTreeBuilder::new().parse(cursor);
    assert!(result.is_ok(), "Basic link external: {:?}", result.err());
}

#[test]
fn test_parse_page_number_inline() {
    let xml = make_minimal_fo(r#"<fo:block>Page <fo:page-number/></fo:block>"#);
    let cursor = Cursor::new(xml);
    let result = FoTreeBuilder::new().parse(cursor);
    assert!(result.is_ok(), "Page number: {:?}", result.err());
}

#[test]
fn test_parse_page_number_citation() {
    let xml = make_minimal_fo(
        r#"<fo:block>See page <fo:page-number-citation ref-id="target"/></fo:block>"#,
    );
    let cursor = Cursor::new(xml);
    let result = FoTreeBuilder::new().parse(cursor);
    assert!(result.is_ok(), "Page number citation: {:?}", result.err());
}

#[test]
fn test_parse_leader_dots() {
    let xml =
        make_minimal_fo(r#"<fo:block>Chapter<fo:leader leader-pattern="dots"/>10</fo:block>"#);
    let cursor = Cursor::new(xml);
    let result = FoTreeBuilder::new().parse(cursor);
    assert!(result.is_ok(), "Leader: {:?}", result.err());
}

#[test]
fn test_parse_footnote() {
    let xml = make_minimal_fo(
        r#"<fo:block>Text<fo:footnote>
                <fo:inline font-size="8pt" vertical-align="super">1</fo:inline>
                <fo:footnote-body>
                    <fo:block font-size="8pt">Footnote text</fo:block>
                </fo:footnote-body>
            </fo:footnote></fo:block>"#,
    );
    let cursor = Cursor::new(xml);
    let result = FoTreeBuilder::new().parse(cursor);
    assert!(result.is_ok(), "Footnote: {:?}", result.err());
}

#[test]
fn test_parse_block_container() {
    let xml = make_minimal_fo(
        r#"<fo:block-container width="100pt" height="100pt">
                <fo:block>Inside block container</fo:block>
            </fo:block-container>"#,
    );
    let cursor = Cursor::new(xml);
    let result = FoTreeBuilder::new().parse(cursor);
    assert!(result.is_ok(), "Block container: {:?}", result.err());
}

#[test]
fn test_parse_bookmark_tree() {
    let xml = r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <fo:layout-master-set>
        <fo:simple-page-master master-name="A4">
            <fo:region-body/>
        </fo:simple-page-master>
    </fo:layout-master-set>
    <fo:bookmark-tree>
        <fo:bookmark internal-destination="ch1">
            <fo:bookmark-title>Chapter 1</fo:bookmark-title>
        </fo:bookmark>
    </fo:bookmark-tree>
    <fo:page-sequence master-reference="A4">
        <fo:flow flow-name="xsl-region-body">
            <fo:block id="ch1">Chapter 1 content</fo:block>
        </fo:flow>
    </fo:page-sequence>
</fo:root>"#;
    let cursor = Cursor::new(xml);
    let result = FoTreeBuilder::new().parse(cursor);
    assert!(result.is_ok(), "Bookmark tree: {:?}", result.err());
}

#[test]
fn test_parse_document_with_static_content() {
    let xml = r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <fo:layout-master-set>
        <fo:simple-page-master master-name="A4">
            <fo:region-before extent="20mm"/>
            <fo:region-body/>
            <fo:region-after extent="20mm"/>
        </fo:simple-page-master>
    </fo:layout-master-set>
    <fo:page-sequence master-reference="A4">
        <fo:static-content flow-name="xsl-region-before">
            <fo:block>Header text</fo:block>
        </fo:static-content>
        <fo:static-content flow-name="xsl-region-after">
            <fo:block>Footer text</fo:block>
        </fo:static-content>
        <fo:flow flow-name="xsl-region-body">
            <fo:block>Body content</fo:block>
        </fo:flow>
    </fo:page-sequence>
</fo:root>"#;
    let cursor = Cursor::new(xml);
    let result = FoTreeBuilder::new().parse(cursor);
    assert!(result.is_ok(), "Static content: {:?}", result.err());
}

#[test]
fn test_parse_document_returns_non_empty_tree() {
    let xml = make_minimal_fo("<fo:block>Content</fo:block>");
    let cursor = Cursor::new(xml);
    let tree = FoTreeBuilder::new()
        .parse(cursor)
        .expect("test: should succeed");
    assert!(
        !tree.is_empty(),
        "The tree should not be empty after parsing"
    );
}

#[test]
fn test_parse_document_root_is_fo_root() {
    let xml = make_minimal_fo("<fo:block>Content</fo:block>");
    let cursor = Cursor::new(xml);
    let tree = FoTreeBuilder::new()
        .parse(cursor)
        .expect("test: should succeed");
    let (_, root_node) = tree.root().expect("Should have root node");
    assert!(matches!(root_node.data, FoNodeData::Root));
}

#[test]
fn test_parse_document_with_text_align_center() {
    let xml = make_minimal_fo(r#"<fo:block text-align="center">Centered</fo:block>"#);
    let cursor = Cursor::new(xml);
    let result = FoTreeBuilder::new().parse(cursor);
    assert!(result.is_ok(), "text-align center: {:?}", result.err());
}

#[test]
fn test_parse_document_with_text_align_justify() {
    let xml = make_minimal_fo(r#"<fo:block text-align="justify">Justified</fo:block>"#);
    let cursor = Cursor::new(xml);
    let result = FoTreeBuilder::new().parse(cursor);
    assert!(result.is_ok(), "text-align justify: {:?}", result.err());
}

#[test]
fn test_parse_line_height_property() {
    let xml = make_minimal_fo(r#"<fo:block line-height="1.5">Text</fo:block>"#);
    let cursor = Cursor::new(xml);
    let result = FoTreeBuilder::new().parse(cursor);
    assert!(result.is_ok(), "line-height: {:?}", result.err());
}

#[test]
fn test_parse_keep_together_property() {
    let xml =
        make_minimal_fo(r#"<fo:block keep-together.within-page="always">Kept together</fo:block>"#);
    let cursor = Cursor::new(xml);
    let result = FoTreeBuilder::new().parse(cursor);
    assert!(result.is_ok(), "keep-together: {:?}", result.err());
}

#[test]
fn test_parse_background_color_property() {
    let xml = make_minimal_fo(r#"<fo:block background-color="yellow">Highlighted</fo:block>"#);
    let cursor = Cursor::new(xml);
    let result = FoTreeBuilder::new().parse(cursor);
    assert!(result.is_ok(), "background-color: {:?}", result.err());
}

#[test]
fn test_parse_multiple_page_sequences_with_content() {
    let xml = r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <fo:layout-master-set>
        <fo:simple-page-master master-name="A4">
            <fo:region-body/>
        </fo:simple-page-master>
    </fo:layout-master-set>
    <fo:page-sequence master-reference="A4">
        <fo:flow flow-name="xsl-region-body">
            <fo:block>Page sequence 1</fo:block>
        </fo:flow>
    </fo:page-sequence>
    <fo:page-sequence master-reference="A4">
        <fo:flow flow-name="xsl-region-body">
            <fo:block>Page sequence 2</fo:block>
        </fo:flow>
    </fo:page-sequence>
    <fo:page-sequence master-reference="A4">
        <fo:flow flow-name="xsl-region-body">
            <fo:block>Page sequence 3</fo:block>
        </fo:flow>
    </fo:page-sequence>
</fo:root>"#;
    let cursor = Cursor::new(xml);
    let result = FoTreeBuilder::new().parse(cursor);
    assert!(
        result.is_ok(),
        "Multiple page sequences: {:?}",
        result.err()
    );
}

/// It was fatal, without a place, until the owner of the project decided that the rest of the
/// document is worth more.
#[test]
fn test_parse_missing_flow_name_is_error() {
    let xml = r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <fo:layout-master-set>
        <fo:simple-page-master master-name="A4">
            <fo:region-body/>
        </fo:simple-page-master>
    </fo:layout-master-set>
    <fo:page-sequence master-reference="A4">
        <fo:flow>
            <fo:block>No flow-name attribute</fo:block>
        </fo:flow>
    </fo:page-sequence>
</fo:root>"#;
    let cursor = Cursor::new(xml);
    let tree = FoTreeBuilder::new().parse(cursor).expect("test: a tree");
    assert_eq!(
        errors(&tree),
        [
            "line 9, column 9: fo:flow: the required property flow-name is missing; it is laid out \
          in the region body"
        ]
    );
}

/// See [`test_parse_missing_flow_name_is_error`].
#[test]
fn test_parse_missing_master_name_is_error() {
    let xml = r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <fo:layout-master-set>
        <fo:simple-page-master>
            <fo:region-body/>
        </fo:simple-page-master>
    </fo:layout-master-set>
    <fo:page-sequence master-reference="A4">
        <fo:flow flow-name="xsl-region-body">
            <fo:block>Text</fo:block>
        </fo:flow>
    </fo:page-sequence>
</fo:root>"#;
    let cursor = Cursor::new(xml);
    let tree = FoTreeBuilder::new().parse(cursor).expect("test: a tree");
    assert_eq!(
        errors(&tree),
        [
            "line 4, column 9: fo:simple-page-master: the required property master-name is \
          missing; the object is left out"
        ]
    );
    let is_master = |node: &FoNode| matches!(node.data, FoNodeData::SimplePageMaster { .. });
    assert!(!tree.iter().any(|(_, node)| is_master(node)));
}

/// The problems of a document that are errors
fn errors(tree: &FoTree) -> Vec<String> {
    let problems = tree.diagnostics.iter();
    let errors = problems.filter(|problem| problem.code.is_error());
    errors.map(ToString::to_string).collect()
}

/// Every property without which XSL-FO 1.1 leaves an object no meaning, also with an empty
/// value. What is in the object stays in the tree, where nothing uses it.
#[test]
fn objects_without_a_required_property_are_left_out() {
    let left_out = |name: &str, property: &str| {
        let given = format!(" {property}=\"x\"");
        for (attributes, is_missing) in [
            (String::new(), true),
            (format!(" {property}=\" \""), true),
            (given, false),
        ] {
            let source = format!(
                "<fo:root xmlns:fo=\"http://www.w3.org/1999/XSL/Format\">\n  <fo:{name}{attributes}/></fo:root>"
            );
            let tree = FoTreeBuilder::new()
                .parse_str(&source)
                .expect("test: a tree");
            let expected = format!(
                "line 2, column 3: fo:{name}: the required property {property} is missing; the \
                 object is left out"
            );
            let expected = is_missing.then_some(expected);
            // A space is a character.
            let expected = expected.filter(|_| property != "character" || attributes.is_empty());
            assert_eq!(errors(&tree), Vec::from_iter(expected.clone()), "{source}");
            let (_, node) = tree.iter().nth(1).expect("test: a node");
            let is_unused = matches!(node.data, FoNodeData::UnsupportedElement { .. });
            assert_eq!(is_unused, expected.is_some(), "{source}");
        }
    };
    for (name, property) in [
        ("simple-page-master", "master-name"),
        ("page-sequence-master", "master-name"),
        ("single-page-master-reference", "master-reference"),
        ("repeatable-page-master-reference", "master-reference"),
        ("conditional-page-master-reference", "master-reference"),
        ("static-content", "flow-name"),
        ("external-graphic", "src"),
        ("page-number-citation", "ref-id"),
        ("page-number-citation-last", "ref-id"),
        ("marker", "marker-class-name"),
        ("retrieve-marker", "retrieve-class-name"),
        ("retrieve-table-marker", "retrieve-class-name"),
        ("scaling-value-citation", "ref-id"),
        ("character", "character"),
    ] {
        left_out(name, property);
    }
}

/// A link should have a destination (7.23.6, 7.23.8), but its text is there without one.
#[test]
fn links_without_a_destination_are_reported() {
    let found = |object: &str| {
        let source =
            format!("<fo:root xmlns:fo=\"http://www.w3.org/1999/XSL/Format\">\n{object}</fo:root>");
        let tree = FoTreeBuilder::new()
            .parse_str(&source)
            .expect("test: a tree");
        assert_eq!(errors(&tree), [""; 0]);
        let mut problems = tree.diagnostics.iter().map(|p| (p.code, p.location.line));
        problems.find(|(code, _)| *code == DiagnosticCode::MissingDestination)
    };
    let expected = Some((DiagnosticCode::MissingDestination, 2));
    for name in ["basic-link", "bookmark"] {
        assert_eq!(found(&format!("<fo:{name}/>")), expected);
        assert_eq!(
            found(&format!("<fo:{name} internal-destination=''/>")),
            expected
        );
        for kind in ["internal", "external"] {
            assert_eq!(found(&format!("<fo:{name} {kind}-destination='a'/>")), None);
        }
    }
}

/// `xml:id` is no property of XSL-FO. The warning comes once, and only if a reference could
/// miss it.
#[test]
fn xml_id_is_reported() {
    let found = |blocks: &str| {
        let source =
            format!("<fo:root xmlns:fo=\"http://www.w3.org/1999/XSL/Format\">\n{blocks}</fo:root>");
        let tree = FoTreeBuilder::new()
            .parse_str(&source)
            .expect("test: a tree");
        let mut problems = tree.diagnostics.iter().collect::<Vec<_>>();
        problems.retain(|p| p.code == DiagnosticCode::UnsupportedExtensionAttribute);
        problems
            .into_iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
    };
    let message = "fo:block: xml:id has no effect in XSL-FO; references go to the property id";
    assert_eq!(
        found("<fo:block xml:id='a'/>\n<fo:block xml:id='b'/>"),
        [format!("line 2, column 1: {message}")]
    );
    assert_eq!(found("<fo:block id='b' xml:id='a'/>").len(), 1);
    assert_eq!(found("<fo:block id='a' xml:id='a'/>"), [""; 0]);
}

#[test]
fn the_first_colour_in_cmyk_is_known() {
    let found = |properties: &str| {
        let source = format!(
            "<fo:root xmlns:fo=\"http://www.w3.org/1999/XSL/Format\" color=\"#123456\">\n\
             <fo:page-sequence master-reference=\"m\"><fo:flow flow-name=\"f\">\n\
             <fo:block {properties}/></fo:flow></fo:page-sequence></fo:root>"
        );
        let tree = FoTreeBuilder::new().parse_str(&source);
        let first = tree.expect("test: a document").first_cmyk;
        first.map(|(value, place)| (value, place.line))
    };
    for value in ["cmyk(0, 1, 1, 0)", "rgb-icc(1, 2, 3, #CMYK, 0, 0, 0, 1)"] {
        let expected = Some((value.to_string(), 3));
        assert_eq!(found(&format!("background-color='{value}'")), expected);
    }
    assert_eq!(found("color='rgb-icc(1, 2, 3, p, 1)' id='#CMYK'"), None);
    for property in ["border", "border-top", "background", "border-before-color"] {
        let value = "1pt solid CMYK( 0, 1, 1, 0)";
        let expected = Some((value.to_string(), 3));
        assert_eq!(found(&format!("{property}='{value}'")), expected);
    }
    // Only colours count: no ids, texts and addresses.
    for other in [
        "id='cmyk(0,0,0,1)'",
        "fox:alt-text='the colour cmyk(0,0,0,1)' xmlns:fox='http://xmlgraphics.apache.org/fop/extensions'",
        "role='cmyk(1)'",
        "background-image='url(cmyk(1).png)'",
        "background='url(cmyk(1).png) red'",
        "background='url(\"rgb-icc(#CMYK)\") red'",
        "background-color='xcmyk(0,0,0,1)'",
        "color='rgb-icc(1,2,3,p,1)' border='1pt solid #CMYK'",
    ] {
        assert_eq!(found(other), None, "{other}");
    }
}

#[test]
fn test_parse_xml_lang_sets_document_lang() {
    let xml = r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format" xml:lang="en">
    <fo:layout-master-set>
        <fo:simple-page-master master-name="A4">
            <fo:region-body/>
        </fo:simple-page-master>
    </fo:layout-master-set>
    <fo:page-sequence master-reference="A4">
        <fo:flow flow-name="xsl-region-body">
            <fo:block>English text</fo:block>
        </fo:flow>
    </fo:page-sequence>
</fo:root>"#;
    let cursor = Cursor::new(xml);
    let tree = FoTreeBuilder::new()
        .parse(cursor)
        .expect("test: should succeed");
    assert_eq!(tree.document_lang, Some("en".to_string()));
}

#[test]
fn test_parse_document_without_lang_has_none() {
    let xml = make_minimal_fo("<fo:block>Text</fo:block>");
    let cursor = Cursor::new(xml);
    let tree = FoTreeBuilder::new()
        .parse(cursor)
        .expect("test: should succeed");
    assert!(tree.document_lang.is_none());
}

#[test]
fn test_parse_cdata_in_block() {
    let xml = make_minimal_fo(r#"<fo:block><![CDATA[<special> & content]]></fo:block>"#);
    let cursor = Cursor::new(xml);
    let result = FoTreeBuilder::new().parse(cursor);
    assert!(result.is_ok(), "CDATA in block: {:?}", result.err());
}

#[test]
fn test_xmp_packet_captured_from_declarations() {
    let xml = r##"<?xml version="1.0" encoding="utf-8"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
<fo:simple-page-master master-name="A4" page-width="210mm" page-height="297mm">
  <fo:region-body margin="2cm"/>
</fo:simple-page-master>
  </fo:layout-master-set>
  <fo:declarations>
<x:xmpmeta xmlns:x="adobe:ns:meta/">
  <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
    <rdf:Description xmlns:dc="http://purl.org/dc/elements/1.1/" rdf:about="">
      <dc:title>
        <rdf:Alt><rdf:li xml:lang="x-default">Test Invoice</rdf:li></rdf:Alt>
      </dc:title>
    </rdf:Description>
  </rdf:RDF>
</x:xmpmeta>
  </fo:declarations>
  <fo:page-sequence master-reference="A4">
<fo:flow flow-name="xsl-region-body">
  <fo:block>Hello.</fo:block>
</fo:flow>
  </fo:page-sequence>
</fo:root>"##;

    let cursor = Cursor::new(xml);
    let tree = FoTreeBuilder::new()
        .parse(cursor)
        .expect("FO with fo:declarations + XMP metadata should parse successfully");

    // Verify the XMP packet was captured
    assert_eq!(
        tree.xmp_packets.len(),
        1,
        "Should have exactly one XMP packet captured from fo:declarations"
    );

    let packet = &tree.xmp_packets[0];
    assert!(
        packet.contains("xmpmeta"),
        "XMP packet should contain the xmpmeta element: {}",
        packet
    );
    assert!(
        packet.contains("Test Invoice"),
        "XMP packet should contain the dc:title value: {}",
        packet
    );

    // Verify the document also has the correct page-sequence structure
    let page_seq_count = tree
        .iter()
        .filter(|(_, n)| matches!(n.data, FoNodeData::PageSequence { .. }))
        .count();
    assert_eq!(
        page_seq_count, 1,
        "Document should have exactly one page-sequence"
    );
}

// ===== XMP NAMESPACE INHERITANCE TESTS =====

fn make_fo_with_declarations(declarations_content: &str) -> String {
    format!(
        r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"
         xmlns:x="adobe:ns:meta/"
         xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"
         xmlns:dc="http://purl.org/dc/elements/1.1/">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4" page-height="297mm" page-width="210mm">
      <fo:region-body/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:declarations>
    {}
  </fo:declarations>
  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:block>Hello.</fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"#,
        declarations_content
    )
}

#[test]
fn test_xmp_namespace_inheritance_captures_inherited_xmlns() {
    // xmlns:x, xmlns:rdf, xmlns:dc declared on fo:root only — NOT on x:xmpmeta
    let fo = make_fo_with_declarations(
        r#"<x:xmpmeta>
      <rdf:RDF>
        <rdf:Description rdf:about="">
          <dc:title>
            <rdf:Alt><rdf:li xml:lang="x-default">Test Invoice</rdf:li></rdf:Alt>
          </dc:title>
        </rdf:Description>
      </rdf:RDF>
    </x:xmpmeta>"#,
    );

    let cursor = Cursor::new(fo);
    let tree = FoTreeBuilder::new()
        .parse(cursor)
        .expect("FO with inherited xmlns should parse");

    assert_eq!(tree.xmp_packets.len(), 1, "should have one XMP packet");
    let packet = &tree.xmp_packets[0];

    // All three prefixes must be declared on the captured root
    assert!(packet.contains("xmlns:x="), "missing xmlns:x in: {packet}");
    assert!(
        packet.contains("xmlns:rdf="),
        "missing xmlns:rdf in: {packet}"
    );
    assert!(
        packet.contains("xmlns:dc="),
        "missing xmlns:dc in: {packet}"
    );

    // Must not duplicate — each prefix appears exactly once
    assert_eq!(
        packet.matches("xmlns:x=").count(),
        1,
        "xmlns:x duplicated in: {packet}"
    );
    assert_eq!(
        packet.matches("xmlns:rdf=").count(),
        1,
        "xmlns:rdf duplicated in: {packet}"
    );
    assert_eq!(
        packet.matches("xmlns:dc=").count(),
        1,
        "xmlns:dc duplicated in: {packet}"
    );
}

#[test]
fn test_xmp_well_formed_via_ns_reader() {
    // Same FO as above — after capture, feed the packet to NsReader
    // and assert no undefined prefixes
    let fo = make_fo_with_declarations(
        r#"<x:xmpmeta>
      <rdf:RDF>
        <rdf:Description rdf:about="">
          <dc:title><rdf:Alt><rdf:li xml:lang="x-default">Invoice</rdf:li></rdf:Alt></dc:title>
        </rdf:Description>
      </rdf:RDF>
    </x:xmpmeta>"#,
    );

    let cursor = Cursor::new(fo);
    let tree = FoTreeBuilder::new()
        .parse(cursor)
        .expect("FO with inherited xmlns should parse");

    let packet = &tree.xmp_packets[0];

    use quick_xml::name::ResolveResult;
    use quick_xml::NsReader;
    let mut ns_reader = NsReader::from_str(packet);
    ns_reader.config_mut().trim_text(true);
    let mut buf = Vec::new();
    loop {
        match ns_reader.read_resolved_event_into(&mut buf) {
            Ok((ResolveResult::Unknown(prefix), _)) => {
                panic!(
                    "undefined prefix in captured XMP packet: {:?}",
                    std::str::from_utf8(&prefix)
                );
            }
            Ok((_, quick_xml::events::Event::Eof)) => break,
            Ok(_) => {}
            Err(e) => panic!("parse error in captured XMP packet: {e}"),
        }
        buf.clear();
    }
}

#[test]
fn test_xmp_capture_round_trips_cdata() {
    // xmlns:x and xmlns:rdf declared on xmpmeta directly (no inheritance needed)
    let fo = make_fo_with_declarations(
        r#"<x:xmpmeta xmlns:x="adobe:ns:meta/" xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
      <rdf:RDF><![CDATA[<not-an-element/>]]></rdf:RDF>
    </x:xmpmeta>"#,
    );

    let cursor = Cursor::new(fo);
    let tree = FoTreeBuilder::new()
        .parse(cursor)
        .expect("FO with CDATA in XMP should parse");

    assert_eq!(tree.xmp_packets.len(), 1);
    assert!(
        tree.xmp_packets[0].contains("<![CDATA[<not-an-element/>]]>"),
        "CDATA dropped: {}",
        tree.xmp_packets[0]
    );
}

#[test]
fn test_xmp_capture_round_trips_comment() {
    let fo = make_fo_with_declarations(
        r#"<x:xmpmeta xmlns:x="adobe:ns:meta/" xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
      <!-- intentional comment -->
      <rdf:RDF/>
    </x:xmpmeta>"#,
    );

    let cursor = Cursor::new(fo);
    let tree = FoTreeBuilder::new()
        .parse(cursor)
        .expect("FO with comment in XMP should parse");

    assert_eq!(tree.xmp_packets.len(), 1);
    let packet = &tree.xmp_packets[0];
    // Comment content should be preserved (with or without surrounding spaces depending on trim)
    assert!(
        packet.contains("<!-- intentional comment -->")
            || packet.contains("<!--intentional comment-->")
            || packet.contains("<!-- intentional comment-->")
            || packet.contains("<!--intentional comment -->"),
        "comment dropped: {packet}"
    );
}

#[test]
fn test_xmp_no_injection_when_all_declared_locally() {
    // When all prefixes are declared on the xmpmeta root itself, no injection needed.
    // The canary test already covers this; this test makes it explicit.
    let fo = r##"<?xml version="1.0" encoding="utf-8"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
<fo:simple-page-master master-name="A4" page-width="210mm" page-height="297mm">
  <fo:region-body margin="2cm"/>
</fo:simple-page-master>
  </fo:layout-master-set>
  <fo:declarations>
<x:xmpmeta xmlns:x="adobe:ns:meta/">
  <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
    <rdf:Description xmlns:dc="http://purl.org/dc/elements/1.1/" rdf:about="">
      <dc:title>Local Decl Test</dc:title>
    </rdf:Description>
  </rdf:RDF>
</x:xmpmeta>
  </fo:declarations>
  <fo:page-sequence master-reference="A4">
<fo:flow flow-name="xsl-region-body">
  <fo:block>Hello.</fo:block>
</fo:flow>
  </fo:page-sequence>
</fo:root>"##;

    let cursor = Cursor::new(fo);
    let tree = FoTreeBuilder::new()
        .parse(cursor)
        .expect("locally-declared prefixes should parse");

    assert_eq!(tree.xmp_packets.len(), 1);
    let packet = &tree.xmp_packets[0];
    // xmlns:x is declared on the root — count must remain exactly 1 (no injection)
    assert_eq!(
        packet.matches("xmlns:x=").count(),
        1,
        "xmlns:x must appear exactly once (no double-injection): {packet}"
    );
    assert!(
        packet.contains("Local Decl Test"),
        "content preserved: {packet}"
    );
}

/// `xml:lang` stands for `language`, `script` and `country` (XSL-FO 1.1, 7.31.24), so these say
/// the language of the document as well. `none` is no language (7.10.2).
#[test]
fn the_language_of_the_document_can_come_from_the_properties() {
    for (attributes, expected) in [
        ("language=\"en\"", Some("en")),
        ("language=\"en\" country=\"US\"", Some("en-US")),
        (
            "language=\"zh\" script=\"Hant\" country=\"TW\"",
            Some("zh-Hant-TW"),
        ),
        ("xml:lang=\"de-1996\"", Some("de-1996")),
        // The longhand counts more than the shorthand (5.2).
        ("xml:lang=\"en-US\" country=\"GB\"", Some("en-GB")),
        ("xml:lang=\"de-CH\" language=\"en\"", Some("en-CH")),
        // It stays as it is, so that the output can say that it is no tag.
        ("xml:lang=\"en_US\"", Some("en_US")),
        ("country=\"US\"", None),
        ("language=\"none\"", None),
        ("xml:lang=\"none\"", None),
    ] {
        let xml = make_minimal_fo("<fo:block>Text</fo:block>");
        let xml = xml.replacen("<fo:root ", &format!("<fo:root {attributes} "), 1);
        let tree = FoTreeBuilder::new().parse(Cursor::new(xml));
        let tree = tree.expect("test: a document");
        assert_eq!(tree.document_lang.as_deref(), expected, "{attributes}");
    }
}

/// The element `x:xmpmeta` is optional around `rdf:RDF` (ISO 16684-1). An element of the same
/// name in another namespace is none of XMP.
#[test]
fn metadata_can_begin_with_rdf() {
    let packets = |namespace: &str| {
        let xml = make_minimal_fo("<fo:block>Text</fo:block>");
        let packet = format!(
            "<fo:declarations><r:RDF xmlns:r=\"{namespace}\"><r:a/></r:RDF></fo:declarations>\
             <fo:page-sequence "
        );
        let xml = xml.replacen("<fo:page-sequence ", &packet, 1);
        let tree = FoTreeBuilder::new().parse(Cursor::new(xml));
        tree.expect("test: a document").xmp_packets
    };
    let namespace = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
    let expected = format!("<r:RDF xmlns:r=\"{namespace}\"><r:a/></r:RDF>");
    let found = packets(namespace);
    assert_eq!(found.len(), 1);
    assert!(
        found[0].starts_with(&expected[..expected.len() - 20]),
        "{found:?}"
    );
    assert_eq!(packets("urn:other"), [""; 0]);
}
