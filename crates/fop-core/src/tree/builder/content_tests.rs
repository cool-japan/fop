//! Tests of what ends up in the tree: text, foreign content and encodings

use super::*;
use crate::xml::Namespace;
use crate::xml::ParseLimits;
use fop_types::Color;
use quick_xml::events::Event;

/// A document with `body` in its flow.
fn document(body: &str) -> String {
    document_with("", body)
}

/// A document with a `prolog` before the root element and `body` in its flow.
fn document_with(prolog: &str, body: &str) -> String {
    format!(
        r#"{prolog}<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"><fo:layout-master-set><fo:simple-page-master master-name="p"><fo:region-body/></fo:simple-page-master></fo:layout-master-set><fo:page-sequence master-reference="p"><fo:flow flow-name="xsl-region-body">{body}</fo:flow></fo:page-sequence></fo:root>"#
    )
}

fn parse(document: &str) -> FoTree {
    FoTreeBuilder::new()
        .parse(document.as_bytes())
        .expect("test: valid document")
}

fn parse_error(document: impl AsRef<[u8]>) -> FopError {
    FoTreeBuilder::new()
        .parse(document.as_ref())
        .expect_err("test: invalid document")
}

fn texts(tree: &FoTree) -> Vec<String> {
    tree.iter()
        .filter_map(|(_, node)| match &node.data {
            FoNodeData::Text(text) => Some(text.clone()),
            _ => None,
        })
        .collect()
}

fn codes(tree: &FoTree) -> Vec<DiagnosticCode> {
    tree.diagnostics.iter().map(|d| d.code).collect()
}

fn foreign_xml(tree: &FoTree) -> String {
    tree.iter()
        .find_map(|(_, node)| match &node.data {
            FoNodeData::InstreamForeignObject { foreign_xml, .. } => Some(foreign_xml.clone()),
            _ => None,
        })
        .expect("test: foreign object")
}

// ── text ────────────────────────────────────────────────────────────────────

#[test]
fn references_are_part_of_the_text() {
    let tree = parse(&document(
        "<fo:block>Tom &amp; Jerry &#8212; 5 &lt; 6 &gt; caf&#xE9; &quot;q&quot; &apos;a&apos;</fo:block>",
    ));
    assert_eq!(
        texts(&tree),
        ["Tom & Jerry \u{2014} 5 < 6 > café \"q\" 'a'"]
    );
}

#[test]
fn text_is_one_node_across_comments_instructions_and_cdata() {
    let tree = parse(&document(
        "<fo:block>foo <!-- c -->bar<?pi x?> <![CDATA[<cd> & ]]>baz</fo:block>",
    ));
    assert_eq!(texts(&tree), ["foo bar <cd> & baz"]);
}

#[test]
fn white_space_around_inlines_is_kept() {
    let tree = parse(&document(
        "<fo:block>one <fo:inline>two</fo:inline> <fo:inline>three</fo:inline> four</fo:block>",
    ));
    assert_eq!(texts(&tree), ["one ", "two", " ", "three", " four"]);
}

#[test]
fn white_space_is_dropped_only_without_pcdata() {
    let tree = parse(&document(
        "\n <fo:table>\n <fo:table-body>\n <fo:table-row>\n <fo:table-cell>\n <fo:block> x </fo:block>\n </fo:table-cell>\n </fo:table-row>\n </fo:table-body>\n </fo:table>\n",
    ));
    assert_eq!(texts(&tree), [" x "]);
    assert!(tree.diagnostics.is_empty());
}

#[test]
fn no_break_space_is_content() {
    let tree = parse(&document("<fo:block>&#160;</fo:block>"));
    assert_eq!(texts(&tree), ["\u{A0}"]);
}

#[test]
fn text_without_pcdata_is_reported() {
    let tree = parse(&document("lost &#160;<fo:block>kept</fo:block>"));
    assert_eq!(texts(&tree), ["kept"]);
    assert_eq!(codes(&tree), [DiagnosticCode::MisplacedContent]);
    let warning = tree.diagnostics.iter().next().expect("test: warning");
    assert!(warning.message.contains("fo:flow"), "{warning}");
    assert!(warning.message.contains("\"lost"), "{warning}");
}

#[test]
fn wrapper_takes_text_where_its_parent_does() {
    // XSL-FO 1.1 section 6.13.3
    let tree = parse(&document(
        "<fo:wrapper color=\"red\"> <fo:block>a<fo:wrapper>b</fo:wrapper></fo:block> </fo:wrapper>",
    ));
    assert_eq!(texts(&tree), ["a", "b"]);
    assert!(tree.diagnostics.is_empty());
}

