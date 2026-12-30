//! Stylesheets and texts that try to read what nothing allows, or to use up the memory

use fop_context::{CollectSink, Context, Limits, StopReason};
use fop_resources::{
    AccessPolicy, MemoryResolver, PolicyResolver, ResourceKind, ResourceResolver, Uri,
};
use fop_types::Resource;
use fop_xslt::{Catalogs, Source, Transformation, XsltError};
use std::path::Path;
use std::sync::Arc;

/// A stylesheet whose result is an element with the value of `expression`. `more` is before its
/// template.
fn sheet(expression: &str, more: &str) -> String {
    format!(
        "<xsl:stylesheet version=\"3.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\">\
         {more}<xsl:template match=\"/\"><o><xsl:value-of select=\"{expression}\"/></o>\
         </xsl:template></xsl:stylesheet>"
    )
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('"', "&quot;")
}

/// Files in a directory, with a stylesheet that is there as well
struct Job {
    directory: tempfile::TempDir,
    resolver: Arc<dyn ResourceResolver>,
    catalogs: Option<Catalogs>,
}

impl Job {
    fn new(files: &[(&str, &str)], policy: impl FnOnce(&Path) -> AccessPolicy) -> Self {
        let directory = tempfile::tempdir().expect("test: directory");
        for (name, content) in files {
            let path = directory.path().join(name);
            let parent = path.parent().expect("test: parent");
            std::fs::create_dir_all(parent).expect("test: directory");
            std::fs::write(&path, content).expect("test: file");
        }
        let policy = policy(directory.path());
        let resolver = PolicyResolver::new(&policy, []).expect("test: policy");
        Self {
            directory,
            resolver: Arc::new(resolver),
            catalogs: None,
        }
    }

    fn uri(&self, name: &str) -> Uri {
        Uri::from_file_path(&self.directory.path().join(name)).expect("test: URI")
    }

    /// The content of the result, or the error, and the names of the events
    fn run(&self, stylesheet: &str, document: &str) -> (Result<String, String>, Vec<&'static str>) {
        let events = Arc::new(CollectSink::default());
        let ctx = Context::builder().sink(events.clone()).build();
        let (main, data) = (self.uri("in/main.xsl"), self.uri("in/data.xml"));
        let stylesheet = Source::new("main.xsl", stylesheet.as_bytes()).with_uri(&main);
        let mut transformation =
            Transformation::new(stylesheet).with_resolver(Arc::clone(&self.resolver));
        if let Some(catalogs) = &self.catalogs {
            transformation = transformation.with_catalogs(catalogs.clone());
        }
        let result = transformation.run(
            &ctx.expect("test: context"),
            Source::new("data.xml", document.as_bytes()).with_uri(&data),
        );
        let result = result
            .map(|result| result.to_xml())
            .map_err(|error| error.to_string());
        let events = events.take();
        (
            result,
            events.iter().map(|event| event.id.as_str()).collect(),
        )
    }
}

/// Every way in which a stylesheet can parse the text of the document
fn parsers(directory: &Uri) -> Vec<(&'static str, String)> {
    let inner = format!(
        "<xsl:variable name=\"inner\">{}</xsl:variable>",
        escaped(&sheet("parse-xml(string(.))", ""))
    );
    let transform =
        |options: &str| format!("string(transform(map{{{options}, 'source-node': /}})?output)");
    let location = format!("'stylesheet-location': '{directory}/in/inner.xsl'");
    let text = "'stylesheet-text': string($inner)";
    let base = format!("'stylesheet-base-uri': '{directory}/in/x.xsl'");
    let plain = sheet("parse-xml(string(.))", "");
    let based = format!("<xsl:stylesheet xml:base=\"{directory}/in/\" ");
    vec![
        ("parse-xml", plain.clone()),
        ("xml:base", plain.replacen("<xsl:stylesheet ", &based, 1)),
        ("text", sheet(&transform(text), &inner)),
        (
            "text and base",
            sheet(&transform(&format!("{text}, {base}")), &inner),
        ),
        (
            "relative location",
            sheet(&transform("'stylesheet-location': 'inner.xsl'"), ""),
        ),
        ("absolute location", sheet(&transform(&location), "")),
        (
            "location and base",
            sheet(&transform(&format!("{location}, {base}")), ""),
        ),
        (
            "node",
            sheet(&transform("'stylesheet-node': doc('inner.xsl')"), ""),
        ),
        (
            "node and base",
            sheet(
                &transform(&format!("'stylesheet-node': doc('inner.xsl'), {base}")),
                "",
            ),
        ),
        (
            "data",
            sheet(
                "document(concat('data:text/xml,', encode-for-uri(string(.))))",
                "",
            ),
        ),
    ]
}

