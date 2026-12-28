//! Transformations with stylesheets of our own

use fop_context::{
    CancelToken, CollectSink, Context, Event, EventPolicy, Limits, Severity, StopReason,
};
use fop_core::{FoNodeData, FoTree};
use fop_resources::{AccessPolicy, MemoryResolver, PolicyResolver, ResourceResolver, Uri};
use fop_types::Location;
use fop_xslt::{Catalogs, FoResult, Source, Transformation, XsltError};
use std::sync::Arc;
use std::time::{Duration, Instant};

const BASE: &str = "file:///job/styles/main.xsl";

/// A stylesheet in the file `main.xsl` with the two usual prefixes; the content begins
/// on line 2.
fn stylesheet(content: &str) -> String {
    format!(
        "<xsl:stylesheet version=\"3.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" \
         xmlns:fo=\"http://www.w3.org/1999/XSL/Format\">\n{content}\n</xsl:stylesheet>"
    )
}

/// A stylesheet with one template, which makes `content` in a block
fn block(content: &str) -> String {
    stylesheet(&format!(
        "<xsl:template match=\"/\">\n<fo:root><fo:page-sequence master-reference=\"p\"><fo:flow flow-name=\"f\"><fo:block>{content}\
         </fo:block></fo:flow></fo:page-sequence></fo:root></xsl:template>"
    ))
}

fn uri(text: &str) -> Uri {
    Uri::parse(text).expect("test: URI")
}

fn files(files: &[(&str, &str)]) -> Arc<dyn ResourceResolver> {
    let mut resolver = MemoryResolver::new();
    for (name, content) in files {
        resolver.insert(&uri(name), content.as_bytes());
    }
    Arc::new(resolver)
}

struct Run {
    result: Result<FoResult, XsltError>,
    events: Vec<Event>,
}

impl Run {
    fn with(resolver: Arc<dyn ResourceResolver>, stylesheet: &str, document: &str) -> Self {
        let events = Arc::new(CollectSink::default());
        let ctx = Context::builder().sink(events.clone()).build();
        let base = uri(BASE);
        let document_uri = uri("file:///job/data.xml");
        let result =
            Transformation::new(Source::new("main.xsl", stylesheet.as_bytes()).with_uri(&base))
                .with_resolver(resolver)
                .run(
                    &ctx.expect("test: context"),
                    Source::new("data.xml", document.as_bytes()).with_uri(&document_uri),
                );
        Self {
            result,
            events: events.take(),
        }
    }

    fn new(stylesheet: &str, document: &str) -> Self {
        Self::with(files(&[]), stylesheet, document)
    }

    fn result(&self) -> &FoResult {
        self.result.as_ref().expect("test: a result")
    }

    fn tree(&self) -> FoTree {
        self.result().fo_tree(Default::default()).expect("test: FO")
    }

    fn text(&self) -> String {
        text(&self.tree())
    }

    fn error(&self) -> String {
        match &self.result {
            Ok(result) => match result.fo_tree(Default::default()) {
                Ok(_) => panic!("test: this has a result"),
                Err(error) => error.to_string(),
            },
            Err(error) => error.to_string(),
        }
    }
}