#[test]
fn multi_case_takes_text_where_its_switch_does() {
    // XSL-FO 1.1 section 6.9.4
    let case = "<fo:multi-switch> <fo:multi-case> t </fo:multi-case> </fo:multi-switch>";
    let in_block = parse(&document(&format!("<fo:block>{case}</fo:block>")));
    assert_eq!(texts(&in_block), [" t "]);
    let in_flow = parse(&document(case));
    assert!(texts(&in_flow).is_empty());
    assert_eq!(codes(&in_flow), [DiagnosticCode::MisplacedContent]);
}

#[test]
fn bookmark_titles_are_normalized() {
    let document = r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"><fo:bookmark-tree><fo:bookmark internal-destination="a"><fo:bookmark-title>
        R&amp;D
        2024
    </fo:bookmark-title></fo:bookmark></fo:bookmark-tree></fo:root>"#;
    assert_eq!(texts(&parse(document)), ["R&D 2024"]);
}

// ── entities ────────────────────────────────────────────────────────────────

#[test]
fn internal_entities_are_expanded() {
    let tree = parse(&document_with(
        r#"<!DOCTYPE fo:root [<!ENTITY nbsp "&#160;"><!ENTITY co "A&#38;#38;C &x;"><!ENTITY x "X">]>"#,
        r#"<fo:block id="i-&x;">a&nbsp;b &co;</fo:block>"#,
    ));
    assert_eq!(texts(&tree), ["a\u{A0}b A&C X"]);
    assert!(tree.id_registry().has_id("i-X"));
}

#[test]
fn entities_may_contain_elements() {
    let tree = parse(&document_with(
        r#"<!DOCTYPE fo:root [<!ENTITY note "see <fo:inline color='red'>R&#38;#38;D</fo:inline>!">]>"#,
        "<fo:block>a &note; b</fo:block>",
    ));
    assert_eq!(texts(&tree), ["a see ", "R&D", "! b"]);
}

#[test]
fn attribute_defaults_apply() {
    let tree = parse(&document_with(
        r#"<!DOCTYPE fo:root [<!ATTLIST fo:block id CDATA "from-dtd">]>"#,
        "<fo:block>x</fo:block>",
    ));
    assert!(tree.id_registry().has_id("from-dtd"));
}

#[test]
fn undeclared_entities_are_located_errors() {
    let error = parse_error(document("<fo:block>\na&nbsp;b</fo:block>"));
    match error {
        FopError::EntityError { message, location } => {
            assert!(message.contains("&#160;"), "{message}");
            assert_eq!((location.line, location.column), (2, 2));
        }
        error => panic!("unexpected {error}"),
    }
}

#[test]
fn external_entities_are_not_read() {
    let tree = parse(&document_with(
        r#"<!DOCTYPE fo:root [<!ENTITY secret SYSTEM "file:///etc/passwd">]>"#,
        "<fo:block>a&secret;b</fo:block>",
    ));
    assert_eq!(texts(&tree), ["ab"]);
    assert_eq!(codes(&tree), [DiagnosticCode::ExternalEntity]);
}

#[test]
fn entity_expansion_is_bounded() {
    // The "billion laughs"
    let mut dtd = String::from("<!DOCTYPE fo:root [<!ENTITY l0 \"lolololol\">");
    for level in 1..10 {
        let reference = format!("&l{};", level - 1);
        dtd.push_str(&format!("<!ENTITY l{level} \"{}\">", reference.repeat(10)));
    }
    dtd.push_str("]>");
    let error = parse_error(document_with(&dtd, "<fo:block>&l9;</fo:block>"));
    assert!(error.to_string().contains("limit"), "{error}");
}

#[test]
fn a_long_document_may_use_entities_often() {
    // More references than the fixed part of the limit, but each one is written
    // out in the document.
    let limits = ParseLimits {
        max_entity_expansions: 10,
        max_expanded_entity_bytes: 20,
        ..ParseLimits::default()
    };
    let dtd = r#"<!DOCTYPE fo:root [<!ENTITY nbsp "&#160;">]>"#;
    let body = "<fo:block>a&nbsp;b</fo:block>".repeat(2000);
    let tree = FoTreeBuilder::new()
        .with_limits(limits)
        .parse(document_with(dtd, &body).as_bytes())
        .expect("test: nothing multiplies");
    assert_eq!(texts(&tree), vec!["a\u{A0}b"; 2000]);
}

