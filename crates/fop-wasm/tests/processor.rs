//! Native tests of `FopProcessor`

mod support;

use fop::{CollectSink, Format, OutputOptions};
use fop_wasm::error::Failure;
use fop_wasm::options::{Item, Options, NAMES};
use fop_wasm::processor::event_value;
use fop_wasm::FopProcessor;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::sync::Arc;
use support::{bmp, contains, document, font, picture};

/// The output, and the events as JavaScript gets them
fn convert(
    processor: &mut FopProcessor,
    fo: &str,
    options: impl Into<Given>,
) -> (Vec<u8>, Vec<Value>) {
    let (result, events) = try_convert(processor, fo, options);
    (result.expect("test: convert"), events)
}

fn try_convert(
    processor: &mut FopProcessor,
    fo: &str,
    options: impl Into<Given>,
) -> (Result<Vec<u8>, String>, Vec<Value>) {
    let sink = Arc::new(CollectSink::default());
    let Given(options) = options.into();
    let result = options.and_then(|options| {
        let sink = Arc::clone(&sink) as _;
        processor.convert_with(fo.into(), options, sink)
    });
    let events = sink.take().iter().map(event_value).collect();
    (result.map_err(|failure| failure.to_string()), events)
}

/// The options as JavaScript gives them: the name of a format, or an object
struct Given(Result<Options, Failure>);

impl From<&str> for Given {
    fn from(format: &str) -> Self {
        json!({ "format": format }).into()
    }
}

impl From<Value> for Given {
    fn from(options: Value) -> Self {
        let Value::Object(options) = options else {
            panic!("test: no object: {options}");
        };
        let items = options.into_iter();
        Self(Options::from_items(
            items.map(|(name, value)| (name, value.into())).collect(),
        ))
    }
}

fn ids(events: &[Value]) -> Vec<&str> {
    events
        .iter()
        .filter_map(|event| event["id"].as_str())
        .collect()
}

fn set_limits(processor: &mut FopProcessor, limits: Value) -> Result<(), String> {
    let limits = serde_json::from_value(limits).expect("test: object");
    let result = processor.set_limit_values(&limits);
    result.map_err(|failure| failure.to_string())
}