fn text(tree: &FoTree) -> String {
    tree.iter()
        .filter_map(|(_, node)| match &node.data {
            FoNodeData::Text(text) => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn the_tree_is_that_of_the_written_document() {
    let content = r#"<xsl:output indent="yes" method="html" encoding="US-ASCII"/>
<xsl:template match="/a">
  <fo:root xml:lang="{@lang}" xmlns:unused="urn:unused">
    <fo:layout-master-set>
      <fo:simple-page-master master-name="p"><fo:region-body/></fo:simple-page-master>
    </fo:layout-master-set>
    <fo:declarations>
      <x:xmpmeta xmlns:x="adobe:ns:meta/"><t:title xmlns:t="urn:t"><xsl:value-of select="t[1]"/></t:title>
        <xsl:comment>why</xsl:comment><xsl:processing-instruction name="p">i</xsl:processing-instruction>
      </x:xmpmeta>
    </fo:declarations>
    <fo:page-sequence master-reference="p">
      <fo:flow flow-name="xsl-region-body">
        <xsl:for-each select="t"><fo:block id="b{position()}" color="red"><xsl:value-of select="."/><xsl:comment/> &#x20AC;
          <fo:instream-foreign-object><svg xmlns="http://www.w3.org/2000/svg"><g x="&lt;"/><xsl:element name="none" namespace=""/></svg></fo:instream-foreign-object>
          <xsl:element name="block" namespace="http://www.w3.org/1999/XSL/Format">default</xsl:element>
        </fo:block></xsl:for-each>
      </fo:flow>
    </fo:page-sequence>
  </fo:root>
</xsl:template>"#;
    let run = Run::new(
        &stylesheet(content),
        "<a lang='de'><t>B &amp; C</t><t>&lt;D></t></a>",
    );
    let tree = run.tree();
    let xml = run.result().to_xml();
    assert!(xml.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>"));
    assert!(xml.contains('\u{20ac}'), "UTF-8, not US-ASCII: {xml}");
    let parsed = fop_core::FoTreeBuilder::new()
        .parse_str(&xml)
        .expect("test: FO");
    let nodes = |tree: &FoTree| -> Vec<String> {
        tree.iter()
            .map(|(_, node)| format!("{:?} {:?} {:?}", node.data, node.id, node.style))
            .collect()
    };
    assert_eq!(nodes(&tree), nodes(&parsed));
    assert_eq!(tree.document_lang.as_deref(), Some("de"));
    assert_eq!(tree.xmp_packets.len(), 1);
    // An empty element is written in another way, which means the same.
    let packet = |tree: &FoTree| tree.xmp_packets[0].clone();
    assert_eq!(packet(&tree), packet(&parsed));
    assert!(packet(&tree).contains(">B &amp; C</t:title>"));
    assert!(packet(&tree).contains("<!--why--><?p i?>"));
    let (_, last) = tree
        .iter()
        .filter(|(_, node)| matches!(node.data, FoNodeData::InstreamForeignObject { .. }))
        .next_back()
        .expect("test: a picture");
    let FoNodeData::InstreamForeignObject { foreign_xml, .. } = &last.data else {
        panic!("test: a picture");
    };
    assert_eq!(
        foreign_xml,
        "<svg xmlns=\"http://www.w3.org/2000/svg\"><g x=\"&lt;\"></g><none xmlns=\"\"></none></svg>"
    );
}

#[test]
fn locations_are_those_of_the_stylesheets() {
    let part = "<xsl:stylesheet version=\"1.0\" \
                xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\">\n\
                <xsl:template match=\"b\">\n\
                <f:block xmlns:f=\"http://www.w3.org/1999/XSL/Format\" colour=\"red\">x</f:block>\n\
                </xsl:template></xsl:stylesheet>";
    let content = "<xsl:include href=\"parts/b.xsl\"/><xsl:template match=\"/\">\n\
                   <fo:root><fo:page-sequence master-reference=\"p\"><fo:flow flow-name=\"f\"><xsl:apply-templates/></fo:flow>\
                   </fo:page-sequence></fo:root></xsl:template>";
    let run = Run::with(
        files(&[("file:///job/styles/parts/b.xsl", part)]),
        &stylesheet(content),
        "<b/>",
    );
    let tree = run.tree();
    let warnings: Vec<_> = tree.diagnostics.iter().collect();
    // The property, and the root element without page masters
    assert_eq!(warnings.len(), 2, "{warnings:?}");
    assert_eq!(warnings[0].location, Location::new(3, 1));
    let result = run.result();
    assert_eq!(
        result.file_at(warnings[0].location).as_deref(),
        // The root element of the main stylesheet is on line 3 too.
        Some("main.xsl or parts/b.xsl")
    );
    assert_eq!(
        result.file_at(Location::new(3, 10)).as_deref(),
        Some("main.xsl")
    );
    assert_eq!(result.file_at(Location::new(99, 1)), None);
}

#[test]
fn parameters_are_strings() {
    let content =
        "<xsl:param name=\"sum\" select=\"'none'\"/><xsl:param name=\"other\" select=\"'own'\"/>\
                   <xsl:param name=\"p:x\" xmlns:p=\"urn:p\"/>\
                   <xsl:template match=\"/\"><fo:root><fo:page-sequence master-reference=\"p\"><fo:flow flow-name=\"f\"><fo:block>\
                   <xsl:value-of select=\"$sum, $other, $p:x\" separator=\";\" xmlns:p=\"urn:p\"/>\
                   </fo:block></fo:flow></fo:page-sequence></fo:root></xsl:template>";
    let stylesheet = stylesheet(content);
    let result = Transformation::new(Source::new("s", stylesheet.as_bytes()))
        .with_parameter("sum", "1 + 'a' < 2")
        .with_parameter("{urn:p}x", "in a namespace")
        .with_parameter("unknown", "?")
        .run(&Context::default(), Source::new("d", b"<a/>"))
        .expect("test: a result");
    let tree = result.fo_tree(Default::default()).expect("test: FO");
    assert_eq!(text(&tree), "1 + 'a' < 2;own;in a namespace");
}

#[test]
fn messages_are_events_and_can_end_the_job() {
    let content = "<xsl:template match=\"/\">\n<xsl:message>first</xsl:message>\
                   <xsl:message>first</xsl:message><xsl:message/>\n\
                   <xsl:try><xsl:message terminate=\"yes\">caught</xsl:message>\
                   <xsl:catch><fo:root/></xsl:catch></xsl:try></xsl:template>";
    let run = Run::new(&stylesheet(content), "<a/>");
    assert_eq!(run.tree().len(), 1);
    let messages: Vec<_> = run
        .events
        .iter()
        .map(|event| {
            assert_eq!(event.id.as_str(), "xslt.message");
            assert_eq!(event.severity, Severity::Info);
            assert_eq!(event.param("stylesheet"), Some("main.xsl"));
            let location = event.location.expect("test: a location");
            (event.message.as_str(), location.line, location.column)
        })
        .collect();
    // `<xsl:message>first</xsl:message>` has 32 characters, `<xsl:try>` has 9.
    assert_eq!(
        messages,
        [
            ("first", 3, 1),
            ("first", 3, 33),
            ("(a message without text)", 3, 65),
            ("caught", 4, 10)
        ]
    );

    let content = "<xsl:template match=\"/\">\n <xsl:message terminate=\"yes\">No \
                   <xsl:value-of select=\"name(*)\"/>!</xsl:message></xsl:template>";
    let run = Run::new(&stylesheet(content), "<a/>");
    assert_eq!(
        run.error(),
        "main.xsl:3:2: the stylesheet stops with the message: No a!"
    );
    assert!(matches!(run.result, Err(XsltError::Terminated { .. })));
    assert_eq!(run.events, [], "the message is a part of the error");

    // The policy of the job can take a message seriously.
    let stylesheet = block("<xsl:message>careful</xsl:message>");
    let ctx = Context::builder()
        .policy(EventPolicy::default().severity("xslt.message", Severity::Fatal))
        .build()
        .expect("test: context");
    let result = Transformation::new(Source::new("s", stylesheet.as_bytes()))
        .run(&ctx, Source::new("d", b"<a/>"));
    assert!(matches!(
        result,
        Err(XsltError::Stopped(StopReason::AbortedByEvent(id))) if id.as_str() == "xslt.message"
    ));
}

#[test]
fn errors_name_the_file_and_the_place() {
    let error = |stylesheet: &str, document| Run::new(stylesheet, document).error();
    let starts = |error: String, start: &str| {
        assert!(error.starts_with(start), "{error}\nis not\n{start}");
    };
    starts(
        error(
            &stylesheet("<xsl:template match=\"/\">\n<xsl:nonesuch/></xsl:template>"),
            "<a/>",
        ),
        "main.xsl:3:1: XTSE0010: ",
    );
    starts(
        error(&block("<xsl:value-of select=\"1 idiv 0\"/>"), "<a/>"),
        "main.xsl:3:82: ",
    );
    starts(error("<a>\n</b>", "<a/>"), "main.xsl:2:");
    starts(error(&block(""), "<a>\n &x;</a>"), "data.xml:2:2: ");
    starts(error(&block(""), ""), "data.xml");
    starts(
        error(&stylesheet("<xsl:import href=\"parts/none.xsl\"/>"), "<a/>"),
        "main.xsl:2:1: XTSE0165: the stylesheet module `parts/none.xsl` could not be retrieved: \
         it was not found",
    );
    // An error in another file
    let bad = Run::with(
        files(&[("file:///job/styles/parts/bad.xsl", "<a>\n</b>")]),
        &stylesheet("<xsl:include href=\"parts/bad.xsl\"/>"),
        "<a/>",
    );
    starts(bad.error(), "parts/bad.xsl:2:");
    assert!(!bad.error().contains("/job/"), "{}", bad.error());

    let nothing = "<xsl:template match=\"/\"/>";
    assert_eq!(
        error(&stylesheet(nothing), "<a/>"),
        "the result of the stylesheet is empty, not an XSL-FO document"
    );
    // What the built-in templates make
    assert_eq!(
        error(&stylesheet(""), "<a>Hello\n</a>"),
        "the result of the stylesheet is the text \"Hello\", not an XSL-FO document"
    );
    assert_eq!(
        error(
            &stylesheet("<xsl:template match=\"/\">\n<html/></xsl:template>"),
            "<a/>"
        ),
        "Not an XSL-FO document at line 3, column 1: the root element is html in no namespace, \
         expected {http://www.w3.org/1999/XSL/Format}root (in main.xsl)"
    );
    starts(
        error(
            &stylesheet("<xsl:template match=\"/\">\n<fo:root/><fo:root/></xsl:template>"),
            "<a/>",
        ),
        "XML parsing error at line 3, column 11: the document has a second root element",
    );
}

/// Files in a directory that may be read, and one next to it that may not
#[test]
fn nothing_outside_the_allowed_directories_can_be_read() {
    let directory = tempfile::tempdir().expect("test: directory");
    let write = |name: &str, content: &str| {
        let path = directory.path().join(name);
        std::fs::create_dir_all(path.parent().expect("test: parent")).expect("test: directory");
        std::fs::write(&path, content).expect("test: file");
        Uri::from_file_path(&path).expect("test: URI")
    };
    let root = directory.path().display().to_string();
    let secret = write("secret.xml", "<x>secret</x>");
    write("open/part.xml", "<x>public</x>");
    write("secret.xsl", &stylesheet(""));
    let main = write("open/main.xsl", "");
    let policy = AccessPolicy::below([directory.path().join("open")]);
    let resolver = PolicyResolver::new(&policy, []).expect("test: policy");
    let resolver: Arc<dyn ResourceResolver> = Arc::new(resolver);

    let run = |stylesheet: &str, document: &str| {
        let result =
            Transformation::new(Source::new("main.xsl", stylesheet.as_bytes()).with_uri(&main))
                .with_resolver(Arc::clone(&resolver))
                .run(
                    &Context::default(),
                    Source::new("data.xml", document.as_bytes()).with_uri(&main),
                );
        match result {
            Ok(result) => text(&result.fo_tree(Default::default()).expect("test: FO")),
            Err(error) => error.to_string(),
        }
    };
    let select = |expression: &str| block(&format!("<xsl:value-of select=\"{expression}\"/>"));

    assert_eq!(run(&select("document('part.xml')"), "<a/>"), "public");
    // By every way that leads to the secret
    let mut attempts = vec![
        (select("document('../secret.xml')"), "<a/>".to_string()),
        (select(&format!("document('{secret}')")), "<a/>".into()),
        (select("doc('../secret.xml')"), "<a/>".into()),
        (select("unparsed-text('../secret.xml')"), "<a/>".into()),
        (
            select("unparsed-text-lines('../secret.xml')"),
            "<a/>".into(),
        ),
        (select("collection('../secret.xml')"), "<a/>".into()),
        (select("document(/a)"), "<a>../secret.xml</a>".into()),
        (
            stylesheet("<xsl:include href=\"../secret.xsl\"/>"),
            "<a/>".into(),
        ),
        (
            stylesheet("<xsl:import href=\"../secret.xsl\"/>"),
            "<a/>".into(),
        ),
        (
            select("/"),
            "<!DOCTYPE a [<!ENTITY s SYSTEM '../secret.xml'>]><a>&s;</a>".into(),
        ),
        (
            select("/"),
            "<!DOCTYPE a [<!ENTITY s SYSTEM 'part.xml'>\
             <!ENTITY t SYSTEM '../secret.xml'>]><a>&s;&t;</a>"
                .into(),
        ),
    ];
    #[cfg(unix)]
    {
        let link = directory.path().join("open/link.xml");
        std::os::unix::fs::symlink(directory.path().join("secret.xml"), link).expect("test: link");
        attempts.push((select("document('link.xml')"), "<a/>".into()));
    }
    for (stylesheet, document) in attempts {
        let outcome = run(&stylesheet, &document);
        assert_ne!(outcome, "secret");
        assert!(!outcome.contains(&root), "no absolute path: {outcome}");
        assert!(
            outcome.contains("access is not allowed")
                || outcome.contains("was refused")
                || outcome.contains("FODC0002"),
            "{outcome}"
        );
    }
    assert_eq!(
        run(&select("doc-available('../secret.xml')"), "<a/>"),
        "false"
    );
    assert_eq!(run(&select("doc-available('part.xml')"), "<a/>"), "true");
    // The caller has read these two; what may be read otherwise does not matter.
    assert_eq!(run(&select("count(document(''))"), "<a/>"), "1");
}

#[test]
fn a_result_document_is_not_written() {
    let content = "<xsl:template match=\"/\"><fo:root/>\
                   <xsl:result-document href=\"other.fo\"><fo:root/></xsl:result-document>\
                   </xsl:template>";
    let run = Run::new(&stylesheet(content), "<a/>");
    assert_eq!(run.tree().len(), 1);
    let [event] = run.events.as_slice() else {
        panic!("one event: {:?}", run.events);
    };
    assert_eq!(event.id.as_str(), "xslt.secondary-result");
    assert_eq!(event.severity, Severity::Warning);
    assert!(event.message.contains("other.fo"), "{event}");
}

/// Some parts of XSLT are about the characters that are written.
#[test]
fn text_that_becomes_markup_when_it_is_written_is_markup() {
    let escaped = block(
        "<xsl:text disable-output-escaping=\"yes\">&lt;fo:inline>x&lt;/fo:inline></xsl:text>",
    );
    let run = Run::new(&escaped, "<a/>");
    let tree = run.tree();
    let is_inline = |(_, node): &(_, &fop_core::FoNode)| matches!(node.data, FoNodeData::Inline);
    assert_eq!(tree.iter().filter(is_inline).count(), 1);
    assert_eq!(text(&tree), "x");
    assert_eq!(run.result().file_at(Location::new(3, 1)), None);

    let content = "<xsl:character-map name=\"m\"><xsl:output-character character=\"~\" \
                   string=\"&#xA0;\"/></xsl:character-map><xsl:output use-character-maps=\"m\"/>\
                   <xsl:template match=\"/\"><fo:root><fo:page-sequence master-reference=\"p\"><fo:flow flow-name=\"f\"><fo:block>a~b\
                   </fo:block></fo:flow></fo:page-sequence></fo:root></xsl:template>";
    let run = Run::new(&stylesheet(content), "<a/>");
    assert_eq!(run.text(), "a\u{a0}b");
}

#[test]
fn encodings_and_document_types_are_respected() {
    let mut resolver = MemoryResolver::new();
    resolver.insert(
        &uri("file:///job/styles/latin.xml"),
        b"<?xml version='1.0' encoding='ISO-8859-1'?><a>\xe9</a>".as_slice(),
    );
    resolver.insert(
        &uri("file:///job/doc.dtd"),
        b"<!ENTITY greeting 'Hello'><!ENTITY % more SYSTEM 'more.ent'>%more;\
          <!ATTLIST a kind CDATA 'usual'>"
            .as_slice(),
    );
    resolver.insert(
        &uri("file:///job/more.ent"),
        b"<!ENTITY end SYSTEM 'end.txt'>".as_slice(),
    );
    resolver.insert(&uri("file:///job/end.txt"), b"world".as_slice());
    let content = block("<xsl:value-of select=\"document('latin.xml'), a, a/@kind\"/>");
    let document = "<!DOCTYPE a SYSTEM 'doc.dtd'><a>&greeting; &end;</a>";
    let run = Run::with(Arc::new(resolver), &content, document);
    assert_eq!(run.text(), "\u{e9} Hello world usual");
    assert_eq!(run.events, []);

    // Without the document type, only its declarations are missing.
    let content = block("<xsl:value-of select=\"a, 'no', a/@kind\"/>");
    let run = Run::new(&content, "<!DOCTYPE a SYSTEM 'doc.dtd'><a>x</a>");
    assert_eq!(run.text(), "x no");
    let [event] = run.events.as_slice() else {
        panic!("one event: {:?}", run.events);
    };
    assert_eq!(event.id.as_str(), "xslt.dtd-not-read");
    assert_eq!(event.param("uri"), Some("file:///job/doc.dtd"));
    assert_eq!(event.param("reason"), Some("it was not found"));
}

#[test]
fn catalogs_say_where_things_are() {
    let catalog = |entries: &str| {
        format!("<catalog xmlns='urn:oasis:names:tc:entity:xmlns:xml:catalog'>{entries}</catalog>")
    };
    let main = catalog(
        "<rewriteURI uriStartString='http://example.org/xsl/' rewritePrefix='local/'/>\
         <nextCatalog catalog='next.xml'/><nextCatalog catalog='missing.xml'/>",
    );
    let next = catalog(
        "<public publicId='-//X//DTD A//EN' uri='a.dtd'/>\
         <system systemId='http://example.org/b.dtd' uri='b.dtd'/>",
    );
    let shared = files(&[
        ("file:///cat/main.xml", &main),
        ("file:///cat/next.xml", &next),
        ("file:///cat/a.dtd", "<!ENTITY e 'from a'>"),
        ("file:///cat/b.dtd", "<!ENTITY e 'from b'>"),
        (
            "file:///cat/local/lib.xsl",
            // This is relative to the place where the file is.
            &stylesheet("<xsl:include href=\"names.xsl\"/>"),
        ),
        (
            "file:///cat/local/names.xsl",
            &stylesheet("<xsl:template name=\"n\"><fo:block>local</fo:block></xsl:template>"),
        ),
        ("file:///cat/broken.xml", "<catalog"),
    ]);
    let stylesheet = stylesheet(
        "<xsl:import href=\"http://example.org/xsl/lib.xsl\"/><xsl:template match=\"/\">\
         <fo:root><fo:page-sequence master-reference=\"p\"><fo:flow flow-name=\"f\"><xsl:call-template name=\"n\"/>\
         <fo:block><xsl:value-of select=\"a\"/></fo:block></fo:flow></fo:page-sequence></fo:root>\
         </xsl:template>",
    );
    let events = Arc::new(CollectSink::default());
    let ctx = Context::builder().sink(events.clone()).build();
    let ctx = ctx.expect("test: context");
    let mut catalogs = Catalogs::new(Arc::clone(&shared));
    catalogs
        .add(&ctx, &uri("file:///cat/main.xml"))
        .expect("test: a catalog");
    let transformation = Transformation::new(Source::new("main.xsl", stylesheet.as_bytes()))
        .with_resolver(Arc::clone(&shared));
    let run = |transformation: &Transformation<'_>, document: &str| {
        let result = transformation.run(&ctx, Source::new("data.xml", document.as_bytes()));
        result.map(|result| text(&result.fo_tree(Default::default()).expect("test: FO")))
    };
    let public = "<!DOCTYPE a PUBLIC '-//X//DTD A//EN' 'http://example.org/a.dtd'><a>&e;</a>";
    let system = "<!DOCTYPE a SYSTEM 'http://example.org/b.dtd'><a>&e;</a>";
    // Without the catalog there is nothing at the address.
    let error = run(&transformation, public).expect_err("test: no catalog");
    assert!(error.to_string().contains("lib.xsl"), "{error}");
    let transformation = transformation.with_catalogs(catalogs.clone());
    assert_eq!(
        run(&transformation, public).ok().as_deref(),
        Some("localfrom a")
    );
    assert_eq!(
        run(&transformation, system).ok().as_deref(),
        Some("localfrom b")
    );
    // A document that no entry is about is where it says.
    let error = run(
        &transformation,
        "<!DOCTYPE a SYSTEM 'http://x.org/c'><a>&e;</a>",
    );
    assert!(error.is_err());
    let ids: Vec<_> = events
        .take()
        .into_iter()
        .map(|event| (event.id.as_str(), event.param("uri").map(str::to_string)))
        .collect();
    assert!(ids.contains(&(
        "xslt.catalog-not-read",
        Some("file:///cat/missing.xml".into())
    )));
    for bad in [
        "file:///cat/none.xml",
        "file:///cat/broken.xml",
        "file:///cat/a.dtd",
    ] {
        assert!(catalogs.add(&ctx, &uri(bad)).is_err(), "{bad}");
    }
}

/// A stylesheet that never ends, and does so in one instruction after the other
fn endless() -> String {
    block(
        "<xsl:for-each select=\"1 to 100000\"><xsl:for-each select=\"1 to 100000\">\
         <xsl:if test=\". = 0\">x</xsl:if></xsl:for-each></xsl:for-each>",
    )
}

#[test]
fn the_deadline_and_the_caller_stop_an_endless_stylesheet() {
    let stylesheet = endless();
    let transformation = Transformation::new(Source::new("s", stylesheet.as_bytes()));
    let start = Instant::now();
    let ctx = Context::builder().deadline(Duration::from_millis(300));
    let result = transformation.run(
        &ctx.build().expect("test: context"),
        Source::new("d", b"<a/>"),
    );
    assert!(matches!(
        result,
        Err(XsltError::Stopped(StopReason::DeadlineExceeded))
    ));

    let token = CancelToken::default();
    let ctx = Context::builder()
        .cancel_token(token.clone())
        // So that the thread ends too
        .limits(Limits::default().with_max_nodes(Some(20_000)));
    let ctx = ctx.build().expect("test: context");
    let result = std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(100));
            token.cancel();
        });
        transformation.run(&ctx, Source::new("d", b"<a/>"))
    });
    assert!(matches!(
        result,
        Err(XsltError::Stopped(StopReason::Cancelled))
    ));
    assert!(start.elapsed() < Duration::from_secs(20));
}