#[test]
fn attribute_defaults_are_bounded() {
    // Written once in the DTD, but repeated by every element
    let dtd = format!(
        r#"<!DOCTYPE fo:root [<!ATTLIST fo:index-key-reference x CDATA "{}">]>"#,
        "y".repeat(100_000)
    );
    let body = "<fo:index-key-reference/>".repeat(1000);
    match parse_error(document_with(&dtd, &body)) {
        FopError::LimitExceeded {
            limit, location, ..
        } => {
            assert!(limit.contains("attribute defaults"), "{limit}");
            assert_eq!(location.line, 1);
        }
        error => panic!("unexpected {error}"),
    }
    // Defaults of the usual size are never too many.
    let dtd =
        r#"<!DOCTYPE fo:root [<!ATTLIST fo:block color CDATA "red" hyphenate CDATA "false">]>"#;
    let limits = ParseLimits {
        max_expanded_entity_bytes: 0,
        ..ParseLimits::default()
    };
    let tree = FoTreeBuilder::new()
        .with_limits(limits)
        .parse(document_with(dtd, &"<fo:block/>".repeat(2000)).as_bytes())
        .expect("test: small defaults");
    let is_red = |(_, node): &(NodeId, &FoNode)| node.style.text.color == Color::RED;
    assert_eq!(tree.iter().filter(is_red).count(), 2000);
}

#[test]
fn recursive_entities_are_errors() {
    let error = parse_error(document_with(
        r#"<!DOCTYPE fo:root [<!ENTITY a "&b;"><!ENTITY b "&a;">]>"#,
        "<fo:block>&a;</fo:block>",
    ));
    assert!(error.to_string().contains("line 1"), "{error}");
}

// ── foreign content ─────────────────────────────────────────────────────────

#[test]
fn foreign_objects_are_complete_xml() {
    let tree = parse(&document(
        r#"<fo:block><fo:instream-foreign-object><svg xmlns="http://www.w3.org/2000/svg" a="1 &lt; 2"><text>R&amp;D &#233; <![CDATA[<x>]]></text><g/></svg></fo:instream-foreign-object></fo:block>"#,
    ));
    assert_eq!(
        foreign_xml(&tree),
        r#"<svg xmlns="http://www.w3.org/2000/svg" a="1 &lt; 2"><text>R&amp;D é <![CDATA[<x>]]></text><g></g></svg>"#
    );
    assert!(texts(&tree).is_empty());
}

#[test]
fn foreign_objects_keep_namespaces_from_outside() {
    let document = document(
        r#"<fo:block><fo:instream-foreign-object><s:svg><s:g x:href="q"/></s:svg></fo:instream-foreign-object></fo:block>"#,
    )
    .replacen(
        "<fo:root ",
        r#"<fo:root xmlns:s="http://www.w3.org/2000/svg" xmlns:x="u?a&amp;b" xmlns:unused="n" "#,
        1,
    );
    let xml = foreign_xml(&parse(&document));
    // It has to be well-formed on its own.
    let mut parser = XmlParser::new(xml.as_bytes());
    let mut names = Vec::new();
    loop {
        match parser.read_event().expect("test: well-formed") {
            Event::Start(start) => {
                parser.push_namespace_scope(&start);
                names.push(parser.extract_name(&start).expect("test: name"));
                assert_eq!(parser.resolve_prefix("x"), Some("u?a&b"));
            }
            Event::Eof => break,
            _ => {}
        }
    }
    let svg = |name: &str| (name.to_string(), Namespace::Svg);
    assert_eq!(names, [svg("svg"), svg("g")]);
    assert!(!xml.contains("unused"), "{xml}");
}

