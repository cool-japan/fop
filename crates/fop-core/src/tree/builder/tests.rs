//! Tests for the parent module

use super::*;
use crate::style::{AutoLength, LengthPercent, PageSize};
use crate::{Color, Length};
use std::io::Cursor;

#[test]
fn test_parse_simple_document() {
    let xml = r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <fo:layout-master-set>
        <fo:simple-page-master master-name="A4">
            <fo:region-body/>
        </fo:simple-page-master>
    </fo:layout-master-set>
</fo:root>"#;

    let cursor = Cursor::new(xml);
    let builder = FoTreeBuilder::new();
    let tree = builder.parse(cursor).expect("test: should succeed");

    assert!(!tree.is_empty());
    assert_eq!(tree.len(), 4); // root, layout-master-set, simple-page-master, region-body
}

#[test]
fn test_parse_with_text() {
    let xml = r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <fo:layout-master-set>
        <fo:simple-page-master master-name="A4">
            <fo:region-body/>
        </fo:simple-page-master>
    </fo:layout-master-set>
    <fo:page-sequence master-reference="A4">
        <fo:flow flow-name="xsl-region-body">
            <fo:block>Hello World</fo:block>
        </fo:flow>
    </fo:page-sequence>
</fo:root>"#;

    let cursor = Cursor::new(xml);
    let builder = FoTreeBuilder::new();
    let tree = builder.parse(cursor).expect("test: should succeed");

    // Should have: root, layout-master-set, simple-page-master, region-body,
    //              page-sequence, flow, block, text
    assert!(tree.len() >= 8);
}

#[test]
fn test_property_parsing() {
    let xml = r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <fo:layout-master-set>
        <fo:simple-page-master master-name="A4" page-width="210mm" page-height="297mm">
            <fo:region-body margin="1in"/>
        </fo:simple-page-master>
    </fo:layout-master-set>
</fo:root>"#;

    let cursor = Cursor::new(xml);
    let builder = FoTreeBuilder::new();
    let tree = builder.parse(cursor).expect("test: should succeed");

    let styles: Vec<_> = tree.iter().map(|(_, node)| &node.style).collect();
    let millimeters = |mm| PageSize::Length(Length::from_pt(mm * 72.0 / 25.4));
    assert_eq!(styles[2].page.width, millimeters(210.0));
    assert_eq!(styles[2].page.height, millimeters(297.0));
    let inch = AutoLength::Length(LengthPercent::fixed(Length::from_pt(72.0)));
    let margin = &styles[3].margin;
    assert_eq!(
        [margin.top, margin.right, margin.bottom, margin.left],
        [inch; 4]
    );
}

#[test]
fn test_parse_document_with_block_and_inline() {
    let xml = r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <fo:layout-master-set>
        <fo:simple-page-master master-name="A4">
            <fo:region-body/>
        </fo:simple-page-master>
    </fo:layout-master-set>
    <fo:page-sequence master-reference="A4">
        <fo:flow flow-name="xsl-region-body">
            <fo:block>
                <fo:inline font-weight="bold">Bold text</fo:inline>
                Normal text
            </fo:block>
        </fo:flow>
    </fo:page-sequence>
</fo:root>"#;

    let cursor = Cursor::new(xml);
    let builder = FoTreeBuilder::new();
    let tree = builder.parse(cursor).expect("test: should succeed");

    // Should have root, layout-master-set, simple-page-master, region-body,
    // page-sequence, flow, block, inline, text nodes
    assert!(tree.len() >= 8);
}

#[test]
fn test_parse_document_with_multiple_blocks() {
    let xml = r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <fo:layout-master-set>
        <fo:simple-page-master master-name="A4">
            <fo:region-body/>
        </fo:simple-page-master>
    </fo:layout-master-set>
    <fo:page-sequence master-reference="A4">
        <fo:flow flow-name="xsl-region-body">
            <fo:block>First block</fo:block>
            <fo:block>Second block</fo:block>
            <fo:block>Third block</fo:block>
        </fo:flow>
    </fo:page-sequence>
</fo:root>"#;

    let cursor = Cursor::new(xml);
    let builder = FoTreeBuilder::new();
    let tree = builder.parse(cursor).expect("test: should succeed");

    // At least root, layout-master-set, simple-page-master, region-body,
    // page-sequence, flow, 3 blocks (text nodes may or may not be separate)
    assert!(tree.len() >= 9);
}