#[test]
fn limits_hold() {
    let run = |limits: Limits, stylesheet: &str, document: &str| {
        let ctx = Context::builder().limits(limits).build();
        let base = uri(BASE);
        Transformation::new(Source::new("s", stylesheet.as_bytes()).with_uri(&base))
            .with_resolver(files(&[(
                "file:///job/styles/big.xml",
                "<x>more than twenty bytes</x>",
            )]))
            .run(
                &ctx.expect("test: context"),
                Source::new("d", document.as_bytes()),
            )
    };
    let steps = run(
        Limits::default().with_max_nodes(Some(1000)),
        &endless(),
        "<a/>",
    );
    assert_eq!(
        steps.map(|_| ()).map_err(|error| error.to_string()),
        Err("the stylesheet does not end within 100000 steps".into())
    );
    let input = run(
        Limits::default().with_max_input_bytes(Some(4)),
        &block(""),
        "<abc/>",
    );
    assert!(matches!(
        input,
        Err(XsltError::Stopped(StopReason::LimitExceeded {
            maximum: 4,
            ..
        }))
    ));
    let read = block("<xsl:value-of select=\"document('big.xml')\"/>");
    let resource = |maximum| {
        run(
            Limits::default().with_max_resource_bytes(maximum),
            &read,
            "<a/>",
        )
    };
    let error = resource(Some(20)).expect_err("test: too large").to_string();
    assert!(error.contains("more than 20 bytes"), "{error}");
    assert!(resource(Some(29)).is_ok());
}