#[test]
fn xmp_packets_keep_references_and_the_end_tag() {
    let document = r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"><fo:declarations><x:xmpmeta xmlns:x="adobe:ns:meta/"><t>R&amp;D &#169;</t></x:xmpmeta></fo:declarations></fo:root>"#;
    assert_eq!(
        parse(document).xmp_packets,
        [r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><t>R&amp;D ©</t></x:xmpmeta>"#]
    );
}

#[test]
fn unknown_foreign_elements_do_not_leak_into_the_text() {
    let tree = parse(
        &document("<fo:block>a<e:x>leak<fo:inline>leak</fo:inline></e:x>b<e:x/><e:y/></fo:block>")
            .replacen("<fo:root ", "<fo:root xmlns:e=\"urn:e\" ", 1),
    );
    assert_eq!(texts(&tree), ["a", "b"]);
    // Once for each element name
    assert_eq!(
        codes(&tree),
        [DiagnosticCode::UnsupportedExtensionElement; 2]
    );
}

// ── encodings ───────────────────────────────────────────────────────────────

#[test]
fn declared_encodings_are_decoded() {
    let encoded = |encoding: &str, text: &[u8]| {
        let prolog = format!("<?xml version=\"1.0\" encoding=\"{encoding}\"?>");
        let document = document_with(&prolog, "<fo:block>@</fo:block>");
        let (before, after) = document.split_once('@').expect("test: marker");
        [before.as_bytes(), text, after.as_bytes()].concat()
    };
    for (encoding, bytes, text) in [
        ("ISO-8859-1", &b"caf\xE9"[..], "café"),
        ("windows-1252", b"\x80 5 \x96", "€ 5 –"),
        ("Shift_JIS", b"\x93\xFA\x96\x7B", "日本"),
        ("UTF-8", "日本".as_bytes(), "日本"),
    ] {
        let tree = FoTreeBuilder::new()
            .parse(&encoded(encoding, bytes)[..])
            .expect("test: decodes");
        assert_eq!(texts(&tree), [text], "{encoding}");
        assert!(tree.diagnostics.is_empty(), "{encoding}");
    }
}

#[test]
fn utf16_is_decoded() {
    let document = document_with(
        "<?xml version=\"1.0\" encoding=\"UTF-16\"?>",
        "<fo:block>日本 é</fo:block>",
    );
    let little: Vec<u8> = "\u{FEFF}"
        .encode_utf16()
        .chain(document.encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect();
    let big: Vec<u8> = "\u{FEFF}"
        .encode_utf16()
        .chain(document.encode_utf16())
        .flat_map(u16::to_be_bytes)
        .collect();
    for bytes in [little, big] {
        let tree = FoTreeBuilder::new()
            .parse(&bytes[..])
            .expect("test: decodes");
        assert_eq!(texts(&tree), ["日本 é"]);
    }
}

#[test]
fn strings_are_not_decoded_again() {
    let document = document_with(
        "<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?>",
        "<fo:block>é</fo:block>",
    );
    let tree = FoTreeBuilder::new()
        .parse_str(&document)
        .expect("test: valid document");
    assert_eq!(texts(&tree), ["é"]);
}

#[test]
fn unknown_encodings_and_wrong_bytes_are_errors() {
    let error = parse_error(document_with(
        "<?xml version=\"1.0\" encoding=\"x-bogus\"?>",
        "",
    ));
    assert!(error.to_string().contains("x-bogus"), "{error}");
    let mut document = document("<fo:block>\n@</fo:block>").into_bytes();
    let position = document.iter().position(|b| *b == b'@');
    document[position.expect("test: marker")] = 0xE9;
    let error = parse_error(&document);
    assert!(error.to_string().contains("line 2, column 1"), "{error}");
}

// ── not XSL-FO, or not XML ──────────────────────────────────────────────────

#[test]
fn malformed_documents_are_located_errors() {
    let valid = document("<fo:block>x</fo:block>");
    let truncated = &valid[..valid.len() - 30];
    for (document, location) in [
        (String::new(), "line 1, column 1"),
        ("just text".to_string(), "line 1"),
        (truncated.to_string(), "line 1"),
        (format!("{valid}\n{valid}"), "line 2"),
        (format!("{valid}\ntrailing"), "line 2, column"),
        (document("\n<fo:block>a</fo:blok>"), "line 2, column 12"),
        (document("\n<fo:block>a & b</fo:block>"), "line 2, column 1"),
        (document("\n<e:x/>"), "line 2, column 1"),
        (document("\n<fo:block a='1' a='2'/>"), "line 2, column"),
        (document("\n<fo:block>&#0;</fo:block>"), "line 2, column 1"),
    ] {
        let error = parse_error(&document);
        assert!(error.to_string().contains(location), "{document}: {error}");
    }
}

#[test]
fn other_root_elements_are_not_xsl_fo() {
    for (document, found) in [
        ("<html><body/></html>", "html in no namespace"),
        ("<root/>", "root in no namespace"),
        (
            "<html xmlns='http://www.w3.org/1999/xhtml'/>",
            "{http://www.w3.org/1999/xhtml}html",
        ),
        (
            "<fo:block xmlns:fo='http://www.w3.org/1999/XSL/Format'/>",
            "{http://www.w3.org/1999/XSL/Format}block",
        ),
    ] {
        match parse_error(document) {
            FopError::NotAnFoDocument {
                found: name,
                location,
            } => {
                assert_eq!(name, found);
                assert_eq!((location.line, location.column), (1, 1));
            }
            error => panic!("{document}: {error}"),
        }
    }
}

#[test]
fn nesting_depth_is_bounded() {
    let limits = ParseLimits {
        max_element_depth: 6,
        ..ParseLimits::default()
    };
    let parse = |levels: usize| {
        let body = format!(
            "{}x{}",
            "<fo:block>".repeat(levels),
            "</fo:block>".repeat(levels)
        );
        // fo:root, fo:page-sequence and fo:flow come on top.
        FoTreeBuilder::new()
            .with_limits(limits)
            .parse(document(&body).as_bytes())
    };
    assert_eq!(texts(&parse(3).expect("test: at the limit")), ["x"]);
    match parse(4).err() {
        Some(FopError::LimitExceeded {
            maximum, location, ..
        }) => {
            assert_eq!(maximum, 6);
            assert_eq!(location.line, 1);
        }
        error => panic!("unexpected {error:?}"),
    }
}

#[test]
fn foreign_content_counts_towards_the_depth() {
    let levels = ParseLimits::default().max_element_depth;
    let body = format!("{}{}", "<x>".repeat(levels), "</x>".repeat(levels));
    let error = parse_error(document(&body));
    assert!(matches!(error, FopError::LimitExceeded { .. }), "{error}");
}

// ── xml:base ────────────────────────────────────────────────────────────────

/// The bases in scope at the element with an id
fn bases<'t>(tree: &'t FoTree, id: &str) -> (Option<&'t str>, Vec<&'t str>) {
    let node = tree.id_registry().lookup_id(id).expect("test: id");
    (tree.base_uri(node), tree.base_uris(node))
}

#[test]
fn base_uris_of_nested_elements() {
    let document = document(
        r#"<fo:block id="a" xml:base="img/"><fo:block id="b"><fo:inline id="c" xml:base="../x&amp;y/">text</fo:inline></fo:block><fo:block id="d" xml:base=""/></fo:block><fo:block id="e"/>"#,
    )
    .replace("<fo:root ", r#"<fo:root xml:base="http://example.org/" "#);
    let tree = parse(&document);
    assert!(tree.diagnostics.is_empty());
    let root = "http://example.org/";
    assert_eq!(bases(&tree, "a"), (Some("img/"), vec![root, "img/"]));
    assert_eq!(bases(&tree, "b"), (Some("img/"), vec![root, "img/"]));
    let inner = vec![root, "img/", "../x&y/"];
    assert_eq!(bases(&tree, "c"), (Some("../x&y/"), inner.clone()));
    assert_eq!(bases(&tree, "d"), (Some(""), vec![root, "img/", ""]));
    assert_eq!(bases(&tree, "e"), (Some(root), vec![root]));

    // The base of text is that of the element around it.
    let is_text = |node: &FoNode| node.data == FoNodeData::Text("text".to_string());
    let text = tree.iter().find(|(_, node)| is_text(node));
    let (text, _) = text.expect("test: text");
    assert_eq!(tree.base_uris(text), inner);
}

#[test]
fn documents_without_a_base() {
    let tree = parse(&document(
        r#"<fo:block id="a"/><fo:block xml:base="x/"/><fo:block id="b" base="y/"/>"#,
    ));
    for id in ["a", "b"] {
        assert_eq!(bases(&tree, id), (None, vec![]));
    }
    assert_eq!(tree.base_uri(NodeId::from_index(usize::MAX)), None);
}

/// The base depends on where an element is written, not on where its content is
/// shown.
#[test]
fn the_content_of_a_marker_keeps_its_base() {
    let tree = parse(&document(
        r#"<fo:block xml:base="chapter/"><fo:marker marker-class-name="m"><fo:block id="a"/></fo:marker></fo:block>"#,
    ));
    assert_eq!(bases(&tree, "a"), (Some("chapter/"), vec!["chapter/"]));
}

/// A document type declaration can supply the attribute.
#[test]
fn a_base_from_the_document_type() {
    let tree = parse(&document_with(
        r#"<!DOCTYPE fo:root [<!ATTLIST fo:block xml:base CDATA "dtd/">]>"#,
        r#"<fo:block id="a"/><fo:block id="b" xml:base="own/"/>"#,
    ));
    assert_eq!(bases(&tree, "a"), (Some("dtd/"), vec!["dtd/"]));
    assert_eq!(bases(&tree, "b"), (Some("own/"), vec!["own/"]));
}