#[test]
fn test_parse_document_with_font_properties() {
    let xml = r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <fo:layout-master-set>
        <fo:simple-page-master master-name="A4">
            <fo:region-body/>
        </fo:simple-page-master>
    </fo:layout-master-set>
    <fo:page-sequence master-reference="A4">
        <fo:flow flow-name="xsl-region-body">
            <fo:block font-size="14pt" font-family="Arial" color="red">Styled text</fo:block>
        </fo:flow>
    </fo:page-sequence>
</fo:root>"#;

    let cursor = Cursor::new(xml);
    let builder = FoTreeBuilder::new();
    let result = builder.parse(cursor);
    assert!(
        result.is_ok(),
        "Should parse document with font properties: {:?}",
        result.err()
    );

    let tree = result.expect("test: should succeed");
    assert!(tree.len() >= 7);
}

#[test]
fn test_parse_document_with_list() {
    let xml = r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <fo:layout-master-set>
        <fo:simple-page-master master-name="A4">
            <fo:region-body/>
        </fo:simple-page-master>
    </fo:layout-master-set>
    <fo:page-sequence master-reference="A4">
        <fo:flow flow-name="xsl-region-body">
            <fo:list-block>
                <fo:list-item>
                    <fo:list-item-label><fo:block>1.</fo:block></fo:list-item-label>
                    <fo:list-item-body><fo:block>Item one</fo:block></fo:list-item-body>
                </fo:list-item>
            </fo:list-block>
        </fo:flow>
    </fo:page-sequence>
</fo:root>"#;

    let cursor = Cursor::new(xml);
    let builder = FoTreeBuilder::new();
    let result = builder.parse(cursor);
    assert!(
        result.is_ok(),
        "Should parse list structure: {:?}",
        result.err()
    );
}

#[test]
fn test_parse_document_with_cdata() {
    let xml = r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <fo:layout-master-set>
        <fo:simple-page-master master-name="A4">
            <fo:region-body/>
        </fo:simple-page-master>
    </fo:layout-master-set>
    <fo:page-sequence master-reference="A4">
        <fo:flow flow-name="xsl-region-body">
            <fo:block><![CDATA[Text with <special> & chars]]></fo:block>
        </fo:flow>
    </fo:page-sequence>
</fo:root>"#;

    let cursor = Cursor::new(xml);
    let builder = FoTreeBuilder::new();
    let result = builder.parse(cursor);
    // CDATA sections should be parsed without error
    assert!(
        result.is_ok(),
        "Should parse CDATA sections: {:?}",
        result.err()
    );

    let tree = result.expect("test: should succeed");
    // Find text node with CDATA content
    let has_cdata_text = tree.iter().any(|(_, node)| {
        if let FoNodeData::Text(text) = &node.data {
            text.contains("Text with")
        } else {
            false
        }
    });
    assert!(
        has_cdata_text,
        "CDATA content should be stored as text node"
    );
}

#[test]
fn test_parse_invalid_xml_returns_error() {
    let xml = r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <fo:layout-master-set>
        <fo:unclosed-element>
    </fo:layout-master-set>
</fo:root>"#;

    let cursor = Cursor::new(xml);
    let builder = FoTreeBuilder::new();
    // XML 1.0 section 1.2: a violation of well-formedness is a fatal error.
    let error = builder.parse(cursor).expect_err("test: not well-formed");
    assert!(error.to_string().contains("line 5"), "{error}");
}

