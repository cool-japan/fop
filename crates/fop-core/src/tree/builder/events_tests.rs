//! Trees from events are those from text.

use super::*;
use crate::tree::FoNodeData;

const FO: &str = "http://www.w3.org/1999/XSL/Format";

/// Give the events of a document to [`FoEvents`], as a program would.
fn through_events(document: &str) -> Result<FoTree> {
    let mut events = FoTreeBuilder::new().events();
    let mut parser = XmlParser::from_utf8(document.as_bytes(), ParseLimits::default());
    loop {
        let event = parser.read_event()?;
        let location = parser.location();
        match &event {
            XmlEvent::Start(start) => {
                parser.push_namespace_scope(start);
                let tag = ParsedTag {
                    start,
                    parser: &parser,
                };
                let declarations: Vec<_> = tag
                    .all_attributes()?
                    .into_iter()
                    .filter_map(|(name, uri)| {
                        let prefix = name.strip_prefix("xmlns")?;
                        Some((prefix.trim_start_matches(':').to_string(), uri))
                    })
                    .collect();
                events.start_element(&ElementStart {
                    name: &tag.qualified_name()?,
                    namespace: &tag.namespace_name().unwrap_or_default(),
                    declarations: &declarations,
                    attributes: &tag.attributes()?,
                    location,
                })?;
            }
            XmlEvent::End(_) => {
                parser.pop_namespace_scope();
                events.end_element()?;
            }
            XmlEvent::Text(text) => events.characters(&parser.extract_text(text)?, location)?,
            XmlEvent::GeneralRef(name) => {
                events.characters(&parser.resolve_reference(name)?, location)?;
            }
            XmlEvent::Comment(text) => events.comment(&parser.extract_cdata(text)?)?,
            XmlEvent::PI(pi) => {
                let data = String::from_utf8_lossy(pi.content()).trim().to_string();
                events.processing_instruction(&String::from_utf8_lossy(pi.target()), &data)?;
            }
            XmlEvent::Eof => return events.finish(),
            _ => {}
        }
    }
}

const DOCUMENT: &str = r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format" font-size="10pt"
    xml:lang="de" xmlns:rdf="urn:rdf" xmlns:dc="urn:dc" xmlns:svg="urn:svg" xmlns:unused="urn:un">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A"><fo:region-body/></fo:simple-page-master>
  </fo:layout-master-set>
  <fo:declarations>
    <x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF><!-- why --><dc:title>A &amp; B</dc:title>
      <?keep this one?></rdf:RDF></x:xmpmeta>
  </fo:declarations>
  <fo:page-sequence master-reference="A">
    <fo:flow flow-name="xsl-region-body">
      <fo:block id="a" color="red" xml:base="pictures/">one <!-- two -->&#x20AC;<?three?> four</fo:block>
      <fo:block id="a" colour="red">x<unknown><fo:block>lost</fo:block></unknown>y</fo:block>
      <fo:block><fo:instream-foreign-object><svg:svg width="1"><svg:g svg:a="&lt;"/></svg:svg>
      </fo:instream-foreign-object></fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"#;

#[test]
fn events_and_text_give_the_same_tree() {
    let parsed = FoTreeBuilder::new().parse_str(DOCUMENT).expect("test: FO");
    let built = through_events(DOCUMENT).expect("test: events");

    let nodes = |tree: &FoTree| {
        tree.iter()
            .map(|(id, node)| {
                let bases = tree.base_uris(id);
                format!("{node:?} {bases:?}")
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(nodes(&built), nodes(&parsed));
    assert_eq!(built.diagnostics, parsed.diagnostics);
    // A duplicate id, an unknown property and an unknown element
    assert_eq!(built.diagnostics.len(), 3);
    assert_eq!(built.document_lang.as_deref(), Some("de"));
    assert_eq!(
        built.xmp_packets,
        [concat!(
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/" xmlns:dc="urn:dc" xmlns:rdf="urn:rdf">"#,
            "<rdf:RDF><!-- why --><dc:title>A &amp; B</dc:title>\n      ",
            "<?keep this one?></rdf:RDF></x:xmpmeta>"
        )]
    );
    let foreign = built.iter().find_map(|(_, node)| match &node.data {
        FoNodeData::InstreamForeignObject { foreign_xml, .. } => Some(foreign_xml.as_str()),
        _ => None,
    });
    assert_eq!(
        foreign,
        Some(r#"<svg:svg width="1" xmlns:svg="urn:svg"><svg:g svg:a="&lt;"></svg:g></svg:svg>"#)
    );
}

fn start<'a>(name: &'a str, namespace: &'a str) -> ElementStart<'a> {
    ElementStart {
        name,
        namespace,
        declarations: &[],
        attributes: &[],
        location: Location::new(3, 7),
    }
}

#[test]
fn a_result_that_is_not_a_document_is_an_error() {
    let message = |result: Result<()>| result.expect_err("must fail").to_string();
    let nothing = FoTreeBuilder::new().events().finish();
    assert!(message(nothing.map(|_| ())).contains("the root element is missing"));

    let mut events = FoTreeBuilder::new().events();
    let error = message(events.start_element(&start("html", "urn:html")));
    assert!(
        error.starts_with("Not an XSL-FO document at line 3, column 7")
            && error.contains("{urn:html}html"),
        "{error}"
    );

    let mut events = FoTreeBuilder::new().events();
    events
        .characters(" \n", Location::unknown())
        .expect("white space is allowed");
    let error = message(events.characters("Hello", Location::new(1, 2)));
    assert!(error.contains("text outside of the root element: \"Hello\""));
    events.start_element(&start("root", FO)).expect("root");
    events.end_element().expect("test: end");
    let error = message(events.start_element(&start("fo:root", FO)));
    assert!(error.contains("a second root element, fo:root"), "{error}");
    assert!(message(events.end_element()).contains("no element is open"));

    let mut events = FoTreeBuilder::new().events();
    events.start_element(&start("root", FO)).expect("root");
    assert!(message(events.finish().map(|_| ())).contains("1 elements are still open"));
}

#[test]
fn the_depth_is_limited() {
    let limits = ParseLimits {
        max_element_depth: 2,
        ..ParseLimits::default()
    };
    let mut events = FoTreeBuilder::new().with_limits(limits).events();
    events.start_element(&start("root", FO)).expect("first");
    // What is ignored counts too, as it does for text.
    events.start_element(&start("x", "urn:x")).expect("second");
    let error = events.start_element(&start("x", "urn:x"));
    assert!(matches!(
        error,
        Err(FopError::LimitExceeded { maximum: 2, .. })
    ));
}
