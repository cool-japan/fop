//! Tests for the parent module

use super::*;
use std::io::Cursor;

#[test]
fn test_parse_simple_fo() {
    let xml = r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <fo:layout-master-set>
        <fo:simple-page-master master-name="A4">
        </fo:simple-page-master>
    </fo:layout-master-set>
</fo:root>"#;

    let cursor = Cursor::new(xml);
    let mut parser = XmlParser::new(cursor);

    let mut found_root = false;
    let mut found_layout_master_set = false;

    loop {
        let event = parser.read_event();
        match event {
            Ok(Event::Start(ref start)) | Ok(Event::Empty(ref start)) => {
                parser.push_namespace_scope(start);
                let (name, ns) = parser.extract_name(start).expect("test: should succeed");

                if name == "root" && ns.is_fo() {
                    found_root = true;
                }
                if name == "layout-master-set" && ns.is_fo() {
                    found_layout_master_set = true;
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => panic!("Parse error: {}", e),
            _ => {}
        }
    }

    assert!(found_root);
    assert!(found_layout_master_set);
}

#[test]
fn test_extract_attributes() {
    let xml = r#"<?xml version="1.0"?>
<fo:simple-page-master xmlns:fo="http://www.w3.org/1999/XSL/Format"
                       master-name="A4"
                       page-width="210mm"
                       page-height="297mm">
</fo:simple-page-master>"#;

    let cursor = Cursor::new(xml);
    let mut parser = XmlParser::new(cursor);

    loop {
        let event = parser.read_event();
        match event {
            Ok(Event::Start(ref start)) | Ok(Event::Empty(ref start)) => {
                parser.push_namespace_scope(start);
                let attrs = parser
                    .extract_attributes(start)
                    .expect("test: should succeed");

                // Find specific attributes
                let master_name = attrs
                    .iter()
                    .find(|(k, _)| k == "master-name")
                    .map(|(_, v)| v.as_str());

                assert_eq!(master_name, Some("A4"));

                let page_width = attrs
                    .iter()
                    .find(|(k, _)| k == "page-width")
                    .map(|(_, v)| v.as_str());

                assert_eq!(page_width, Some("210mm"));

                break;
            }
            Ok(Event::Eof) => break,
            Err(e) => panic!("Parse error: {}", e),
            _ => {}
        }
    }
}

#[test]
fn test_cdata_section() {
    let xml = r#"<?xml version="1.0"?>
<fo:block xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <![CDATA[<tag> & "quotes"]]>
</fo:block>"#;

    let cursor = Cursor::new(xml);
    let mut parser = XmlParser::new(cursor);

    let mut found_cdata = false;
    let mut cdata_content = String::new();

    loop {
        match parser.read_event() {
            Ok(Event::CData(ref cdata)) => {
                found_cdata = true;
                cdata_content = parser.extract_cdata(cdata).expect("test: should succeed");
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => panic!("Parse error: {}", e),
        }
    }

    assert!(found_cdata);
    assert_eq!(cdata_content, r#"<tag> & "quotes""#);
}

#[test]
fn test_entity_resolution_builtin() {
    let resolver = EntityResolver::new();
    let location = Location::new(1, 1);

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
fn test_entity_resolution_numeric_decimal() {
    let resolver = EntityResolver::new();
    let location = Location::new(1, 1);

    // &#65; = 'A'
    assert_eq!(
        resolver
            .resolve("#65", location)
            .expect("test: should succeed"),
        "A"
    );
    // &#36; = '$'
    assert_eq!(
        resolver
            .resolve("#36", location)
            .expect("test: should succeed"),
        "$"
    );
}

#[test]
fn test_entity_resolution_numeric_hex() {
    let resolver = EntityResolver::new();
    let location = Location::new(1, 1);

    // &#x41; = 'A'
    assert_eq!(
        resolver
            .resolve("#x41", location)
            .expect("test: should succeed"),
        "A"
    );
    assert_eq!(
        resolver
            .resolve("#X41", location)
            .expect("test: should succeed"),
        "A"
    );
    // &#xA9; = '©'
    assert_eq!(
        resolver
            .resolve("#xA9", location)
            .expect("test: should succeed"),
        "©"
    );
}

#[test]
fn test_entity_resolution_custom() {
    let mut resolver = EntityResolver::new();
    resolver.add_entity("copy".to_string(), "©".to_string());

    let location = Location::new(1, 1);
    assert_eq!(
        resolver
            .resolve("copy", location)
            .expect("test: should succeed"),
        "©"
    );
}

#[test]
fn test_entity_resolution_in_text() {
    let resolver = EntityResolver::new();
    let location = Location::new(1, 1);

    let text = "Price: &#36;100 &amp; up";
    let resolved = resolver
        .resolve_entities(text, location)
        .expect("test: should succeed");
    assert_eq!(resolved, "Price: $100 & up");
}

#[test]
fn test_entity_resolution_unknown() {
    let resolver = EntityResolver::new();
    let location = Location::new(1, 1);

    let result = resolver.resolve("unknown", location);
    assert!(result.is_err());
}

#[test]
fn test_processing_instruction() {
    let xml = r#"<?xml version="1.0"?>
<?xml-stylesheet type="text/xsl" href="style.xsl"?>
<?fop-renderer backend="pdf"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
</fo:root>"#;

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
    assert_eq!(pis.len(), 2);

    assert_eq!(pis[0].target, "xml-stylesheet");
    assert!(pis[0].data.is_some());

    assert_eq!(pis[1].target, "fop-renderer");
    assert!(pis[1].data.is_some());
}

#[test]
fn test_entities_in_attributes() {
    let xml = r#"<?xml version="1.0"?>
<fo:block xmlns:fo="http://www.w3.org/1999/XSL/Format" title="Test &amp; More">
</fo:block>"#;

    let cursor = Cursor::new(xml);
    let mut parser = XmlParser::new(cursor);

    loop {
        match parser.read_event() {
            Ok(Event::Start(ref start)) | Ok(Event::Empty(ref start)) => {
                parser.push_namespace_scope(start);
                let attrs = parser
                    .extract_attributes(start)
                    .expect("test: should succeed");

                let title = attrs
                    .iter()
                    .find(|(k, _)| k == "title")
                    .map(|(_, v)| v.as_str());

                assert_eq!(title, Some("Test & More"));
                break;
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => panic!("Parse error: {}", e),
        }
    }
}

#[test]
fn test_cdata_preserves_content() {
    let xml = r#"<?xml version="1.0"?>
<fo:block xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <![CDATA[Code with <tags> & "special" &amp; chars]]>
</fo:block>"#;

    let cursor = Cursor::new(xml);
    let mut parser = XmlParser::new(cursor);

    let mut cdata_content = String::new();

    loop {
        match parser.read_event() {
            Ok(Event::CData(ref cdata)) => {
                cdata_content = parser.extract_cdata(cdata).expect("test: should succeed");
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => panic!("Parse error: {}", e),
        }
    }

    // CDATA should preserve everything, including &amp;
    assert_eq!(cdata_content, r#"Code with <tags> & "special" &amp; chars"#);
}

#[test]
fn test_multiple_entities() {
    let resolver = EntityResolver::new();
    let location = Location::new(1, 1);

    let text = "&lt;tag&gt; &amp; &quot;text&quot;";
    let resolved = resolver
        .resolve_entities(text, location)
        .expect("test: should succeed");
    assert_eq!(resolved, r#"<tag> & "text""#);
}

#[test]
fn test_unterminated_entity() {
    let resolver = EntityResolver::new();
    let location = Location::new(1, 1);

    let text = "&amp no semicolon";
    let result = resolver.resolve_entities(text, location);
    assert!(result.is_err());
}

#[test]
fn test_location_tracking() {
    let xml = r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
</fo:root>"#;

    let cursor = Cursor::new(xml);
    let parser = XmlParser::new(cursor);

    // Location should be available (just verify we can get it)
    let _location = parser.location();
}

#[test]
fn test_error_with_location() {
    let xml = r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <unclosed-tag>
</fo:root>"#;

    let cursor = Cursor::new(xml);
    let mut parser = XmlParser::new(cursor);

    let mut error_found = false;

    loop {
        match parser.read_event() {
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => {
                error_found = true;
                // Error should contain location information
                let error_str = format!("{}", e);
                assert!(error_str.contains("line") || error_str.contains("XML parsing error"));
                break;
            }
        }
    }

    assert!(error_found);
}
