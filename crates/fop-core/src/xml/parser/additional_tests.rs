//! Tests for the parent module

use super::*;
use std::io::Cursor;

// ===== ENTITY RESOLVER EDGE CASES =====

#[test]
fn test_entity_resolver_apos() {
    let resolver = EntityResolver::new();
    let location = Location::new(1, 1);
    assert_eq!(
        resolver
            .resolve("apos", location)
            .expect("test: should succeed"),
        "'"
    );
}

#[test]
fn test_entity_resolver_quot() {
    let resolver = EntityResolver::new();
    let location = Location::new(1, 1);
    assert_eq!(
        resolver
            .resolve("quot", location)
            .expect("test: should succeed"),
        "\""
    );
}

#[test]
fn test_entity_resolver_gt() {
    let resolver = EntityResolver::new();
    let location = Location::new(1, 1);
    assert_eq!(
        resolver
            .resolve("gt", location)
            .expect("test: should succeed"),
        ">"
    );
}

#[test]
fn test_entity_resolver_empty_text() {
    let resolver = EntityResolver::new();
    let location = Location::new(1, 1);
    let result = resolver
        .resolve_entities("", location)
        .expect("test: should succeed");
    assert_eq!(result, "");
}

#[test]
fn test_entity_resolver_text_without_entities() {
    let resolver = EntityResolver::new();
    let location = Location::new(1, 1);
    let result = resolver
        .resolve_entities("hello world", location)
        .expect("test: should succeed");
    assert_eq!(result, "hello world");
}

#[test]
fn test_entity_resolver_only_entity() {
    let resolver = EntityResolver::new();
    let location = Location::new(1, 1);
    let result = resolver
        .resolve_entities("&amp;", location)
        .expect("test: should succeed");
    assert_eq!(result, "&");
}

#[test]
fn test_entity_resolver_hex_zero() {
    // &#x0041; = 'A'
    let resolver = EntityResolver::new();
    let location = Location::new(1, 1);
    let result = resolver
        .resolve("#x0041", location)
        .expect("test: should succeed");
    assert_eq!(result, "A");
}

#[test]
fn test_entity_resolver_decimal_newline() {
    // &#10; = newline
    let resolver = EntityResolver::new();
    let location = Location::new(1, 1);
    let result = resolver
        .resolve("#10", location)
        .expect("test: should succeed");
    assert_eq!(result, "\n");
}

#[test]
fn test_entity_resolver_decimal_tab() {
    // &#9; = tab
    let resolver = EntityResolver::new();
    let location = Location::new(1, 1);
    let result = resolver
        .resolve("#9", location)
        .expect("test: should succeed");
    assert_eq!(result, "\t");
}

#[test]
fn test_entity_resolver_unicode_multibyte() {
    // &#x4e2d; = '中' (U+4E2D, Chinese character)
    let resolver = EntityResolver::new();
    let location = Location::new(1, 1);
    let result = resolver
        .resolve("#x4e2d", location)
        .expect("test: should succeed");
    assert_eq!(result, "中");
}

#[test]
fn test_entity_resolver_add_multiple_custom() {
    let mut resolver = EntityResolver::new();
    resolver.add_entity("euro".to_string(), "€".to_string());
    resolver.add_entity("yen".to_string(), "¥".to_string());
    resolver.add_entity("pound".to_string(), "£".to_string());

    let location = Location::new(1, 1);
    assert_eq!(
        resolver
            .resolve("euro", location)
            .expect("test: should succeed"),
        "€"
    );
    assert_eq!(
        resolver
            .resolve("yen", location)
            .expect("test: should succeed"),
        "¥"
    );
    assert_eq!(
        resolver
            .resolve("pound", location)
            .expect("test: should succeed"),
        "£"
    );
}

#[test]
fn test_entity_resolver_override_custom() {
    let mut resolver = EntityResolver::new();
    // Override the built-in amp entity
    resolver.add_entity("amp".to_string(), "AMPERSAND".to_string());

    let location = Location::new(1, 1);
    assert_eq!(
        resolver
            .resolve("amp", location)
            .expect("test: should succeed"),
        "AMPERSAND"
    );
}