#[test]
fn font_bytes_are_in_the_pdf() {
    let text = document(r#"<fo:block font-family="Boxes">Hello</fo:block>"#);
    let mut processor = FopProcessor::new();
    let (pdf, events) = convert(&mut processor, &text, "pdf");
    assert!(!contains(&pdf, "/FontFile"));
    assert_eq!(ids(&events), ["fonts.family-not-found"]);
    assert_eq!(
        events[0]["params"],
        json!({"families": "Boxes", "used": "Helvetica"})
    );
    assert_eq!(events[0]["line"], Value::Null);

    assert_eq!(
        processor.add_font_bytes(&font()),
        Ok(vec!["Boxes".to_owned()])
    );
    let (pdf, events) = convert(&mut processor, &text, "pdf");
    assert!(pdf.starts_with(b"%PDF-"));
    assert!(contains(&pdf, "+Boxes") && contains(&pdf, "/FontFile"));
    assert_eq!(events, [] as [Value; 0]);
    let (svg, _) = convert(&mut processor, &text, "svg");
    assert!(contains(&svg, "Boxes"));
}

#[test]
fn a_bad_font_changes_nothing() {
    let mut processor = FopProcessor::new();
    assert!(processor.add_font_bytes(b"no font").is_err());
    convert(&mut processor, &document("<fo:block>A</fo:block>"), "pdf");
}

#[test]
fn a_resource_is_found_by_its_reference() {
    let mut processor = FopProcessor::new();
    let (_, events) = convert(&mut processor, &picture("logo.bmp"), "pdf");
    assert_eq!(ids(&events), ["resources.not-found"]);
    assert_eq!([&events[0]["line"], &events[0]["column"]], [7, 11]);

    processor
        .add_resource_bytes("logo.bmp", &bmp(2, 2))
        .expect("test: add");
    for base in [None, Some("https://example.org/a/b.fo")] {
        processor.set_base(base).expect("test: base");
        let (pdf, events) = convert(&mut processor, &picture("logo.bmp"), "pdf");
        assert!(contains(&pdf, "/Subtype /Image"));
        assert_eq!(events, [] as [Value; 0]);
    }
    let absolute = picture("https://example.org/a/logo.bmp");
    let (pdf, events) = convert(&mut processor, &absolute, "pdf");
    assert!(contains(&pdf, "/Subtype /Image"));
    assert_eq!(events, [] as [Value; 0]);
    processor.set_base(None).expect("test: base");
    let (_, events) = convert(&mut processor, &absolute, "pdf");
    assert_eq!(ids(&events), ["resources.not-found"]);
}

#[test]
fn a_picture_is_in_the_pdf() {
    let mut processor = FopProcessor::new();
    processor
        .add_resource_bytes("logo.bmp", &bmp(2, 3))
        .expect("test: add");
    let (pdf, _) = convert(&mut processor, &picture("logo.bmp"), "pdf");
    for part in ["/Subtype /Image", "/Width 2", "/Height 3"] {
        assert!(contains(&pdf, part), "{part}");
    }
}

#[test]
fn every_limit_works() {
    let mut processor = FopProcessor::new();
    processor
        .add_resource_bytes("logo.bmp", &bmp(20, 20))
        .expect("test: add");
    let fo = picture("logo.bmp");
    // The value, and the event if it is only the picture that is refused
    let small = [
        ("maxInputBytes", 10, None),
        ("maxNodes", 2, None),
        ("maxDepth", 2, None),
        ("maxPages", 0, None),
        ("maxAreas", 1, None),
        ("maxImagePixels", 399, Some("images.too-large")),
        ("maxResourceBytes", 100, Some("resources.too-large")),
        ("maxOutputBytes", 100, None),
        ("maxStylesheetMemory", 1000, None),
    ];
    let names: Vec<_> = small.iter().map(|(name, ..)| *name).collect();
    assert_eq!(names, documented("The limits are ", "."));
    for (name, value, event) in small {
        if name == "maxStylesheetMemory" {
            continue; // see `a_stylesheet_has_a_limit_for_its_memory`
        }
        set_limits(&mut processor, json!({name: value})).expect("test: limit");
        let (result, events) = try_convert(&mut processor, &fo, "pdf");
        if let Some(event) = event {
            assert!(result.is_ok());
            assert_eq!(ids(&events), [event]);
        } else {
            let message = result.expect_err("test: limit");
            assert!(message.contains(&format!("(maximum {value})")), "{message}");
        }
    }
    for limits in [
        json!({}),
        json!({"strict": true}),
        json!({"maxImagePixels": 400, "maxPages": null}),
    ] {
        set_limits(&mut processor, limits).expect("test: limits");
        let (pdf, events) = convert(&mut processor, &fo, "pdf");
        assert!(contains(&pdf, "/Subtype /Image"));
        assert_eq!(events, [] as [Value; 0]);
    }
    for (wrong, message) in [
        (json!({"maxPage": 1}), "there is no limit maxPage"),
        (
            json!({"maxPages": 1.5}),
            "maxPages: 1.5 is not a whole number from 0 up",
        ),
        (
            json!({"maxPages": -1}),
            "maxPages: -1 is not a whole number from 0 up",
        ),
        (json!({"maxDepth": 201}), "maxDepth can be 200 at most"),
        (json!({"maxDepth": null}), "maxDepth can be 200 at most"),
        (json!({"strict": 1}), "strict: 1 is neither true nor false"),
    ] {
        assert_eq!(set_limits(&mut processor, wrong), Err(message.to_owned()));
    }
}

/// The codes are those that the documentation of `fop::Error::code` promises.
#[test]
fn the_error_names_the_limit() {
    let mut processor = FopProcessor::new();
    let fo = document("<fo:block>A</fo:block>");
    for (name, code) in [
        ("maxInputBytes", "input-bytes"),
        ("maxNodes", "nodes"),
        ("maxDepth", "depth"),
        ("maxPages", "pages"),
        ("maxAreas", "areas"),
        ("maxOutputBytes", "output-bytes"),
    ] {
        set_limits(&mut processor, json!({name: 0})).expect("test: limit");
        let sink = Arc::new(CollectSink::default());
        let result = processor.convert_with(fo.as_str().into(), Options::from(Format::Pdf), sink);
        let error = result.expect_err("test: limit");
        assert_eq!((error.kind, error.code.as_deref()), ("limit", Some(code)));
    }
}

#[test]
fn a_timeout_stops_the_conversion() {
    let mut processor = FopProcessor::new();
    let long = document(&"<fo:block>Some words that fill a line</fo:block>".repeat(20_000));
    processor
        .set_timeout_milliseconds(Some(50.0))
        .expect("test: timeout");
    let message = try_convert(&mut processor, &long, "pdf")
        .0
        .expect_err("test: time");
    assert!(
        message.contains("the time limit of the job is exceeded"),
        "{message}"
    );
    for wrong in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(processor.set_timeout_milliseconds(Some(wrong)).is_err());
    }
}