/// Neither of these may overflow the stack, which would end the whole program.
#[test]
fn deep_recursion_and_deep_documents_do_no_harm() {
    let content = "<xsl:template match=\"/\"><fo:root><xsl:call-template name=\"r\"/></fo:root>\
                   </xsl:template><xsl:template name=\"r\"><x><xsl:call-template name=\"r\"/></x>\
                   </xsl:template>";
    let error = Run::new(&stylesheet(content), "<a/>").error();
    assert!(error.contains("XTDE0640"), "{error}");

    let deep = 100_000;
    let document = format!("{}{}", "<a>".repeat(deep), "</a>".repeat(deep));
    let count = block("<xsl:value-of select=\"count(//a)\"/>");
    let run = Run::new(&count, &document);
    match &run.result {
        Ok(_) => assert_eq!(run.text(), "100000"),
        Err(error) => assert!(matches!(error, XsltError::NotXml { .. }), "{error}"),
    }
    // Templates for every level need the stack; the depth of the result is limited.
    let copy = stylesheet(
        "<xsl:template match=\"/\"><fo:root><xsl:apply-templates/></fo:root></xsl:template>\
         <xsl:template match=\"a\"><x><xsl:apply-templates/></x></xsl:template>",
    );
    let error = Run::new(&copy, &document[deep * 3 - 900..deep * 3 + 1200]).error();
    assert!(error.contains("element nesting depth"), "{error}");
}