#[test]
fn test_parse_document_with_multiple_page_sequences() {
    let xml = r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <fo:layout-master-set>
        <fo:simple-page-master master-name="A4">
            <fo:region-body/>
        </fo:simple-page-master>
    </fo:layout-master-set>
    <fo:page-sequence master-reference="A4">
        <fo:flow flow-name="xsl-region-body">
            <fo:block>Page 1 content</fo:block>
        </fo:flow>
    </fo:page-sequence>
    <fo:page-sequence master-reference="A4">
        <fo:flow flow-name="xsl-region-body">
            <fo:block>Page 2 content</fo:block>
        </fo:flow>
    </fo:page-sequence>
</fo:root>"#;

    let cursor = Cursor::new(xml);
    let builder = FoTreeBuilder::new();
    let result = builder.parse(cursor);
    assert!(result.is_ok(), "Should parse multiple page sequences");
}

#[test]
fn test_parse_document_with_margin_property() {
    let xml = r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <fo:layout-master-set>
        <fo:simple-page-master master-name="A4">
            <fo:region-body margin-top="1cm" margin-bottom="2cm"/>
        </fo:simple-page-master>
    </fo:layout-master-set>
</fo:root>"#;

    let cursor = Cursor::new(xml);
    let builder = FoTreeBuilder::new();
    let result = builder.parse(cursor);
    assert!(result.is_ok(), "Should parse margin properties");
}

#[test]
fn test_parse_document_with_table() {
    let xml = r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <fo:layout-master-set>
        <fo:simple-page-master master-name="A4">
            <fo:region-body/>
        </fo:simple-page-master>
    </fo:layout-master-set>
    <fo:page-sequence master-reference="A4">
        <fo:flow flow-name="xsl-region-body">
            <fo:table>
                <fo:table-body>
                    <fo:table-row>
                        <fo:table-cell>
                            <fo:block>Cell content</fo:block>
                        </fo:table-cell>
                    </fo:table-row>
                </fo:table-body>
            </fo:table>
        </fo:flow>
    </fo:page-sequence>
</fo:root>"#;

    let cursor = Cursor::new(xml);
    let builder = FoTreeBuilder::new();
    let result = builder.parse(cursor);
    assert!(
        result.is_ok(),
        "Should parse table structure: {:?}",
        result.err()
    );
}

#[test]
fn test_parse_document_is_not_empty() {
    let xml = r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <fo:layout-master-set>
        <fo:simple-page-master master-name="A4">
            <fo:region-body/>
        </fo:simple-page-master>
    </fo:layout-master-set>
</fo:root>"#;

    let cursor = Cursor::new(xml);
    let builder = FoTreeBuilder::new();
    let tree = builder.parse(cursor).expect("test: should succeed");

    assert!(!tree.is_empty());
    assert!(!tree.is_empty());
}

#[test]
fn test_parse_preserves_text_content() {
    let xml = r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <fo:layout-master-set>
        <fo:simple-page-master master-name="A4">
            <fo:region-body/>
        </fo:simple-page-master>
    </fo:layout-master-set>
    <fo:page-sequence master-reference="A4">
        <fo:flow flow-name="xsl-region-body">
            <fo:block>Hello World</fo:block>
        </fo:flow>
    </fo:page-sequence>
</fo:root>"#;

    let cursor = Cursor::new(xml);
    let builder = FoTreeBuilder::new();
    let tree = builder.parse(cursor).expect("test: should succeed");

    // Find the text node
    let text_found = tree
        .iter()
        .any(|(_, node)| matches!(&node.data, FoNodeData::Text(t) if t == "Hello World"));
    assert!(text_found, "Text content should be preserved in tree");
}

#[test]
fn test_parse_document_with_whitespace_only_text_is_trimmed() {
    let xml = r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <fo:layout-master-set>
        <fo:simple-page-master master-name="A4">
            <fo:region-body/>
        </fo:simple-page-master>
    </fo:layout-master-set>
</fo:root>"#;

    let cursor = Cursor::new(xml);
    let builder = FoTreeBuilder::new();
    let tree = builder.parse(cursor).expect("test: should succeed");

    // Whitespace-only text nodes should be stripped
    let whitespace_only_text = tree.iter().any(|(_, node)| {
        matches!(&node.data, FoNodeData::Text(t) if t.trim().is_empty() && !t.is_empty())
    });
    assert!(
        !whitespace_only_text,
        "Whitespace-only text nodes should be stripped"
    );
}

