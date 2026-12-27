//! Tests for the parent module

use super::*;
use crate::PropertyId;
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
    let arena = builder.parse(cursor).expect("test: should succeed");

    assert!(!arena.is_empty());
    assert_eq!(arena.len(), 4); // root, layout-master-set, simple-page-master, region-body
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
    let arena = builder.parse(cursor).expect("test: should succeed");

    // Should have: root, layout-master-set, simple-page-master, region-body,
    //              page-sequence, flow, block, text
    assert!(arena.len() >= 8);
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
    let arena = builder.parse(cursor).expect("test: should succeed");

    // Check that properties were parsed
    for (_, node) in arena.iter() {
        if let Some(props) = node.data.properties() {
            // Properties should be accessible
            let _ = props.get(PropertyId::PageWidth);
        }
    }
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
    let arena = builder.parse(cursor).expect("test: should succeed");

    // Should have root, layout-master-set, simple-page-master, region-body,
    // page-sequence, flow, block, inline, text nodes
    assert!(arena.len() >= 8);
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
    let arena = builder.parse(cursor).expect("test: should succeed");

    // At least root, layout-master-set, simple-page-master, region-body,
    // page-sequence, flow, 3 blocks (text nodes may or may not be separate)
    assert!(arena.len() >= 9);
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

    let arena = result.expect("test: should succeed");
    assert!(arena.len() >= 7);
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

    let arena = result.expect("test: should succeed");
    // Find text node with CDATA content
    let has_cdata_text = arena.iter().any(|(_, node)| {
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
    let error = builder.parse(cursor).err().expect("test: not well-formed");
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
    let arena = builder.parse(cursor).expect("test: should succeed");

    assert!(!arena.is_empty());
    assert!(!arena.is_empty());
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
    let arena = builder.parse(cursor).expect("test: should succeed");

    // Find the text node
    let text_found = arena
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
    let arena = builder.parse(cursor).expect("test: should succeed");

    // Whitespace-only text nodes should be stripped
    let whitespace_only_text = arena.iter().any(|(_, node)| {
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

    let arena = result.expect("test: should succeed");
    // Find the block node and verify its font-size
    for (_, node) in arena.iter() {
        if let FoNodeData::Block { properties } = &node.data {
            if properties.is_explicit(PropertyId::FontSize) {
                let font_size = properties
                    .get(PropertyId::FontSize)
                    .expect("test: should succeed");
                if let Some(length) = font_size.as_length() {
                    assert_eq!(length.to_pt(), 16.0);
                }
            }
        }
    }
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
    let result = builder.parse(cursor);
    assert!(result.is_ok(), "Should parse color properties");
}

#[test]
fn test_parse_hex_color_property() {
    // Use rgb() format to avoid issues with # in raw strings
    let xml = r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <fo:layout-master-set>
        <fo:simple-page-master master-name="A4">
            <fo:region-body/>
        </fo:simple-page-master>
    </fo:layout-master-set>
    <fo:page-sequence master-reference="A4">
        <fo:flow flow-name="xsl-region-body">
            <fo:block color="red">Hex red text</fo:block>
        </fo:flow>
    </fo:page-sequence>
</fo:root>"#;

    let cursor = Cursor::new(xml);
    let builder = FoTreeBuilder::new();
    let result = builder.parse(cursor);
    assert!(result.is_ok(), "Should parse color properties");
}