#[test]
fn wrong_values_are_refused() {
    let mut processor = FopProcessor::new();
    assert!(processor.set_base(Some("relative/")).is_err());
    let (result, _) = try_convert(&mut processor, &picture("a.bmp"), "gif");
    let names = match cfg!(feature = "raster") {
        true => r#""pdf", "ps", "svg", "png", "jpeg", "text""#,
        false => r#""pdf", "ps", "svg", "text""#,
    };
    assert_eq!(
        result,
        Err(format!(r#"format: there is no "gif", only {names}"#))
    );
    assert!(try_convert(&mut processor, "<broken", "pdf").0.is_err());
}

#[test]
fn text_needs_no_fonts() {
    let fo = document("<fo:block>日本</fo:block>");
    let (text, events) = convert(&mut FopProcessor::new(), &fo, "text");
    assert!(contains(&text, "日本"));
    assert_eq!(events, [] as [Value; 0]);
}

/// Names between backticks in the part of the README from `start` to `end`
fn documented(start: &str, end: &str) -> Vec<&'static str> {
    let readme = include_str!("../README.md");
    let part = readme.split_once(start).expect("test: start").1;
    let part = part.split_once(end).expect("test: end").0;
    part.split('`').skip(1).step_by(2).collect()
}

/// The names that JavaScript sees, and those of the README
#[test]
fn every_method_is_documented_and_exists() {
    let source = include_str!("../src/processor.rs");
    let mut methods: BTreeSet<&str> = source
        .split("js_name = ")
        .skip(1)
        .filter_map(|rest| rest.split_once(')').map(|(name, _)| name))
        .collect();
    methods.extend(["convert", "process", "check"]);
    let documented: BTreeSet<&str> = include_str!("../README.md")
        .split_once("| Method of `FopProcessor` |")
        .expect("test: table")
        .1
        .lines()
        .skip(2)
        .map_while(|line| {
            line.strip_prefix("| `")?
                .split_once('(')
                .map(|(name, _)| name)
        })
        .collect();
    assert_eq!(documented, methods);
    // The type declarations have the same limits.
    let types = include_str!("../src/types.d.ts");
    for name in self::documented("The limits are ", ".") {
        assert!(types.contains(&format!("    {name}?: number")), "{name}");
    }
}

/// The names of the options in the README and in the type declarations
#[test]
fn every_option_is_documented_and_has_a_type() {
    let readme = include_str!("../README.md");
    let table = readme.split_once("| Option |").expect("test: table").1;
    let rows = table
        .lines()
        .skip(2)
        .map_while(|line| line.strip_prefix("| "));
    let documented: Vec<&str> = rows
        .flat_map(|row| {
            let names = row.split_once(" |").expect("test: column").0;
            names.split('`').skip(1).step_by(2)
        })
        .collect();
    assert_eq!(documented, NAMES);

    let types = include_str!("../src/types.d.ts");
    let interface = types.split_once("interface FopOptions {").expect("test").1;
    let interface = interface.split_once("\n}\n").expect("test: end").0;
    let typed: Vec<&str> = interface
        .lines()
        .filter_map(|line| line.strip_prefix("    ")?.split_once("?: "))
        .map(|(name, _)| name)
        .collect();
    assert_eq!(typed, NAMES);
}

/// What an option does shows in the file, or in the options for the library.
#[test]
fn options_reach_the_library() {
    let options = json!({
        "title": "T", "author": "A", "subject": "S", "keywords": "K", "creationDate": 1500,
        "pdfVersion": "1.7", "pdfa": "PDF/A-2a", "pdfUa": true, "tagged": true,
        "ownerPassword": "o", "userPassword": "u", "encryption": "aes128",
        "forbid": ["print", "copy"], "compress": false, "name": null,
    });
    let options = Given::from(options).0.expect("test: options");
    let OutputOptions::Pdf(pdf) = options.output else {
        panic!("test: PDF");
    };
    let info = &pdf.information;
    let texts = [&info.title, &info.author, &info.subject, &info.keywords];
    assert_eq!(texts.map(Option::as_deref), ["T", "A", "S", "K"].map(Some));
    let time = std::time::UNIX_EPOCH + std::time::Duration::from_millis(1500);
    assert_eq!(pdf.produced_at, Some(time));
    assert_eq!(pdf.version, Some(fop::PdfVersion::V1_7));
    assert_eq!(pdf.pdfa, Some(fop::PdfALevel::A2a));
    assert!(pdf.is_ua && pdf.is_tagged);
    assert_eq!(pdf.compress, Some(false));
    let encryption = &pdf.encryption;
    assert_eq!(encryption.owner_password.as_deref(), Some("o"));
    assert_eq!(encryption.user_password.as_deref(), Some("u"));
    let algorithm = Some(fop::EncryptionAlgorithm::Aes128);
    assert_eq!(encryption.algorithm, algorithm);
    let permissions = fop::PdfPermissions {
        allow_print: false,
        allow_copy: false,
        ..Default::default()
    };
    assert_eq!(encryption.permissions, permissions);

    let options = Given::from(json!({"parameters": {"a": "x", "b": 1e21, "c": -0.0, "d": null}}));
    let parameters = options.0.expect("test: options").parameters;
    let expected = [("a", "x"), ("b", "1000000000000000000000"), ("c", "0")];
    assert_eq!(
        parameters,
        expected.map(|(name, value)| (name.into(), value.into()))
    );
}

/// The font in the format WOFF 1.0 (W3C Recommendation of 2012), whose tables may stay
/// uncompressed: a header of 44 bytes, and 20 bytes for each table
#[cfg(feature = "woff")]
fn woff(font: &[u8]) -> Vec<u8> {
    let word = |at: usize| u32::from_be_bytes([0, 1, 2, 3].map(|i| font[at + i]));
    let count = usize::from(font[5]);
    let start = 44 + 20 * count;
    let (mut directory, mut data) = (Vec::new(), Vec::new());
    for entry in (0..count).map(|table| 12 + 16 * table) {
        let (offset, length) = (word(entry + 8) as usize, word(entry + 12));
        let place = (start + data.len()) as u32;
        // Tag, offset, both lengths, and the check sum
        for field in [word(entry), place, length, length, word(entry + 4)] {
            directory.extend(field.to_be_bytes());
        }
        data.extend(&font[offset..offset + length as usize]);
        data.resize(data.len().next_multiple_of(4), 0);
    }
    let size = (start + data.len()) as u32;
    let tables = (count as u32) << 16;
    let mut file = b"wOFF".to_vec();
    let whole = font.len().next_multiple_of(4) as u32;
    for field in [word(0), size, tables, whole, 1 << 16, 0, 0, 0, 0, 0] {
        file.extend(field.to_be_bytes());
    }
    [file, directory, data].concat()
}

#[cfg(feature = "woff")]
#[test]
fn a_web_font_is_embedded_as_its_original() {
    let fo = document("<fo:block font-family='Boxes'>Hello</fo:block>");
    let files = [font(), woff(&font())].map(|font| {
        let mut processor = FopProcessor::new();
        let names = processor.add_font_bytes(&font).expect("test: font");
        assert_eq!(names, ["Boxes"]);
        convert(&mut processor, &fo, json!({"creationDate": 0})).0
    });
    assert!(contains(&files[0], "/FontFile2"));
    assert_eq!(files[0], files[1]);
}

#[test]
fn wrong_options_are_refused() {
    for (options, message) in [
        (
            json!({"titel": "x"}),
            "there is no option titel; there are: ",
        ),
        (json!({"title": 5}), "title must be a string, not 5"),
        (
            json!({"tagged": "yes"}),
            "tagged must be true or false, not \"yes\"",
        ),
        (
            json!({"title": "x", "format": "svg"}),
            "title is for the format pdf only, not for svg",
        ),
        (
            json!({"pdfa": "4"}),
            "pdfa: \"4\" is not a profile such as \"PDF/A-2b\" or \"2b\"",
        ),
        (
            json!({"pdfa": "2b", "userPassword": "x"}),
            "PDF/A-2b cannot be encrypted",
        ),
        (
            json!({"forbid": ["fly"]}),
            "forbid: there is no \"fly\", only \"print\", ",
        ),
        (
            json!({"creationDate": -1}),
            "creationDate must be a Date from 1970 on, or its milliseconds, not -1",
        ),
        (
            json!({"parameters": {"a": "1"}}),
            "parameters need a stylesheet",
        ),
        (
            json!({"stylesheet": 1}),
            "stylesheet must be a string or a Uint8Array, not 1",
        ),
    ] {
        let fo = document("<fo:block>A</fo:block>");
        let error = try_convert(&mut FopProcessor::new(), &fo, options).0;
        let error = error.expect_err("test: wrong");
        assert!(error.starts_with(message), "{error}");
    }
    let title = vec![("title".to_owned(), Item::Bytes(vec![1]))];
    let error = Options::from_items(title).expect_err("test: bytes");
    assert_eq!(error.message, "title cannot be a Uint8Array");
    assert_eq!(error.kind, "options");
}

const TWO_PAGES: &str = "<fo:block font-family='Boxes'>One</fo:block>\
     <fo:block font-family='Boxes' break-before='page' colour='red'>Two</fo:block>";

/// The files, the number of pages, and the names of the events
fn process(
    processor: &FopProcessor,
    fo: &str,
    options: Value,
) -> (Vec<Vec<u8>>, usize, Vec<String>) {
    let options = Given::from(options).0.expect("test: options");
    let sink = Arc::new(CollectSink::default());
    let result = processor.process_with(fo.into(), options, Arc::clone(&sink) as _);
    let (report, files) = result.expect("test: process");
    let ids = |events: &[fop::Event]| -> Vec<String> {
        events.iter().map(|event| event.id.to_string()).collect()
    };
    assert_eq!(ids(&report.events), ids(&sink.take()));
    (files, report.pages, ids(&report.events))
}

#[test]
fn a_file_for_each_page_or_for_all() {
    let mut processor = FopProcessor::new();
    processor.add_font_bytes(&font()).expect("test: font");
    let fo = document(TWO_PAGES);
    let mut formats = vec![
        ("pdf", 1, "%PDF-"),
        ("ps", 1, "%!PS"),
        ("svg", 2, "<?xml"),
        ("text", 1, "One"),
    ];
    if cfg!(feature = "raster") {
        formats.push(("png", 2, "PNG"));
        formats.push(("jpeg", 2, "JFIF"));
    }
    for (format, count, start) in formats {
        let (files, pages, events) = process(&processor, &fo, json!({"format": format}));
        assert_eq!((files.len(), pages), (count, 2), "{format}");
        for file in &files {
            assert!(contains(&file[..file.len().min(20)], start), "{format}");
        }
        assert_eq!(events, ["fo.unknown-property"], "{format}");
    }
}

/// 300 by 400 points at 144 dots per inch are 600 by 800 pixels.
#[cfg(feature = "raster")]
#[test]
fn pictures_have_the_resolution_that_was_asked_for() {
    let mut processor = FopProcessor::new();
    processor.add_font_bytes(&font()).expect("test: font");
    let fo = document("<fo:block font-family='Boxes'>One</fo:block>");
    let options = json!({"format": "png", "resolution": 144});
    let (png, _) = convert(&mut processor, &fo, options);
    // Width and height are the first fields of the first chunk.
    assert_eq!(png[16..24], [0, 0, 2, 88, 0, 0, 3, 32]);
    let sizes = [1, 100].map(|quality| {
        let options = json!({"format": "jpeg", "quality": quality});
        convert(&mut processor, &fo, options).0.len()
    });
    assert!(sizes[0] < sizes[1], "{sizes:?}");

    let (result, _) = try_convert(&mut processor, &document(TWO_PAGES), "png");
    let message = result.expect_err("test: two pages");
    assert!(message.starts_with("The document has 2 pages"), "{message}");
}

#[cfg(feature = "xslt")]
#[test]
fn a_stylesheet_has_a_limit_for_its_memory() {
    let doubles = "<xsl:stylesheet version='1.0' \
         xmlns:xsl='http://www.w3.org/1999/XSL/Transform'><xsl:template match='/' name='t'>\
         <xsl:param name='s' select='\"0123456789\"'/><xsl:call-template name='t'>\
         <xsl:with-param name='s' select='concat($s, $s)'/></xsl:call-template>\
         </xsl:template></xsl:stylesheet>";
    let mut processor = FopProcessor::new();
    for (limits, maximum) in [
        (json!({"maxStylesheetMemory": 5_000_000}), 5_000_000),
        (json!({"strict": true}), 100_000_000),
    ] {
        set_limits(&mut processor, limits).expect("test: limit");
        let sink = Arc::new(CollectSink::default());
        let options = Given::from(json!({"stylesheet": doubles, "format": "text"}))
            .0
            .expect("test: options");
        let error = processor.convert_with("<a/>".into(), options, sink);
        let error = error.expect_err("test: limit");
        let code = Some("stylesheet-memory");
        assert_eq!((error.kind, error.code.as_deref()), ("limit", code));
        let maximum = format!("(maximum {maximum}); the limit maxStylesheetMemory");
        assert!(error.message.contains(&maximum), "{}", error.message);
    }
}

/// The files that a stylesheet names have to be resources too.
#[cfg(feature = "xslt")]
#[test]
fn stylesheets() {
    let head = "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' \
         xmlns:fo='http://www.w3.org/1999/XSL/Format'>";
    let flow =
        document("<fo:block><xsl:value-of select='$who'/>, <xsl:apply-templates/></fo:block>");
    let flow = flow.split_once("?>").expect("test: declaration").1;
    let page = format!("{head}<xsl:param name='who'/><xsl:template match='/'>{flow}</xsl:template></xsl:stylesheet>");
    let main = format!("{head}<xsl:import href='../page.xsl'/></xsl:stylesheet>");
    let mut processor = FopProcessor::new();
    let options = |stylesheet: &str| json!({"stylesheet": stylesheet, "parameters": {"who": "you"}, "format": "text"});
    let text = |result: Vec<u8>| {
        String::from_utf8(result)
            .expect("test: UTF-8")
            .trim()
            .to_owned()
    };

    // As content
    let (output, _) = convert(&mut processor, "<a>hello</a>", options(&page));
    assert_eq!(text(output), "you, hello");
    // By name, with another one by a relative reference
    let missing = try_convert(&mut processor, "<a/>", options("xsl/main.xsl")).0;
    assert_eq!(
        missing,
        Err("there is no stylesheet xsl/main.xsl; addResource has to add it first".to_owned())
    );
    for (name, content) in [("xsl/main.xsl", &main), ("page.xsl", &page)] {
        let result = processor.add_resource_bytes(name, content.as_bytes());
        result.expect("test: resource");
    }
    let (output, _) = convert(&mut processor, "<a>hello</a>", options("xsl/main.xsl"));
    assert_eq!(text(output), "you, hello");

    // An error names the file, the line and the column.
    let wrong = page.replace("<xsl:apply-templates/>", "\n<xsl:nothing/>");
    processor
        .add_resource_bytes("page.xsl", wrong.as_bytes())
        .expect("test: resource");
    let options = Given::from(options("xsl/main.xsl"))
        .0
        .expect("test: options");
    let sink = Arc::new(CollectSink::default());
    let error = processor.convert_with("<a/>".into(), options, sink);
    let error = error.expect_err("test: no instruction");
    assert_eq!(error.kind, "stylesheet");
    assert_eq!(error.code.as_deref(), Some("XTSE0010"));
    assert_eq!(error.file.as_deref(), Some("page.xsl"));
    // `document` puts the flow into line 7, and here is one more line.
    assert_eq!(error.place, Some((8, 1)));
}

/// What the XML document names itself has to be a resource, and the error says so.
#[cfg(feature = "xslt")]
#[test]
fn external_entities() {
    let flow = document("<fo:block><xsl:value-of select='.'/></fo:block>");
    let flow = flow.split_once("?>").expect("test: declaration").1;
    let sheet = format!(
        "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' \
         xmlns:fo='http://www.w3.org/1999/XSL/Format'><xsl:template match='/'>{flow}\
         </xsl:template></xsl:stylesheet>"
    );
    let options = json!({"stylesheet": sheet, "format": "text"});
    let mut processor = FopProcessor::new();
    let entity = "<!DOCTYPE a [<!ENTITY e SYSTEM 'part.txt'>]>\n<a>&e;</a>";
    let error = try_convert(&mut processor, entity, options.clone()).0;
    let error = error.expect_err("test: not added");
    for text in [
        "2:4: the external general entity `&e;`",
        "addResource has to add it first",
    ] {
        assert!(error.contains(text), "{error}");
    }
    let doctype = "<!DOCTYPE a PUBLIC '-//X//EN' 'a.dtd'><a>text</a>";
    let (output, events) = convert(&mut processor, doctype, options.clone());
    assert!(contains(&output, "text"));
    assert_eq!(ids(&events), ["xslt.dtd-not-read"]);
    let message = events[0]["message"].to_string();
    assert!(
        message.contains("addResource has to add it first"),
        "{message}"
    );

    let added = processor.add_resource_bytes("part.txt", b"a part");
    added.expect("test: resource");
    let (output, _) = convert(&mut processor, entity, options);
    assert!(contains(&output, "a part"));
}

/// There are no fonts of the system here. What needs one names the method that adds it.
#[cfg(feature = "raster")]
#[test]
fn pictures_of_text_need_a_font() {
    let mut processor = FopProcessor::new();
    let fo = document("<fo:block font-family='Helvetica'>One</fo:block>");
    for format in ["png", "jpeg"] {
        let error = try_convert(&mut processor, &fo, format).0;
        let error = error.expect_err("test: no font");
        assert!(
            error.contains("the font Helvetica has to be drawn"),
            "{error}"
        );
        assert!(error.ends_with("; add the font with addFont"), "{error}");
    }
    // Without text no font is necessary.
    let drawing = document("<fo:block height='9pt' background-color='red'>\u{a0}</fo:block>");
    assert!(!convert(&mut processor, &drawing, "png").0.is_empty());
    processor.add_font_bytes(&font()).expect("test: font");
    assert!(!convert(&mut processor, &fo, "png").0.is_empty());
}

#[cfg(feature = "config")]
#[test]
fn a_configuration_names_resources() {
    use fop_wasm::options::XmlFile;

    let mut processor = FopProcessor::new();
    let name = XmlFile::Name("conf/fop.xconf".into());
    let error = processor.set_configuration_file(Some(name.clone()));
    let error = error.expect_err("test: missing");
    assert_eq!(error.kind, "io");
    let config = "<?xml version='1.0' encoding='ISO-8859-1'?><fop>\
         <default-page-settings width='200pt' height='100pt'/>\
         <renderers><renderer mime='application/pdf'><fonts>\
         <font embed-url='../f/boxes.ttf'><font-triplet name='Mine' weight='normal'/></font>\
         <font embed-url='none.ttf'/></fonts></renderer></renderers></fop>";
    for (name, content) in [
        ("conf/fop.xconf", config.as_bytes()),
        ("f/boxes.ttf", &font()),
    ] {
        let result = processor.add_resource_bytes(name, content);
        result.expect("test: resource");
    }
    let size = " page-width=\"300pt\" page-height=\"400pt\"";
    let fo = document("<fo:block font-family='Mine'>Hello</fo:block>").replace(size, "");
    for file in [name, XmlFile::Text(config.replace("../", ""))] {
        processor
            .set_configuration_file(Some(file))
            .expect("test: configuration");
        let (pdf, events) = convert(&mut processor, &fo, json!({"compress": false}));
        assert!(contains(&pdf, "+Boxes") && contains(&pdf, "/FontFile"));
        assert!(contains(&pdf, "/MediaBox [0 0 200 100]"));
        // Only the font that does not exist
        assert_eq!(ids(&events), ["config.no-effect"]);
        assert!(events[0]["message"]
            .as_str()
            .is_some_and(|text| text.contains("none.ttf")));
    }

    // One with an error changes nothing.
    let wrong = "<fop>\n<target-resolution>x</target-resolution></fop>";
    let wrong = processor.set_configuration_file(Some(XmlFile::Text(wrong.into())));
    let wrong = wrong.expect_err("test: wrong");
    assert_eq!((wrong.kind, wrong.place), ("options", Some((2, 1))));
    assert_eq!(wrong.file.as_deref(), Some("configuration"));
    let (pdf, _) = convert(&mut processor, &fo, "pdf");
    assert!(contains(&pdf, "+Boxes"));
    processor.set_configuration_file(None).expect("test: none");
    let (pdf, _) = convert(&mut processor, &fo, "pdf");
    assert!(!contains(&pdf, "+Boxes"));
}

/// The pattern divides "zyxwv" between the second and the third letter. The word is 32 points
/// wide in Times, and 40 with what is before it. U+2010 is the initial value of
/// `hyphenation-character`.
#[test]
fn patterns_for_hyphenation() {
    let mut processor = FopProcessor::new();
    let patterns = "<hyphenation-info><hyphen-min before='2' after='2'/>\
         <patterns>zy1x</patterns></hyphenation-info>";
    processor
        .add_resource_bytes("zz.xml", patterns.as_bytes())
        .expect("test: resource");
    assert!(processor.add_patterns("5", "zz.xml").is_err());
    let fo = document(
        "<fo:block-container width='34pt'><fo:block hyphenate='true' language='xx'>\
         a zyxwv</fo:block></fo:block-container>",
    );
    let lines = |processor: &mut FopProcessor| {
        let (text, _) = convert(processor, &fo, "text");
        let text = String::from_utf8(text).expect("test: UTF-8");
        text.split_whitespace()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    assert_eq!(lines(&mut processor), ["a", "zyxwv"]);
    processor.add_patterns("xx", "zz.xml").expect("test: add");
    assert_eq!(lines(&mut processor), ["a", "zy\u{2010}", "xwv"]);
}

#[test]
fn severities_and_validation() {
    let fo = document("<fo:block colour='red'>A</fo:block>");
    let mut processor = FopProcessor::new();
    let severities = |id: &str, value: &str| [(id.to_owned(), Value::from(value))];
    assert!(processor
        .set_severity_values(&severities("fo", "bad"))
        .is_err());
    processor
        .set_severity_values(&severities("fo", "error"))
        .expect("test: severity");
    let (_, events) = convert(&mut processor, &fo, "pdf");
    assert_eq!(events[0]["severity"], "error");
    processor
        .set_abort_severity(Some("error"))
        .expect("test: severity");
    let options = Options::from(Format::Pdf);
    let result = processor.convert_with(
        fo.as_str().into(),
        options,
        Arc::new(CollectSink::default()),
    );
    let error = result.expect_err("test: stops");
    assert_eq!(
        (error.kind, error.code.as_deref()),
        ("event", Some("fo.unknown-property"))
    );
    assert_eq!(error.place, Some((7, 1)));

    let mut processor = FopProcessor::new();
    processor.set_strictness(Some(true));
    assert!(try_convert(&mut processor, &fo, "pdf").0.is_err());
    processor.set_strictness(None);
    assert!(try_convert(&mut processor, &fo, "pdf").0.is_ok());
}

/// `check` reads the document, but does not look for its pictures.
#[test]
fn a_check_converts_nothing() {
    let processor = FopProcessor::new();
    let check = |fo: &str| {
        let sink = Arc::new(CollectSink::default());
        processor.check_with(fo.into(), Options::from(Format::Pdf), sink)
    };
    let fo = picture("none.bmp").replace("<fo:block>", "<fo:block colour='red'>");
    let report = check(&fo).expect("test: check");
    let ids: Vec<_> = report
        .events
        .iter()
        .map(|event| event.id.as_str())
        .collect();
    assert_eq!((report.pages, ids), (0, vec!["fo.unknown-property"]));
    // `document` puts the flow into line 7.
    let lost =
        document("<fo:block><fo:basic-link internal-destination='b'>A</fo:basic-link></fo:block>");
    let report = check(&lost).expect("test: check");
    let found = report.events.iter();
    let found: Vec<_> = found
        .map(|event| (event.id.as_str(), event.location.map(|place| place.line)))
        .collect();
    assert_eq!(found, [("layout.unresolved-reference", Some(7))]);
    let wrong = check(&document("<fo:block>A</fo:blok>")).expect_err("test: XML");
    assert_eq!(wrong.kind, "document");
    assert_eq!(wrong.place.map(|place| place.0), Some(7));
}