#[test]
fn test_parse_document_with_processing_instruction() {
    let xml = r#"<?xml version="1.0"?>
<?fop-processor key="value"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <fo:layout-master-set>
        <fo:simple-page-master master-name="A4">
            <fo:region-body/>
        </fo:simple-page-master>
    </fo:layout-master-set>
</fo:root>"#;

    let cursor = Cursor::new(xml);
    let builder = FoTreeBuilder::new();
    let result = builder.parse(cursor);
    // Processing instructions should not cause parse errors
    assert!(
        result.is_ok(),
        "Processing instructions should be handled gracefully"
    );
}

#[test]
fn test_parse_document_with_xml_comment() {
    let xml = r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <!-- This is a comment -->
    <fo:layout-master-set>
        <fo:simple-page-master master-name="A4">
            <!-- Page master comment -->
            <fo:region-body/>
        </fo:simple-page-master>
    </fo:layout-master-set>
</fo:root>"#;

    let cursor = Cursor::new(xml);
    let builder = FoTreeBuilder::new();
    let result = builder.parse(cursor);
    assert!(result.is_ok(), "XML comments should be handled gracefully");
}

#[test]
fn test_parse_font_size_in_pts() {
    let xml = r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <fo:layout-master-set>
        <fo:simple-page-master master-name="A4">
            <fo:region-body/>
        </fo:simple-page-master>
    </fo:layout-master-set>
    <fo:page-sequence master-reference="A4">
        <fo:flow flow-name="xsl-region-body">
            <fo:block font-size="16pt">Large text</fo:block>
        </fo:flow>
    </fo:page-sequence>
</fo:root>"#;

    let cursor = Cursor::new(xml);
    let builder = FoTreeBuilder::new();
    let result = builder.parse(cursor);
    assert!(result.is_ok());

    let tree = result.expect("test: should succeed");
    let (_, block) = tree
        .iter()
        .find(|(_, node)| node.data == FoNodeData::Block)
        .expect("test: a block");
    assert_eq!(block.style.font.size, Length::from_pt(16.0));
}

#[test]
fn test_parse_color_property_red() {
    let xml = r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <fo:layout-master-set>
        <fo:simple-page-master master-name="A4">
            <fo:region-body/>
        </fo:simple-page-master>
    </fo:layout-master-set>
    <fo:page-sequence master-reference="A4">
        <fo:flow flow-name="xsl-region-body">
            <fo:block color="red">Red text</fo:block>
        </fo:flow>
    </fo:page-sequence>
</fo:root>"#;

    let cursor = Cursor::new(xml);
    let builder = FoTreeBuilder::new();
    let tree = builder.parse(cursor).expect("test: should succeed");
    let (_, text) = tree.iter().next_back().expect("test: a node");
    assert_eq!(text.style.text.color, Color::RED);
}

#[test]
fn test_parse_hex_color_property() {
    let xml = r##"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <fo:layout-master-set>
        <fo:simple-page-master master-name="A4">
            <fo:region-body/>
        </fo:simple-page-master>
    </fo:layout-master-set>
    <fo:page-sequence master-reference="A4">
        <fo:flow flow-name="xsl-region-body">
            <fo:block color="#ff0000">Hex red text</fo:block>
        </fo:flow>
    </fo:page-sequence>
</fo:root>"##;

    let cursor = Cursor::new(xml);
    let builder = FoTreeBuilder::new();
    let tree = builder.parse(cursor).expect("test: should succeed");
    let (_, text) = tree.iter().next_back().expect("test: a node");
    assert_eq!(text.style.text.color, Color::RED);
}