#[test]
fn test_entity_resolver_resolve_entities_multiple() {
    let resolver = EntityResolver::new();
    let location = Location::new(1, 1);
    let text = "&lt;&gt;&amp;&quot;&apos;";
    let result = resolver
        .resolve_entities(text, location)
        .expect("test: should succeed");
    assert_eq!(result, "<>&\"'");
}

#[test]
fn test_entity_resolver_numeric_in_text() {
    let resolver = EntityResolver::new();
    let location = Location::new(1, 1);
    let text = "A&#65;B&#66;C";
    let result = resolver
        .resolve_entities(text, location)
        .expect("test: should succeed");
    assert_eq!(result, "AABBC");
}

#[test]
fn test_entity_resolver_hex_uppercase() {
    // &#X41; (uppercase X) should also resolve
    let resolver = EntityResolver::new();
    let location = Location::new(1, 1);
    let result = resolver
        .resolve("#X41", location)
        .expect("test: should succeed");
    assert_eq!(result, "A");
}

// ===== PROCESSING INSTRUCTION TESTS =====

#[test]
fn test_processing_instruction_new() {
    let pi = ProcessingInstruction::new("target".to_string(), Some("data".to_string()));
    assert_eq!(pi.target, "target");
    assert_eq!(pi.data, Some("data".to_string()));
}

#[test]
fn test_processing_instruction_no_data() {
    let pi = ProcessingInstruction::new("target".to_string(), None);
    assert_eq!(pi.target, "target");
    assert!(pi.data.is_none());
}

#[test]
fn test_processing_instruction_equality() {
    let pi1 = ProcessingInstruction::new("foo".to_string(), Some("bar".to_string()));
    let pi2 = ProcessingInstruction::new("foo".to_string(), Some("bar".to_string()));
    assert_eq!(pi1, pi2);
}

#[test]
fn test_processing_instruction_inequality() {
    let pi1 = ProcessingInstruction::new("foo".to_string(), Some("bar".to_string()));
    let pi2 = ProcessingInstruction::new("baz".to_string(), Some("bar".to_string()));
    assert_ne!(pi1, pi2);
}

// ===== NAMESPACE TESTS =====