const SECRET: &str = "TOPSECRET";

fn files() -> [(&'static str, String); 5] {
    [
        ("secret.txt", SECRET.to_string()),
        ("in/secret.txt", SECRET.to_string()),
        ("in/part.txt", "a part".to_string()),
        ("in/e.dtd", "<!ENTITY e 'a part'>".to_string()),
        ("in/inner.xsl", sheet("parse-xml(string(.))", "")),
    ]
}

fn job(policy: impl FnOnce(&Path) -> AccessPolicy) -> Job {
    let files = files();
    let files: Vec<_> = (files.iter())
        .map(|(name, content)| (*name, content.as_str()))
        .collect();
    Job::new(&files, policy)
}

fn in_document(text: &str) -> String {
    format!("<d>{}</d>", escaped(text))
}

fn with_entity(file: &str) -> String {
    in_document(&format!(
        "<!DOCTYPE d [<!ENTITY e SYSTEM \"{file}\">]><d>&e;</d>"
    ))
}

#[test]
fn a_text_brings_in_no_file_without_a_permission() {
    // What the stylesheet names may be read, and so may its own files in the third case.
    let any = job(|_| AccessPolicy::any_local_file());
    let one = job(|directory| AccessPolicy::below([directory.join("in/inner.xsl")]));
    let within = job(|directory| AccessPolicy::below([directory.join("in")]));
    #[cfg(unix)]
    for job in [&any, &one, &within] {
        let link = job.directory.path().join("in/link.txt");
        std::os::unix::fs::symlink(job.directory.path().join("secret.txt"), link)
            .expect("test: link");
    }
    for (job, inside) in [(&any, true), (&one, true), (&within, false)] {
        let directory = job.uri("");
        let directory = Uri::parse(directory.as_str().trim_end_matches('/')).expect("test: URI");
        let path = directory.as_str().trim_start_matches("file://");
        let mut names = vec![
            "../secret.txt".to_string(),
            "%2e%2e/secret.txt".into(),
            "..%2Fsecret.txt".into(),
            format!("{directory}/secret.txt"),
            format!("{directory}/in/../secret.txt"),
            format!("{directory}/in/%2E%2e/secret.txt"),
            format!("file://localhost{path}/secret.txt"),
            format!("FILE:{path}/secret.txt"),
        ];
        if cfg!(unix) {
            names.push("link.txt".into());
        }
        if inside {
            names.push("secret.txt".into());
            names.push(format!("{directory}/in/secret.txt"));
        }
        for (way, stylesheet) in parsers(&directory) {
            for name in &names {
                let (result, _) = job.run(&stylesheet, &with_entity(name));
                let error = result.expect_err(way);
                assert!(!error.contains(SECRET), "{way}, {name}: {error}");
                // An absolute path is there only if the text has it in a form of its own.
                let is_own = name.starts_with("FILE:");
                assert!(is_own || !error.contains(path), "{way}, {name}: {error}");
            }
        }
    }
}

#[test]
fn a_text_brings_in_what_is_allowed() {
    let within = job(|directory| AccessPolicy::below([directory.join("in")]));
    let directory = within.uri("");
    let directory = Uri::parse(directory.as_str().trim_end_matches('/')).expect("test: URI");
    for (way, stylesheet) in parsers(&directory) {
        let part = format!("{directory}/in/part.txt");
        let (result, events) = within.run(&stylesheet, &with_entity(&part));
        assert!(result.expect(way).ends_with("<o>a part</o>"), "{way}");
        assert_eq!(events, [""; 0], "{way}");
        // Its base is that of the stylesheet, which a `data:` URI does not have.
        if way != "data" {
            let (result, _) = within.run(&stylesheet, &with_entity("part.txt"));
            assert!(result.expect(way).ends_with("<o>a part</o>"), "{way}");
        }
    }
    // A document type definition is left out without the permission, as for the XML document.
    let stylesheet = sheet("parse-xml(string(.))", "");
    let plain = in_document("<!DOCTYPE d SYSTEM \"e.dtd\"><d>text</d>");
    let entity = in_document("<!DOCTYPE d SYSTEM \"e.dtd\"><d>&e;</d>");
    let (result, events) = within.run(&stylesheet, &entity);
    assert!(result.expect("test: definition").ends_with("<o>a part</o>"));
    assert_eq!(events, [""; 0]);
    let any = job(|_| AccessPolicy::any_local_file());
    let (result, events) = any.run(&stylesheet, &plain);
    assert!(result.expect("test: definition").ends_with("<o>text</o>"));
    assert_eq!(events, ["xslt.dtd-not-read"]);
    assert!(any.run(&stylesheet, &entity).0.is_err());
}

/// The catalog is from the caller, and gives a permission for what it leads to.
#[test]
fn a_catalog_leads_to_the_entities_of_a_text() {
    let mut job = job(|_| AccessPolicy::any_local_file());
    let catalog = "<catalog xmlns=\"urn:oasis:names:tc:entity:xmlns:xml:catalog\">\
                   <rewriteSystem systemIdStartString=\"urn:parts/\" rewritePrefix=\"in/\"/>\
                   </catalog>";
    std::fs::write(job.directory.path().join("catalog.xml"), catalog).expect("test: file");
    let mut catalogs = Catalogs::new(Arc::clone(&job.resolver));
    let added = catalogs.add(&Context::default(), &job.uri("catalog.xml"));
    added.expect("test: catalog");
    job.catalogs = Some(catalogs);
    let stylesheet = sheet("parse-xml(string(.))", "");
    let (result, _) = job.run(&stylesheet, &with_entity("urn:parts/part.txt"));
    assert!(result.expect("test: mapped").ends_with("<o>a part</o>"));
    for name in ["part.txt", "urn:parts/%2e%2e/secret.txt", "urn:other"] {
        let error = job.run(&stylesheet, &with_entity(name)).0;
        assert!(!error.expect_err(name).contains(SECRET), "{name}");
    }
}

/// The kind of the request tells a resolver of the program who has named the file.
#[test]
fn a_resolver_of_the_program_sees_who_asks() {
    use fop_resources::{ResourceData, ResourceError, ResourceRequest};
    use std::sync::Mutex;

    #[derive(Default)]
    struct Kinds(Mutex<Vec<ResourceKind>>);
    impl ResourceResolver for Kinds {
        fn resolve(&self, request: &ResourceRequest<'_>) -> Result<ResourceData, ResourceError> {
            self.0.lock().expect("test: lock").push(request.kind);
            Err(ResourceError::NotFound)
        }
    }
    let kinds = Arc::new(Kinds::default());
    let resolver: Arc<dyn ResourceResolver> = kinds.clone();
    let stylesheet = sheet("parse-xml(string(.))", "");
    let base = Uri::parse("app:/main.xsl").expect("test: URI");
    let source = Source::new("main.xsl", stylesheet.as_bytes()).with_uri(&base);
    let result = Transformation::new(source).with_resolver(resolver).run(
        &Context::default(),
        Source::new("d", with_entity("a").as_bytes()),
    );
    assert!(result.is_err());
    let kinds = kinds.0.lock().expect("test: lock");
    assert_eq!(*kinds, [ResourceKind::InputEntity]);
}

const LIMIT: u64 = 20_000_000;

fn with_limit(stylesheet: &str, maximum: Option<u64>) -> Result<String, XsltError> {
    let mut resolver = MemoryResolver::new();
    let large = format!("<r>{}</r>", "<a/>".repeat(20_000));
    let base = Uri::parse("app:/main.xsl").expect("test: URI");
    // The same content under many names
    for number in 1..=100 {
        let name = Uri::parse(&format!("app:/{number}.xml")).expect("test: URI");
        resolver.insert(&name, large.as_bytes());
    }
    let limits = Limits::default().with_max_stylesheet_memory(maximum);
    let ctx = Context::builder().limits(limits).build();
    let resolver = PolicyResolver::new(&AccessPolicy::deny_all(), [Arc::new(resolver) as _]);
    Transformation::new(Source::new("s", stylesheet.as_bytes()).with_uri(&base))
        .with_resolver(Arc::new(resolver.expect("test: policy")))
        .run(&ctx.expect("test: context"), Source::new("d", b"<a/>"))
        .map(|result| result.to_xml())
}

fn assert_too_large(what: &str, result: Result<String, XsltError>) {
    match result {
        Err(XsltError::Stopped(StopReason::LimitExceeded {
            resource: Resource::StylesheetMemory,
            maximum: LIMIT,
        })) => {}
        other => panic!("{what}: {other:?}"),
    }
}

#[test]
fn a_stylesheet_cannot_use_up_the_memory() {
    let double = sheet(
        "1",
        "<xsl:template name=\"d\"><xsl:param name=\"t\" select=\"'0123456789'\"/>\
         <xsl:call-template name=\"d\"><xsl:with-param name=\"t\" select=\"concat($t, $t)\"/>\
         </xsl:call-template></xsl:template>",
    )
    .replace(
        "<xsl:value-of select=\"1\"/>",
        "<xsl:call-template name=\"d\"/>",
    );
    let keep = |value: &str| {
        sheet(
            "count($v)",
            &format!("<xsl:variable name=\"v\" select=\"{value}\"/>"),
        )
    };
    for (what, stylesheet) in [
        ("a string that doubles", double.clone()),
        ("in XSLT 1.0", double.replacen("3.0", "1.0", 1)),
        (
            "nested loops",
            keep("for $a in 1 to 100000, $b in 1 to 100000 return $a * $b"),
        ),
        (
            "a regular expression with many groups",
            keep("matches('aaaa', string-join((1 to 200000) ! '(a?)'))"),
        ),
        (
            "a static expression",
            sheet("1", "").replacen(
                "<xsl:template ",
                "<xsl:variable name=\"s\" static=\"yes\" \
                 select=\"string-join((1 to 2000000) ! '0123456789')\"/><xsl:template ",
                1,
            ),
        ),
        (
            "texts that are parsed",
            keep(
                "for $i in 1 to 100000 return parse-xml(concat('&lt;r>', \
                 string-join((1 to 1000) ! '&lt;a/>'), $i, '&lt;/r>'))",
            ),
        ),
        (
            "documents in URIs",
            keep(
                "for $i in 1 to 100000 return document(concat('data:text/xml,%3Cr%3E', \
                 string-join((1 to 1000) ! '%3Ca/%3E'), $i, '%3C/r%3E'))",
            ),
        ),
        (
            "one file under many names",
            keep("for $i in 1 to 100 return document(concat($i, '.xml'))"),
        ),
        (
            // No `xsl:try` can go on after it.
            "a caught error",
            sheet("1", "").replace(
                "<xsl:value-of select=\"1\"/>",
                "<xsl:try><xsl:value-of select=\"string-join((1 to 2000000) ! '0123456789')\"/>\
                 <xsl:catch>caught</xsl:catch></xsl:try>",
            ),
        ),
    ] {
        assert_too_large(what, with_limit(&stylesheet, Some(LIMIT)));
    }
}

#[test]
fn the_limit_of_the_memory_leaves_room_for_work() {
    // A file is no part of it, or a large one would need another limit than the XML document.
    let large = sheet("count(document('1.xml')//a)", "");
    let small = 3_000_000;
    let count = with_limit(&large, Some(small)).expect("test: a file");
    assert!(count.ends_with("<o>20000</o>"));
    // Values that are not in use any more are not counted.
    let many = sheet(
        "sum(for $i in 1 to 100 return string-length(string-join((1 to 50000) ! '0123456789')))",
        "",
    );
    let sum = with_limit(&many, Some(LIMIT)).expect("test: values");
    assert!(sum.ends_with("<o>50000000</o>"), "{sum}");
    let long = sheet(
        "string-length(string-join((1 to 500000) ! '0123456789'))",
        "",
    );
    assert_too_large("a long string", with_limit(&long, Some(LIMIT)));
    for maximum in [Limits::default().max_stylesheet_memory, None] {
        let length = with_limit(&long, maximum).expect("test: a larger limit");
        assert!(length.ends_with("<o>5000000</o>"), "{length}");
    }
    let error = with_limit(&many, Some(10)).expect_err("test: nothing fits");
    assert_eq!(
        error.to_string(),
        "limit exceeded: bytes of memory for the stylesheet (maximum 10)"
    );
}