#[test]
fn test_nested_namespace_declarations() {
    let xml = r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"
         xmlns:svg="http://www.w3.org/2000/svg">
    <fo:layout-master-set></fo:layout-master-set>
</fo:root>"#;

    let cursor = Cursor::new(xml);
    let mut parser = XmlParser::new(cursor);

    let mut found_root = false;
    loop {
        let event = parser.read_event();
        match event {
            Ok(Event::Start(ref start)) | Ok(Event::Empty(ref start)) => {
                parser.push_namespace_scope(start);
                let result = parser.extract_name(start);
                if let Ok((name, ns)) = result {
                    if name == "root" && ns.is_fo() {
                        found_root = true;
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => panic!("Parse error: {}", e),
            _ => {}
        }
    }
    assert!(found_root);
}

#[test]
fn test_fox_extension_namespace() {
    let xml = r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"
         xmlns:fox="http://xmlgraphics.apache.org/fop/extensions">
    <fo:layout-master-set></fo:layout-master-set>
</fo:root>"#;

    let cursor = Cursor::new(xml);
    let mut parser = XmlParser::new(cursor);

    let mut found_root = false;
    loop {
        let event = parser.read_event();
        match event {
            Ok(Event::Start(ref start)) | Ok(Event::Empty(ref start)) => {
                parser.push_namespace_scope(start);
                if let Ok((name, ns)) = parser.extract_name(start) {
                    if name == "root" && ns.is_fo() {
                        found_root = true;
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => panic!("Parse error: {}", e),
            _ => {}
        }
    }
    assert!(found_root);
}

// ===== XML PARSER EVENT TESTS =====

#[test]
fn test_empty_element_produces_start_end() {
    // With expand_empty_elements=true, empty elements produce Start+End
    let xml = r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <fo:layout-master-set>
        <fo:simple-page-master master-name="A4">
            <fo:region-body/>
        </fo:simple-page-master>
    </fo:layout-master-set>
</fo:root>"#;

    let cursor = Cursor::new(xml);
    let mut parser = XmlParser::new(cursor);

    let mut element_count = 0;
    loop {
        match parser.read_event() {
            Ok(Event::Start(ref start)) => {
                parser.push_namespace_scope(start);
                element_count += 1;
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => panic!("Parse error: {}", e),
        }
    }
    // root, layout-master-set, simple-page-master, region-body (expanded from empty)
    assert!(element_count >= 4);
}

#[test]
fn test_multiple_attributes_preserved_order() {
    let xml = r#"<?xml version="1.0"?>
<fo:block xmlns:fo="http://www.w3.org/1999/XSL/Format"
    font-size="12pt"
    font-family="Arial"
    color="black"
    margin-top="10pt">text</fo:block>"#;

    let cursor = Cursor::new(xml);
    let mut parser = XmlParser::new(cursor);

    loop {
        match parser.read_event() {
            Ok(Event::Start(ref start)) => {
                parser.push_namespace_scope(start);
                let attrs = parser
                    .extract_attributes(start)
                    .expect("test: should succeed");
                // xmlns attrs are skipped, so we expect 4 non-namespace attrs
                assert_eq!(attrs.len(), 4);
                break;
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => panic!("Parse error: {}", e),
        }
    }
}

#[test]
fn test_text_with_special_chars_in_cdata() {
    let xml = r#"<?xml version="1.0"?>
<fo:block xmlns:fo="http://www.w3.org/1999/XSL/Format"><![CDATA[a < b && c > d]]></fo:block>"#;

    let cursor = Cursor::new(xml);
    let mut parser = XmlParser::new(cursor);

    let mut cdata_text = String::new();
    loop {
        match parser.read_event() {
            Ok(Event::CData(ref cdata)) => {
                cdata_text = parser.extract_cdata(cdata).expect("test: should succeed");
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => panic!("Parse error: {}", e),
        }
    }
    assert_eq!(cdata_text, "a < b && c > d");
}

#[test]
fn test_extract_cdata_preserves_angle_brackets() {
    let xml = r#"<?xml version="1.0"?>
<fo:block xmlns:fo="http://www.w3.org/1999/XSL/Format"><![CDATA[<tag attr="val"/>]]></fo:block>"#;

    let cursor = Cursor::new(xml);
    let mut parser = XmlParser::new(cursor);

    let mut cdata_text = String::new();
    loop {
        match parser.read_event() {
            Ok(Event::CData(ref cdata)) => {
                cdata_text = parser.extract_cdata(cdata).expect("test: should succeed");
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => panic!("Parse error: {}", e),
        }
    }
    assert_eq!(cdata_text, r#"<tag attr="val"/>"#);
}

#[test]
fn test_comment_does_not_produce_text_event() {
    let xml = r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"><!-- this is a comment --></fo:root>"#;

    let cursor = Cursor::new(xml);
    let mut parser = XmlParser::new(cursor);

    let mut depth = 0;
    let mut text_events = 0;
    loop {
        match parser.read_event() {
            Ok(Event::Start(_)) => depth += 1,
            Ok(Event::End(_)) => depth -= 1,
            // The line break after the XML declaration is not in an element.
            Ok(Event::Text(_)) if depth > 0 => text_events += 1,
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => panic!("Parse error: {}", e),
        }
    }
    assert_eq!(text_events, 0);
}

#[test]
fn test_multiple_processing_instructions() {
    let xml = r#"<?xml version="1.0"?>
<?stylesheet type="text/css"?>
<?renderer backend="pdf"?>
<?custom-pi data="value"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"></fo:root>"#;

    let cursor = Cursor::new(xml);
    let mut parser = XmlParser::new(cursor);

    loop {
        match parser.read_event() {
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => panic!("Parse error: {}", e),
        }
    }

    let pis = parser.processing_instructions();
    assert_eq!(pis.len(), 3);
    assert_eq!(pis[0].target, "stylesheet");
    assert_eq!(pis[1].target, "renderer");
    assert_eq!(pis[2].target, "custom-pi");
}

#[test]
fn test_no_processing_instructions_when_none_present() {
    let xml = r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"></fo:root>"#;

    let cursor = Cursor::new(xml);
    let mut parser = XmlParser::new(cursor);

    loop {
        match parser.read_event() {
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => panic!("Parse error: {}", e),
        }
    }

    let pis = parser.processing_instructions();
    assert_eq!(pis.len(), 0);
}

#[test]
fn test_attributes_with_apos_entity() {
    let xml = r#"<?xml version="1.0"?>
<fo:block xmlns:fo="http://www.w3.org/1999/XSL/Format" title="it&apos;s">text</fo:block>"#;

    let cursor = Cursor::new(xml);
    let mut parser = XmlParser::new(cursor);

    loop {
        match parser.read_event() {
            Ok(Event::Start(ref start)) => {
                parser.push_namespace_scope(start);
                let attrs = parser
                    .extract_attributes(start)
                    .expect("test: should succeed");
                let title = attrs
                    .iter()
                    .find(|(k, _)| k == "title")
                    .map(|(_, v)| v.as_str());
                assert_eq!(title, Some("it's"));
                break;
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => panic!("Parse error: {}", e),
        }
    }
}

#[test]
fn test_attributes_with_lt_entity() {
    let xml = r#"<?xml version="1.0"?>
<fo:block xmlns:fo="http://www.w3.org/1999/XSL/Format" title="a &lt; b">text</fo:block>"#;

    let cursor = Cursor::new(xml);
    let mut parser = XmlParser::new(cursor);

    loop {
        match parser.read_event() {
            Ok(Event::Start(ref start)) => {
                parser.push_namespace_scope(start);
                let attrs = parser
                    .extract_attributes(start)
                    .expect("test: should succeed");
                let title = attrs
                    .iter()
                    .find(|(k, _)| k == "title")
                    .map(|(_, v)| v.as_str());
                assert_eq!(title, Some("a < b"));
                break;
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => panic!("Parse error: {}", e),
        }
    }
}

#[test]
fn test_attribute_with_numeric_entity() {
    let xml = r#"<?xml version="1.0"?>
<fo:block xmlns:fo="http://www.w3.org/1999/XSL/Format" title="&#65;BC">text</fo:block>"#;

    let cursor = Cursor::new(xml);
    let mut parser = XmlParser::new(cursor);

    loop {
        match parser.read_event() {
            Ok(Event::Start(ref start)) => {
                parser.push_namespace_scope(start);
                let attrs = parser
                    .extract_attributes(start)
                    .expect("test: should succeed");
                let title = attrs
                    .iter()
                    .find(|(k, _)| k == "title")
                    .map(|(_, v)| v.as_str());
                assert_eq!(title, Some("ABC"));
                break;
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => panic!("Parse error: {}", e),
        }
    }
}

#[test]
fn test_xml_with_utf8_text() {
    let xml = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<fo:root xmlns:fo=\"http://www.w3.org/1999/XSL/Format\"><fo:block>日本語テスト</fo:block></fo:root>";

    let cursor = Cursor::new(xml);
    let mut parser = XmlParser::new(cursor);

    let mut text_content = String::new();
    loop {
        match parser.read_event() {
            Ok(Event::Text(ref text)) => {
                text_content = parser.extract_text(text).expect("test: should succeed");
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => panic!("Parse error: {}", e),
        }
    }
    assert_eq!(text_content, "日本語テスト");
}

#[test]
fn test_entity_resolver_clone() {
    let mut resolver = EntityResolver::new();
    resolver.add_entity("test".to_string(), "TEST_VALUE".to_string());
    let cloned = resolver.clone();

    let location = Location::new(1, 1);
    assert_eq!(
        cloned
            .resolve("test", location)
            .expect("test: should succeed"),
        "TEST_VALUE"
    );
    assert_eq!(
        cloned
            .resolve("amp", location)
            .expect("test: should succeed"),
        "&"
    );
}

#[test]
fn test_entity_resolver_default() {
    let resolver = EntityResolver::default();
    let location = Location::new(1, 1);
    // Default should have all 5 built-in entities
    assert_eq!(
        resolver
            .resolve("amp", location)
            .expect("test: should succeed"),
        "&"
    );
    assert_eq!(
        resolver
            .resolve("lt", location)
            .expect("test: should succeed"),
        "<"
    );
    assert_eq!(
        resolver
            .resolve("gt", location)
            .expect("test: should succeed"),
        ">"
    );
    assert_eq!(
        resolver
            .resolve("quot", location)
            .expect("test: should succeed"),
        "\""
    );
    assert_eq!(
        resolver
            .resolve("apos", location)
            .expect("test: should succeed"),
        "'"
    );
}

#[test]
fn test_xml_deeply_nested_elements() {
    // Test parsing with many levels of nesting
    let xml = r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <fo:layout-master-set>
        <fo:simple-page-master master-name="p1">
            <fo:region-body/>
        </fo:simple-page-master>
    </fo:layout-master-set>
    <fo:page-sequence master-reference="p1">
        <fo:flow flow-name="xsl-region-body">
            <fo:block>
                <fo:inline>
                    <fo:inline>
                        <fo:inline>deep nesting</fo:inline>
                    </fo:inline>
                </fo:inline>
            </fo:block>
        </fo:flow>
    </fo:page-sequence>
</fo:root>"#;

    let cursor = Cursor::new(xml);
    let mut parser = XmlParser::new(cursor);
    let mut error = None;

    loop {
        match parser.read_event() {
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => {
                error = Some(e);
                break;
            }
        }
    }
    assert!(error.is_none(), "Deep nesting should parse without error");
}

#[test]
fn test_xml_white_space_is_passed_on() {
    // XML 1.0 section 2.10: a processor must pass all characters that are not
    // markup to the application. Which white space counts is up to the tree
    // builder, because it depends on the element.
    let xml = "<?xml version=\"1.0\"?>\n<a>\n <b>\n  </b>\n</a>";
    let mut parser = XmlParser::new(Cursor::new(xml));

    let mut runs = Vec::new();
    loop {
        match parser.read_event() {
            Ok(Event::Text(ref text)) => {
                runs.push(parser.extract_text(text).expect("test: text"));
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => panic!("Parse error: {}", e),
        }
    }
    assert_eq!(runs, ["\n", "\n ", "\n  ", "\n"]);
}

#[test]
fn test_xml_pi_target_with_data() {
    let xml = r#"<?xml version="1.0"?>
<?fop-config key="value" other="data"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"></fo:root>"#;

    let cursor = Cursor::new(xml);
    let mut parser = XmlParser::new(cursor);

    loop {
        match parser.read_event() {
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => panic!("Parse error: {}", e),
        }
    }

    let pis = parser.processing_instructions();
    assert_eq!(pis.len(), 1);
    assert_eq!(pis[0].target, "fop-config");
    assert!(pis[0].data.is_some());
    let data = pis[0].data.as_ref().expect("test: should succeed");
    assert!(data.contains("key"));
}

#[test]
fn test_entity_resolver_unknown_entity_has_name_in_error() {
    let resolver = EntityResolver::new();
    let location = Location::new(5, 10);
    let result = resolver.resolve("nonexistent", location);
    assert!(result.is_err());
    let err = result.unwrap_err();
    let err_str = format!("{}", err);
    assert!(err_str.contains("nonexistent"));
}

#[test]
fn test_entity_resolver_invalid_hex_ref() {
    let resolver = EntityResolver::new();
    let location = Location::new(1, 1);
    // Non-hex characters after #x
    let result = resolver.resolve("#xZZZZ", location);
    assert!(result.is_err());
}

#[test]
fn test_entity_resolver_invalid_decimal_ref() {
    let resolver = EntityResolver::new();
    let location = Location::new(1, 1);
    // Non-decimal characters after #
    let result = resolver.resolve("#abc", location);
    assert!(result.is_err());
}

// ===== NAMESPACE SCOPE STACK TESTS =====

#[test]
fn test_namespace_scope_pop_restores_outer() {
    let xml = r#"<root xmlns:x="uri:outer"></root>"#;
    let cursor = Cursor::new(xml);
    let mut parser = XmlParser::new(cursor);

    // Manually push scopes to test push/pop semantics
    let outer_start = BytesStart::from_content(r#"root xmlns:x="uri:outer""#, 4);
    let inner_start = BytesStart::from_content(r#"child xmlns:x="uri:inner""#, 5);
    parser.push_namespace_scope(&outer_start);
    parser.push_namespace_scope(&inner_start);
    assert_eq!(
        parser.resolve_prefix("x"),
        Some("uri:inner"),
        "inner scope should shadow outer"
    );
    parser.pop_namespace_scope();
    assert_eq!(
        parser.resolve_prefix("x"),
        Some("uri:outer"),
        "after pop, outer scope should be visible"
    );
    parser.pop_namespace_scope();
    assert_eq!(
        parser.resolve_prefix("x"),
        None,
        "after all pops, prefix should be unresolvable"
    );
}

#[test]
fn test_namespace_scope_sibling_rebind_does_not_leak() {
    let xml = r#"<root></root>"#;
    let cursor = Cursor::new(xml);
    let mut parser = XmlParser::new(cursor);

    let sibling_a = BytesStart::from_content(r#"a xmlns:foo="uri:a""#, 1);
    parser.push_namespace_scope(&sibling_a);
    assert_eq!(parser.resolve_prefix("foo"), Some("uri:a"));
    parser.pop_namespace_scope();

    // Sibling B has no xmlns:foo — must not inherit A's declaration
    let sibling_b = BytesStart::from_content(r#"b"#, 1);
    parser.push_namespace_scope(&sibling_b);
    assert_eq!(
        parser.resolve_prefix("foo"),
        None,
        "sibling's xmlns:foo must not be visible after pop"
    );
    parser.pop_namespace_scope();
}

#[test]
fn test_namespace_snapshot_in_scope_innermost_wins() {
    let xml = r#"<root></root>"#;
    let cursor = Cursor::new(xml);
    let mut parser = XmlParser::new(cursor);

    let outer = BytesStart::from_content(r#"outer xmlns:x="outer:uri""#, 5);
    let inner = BytesStart::from_content(r#"inner xmlns:x="inner:uri""#, 5);
    parser.push_namespace_scope(&outer);
    parser.push_namespace_scope(&inner);

    let snapshot = parser.snapshot_in_scope();
    let x_uri = snapshot
        .iter()
        .find(|(p, _)| p == "x")
        .map(|(_, u)| u.as_str());
    assert_eq!(
        x_uri,
        Some("inner:uri"),
        "innermost binding should win in snapshot"
    );
}

#[test]
fn test_namespace_scope_empty_prefix_default_namespace() {
    let xml = r#"<root></root>"#;
    let cursor = Cursor::new(xml);
    let mut parser = XmlParser::new(cursor);

    let start = BytesStart::from_content(r#"root xmlns="http://example.com/""#, 4);
    parser.push_namespace_scope(&start);
    assert_eq!(
        parser.resolve_prefix(""),
        Some("http://example.com/"),
        "default namespace should be resolvable via empty-string prefix"
    );
    parser.pop_namespace_scope();
}

#[test]
fn test_namespace_resolve_prefix_returns_none_on_empty_stack() {
    let xml = r#"<root></root>"#;
    let cursor = Cursor::new(xml);
    let parser = XmlParser::new(cursor);
    assert_eq!(parser.resolve_prefix("fo"), None);
    assert_eq!(parser.resolve_prefix(""), None);
}
